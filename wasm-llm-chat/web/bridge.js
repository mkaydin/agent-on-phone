// bridge.js — thin JS glue between the Rust/WASM chat UI and the Rust/WASM cera engine.
// All model inference happens locally in this browser through WebGPU (wgpu -> WebGPU).
import init, { WebGpuSession, TurboQuantConfig, ceraVersion } from "/vendor/cera/cera_wasm.js";
import { analyzeData } from "/data-report.js";

const MODEL_CACHE = "llm-chat-models-v1";

let readyPromise = null;
let session = null;
let busy = false;
let cancelRequested = false;
let activeCancel = null;
let loadedCtx = 512;

// Android phones: cera's WASM CPU engine in a dedicated worker. The Galaxy A11's Adreno 506
// GPU process intermittently crashes under long WebGPU prefill (Vulkan/Dawn device lost);
// the CPU worker avoids the GPU entirely while keeping the page responsive. Desktop and iOS
// keep the fast WebGPU path.
const CPU_LLM_WORKER = (typeof navigator !== 'undefined') && /Android/i.test(navigator.userAgent || '') && (typeof Worker !== 'undefined');
let cpuWorker = null;
let cpuReady = false;
let cpuModelUrl = null;
let cpuReloadPromise = null;
let cpuActiveRun = null;
function terminateCpuWorker() {
  if (cpuWorker) { try { cpuWorker.terminate(); } catch (_) { /* ignore */ } }
  cpuWorker = null;
  cpuReady = false;
}
function bootCpuWorker(worker, buffer, ctx) {
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => reject(new Error('CPU worker model load timed out')), 60000);
    worker.onmessage = (ev) => {
      const d = ev.data || {};
      if (d.type === 'ready') { clearTimeout(timer); resolve(d); }
      else if (d.type === 'error') { clearTimeout(timer); reject(new Error(d.error || 'CPU worker failed to load model')); }
    };
    worker.onerror = (ev) => { clearTimeout(timer); reject(new Error('CPU worker failed: ' + ((ev && ev.message) || 'module load error'))); };
    worker.postMessage({ cmd: 'load', bytes: buffer, ctx }, [buffer]);
  });
}
// After a Cancel terminates the worker mid-decode, rebuild it from the browser model cache.
async function restoreCpuWorkerFromCache() {
  if (!cpuModelUrl) return false;
  cpuReloadPromise = (async () => {
    const cache = await openCache();
    const hit = cache ? await cache.match(cpuModelUrl) : null;
    if (!hit) throw new Error('model is not in browser cache for reload');
    const buf = await hit.arrayBuffer();
    const worker = new Worker('/llm-worker.js', { type: 'module' });
    await bootCpuWorker(worker, buf, loadedCtx);
    cpuWorker = worker;
    cpuReady = true;
    return true;
  })();
  try { return await cpuReloadPromise; } finally { cpuReloadPromise = null; }
}

function ensureEngine() {
  if (!readyPromise) readyPromise = init();
  return readyPromise;
}

async function openCache() {
  try {
    if (typeof caches !== "undefined") return await caches.open(MODEL_CACHE);
  } catch (e) {
    console.warn("Cache API unavailable:", e);
  }
  return null;
}

function stripSpecials(s) {
  if (!s) return "";
  return String(s)
    .replace(/<\|im_end\|>/g, "")
    .replace(/<\|im_end\|>\s*/g, "")
    .replace(/<\|endoftext\|>/g, "")
    .replace(/<\|eot_id\|>/g, "")
    .replace(/<\/s>/g, "");
}

function chatmlFallback(messages) {
  let out = "";
  for (const m of messages) {
    const content = String(m.content ?? "").trim();
    if (!content && m.role !== "assistant") continue;
    out += `<|im_start|>${m.role}\n${content}<|im_end|>\n`;
  }
  out += "<|im_start|>assistant\n";
  return out;
}

/** Probe engine + WebGPU adapter. Resolves to JSON {webgpu, gpu, version, error}. */
export async function initEngine() {
  let webgpu = false;
  let gpu = "none";
  let error = null;
  try {
    await ensureEngine();
  } catch (e) {
    return JSON.stringify({ webgpu: false, gpu: "none", version: "unavailable", error: "Engine failed to load: " + String(e) });
  }
  try {
    if (typeof navigator !== "undefined" && "gpu" in navigator && navigator.gpu) {
      const adapter = await navigator.gpu.requestAdapter();
      if (adapter) {
        let info = null;
        try {
          info = adapter.info || (adapter.requestAdapterInfo ? await adapter.requestAdapterInfo() : null);
        } catch (_) { /* ignore */ }
        const bits = info ? [info.vendor, info.architecture, info.device, info.description].filter(Boolean) : [];
        gpu = bits.join(" · ") || "WebGPU adapter";
        webgpu = true;
      } else {
        error = "navigator.gpu exists but no WebGPU adapter was returned";
      }
    } else {
      error = "navigator.gpu is not available (needs Chrome 121+ on Android 12+ in a secure context)";
    }
  } catch (e) {
    error = String(e);
  }
  let version = "";
  try { version = ceraVersion(); } catch (_) { version = "unknown"; }
  return JSON.stringify({ webgpu, gpu, version, error });
}

/** Ask whether a model URL is already in the browser Cache Storage. */
export async function cacheStatus(url) {
  try {
    const cache = await openCache();
    if (!cache) return JSON.stringify({ cached: false });
    const hit = await cache.match(url);
    return JSON.stringify({ cached: !!hit });
  } catch (e) {
    return JSON.stringify({ cached: false });
  }
}

/** Estimate browser storage usage. */
export async function storageEstimate() {
  try {
    if (navigator.storage && navigator.storage.estimate) {
      const est = await navigator.storage.estimate();
      return JSON.stringify({ usage: est.usage || 0, quota: est.quota || 0 });
    }
  } catch (_) { /* ignore */ }
  return JSON.stringify({ usage: 0, quota: 0 });
}

/**
 * Download (or read from Cache Storage) a GGUF model and upload it to WebGPU.
 * onProgress(loaded, total, cached, stage) where stage is "download" | "cache" | "gpu".
 * useTurbo enables TurboQuant compressed KV (works for Q8_0/F16; broken for Q4_0).
 * Resolves to JSON {ok, adapter, kv, bytes, cached, load_ms}.
 */
export async function loadModel(url, contextSize, useTurbo, onProgress) {
  if (busy) throw new Error("The engine is busy — wait for the current operation to finish.");
  busy = true;
  const started = performance.now();
  // Android: free the previous CPU worker's memory BEFORE reading/downloading the next model —
  // loading a 230 MB report model while the 135M model is still resident OOMs the 2 GB A11.
  if (CPU_LLM_WORKER) terminateCpuWorker();
  const report = (loaded, total, cached, stage) => {
    try { onProgress(loaded, total, !!cached, stage); } catch (e) { console.warn(e); }
  };
  try {
    await ensureEngine();
    if (!(typeof navigator !== "undefined" && "gpu" in navigator && navigator.gpu)) {
      throw new Error("WebGPU is not available here. Use Chrome 121+ on Android 12+ over http://localhost (adb reverse) or HTTPS.");
    }
    const ctx = Number.isFinite(contextSize) && contextSize >= 128 ? Math.floor(contextSize) : 2048;
    const cache = await openCache();

    let bytes = null;
    let cached = false;

    if (cache) {
      try {
        const hit = await cache.match(url);
        if (hit) {
          const ab = await hit.arrayBuffer();
          bytes = new Uint8Array(ab);
          cached = true;
          report(bytes.length, bytes.length, true, "cache");
        }
      } catch (e) {
        console.warn("cache read failed:", e);
      }
    }

    if (!bytes) {
      let resp;
      try {
        resp = await fetch(url);
      } catch (e) {
        throw new Error("Model download failed (network): " + String(e));
      }
      if (!resp.ok) throw new Error(`Model download failed: HTTP ${resp.status} ${resp.statusText}`);

      const total = Number(resp.headers.get("content-length") || 0);
      const reader = resp.body.getReader();
      let offset = 0;
      let chunks = [];
      let lastReport = 0;
      let buffer = total > 0 ? new Uint8Array(total) : null;
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        const len = value.byteLength;
        if (buffer) {
          if (offset + len > buffer.length) {
            const grown = new Uint8Array(Math.max(buffer.length * 2, offset + len));
            grown.set(buffer.subarray(0, offset));
            buffer = grown;
          }
          buffer.set(value, offset);
        } else {
          chunks.push(value);
        }
        offset += len;
        const now = performance.now();
        if (now - lastReport > 90) {
          lastReport = now;
          report(offset, total || offset, false, "download");
        }
      }
      if (buffer) {
        bytes = offset === buffer.length ? buffer : buffer.subarray(0, offset);
      } else {
        bytes = new Uint8Array(offset);
        let pos = 0;
        for (const c of chunks) { bytes.set(c, pos); pos += c.byteLength; }
        chunks = null;
      }
      report(offset, total || offset, false, "download");
      // Store the finished response (a streaming clone passed to Cache.put() fails with a
      // NetworkError in current Chrome; a fresh Response over the downloaded bytes works).
      // On 2 GB Android phones skip Cache Storage for models > 160 MB: the extra write/copy
      // pushes the renderer into lmkd OOM (the 230 MB report model is streamed from the PC on
      // demand instead — ~7 s over USB).
      const skipCache = CPU_LLM_WORKER && bytes.length > 160 * 1024 * 1024;
      if (cache && !skipCache) {
        try {
          await cache.put(url, new Response(bytes, {
            headers: { "Content-Type": "application/octet-stream", "Content-Length": String(bytes.length) },
          }));
        } catch (e) {
          console.warn("cache put failed (model still works for this visit):", e);
        }
      }
    }

    const bytesLen = bytes.length;
    if (CPU_LLM_WORKER) {
      terminateCpuWorker();
      if (session) {
        try { session.free(); } catch (e) { console.warn("old session free failed:", e); }
        session = null;
      }
      report(bytesLen, bytesLen, cached, "cpu");
      const worker = new Worker('/llm-worker.js', { type: 'module' });
      // Transfer the existing ArrayBuffer when possible (zero copy) instead of slicing it:
      // duplicating a 230 MB model on a 2 GB phone OOMs the renderer.
      const exact = bytes.byteOffset === 0 && bytes.byteLength === bytes.buffer.byteLength;
      const payload = exact
        ? bytes.buffer
        : bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
      bytes = null;
      try {
        const ready = await bootCpuWorker(worker, payload, ctx);
        cpuWorker = worker;
        cpuReady = true;
        loadedCtx = ctx;
        cpuModelUrl = url;
        report(bytesLen, bytesLen, cached, "ready");
        return JSON.stringify({
          ok: true,
          adapter: String(ready.adapter || 'WASM SIMD'),
          kv: 'uncompressed',
          bytes: bytesLen,
          cached,
          load_ms: Math.round(performance.now() - started),
          worker: true,
        });
      } catch (e) {
        try { worker.terminate(); } catch (_) { /* ignore */ }
        throw e;
      }
    }

    report(bytesLen, bytesLen, cached, "gpu");

    // Free a previously loaded model before allocating the new one on the GPU.
    if (session) {
      try { session.free(); } catch (e) { console.warn("old session free failed:", e); }
      session = null;
    }
    // TurboQuant compresses the GPU KV cache (~3-bit keys / ~2-bit values) but
    // is only reliable for some quantizations (Q8_0/F16); Q4_0 uses plain f32 KV.
    loadedCtx = ctx;
    const kvConfig = useTurbo ? new TurboQuantConfig(42n) : null;
    session = await WebGpuSession.create(bytes, ctx, kvConfig);
    bytes = null;
    const out = {
      ok: true,
      adapter: String(session.adapter || "WebGPU"),
      kv: String(session.kvCompression || "uncompressed"),
      bytes: bytesLen,
      cached,
      load_ms: Math.round(performance.now() - started),
    };
    report(bytesLen, bytesLen, cached, "ready");
    return JSON.stringify(out);
  } finally {
    busy = false;
  }
}

/**
 * Generate a reply for an OpenAI-style messages array.
 * onToken(piece) streams clean text chunks as they arrive.
 * Resolves to JSON {ok, text, tokens, ms, tps, cancelled}.
 */
export async function generate(messagesJson, optsJson, onToken, onProgress) {
  if (busy) throw new Error("The engine is busy — wait for the current operation to finish.");
  if (CPU_LLM_WORKER && !cpuWorker && cpuReloadPromise) {
    // A previous Cancel is rebuilding the worker from browser cache; wait for it.
    try { await cpuReloadPromise; } catch (e) { throw new Error('Model reload failed after Stop: ' + String(e)); }
  }
  if (cpuWorker && cpuReady) {
    busy = true;
    cancelRequested = false;
    const t0 = performance.now();
    try {
      const messages = JSON.parse(messagesJson);
      const opts = JSON.parse(optsJson || "{}");
      const maxTokens = Math.max(1, Math.min(4096, Math.floor(Number(opts.max_tokens) || 256)));
      const temperature = Number.isFinite(Number(opts.temperature)) ? Math.max(0, Math.min(2, Number(opts.temperature))) : 0.7;
      const topP = Number.isFinite(Number(opts.top_p)) ? Math.max(0.05, Math.min(1, Number(opts.top_p))) : 0.95;
      const topK = Number.isFinite(Number(opts.top_k)) ? Math.max(1, Math.floor(Number(opts.top_k))) : 40;
      const w = cpuWorker;
      return await new Promise((resolve, reject) => {
        const run = { worker: w, partial: "", settled: false, phase: "", t0, timer: null, finishCancelled: null };
        cpuActiveRun = run;
        const detach = () => {
          if (run.timer) { clearTimeout(run.timer); run.timer = null; }
          w.onmessage = null;
          w.onerror = null;
          if (cpuActiveRun === run) cpuActiveRun = null;
          run.settled = true;
        };
        run.finishCancelled = (payload) => { if (run.settled) return; detach(); resolve(JSON.stringify(payload)); };
        w.onmessage = (ev) => {
          const d = ev.data || {};
          if (d.type === 'phase') { run.phase = String(d.phase || ''); return; }
          if (d.type === 'prefill') {
            try { if (typeof onProgress === 'function') onProgress(Number(d.done) || 0, Number(d.total) || 0); } catch (_) { /* ignore */ }
            return;
          }
          if (d.type === 'token') {
            const clean = stripSpecials(d.text || "");
            if (!clean) return;
            run.partial += clean;
            try { onToken(clean); } catch (e) { console.warn("onToken failed:", e); }
          } else if (d.type === 'done') {
            if (run.settled) return;
            const ms = Number(d.ms) || Math.round(performance.now() - t0);
            const tokens = Number(d.tokens) || 0;
            const finalText = (d.text !== undefined && d.text !== "" ? String(d.text) : run.partial).trimEnd();
            detach();
            resolve(JSON.stringify({
              ok: true,
              text: finalText,
              tokens,
              prompt_tokens: Number(d.prompt_tokens) || 0,
              prefill_ms: Number(d.prefill_ms) || 0,
              ms,
              tps: ms > 0 ? Number((tokens / (ms / 1000)).toFixed(2)) : 0,
              cancelled: !!d.cancelled,
            }));
          } else if (d.type === 'error') {
            if (run.settled) return;
            detach();
            reject(new Error(d.error || 'CPU worker generation failed'));
          }
        };
        w.onerror = (ev) => {
          if (run.settled) return;
          detach();
          reject(new Error('CPU worker crashed: ' + ((ev && ev.message) || 'worker error')));
        };
        w.postMessage({ cmd: 'generate', messages, maxTokens, temperature, topP, topK, ctx: loadedCtx });
      });
    } finally {
      busy = false;
    }
  }
  if (!session) throw new Error("No model is loaded yet.");
  busy = true;
  cancelRequested = false;
  let partial = "";
  let tokenizer = null;
  try {
    const messages = JSON.parse(messagesJson);
    const opts = JSON.parse(optsJson || "{}");
    const maxTokens = Math.max(1, Math.min(4096, Math.floor(Number(opts.max_tokens) || 256)));
    const temperature = Number.isFinite(Number(opts.temperature)) ? Math.max(0, Math.min(2, Number(opts.temperature))) : 0.7;
    const topP = Number.isFinite(Number(opts.top_p)) ? Math.max(0.05, Math.min(1, Number(opts.top_p))) : 0.95;
    const topK = Number.isFinite(Number(opts.top_k)) ? Math.max(1, Math.floor(Number(opts.top_k))) : 40;

    session.reset();
    session.clearCancel();
    // A separate handle avoids touching the session while generate() borrows it.
    activeCancel = session.cancelHandle();

    tokenizer = session.tokenizer;
    let prompt = "";
    try {
      prompt = tokenizer.applyChatTemplate(messages, true);
    } catch (e) {
      console.warn("applyChatTemplate failed; using ChatML fallback:", e);
    }
    if (!prompt || typeof prompt !== "string") prompt = chatmlFallback(messages);
    if (!/<\|im_start\|>assistant\s*$/.test(prompt)) {
      // Safety net for templates that omitted the generation prompt.
      const last = messages[messages.length - 1];
      if (last && last.role === "assistant") {
        // already ends with assistant turn; nothing to append
      } else if (!prompt.endsWith("<|im_start|>assistant\n")) {
        prompt += "<|im_start|>assistant\n";
      }
    }

    const t0 = performance.now();
    let raw = "";
    let generationError = null;
    try {
      raw = await session.generate(prompt, maxTokens, temperature, topP, topK, null, (piece) => {
        const clean = stripSpecials(piece);
        if (!clean) return;
        partial += clean;
        try { onToken(clean); } catch (e) { console.warn("onToken failed:", e); }
      });
    } catch (e) {
      if (cancelRequested) {
        generationError = null; // partial output is a valid stopped reply
      } else {
        generationError = e;
      }
    }
    if (generationError) throw generationError;
    const ms = performance.now() - t0;
    let finalText = typeof raw === "string" && raw.length > 0 ? stripSpecials(raw) : partial;
    if (!finalText || finalText.startsWith("<|im_")) {
      // Some paths return only the prompt echo; prefer what streamed.
      if (partial.length > 0) finalText = partial;
    }
    finalText = finalText.trimEnd();
    let tokenCount = 0;
    try { tokenCount = tokenizer.encode(finalText).length; } catch (_) { tokenCount = Math.max(1, Math.round(finalText.length / 4)); }
    return JSON.stringify({
      ok: true,
      text: finalText,
      tokens: tokenCount,
      ms: Math.round(ms),
      tps: ms > 0 ? Number((tokenCount / (ms / 1000)).toFixed(2)) : 0,
      cancelled: cancelRequested,
    });
  } finally {
    if (tokenizer) { try { tokenizer.free(); } catch (_) { /* ignore */ } }
    if (activeCancel) { try { activeCancel.free(); } catch (_) { /* ignore */ } activeCancel = null; }
    busy = false;
  }
}

/** Ask the running GPU generation to stop after the current token. */
export function cancelGenerate() {
  cancelRequested = true;
  if (cpuWorker && cpuReady) {
    const run = cpuActiveRun;
    try { cpuWorker.postMessage({ cmd: 'cancel' }); } catch (_) { /* ignore */ }
    const forceStop = () => {
      if (!run || run.settled) return;
      const w = run.worker;
      try { w.terminate(); } catch (_) { /* ignore */ }
      if (cpuWorker === w) { cpuWorker = null; cpuReady = false; }
      const ms = Math.round(performance.now() - run.t0);
      const text = run.partial;
      const tokens = text ? text.split(/\s+/).filter(Boolean).length : 0;
      // finishCancelled detaches handlers, clears the timer, marks settled and resolves generate().
      if (typeof run.finishCancelled === 'function') run.finishCancelled({ ok: true, text, tokens, ms, tps: 0, cancelled: true });
      // Rebuild the worker from the cached GGUF so the next question works without a reload.
      restoreCpuWorkerFromCache().catch((e) => console.warn('CPU worker reload after Stop failed:', e));
    };
    if (run && !run.settled) {
      if (run.phase === 'prefill') {
        // Worker checks the cancel flag between prefill chunks (<= ~8 s); force it if it stalls.
        if (!run.timer) run.timer = setTimeout(forceStop, 12000);
      } else if (run.phase === 'decode') {
        // Decode is one synchronous cera call; terminating and reloading is the only interrupt.
        if (!run.timer) run.timer = setTimeout(forceStop, 80);
      }
    }
  }
  if (activeCancel) {
    try { activeCancel.cancel(); } catch (e) { console.warn("cancel failed:", e); }
  }
}

/** Free the GPU session (the cached GGUF stays in Cache Storage). */
export function unloadModel() {
  if (busy) return JSON.stringify({ ok: false, reason: "busy" });
  terminateCpuWorker();
  if (session) {
    try { session.free(); } catch (e) { console.warn("free failed:", e); }
    session = null;
  }
  return JSON.stringify({ ok: true });
}

export function debugInfo() {
  return JSON.stringify({ hasSession: !!session, busy, cancelRequested, cpuWorker: !!cpuWorker, cpuReady, loadedCtx });
}


// ───────────────────────────── attached-file token fitting ─────────────────────────────
// "Ask about a file" without RAG: the file text is included directly in the prompt.
// fitText(text, maxTokens) returns the longest character prefix that fits the model's
// tokenizer budget, using the loaded model's own tokenizer (WebGPU session or CPU worker).
let fitSeq = 0;

function fitWithTokenizer(tk, text, limit) {
  const s = String(text ?? "");
  const chars = Array.from(s);
  const totalTokens = tk.encode(s).length;
  if (totalTokens <= limit) {
    return { ok: true, text: s, tokens: totalTokens, total_tokens: totalTokens, total_chars: chars.length, shown_chars: chars.length, truncated: false };
  }
  let lo = 0, hi = chars.length, best = "", bestTok = 0;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    const sub = chars.slice(0, mid).join("");
    const tok = tk.encode(sub).length;
    if (tok <= limit) { best = sub; bestTok = tok; lo = mid + 1; } else { hi = mid - 1; }
  }
  return { ok: true, text: best, tokens: bestTok, total_tokens: totalTokens, total_chars: chars.length, shown_chars: Array.from(best).length, truncated: true };
}

/**
 * Fit a text file into at most `maxTokens` of the loaded model's context.
 * Resolves to JSON {ok, text, tokens, total_tokens, total_chars, shown_chars, truncated}.
 */
export async function fitText(text, maxTokens) {
  const limit = Math.max(16, Math.floor(Number(maxTokens) || 256));
  if (CPU_LLM_WORKER && !cpuWorker && cpuReloadPromise) {
    try { await cpuReloadPromise; } catch (e) { throw new Error("Model reload failed after Stop: " + String(e)); }
  }
  if (cpuWorker && cpuReady) {
    return await new Promise((resolve, reject) => {
      const w = cpuWorker;
      const id = ++fitSeq;
      let settled = false;
      const cleanup = () => { clearTimeout(timer); w.onmessage = null; w.onerror = null; };
      const timer = setTimeout(() => {
        if (settled) return;
        settled = true;
        cleanup();
        reject(new Error("Timed out measuring the attached file against the model context"));
      }, 30000);
      w.onmessage = (ev) => {
        const d = ev.data || {};
        if (d.type !== 'fit' || d.id !== id) return;
        if (settled) return;
        settled = true;
        cleanup();
        if (d.ok) resolve(JSON.stringify(d));
        else reject(new Error(d.error || "Could not fit the file into the context"));
      };
      w.onerror = (ev) => {
        if (settled) return;
        settled = true;
        cleanup();
        reject(new Error("CPU worker error while measuring the attached file"));
      };
      w.postMessage({ cmd: 'fit', id, text: String(text), maxTokens: limit });
    });
  }
  if (!session) throw new Error("No model is loaded");
  const tk = session.tokenizer;
  try {
    return JSON.stringify(fitWithTokenizer(tk, text, limit));
  } finally {
    try { tk.free(); } catch (_) { /* ignore */ }
  }
}


/** Synchronous local analysis of an uploaded text file for LLM summary reports (no RAG). */
export function analyzeFile(text, maxFactsChars) {
  try {
    return JSON.stringify(analyzeData(text, maxFactsChars));
  } catch (e) {
    return JSON.stringify({ ok: false, error: String(e), report_lines: [] });
  }
}
