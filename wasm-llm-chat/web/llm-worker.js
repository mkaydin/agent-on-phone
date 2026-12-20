// web/llm-worker.js — cera CPU (WASM SIMD) engine inside a dedicated worker for Android phones.
//
// Why: on the Galaxy A11 (Adreno 506 / Android 12), long WebGPU prefill through cera 0.7.6
// intermittently crashes Chrome's GPU process (Vulkan/Dawn device lost after ~45-100 s of
// compute). The WASM CPU engine is only slightly slower here (measured ~1.1-1.2 s per prefill
// token, ~1.4 s per decoded token) and never touches the GPU. Running it in a worker keeps the
// Rust UI responsive and lets token streaming and Cancel keep working.
let mod = null;
let engine = null;
let session = null;
let tokenizer = null;
let ready = false;
let cancelFlag = false;

function cleanSpecials(s) {
  return String(s || "")
    .replace(/<\|im_end\|>/g, "")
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

async function doLoad(msg) {
  const t0 = performance.now();
  try {
    if (engine) {
      try { session?.free(); } catch (_) {}
      try { engine.free(); } catch (_) {}
      session = null; engine = null; tokenizer = null; ready = false;
    }
    if (!mod) {
      mod = await import('/vendor/cera/cera_wasm.js');
      await mod.default();
    }
    const bytes = new Uint8Array(msg.bytes);
    const len = bytes.byteLength;
    engine = mod.CeraEngine.fromGgufBytes(bytes, msg.ctx);
    const cfg = new mod.SessionConfig();
    cfg.maxSeqLen = msg.ctx;
    cfg.kvCompression = null;
    session = engine.newSession(cfg);
    tokenizer = engine.tokenizer;
    ready = true;
    self.postMessage({
      type: 'ready',
      ms: Math.round(performance.now() - t0),
      kv: 'uncompressed',
      adapter: 'WASM SIMD',
      bytes: len,
    });
  } catch (e) {
    ready = false;
    self.postMessage({ type: 'error', error: String((e && e.message) || e) });
  }
}

async function doGenerate(msg) {
  const t0 = performance.now();
  const messages = msg.messages || [];
  const maxTokens = Math.max(1, Math.min(4096, Math.floor(Number(msg.maxTokens) || 192)));
  const temperature = Number.isFinite(Number(msg.temperature)) ? Math.max(0, Math.min(2, Number(msg.temperature))) : 0.7;
  const topP = Number.isFinite(Number(msg.topP)) ? Math.max(0.05, Math.min(1, Number(msg.topP))) : 0.95;
  const topK = Math.max(1, Math.floor(Number(msg.topK) || 40));
  const ctx = Math.max(128, Math.floor(Number(msg.ctx) || 512));
  cancelFlag = false;
  try {
    if (!session || !tokenizer || !ready) throw new Error('No model loaded in worker');
    let prompt = '';
    try { prompt = tokenizer.applyChatTemplate(messages, true); } catch (_) { prompt = ''; }
    if (!prompt || typeof prompt !== 'string') prompt = chatmlFallback(messages);
    const ids = tokenizer.encode(prompt);
    if (ids.length >= ctx - 2) {
      throw new Error(`prompt (${ids.length} tokens) does not fit the ${ctx}-token phone context`);
    }
    session.reset();
    session.clearCancel();
    // Chunked prefill: yield between small chunks so Cancel messages and progress get through.
    const PREFILL_CHUNK = 6;
    const prefillStart = performance.now();
    self.postMessage({ type: 'phase', phase: 'prefill' });
    for (let i = 0; i < ids.length; i += PREFILL_CHUNK) {
      if (cancelFlag) {
        self.postMessage({ type: 'done', text: '', tokens: 0, ms: Math.round(performance.now() - t0), cancelled: true });
        return;
      }
      const end = Math.min(i + PREFILL_CHUNK, ids.length);
      const chunk = ids.slice(i, end);
      session.appendTokens(chunk);
      self.postMessage({ type: 'prefill', done: end, total: ids.length, ms: Math.round(performance.now() - prefillStart) });
      await new Promise(r => setTimeout(r, 0));
    }
    const prefillMs = Math.round(performance.now() - prefillStart);
    // Decode is one synchronous cera call; a Cancel arriving now is handled by the page
    // terminating this worker and reloading the model from Cache Storage.
    self.postMessage({ type: 'phase', phase: 'decode' });
    const opts = new mod.GenerateOpts();
    opts.maxTokens = maxTokens;
    opts.temperature = temperature;
    opts.topP = topP;
    opts.topK = topK;
    // Deliver each token as it is decoded (token ids -> incremental decode).
    opts.flushEveryTokens = 1;
    opts.flushEveryMs = 0;
    const allIds = [];
    let emitted = '';
    let summary = null;
    let finish = '';
    let tokens = 0;
    try {
      summary = session.generate(opts, (tokIds) => {
        const arr = tokIds instanceof Uint32Array ? tokIds : new Uint32Array(tokIds || []);
        if (!arr.length) return;
        for (let k = 0; k < arr.length; k++) allIds.push(arr[k]);
        tokens = allIds.length;
        const full = cleanSpecials(tokenizer.decode(new Uint32Array(allIds)));
        if (full.length > emitted.length) {
          const piece = full.slice(emitted.length);
          emitted = full;
          self.postMessage({ type: 'token', text: piece });
        }
      });
      finish = String(summary.finishReason || '');
    } finally {
      try { summary?.free(); } catch (_) {}
      try { opts.free(); } catch (_) {}
    }
    self.postMessage({
      type: 'done',
      text: emitted,
      tokens,
      prompt_tokens: ids.length,
      prefill_ms: prefillMs,
      ms: Math.round(performance.now() - t0),
      prefillMs,
      cancelled: finish === 'Cancelled' || cancelFlag,
      finish,
    });
  } catch (e) {
    self.postMessage({ type: 'error', error: String((e && e.message) || e), ms: Math.round(performance.now() - t0) });
  }
}

// Return the longest character prefix of `text` whose token count is <= maxTokens.
// Uses the loaded model's own tokenizer so attached files fill the context exactly.
function doFit(msg) {
  try {
    if (!tokenizer) throw new Error('No model loaded');
    const s = String(msg.text || '');
    const limit = Math.max(16, Math.floor(Number(msg.maxTokens) || 256));
    const chars = Array.from(s);
    const totalTokens = tokenizer.encode(s).length;
    if (totalTokens <= limit) {
      self.postMessage({ type: 'fit', id: msg.id, ok: true, text: s, tokens: totalTokens, total_tokens: totalTokens, total_chars: chars.length, shown_chars: chars.length, truncated: false });
      return;
    }
    let lo = 0, hi = chars.length, best = '', bestTok = 0;
    while (lo <= hi) {
      const mid = (lo + hi) >> 1;
      const sub = chars.slice(0, mid).join('');
      const tok = tokenizer.encode(sub).length;
      if (tok <= limit) { best = sub; bestTok = tok; lo = mid + 1; } else { hi = mid - 1; }
    }
    self.postMessage({ type: 'fit', id: msg.id, ok: true, text: best, tokens: bestTok, total_tokens: totalTokens, total_chars: chars.length, shown_chars: Array.from(best).length, truncated: true });
  } catch (e) {
    self.postMessage({ type: 'fit', id: msg.id, ok: false, error: String((e && e.message) || e) });
  }
}

self.onmessage = async (ev) => {
  const d = ev.data || {};
  if (d.cmd === 'load') { await doLoad(d); return; }
  if (d.cmd === 'generate') { await doGenerate(d); return; }
  if (d.cmd === 'cancel') { cancelFlag = true; return; }
  if (d.cmd === 'fit') { doFit(d); return; }
};
