# Local LLM Chat — Rust/WASM + local inference on phone or PC

A tiny, fully client-side chat app. The **chat UI is Rust compiled to WebAssembly**, the
**inference engine is cera 0.7.6 compiled to WebAssembly**, and the **GGUF models are downloaded
from this PC into the browser** and run locally on the device. The PC server only serves static
files — no prompt, token, reply or attached file ever leaves the browser.

- **Desktop & iPhone:** cera's WebGPU engine (wgpu → WebGPU).
- **Android phones:** the same cera engine on its **WASM CPU backend inside a dedicated worker**
  (reliable on the Galaxy A11's Adreno 506, where long WebGPU prefills crash Chrome's GPU
  process).
- **Chat only — no RAG:** no embeddings model, vector store, chunking or retrieval pipeline.
- **Attach a file & ask:** text from the attached file goes **directly into the prompt**.
- **LLM summary reports:** a **Report** button asks the local LLM to write a summary report
  about the attached file. A small pure-JS analyzer turns the file into short factual lines
  first; on Android the app auto-loads a 360M report model, generates the report locally, then
  restores your previous chat model.

| Phone: file attached | Phone: answer from the file |
|---|---|
| ![phone file attached](docs/screenshot-phone-file-attached.png) | ![phone file answer](docs/screenshot-phone-file-answer.png) |

| Phone: LLM summary report |
|---|
| ![phone llm report](docs/screenshot-phone-llm-report.png) |

More screenshots: `docs/screenshot-phone-llm-report-restored.png`,
`docs/screenshot-models.png`, `docs/screenshot-chat.png`,
`docs/screenshot-file-attached.png`, `docs/screenshot-file-answer.png`.

---

## Quick start

The server runs **HTTP on `:8080`** (PC + Android USB) and **HTTPS on `:8443`**
(iPhone/iPad + LAN). `adb reverse tcp:8080 tcp:8080` is configured for an attached Android
phone. To (re)start later:

```bash
cd wasm-llm-chat
scripts/serve.sh   # builds server if needed, generates certs if missing, sets adb reverse, serves :8080 + :8443
```

- **PC:** <http://localhost:8080>
- **Android (USB):** open `http://localhost:8080` in Chrome on the phone.
- **iPhone/iPad (Wi‑Fi, HTTPS):** open **`https://192.168.1.104:8443`** in Safari after trusting
  the local CA (below).

### First use

1. Pick a model and tap **Download & load**:
   **SmolLM2 135M Instruct · Q4_0** (91.9 MB, default for 2 GB phones) or **Qwen2.5 0.5B**
   on PC. The GGUF streams from the PC and is cached in the browser (`llm-chat-models-v1`), so
   later visits show *Cached in browser*.
2. Desktop/iPhone upload weights to WebGPU; Android hands the GGUF to the **CPU worker**
   (`web/llm-worker.js`, ~3 s from cache on the A11). Status shows `CPU worker · WASM SIMD` and
   the badge shows `● CPU`.
3. Chat normally: type or tap a suggestion chip, **Send**; tokens stream in. **Stop** keeps the
   partial reply (on Android the worker is terminated during decode and the model is reloaded
   from cache automatically).
4. **Ask about a file:** tap **📎** next to the input, pick a text file (`.txt`, `.md`, `.json`,
   `.csv`, `.log`, source code, …), type a question — or leave it empty — and **Send**. A
   removable chip shows the attachment until you send.
5. **Summary report:** with a file attached, tap **Report** next to the chip (or send with an
   empty input / say “summary report”). The local LLM writes the report; on Android the 360M
   report model is loaded automatically and your chat model is restored afterwards.

### iPhone / iPad over Wi‑Fi (HTTPS + local CA)

`scripts/gen-certs.sh` creates a local CA and server certificate in `certs/` (SANs for
`localhost`, `127.0.0.1` and current LAN IPs; private keys are never served). On the iPhone
(same Wi‑Fi as the PC):

1. Open **`http://192.168.1.104:8080/certs/ca.mobileconfig`** in Safari → **Allow**.
2. **Settings → Profile Downloaded → Install** → passcode → Install.
3. **Settings → General → About → Certificate Trust Settings** → enable full trust for
   **Local LLM Chat Root CA**.
4. Open **`https://192.168.1.104:8443`** in Safari. WebGPU needs **iOS/iPadOS 26+** (or iOS 18
   with Safari's WebGPU feature flag enabled under Settings → Safari → Advanced → Feature
   Flags). The HTTPS port is forced to **HTTP/1.1** because Safari rejected HTTP/2 responses
   with “cannot parse response” (`--https-http2` re-enables h2). If the PC's LAN IP changes,
   re-run `scripts/gen-certs.sh` and restart `scripts/serve.sh`; the CA is reused, so the
   profile does not need reinstalling.

---

## Architecture

```
┌────────────────────────── PC (Rust, server/) ──────────────────────────┐
│ llm-chat-server (axum): static web/ + models/                          │
│   Range, COOP/COEP, cache headers, TLS :8443                           │
│   NO inference, NO embeddings, NO retrieval — only serves files        │
└───────────────┬────────────────────────────────────────────────────────┘
                │ HTTP (USB via adb reverse, or LAN/HTTPS)
┌───────────────▼──────────────────── phone browser ─────────────────────┐
│ index.html + style.css + bridge.js                                     │
│                                                                        │
│  llm_chat_ui_bg.wasm  ← Rust UI (ui/) compiled with wasm-bindgen       │
│    DOM: model cards, progress, chat bubbles, streaming, Stop, chips,   │
│    file attachment chip + Report button, settings, cache/storage       │
│            │  #[wasm_bindgen(module = "/bridge.js")]                   │
│            ▼                                                           │
│  bridge.js  (glue)                                                     │
│    Desktop / iOS:  WebGpuSession.create(bytes, ctx, kvConfig)          │
│                    session.generate(prompt, …) → WebGPU                │
│    Android:        web/llm-worker.js (module worker)                    │
│                    cera CeraEngine.fromGgufBytes → Session (WASM CPU)   │
│    Attached file:  bridge.fitText(text, maxTokens) uses the loaded     │
│                    model's tokenizer; text goes straight into prompt   │
│    Report:         web/data-report.js computes short factual lines,    │
│                    then the local LLM writes the report from them      │
│            ▼                                                           │
│  cera_wasm_bg.wasm  ← cera 0.7.6 (WebGPU on PC/iOS; CPU/WASM SIMD in   │
│    the Android worker)                                                 │
└────────────────────────────────────────────────────────────────────────┘
```

Both `.wasm` modules are Rust: the UI (~243 KB, `ui/src/lib.rs` ≈ 2,500 lines) and the cera
engine (~6.5 MB including WebGPU shaders). `bridge.js` exists because the two WASM modules
communicate through JS/Wasm-bindgen boundaries and the browser's async WebGPU / Worker APIs.

---

## Models (`models/catalog.json`)

| id | model | quant | ctx | size | notes |
|---|---|---|---:|---:|---|
| `smollm2-135m-q4` *(default)* | SmolLM2 135M Instruct | Q4_0 | 2048 (1024 phones) | 91.9 MB | Lightest; default chat model for the 2 GB Galaxy A11. Good for short single-fact answers and plain chat; too weak for reliable multi-number reports |
| `smollm2-135m` | SmolLM2 135M Instruct | Q8_0 | 2048 | 144.8 MB | Same model at Q8_0; TurboQuant KV on WebGPU |
| `smollm2-360m-q4` | SmolLM2 360M Instruct | Q4_0 | 2048 (1024 phones) | 229.7 MB | **Phone report model**: auto-loaded by Report on Android, then the previous model is restored. Writes faithful compact bullets; slow (~3.5–5 s/token on the A11) |
| `smollm2-360m` | SmolLM2 360M Instruct | Q8_0 | 2048 | 386.4 MB | Larger 360M variant; PC / 4 GB+ phones |
| `qwen2.5-0.5b` | Qwen2.5 0.5B Instruct | Q8_0 | 2048 | 531.1 MB | Best on PC for file Q&A; reports are fast (~3 s) but terse. Plain f32 KV (TurboQuant garbles Qwen2) |

Downloaded GGUFs live in `models/` (not in git; ~1.38 GB total). `scripts/get-models.sh`
re-downloads them (`--small-only` fetches only the two 135M files). Adding a model = drop its
GGUF in `models/` and add an entry to `catalog.json` (`file` is the URL path under `/models/…`,
`size_bytes` its size).

### Generation controls (Models sheet)

- **Creativity:** `Precise` (greedy, temperature 0 — default and fastest; on WebGPU stochastic
  sampling reads back the whole logits row every token), `Balanced` (0.7), `Creative` (1.0)
- **Max reply tokens:** 96 / 192 / 384 — default **192 on desktop**, **96 on phones**

**Phone defaults:** context **1024**, 96-token replies, and **no history is resent** (each
prefilled token costs ~1.2–1.4 s on the A11). Desktop uses context 2048 and keeps up to 4
recent history turns (2 when a file is attached) inside a 4000-character budget. Prompt framing
comes from the GGUF's own `tokenizer.chat_template` via `applyChatTemplate(messages, true)`;
`bridge.js` and `llm-worker.js` include a ChatML fallback.

---

## Asking about an attached file (direct prompt, no RAG)

The file is read locally with `File.text()` and placed directly in the prompt — there is no
chunking, embedding or retrieval. `bridge.fitText(text, maxTokens)` tokenizes with the loaded
model's own tokenizer (WebGPU session, or a `fit` command sent to the CPU worker) and returns
the longest character prefix that fits.

```
select file (📎) ─► File.text() ─► bridge.fitText(text, budget)
   budget = context − max_reply_tokens − 220   (room for template + system + question)
                    │
                    ▼
user message:  Attached file "notes.txt":
               <<<FILE
               …file text (full, or first N chars with a truncation note)…
               FILE>>>
               Question: <your question>
```

- **Text files only** (`.txt`, `.md`, `.json`, `.csv`, `.log`, source code, …; up to **512 KB**;
  binary/NUL-containing files are rejected). Nothing is uploaded anywhere.
- **No question typed?** Send with just an attachment → defaults to `"Summarize this file."`
  (handled by the report pipeline below).
- **Transparency:** the attachment chip shows `name · size · N chars · included in prompt`.
  After Send, the user-bubble meta shows either `… chars (N tokens) included in prompt` or
  `showing first X of Y chars (N of budget tokens — truncated to fit)`.
- **Context budgets:**
  - Desktop ctx 2048, max reply 192 → **1636 tokens** (~6–7 KB English). A 26,706-char file was
    trimmed to its first 6,991 chars / 1,636 tokens; the fact at the top was answered correctly.
  - Phone ctx 1024, max reply 96 → **708 tokens** (~2–3 KB). Prefill is ~1.2–1.4 s per token
    on the A11, so keep phone attachments short or use a PC.
  - Larger files are **truncated, not retrieved**.
- **One-shot semantics:** the file is sent with that question only. Prior file-bearing messages
  are excluded from desktop history and phones send no history; re-attach the file for another
  question.
- **Where it lives:** `ui/src/lib.rs` (`AttachedFile`, `handle_file_picked`, `send_message`),
  `web/bridge.js` (`fitText`), `web/llm-worker.js` (`fit` command).

---

## LLM summary reports (no RAG)

Tapping **Report** beside the attachment chip (or pressing Send with an empty input, or typing
“summary report”) asks the local LLM to write a summary report about the file.

```
file text ─► web/data-report.js (pure JS in the browser)
   CSV/TSV        → rows × columns; per numeric column: total, average, highest/lowest + labels
   JSON array/obj → fields, array stats, nested object/array summaries
   text/markdown  → line/word count + first key lines (title, owner, budget, dates, …)
   ⇒ report_lines: short factual sentences, capped to fit the prompt budget
        │
        ▼
system: "Write ... bullets from these facts. Keep numbers and names exact."
user:   File: <name> + facts (fitted by the model tokenizer)
        │
        ▼
local LLM (WebGPU on PC, CPU worker on Android)
        │  clean_report_text(): dedupes repeated sentences, strips stray '<'/'`',
        │  keeps only '- ' bullets when present, drops preamble
        ▼
"Summary Report — <name>" + LLM bullets
meta: "LLM report · N tok · M in · ... · adapter"
```

- **Android auto-switch to the 360M report model:** the 135M chat model wrote unreliable
  reports in tests (scrambled numbers/facts), while **SmolLM2 360M Instruct · Q4_0 (230 MB)** was
  faithful on compact facts. If the 135M model is loaded when Report is pressed, the app opens
  the normal loading progress, loads the 360M model, writes the report, and then **restores
  the previous chat model** automatically (`maybe_restore_report_model`). If 360M is already
  loaded it is used directly. Model loading also works manually by picking
  `SmolLM2 360M Instruct · Q4_0` in the Models sheet.
- **Phone prompt budget:** at most **2 compact fact lines** (44 input tokens) and **≤ 60
  output tokens** (usually stops sooner). Status shows `Writing report — prefill x/y tokens`
  while the CPU worker prefills in chunks.
- **PC report:** Qwen2.5 0.5B writes the report directly from up to 8 fact lines (160 input
  tokens) in ~3 s; its 0.5B output is terse (short bullets) but fast. Text files also include an
  excerpt on desktop; structured data does not (raw CSV excerpts confused tiny models).
- **Memory handling on 2 GB phones:** loading the 230 MB model while the 135M worker was alive
  or caching the download OOM-killed Chrome's renderer (`lmkd` reclaim, “Could not load model:
  unreachable”). `bridge.js` now terminates the old CPU worker **before** loading a model,
  transfers the model `ArrayBuffer` **zero-copy** to the worker, and skips Cache Storage on
  Android for models > 160 MB. The 360M model is streamed from the PC on demand (~5–9 s over
  USB); the 135M model stays cached.

### On-phone report test — Galaxy A11, `sales.csv`

Input: `region,revenue,units,growth` with 4 rows (North 48200/310/12, South 31900/205/-4, East
27500/180/8, West 55300/390/21). Phone facts (2 lines, 44 tokens):

```
- CSV table with 4 rows and 4 columns: region, revenue, units, growth.
- Revenue: total 162,900, average 40,725.
```

| Step | Result |
|---|---|
| Load cached chat model 135M Q4_0 (ctx 1024) | **2.6 s**; 427 MB MemAvailable after load |
| Attach `sales.csv` (101 B) | chip visible, **Report** enabled |
| Tap **Report** → auto-load 360M Q4_0 | **8.9 s** total (streamed from PC); MemAvailable dips to min **142 MB** during load/prefill, survives |
| Report generation on the phone CPU worker | **475.3 s** (`87` prompt tokens, `43` output tokens; meta `LLM report · 43 tok · 87 in · 0.1 tok/s · 475.3 s · WASM SIMD`); total from tap **484.5 s** |
| Report | `Summary Report — sales.csv`<br>`- CSV table with 4 rows and 4 columns: region, revenue, units, growth.`<br>`- Revenue: total 162,900, average 40,725.` |
| After report | 135M Q4_0 ctx 1024 auto-restored from cache within ~9 s; input enabled; **486 MB MemAvailable** |

Logs/JSON: `docs/llm-report-phone.log`, `docs/llm-report-phone.json`,
`docs/llm-report-android-ua-pc.log` (desktop Chrome with Android UA + CPU worker),
`docs/llm-report-pc-qwen.log`. Screenshots: `docs/screenshot-phone-llm-report.png`,
`docs/screenshot-phone-llm-report-restored.png`.

**Limits (honest):** the phone report uses only 2–3 compact facts and takes ~8 minutes on the
A11 because the 360M model runs on the CPU at ~3.5 s/prefill token and ~3.9 s/decode token.
Caching the 230 MB model on the phone is disabled (> 160 MB threshold) because it OOM-killed
the renderer; it streams from the PC when Report triggers the auto-switch. Qwen2.5 0.5B Q4_0
(353 MB) could not load on the 2 GB phone; 360M Q4_0 is the practical report model there.
Normal file questions still use the loaded chat model directly (135M on the phone).

---

## Verified results

**PC (headful Chrome, NVIDIA RTX 4060 Laptop via Vulkan WebGPU; desktop UA → WebGPU):**

| Test | Result |
|---|---|
| RAG removed | no `#rag-status` / `#rag-opts` / `#btn-report` nodes; Models sheet shows only Creativity + Max reply tokens; file **Report** button (`#btn-file-report`) appears with an attachment; layout fits 390 px and 360 px |
| Load Qwen2.5 0.5B Q8_0 (cached, ctx 2048) | ~1.9 s |
| Attach `file_small.txt` (303 chars), ask about codename/owner/budget/server | 80 tokens included; exact answer: *“The codename is Bluebird, the owner is Ada Lovelace, the budget is 4200 dollars, and the server is atlas-07.”* — 34 tok, **1.8 s** |
| Attach `file_large.txt` (26,706 chars), ask for the launch code | truncated to first 6,991 chars / 1,636 tokens; answer *“The launch code in the attached file is ALPHA-ONE.”* |
| Attach file, empty input → Send | default `Summarize this file.`; summary in 1.6 s |
| Remove attachment (`✕`) | chip hidden; Send disabled when input empty |
| Plain chat after file messages | *“The capital of France is Paris.”* (0.6 s); no context errors |
| Report (`sales.csv`), Qwen | ~2.7–3.6 s, terse bullets (e.g. `- Revenue: 162,900`), meta `LLM report · 79 tok · ...` |

**Android-UA Chrome on desktop (CPU worker path):**

| Test | Result |
|---|---|
| Load SmolLM2 135M Q4_0 (fresh profile) | 0.8 s; status `CPU worker · WASM SIMD`, badge `● CPU` |
| Attach `file_tiny.txt`, ask *“When and where is the picnic?”* | 21 tokens included; *“The picnic is on Friday at 3 PM in the north park.”* — 6.2 s |
| Synthetic `File` via `DataTransfer` | 20 tokens included; answer contains `PINEAPPLE` |
| Report (`sales.csv`) with 135M loaded → auto-switch | loads `smollm2-360m-q4`, report `22.5 s` on desktop CPU, 2 clean bullets, `44 in / 43 out`; then restores 135M |

**Galaxy A11 (SM-A115F, Android 12, Chrome 150, Snapdragon 450 / Adreno 506, 2 GB RAM):**

| Test | Result |
|---|---|
| UI after removal of RAG | only Creativity + Max reply tokens in Models sheet; attachment **Report** button; screen 411 px, no horizontal overflow |
| Load cached 135M Q4_0, ctx 1024 | 3.1 s; 391–427 MB MemAvailable after load; badge `● CPU` |
| Attach 104-char file and ask *“When and where is the picnic?”* | 29 tokens included; first token 120.9 s, total 188 s, 46 tokens; answered correctly but repeated its sentences (135M limitation); MemAvailable min 399 MB |
| **Report** `sales.csv` with 135M loaded | auto-switched to 360M Q4_0 in 8.9 s; 475.3 s generation (87 in / 43 out tokens); 2 accurate bullets; auto-restored 135M; 486 MB MemAvailable after restore — details above |
| Stop during decode | counting prompt first token at 41.0 s → Stop keeps partial `1`, meta `stopped · WASM SIMD`; worker reloads model from cache; next *“capital of France”* question answered in 42.8 s |

Logs: `docs/file-test-pc.log`, `docs/file-test-android-ua-cpu-worker.log`,
`docs/file-test-phone.log`, `docs/llm-report-phone.log`, `docs/llm-report-phone.json`,
`docs/llm-report-android-ua-pc.log`, `docs/llm-report-pc-qwen.log`.

---

## Gotchas discovered (encoded in the code)

- **Adreno 506 WebGPU prefill crashes Chrome's GPU process:** WebGPU worked in isolation
  (29-token prefill 34.7 s, decode 804 ms/token greedy) and one full question succeeded, but
  repeated long prefills on the A11 produced `vkQueueSubmit failed with VK_TIMEOUT`,
  `BufferAsyncError` and a GPU-process crashpad dump (`exit_code=0`). **Fix:** on Android
  (`/Android/i` UA) `bridge.js` routes loading/generation to `web/llm-worker.js` (cera
  `CeraEngine`/`Session`, WASM CPU SIMD); desktop/iPhone keep WebGPU.
- **CPU worker specifics:** cera's CPU `Session.generate()` is synchronous and one-shot per
  prompt/logits (calling it again for one more token fails with `empty input`).
  `llm-worker.js` prefills in 6-token chunks (yielding so Cancel messages get through and
  posting `prefill done/total` progress), then runs one `session.generate` for the whole reply
  and streams decoded deltas via `postMessage`. **Stop during decode** terminates the blocked
  worker, resolves the partial reply as cancelled, and reloads the GGUF from Cache Storage
  (`restoreCpuWorkerFromCache()`).
- **2 GB phone model loading needs zero-copy + early worker termination:** loading the 230 MB
  report model while the 135M worker was resident, or copying/slicing its buffer or caching it,
  made Android `lmkd` kill Chrome's renderer. `loadModel` now terminates the old CPU worker at
  the start on Android, transfers `bytes.buffer` directly when it is the whole buffer, and
  skips Cache Storage for models > 160 MB on Android.
- **Report model auto-switch/restore:** the Report button sets `pending_report` and loads
  `smollm2-360m-q4`; `load_selected` starts the report once ready, and
  `maybe_restore_report_model` reloads the user's previous model after the report finishes
  (success or error). Manual reports with 360M already selected do not restore anything.
- **Report cleaning:** tiny models repeat sentences and add chatter. `clean_report_text`
  dedupes sentences, strips leading `<`/backticks, and when bullets are present keeps only
  `- ` bullet lines; the app adds the `Summary Report — <file>` header.
- **Token fitting uses the model's own tokenizer:** `bridge.fitText` runs on the WebGPU
  session's `tokenizer` or sends `{cmd:'fit'}` to the CPU worker (binary search over character
  prefixes). `fit` is only called while the model is idle.
- **Cache Storage `put` of a streaming clone fails** in current Chrome with
  `NetworkError: Cache.put() encountered a network error`. `loadModel` reads the model into one
  `Uint8Array`, then stores `new Response(bytes, …)` for models up to the Android 160 MB limit.
- **TurboQuant KV compression breaks Q4_0 and Qwen2.5 output** (garbled/empty replies) but
  works with SmolLM2 Q8_0. The UI passes `useTurbo = quant ∈ {Q8_0, F16, F32, BF16} &&
  !id.starts_with("qwen")` on the WebGPU path; the CPU worker uses plain f32 KV.
- **Phones send no history and use ctx 1024:** every prefilled token costs ~1.2–1.4 s on the
  A11, so resending history made follow-ups take minutes and could overflow the context.
  Desktop keeps a bounded history (skipping greetings, errors and prior file-bearing messages).
- **iPhone HTTPS needed HTTP/1.1** (`:8443` forced to h1.1; `--https-http2` re-enables h2); this
  fixed Safari's “cannot parse response” and was verified on a physical iPhone after trusting
  the local CA.
- **Stop on WebGPU must use `session.cancelHandle()`**, not `session.cancel()`: the latter
  causes a wasm-bindgen borrow conflict while `generate()` awaits on the same object.

---

## Project layout

```
wasm-llm-chat/
├── server/                 Rust static server (axum): web + models, Range, COOP/COEP, MIME, TLS
├── ui/
│   ├── src/lib.rs          Rust UI: chat, file attachment, fitting, reports, phone defaults
│   ├── Cargo.toml
│   └── bridge.js           copy of web/bridge.js consumed by wasm-bindgen(module = "/bridge.js")
├── web/
│   ├── index.html          shell: header, chat, attach button + Report, model sheet
│   ├── style.css           mobile-first dark theme
│   ├── bridge.js           JS glue: WebGPU (PC/iOS), CPU worker (Android), fitText, analyzeFile, cache
│   ├── data-report.js      pure-JS analyzer: CSV/JSON/text → short factual lines for LLM reports
│   ├── llm-worker.js       cera CPU/WASM engine in a module worker + `fit`/`prefill` progress
│   ├── pkg/                built UI wasm (scripts/build-ui.sh)
│   ├── vendor/cera/        built cera 0.7.6 wasm (scripts/build-engine.sh)
│   └── certs/              public CA files served for phone/iPhone setup
├── models/
│   ├── catalog.json        model list (ctx 2048; phones cap at 1024)
│   └── *.gguf              downloaded by scripts/get-models.sh (not in git)
├── certs/                  local CA + HTTPS server cert/key (private keys never served)
├── scripts/                build-engine.sh · build-ui.sh · build-server.sh · get-models.sh ·
│                           gen-certs.sh · serve.sh
├── docs/                   screenshots + test logs/JSON (file-test-*, llm-report-*)
├── .gitignore
└── README.md
```

## Building from source

Prerequisites: Rust with `wasm32-unknown-unknown` (rustup), `wasm-pack` 0.14+, Node only for
optional browser tests. On this machine rustup lives in `~/.cargo/bin` and wasm-pack in
`/tmp/opencode/bin`.

```bash
scripts/get-models.sh       # ~1.38 GB total; --small-only = just the two 135M files (237 MB)
scripts/build-engine.sh     # cera-wasm 0.7.6 -> web/vendor/cera (features: wgpu)
scripts/build-ui.sh         # ui/ -> web/pkg (also copies web/bridge.js -> ui/bridge.js)
scripts/build-server.sh     # server -> server/target/release/llm-chat-server
scripts/gen-certs.sh        # local CA + HTTPS cert (auto-run by serve.sh if missing)
scripts/serve.sh            # HTTP :8080 + HTTPS :8443 + adb reverse if an Android phone is attached
```

`scripts/build-ui.sh` / `wasm-pack` read `ui/bridge.js`; keep it in sync with `web/bridge.js`
before rebuilding the UI.

## Next steps / ideas

- **Faster phone reports:** the 360M report takes ~8 minutes on the A11; fewer fact lines,
  stateful KV, or a reliable WebGPU path would shorten it.
- **Report quality on PC:** desktop Qwen 0.5B report bullets are terse/mislabel relationships
  in some cases; a larger model or better prompt template would help.
- **File follow-ups:** keep the file block in desktop history / stateful KV within the context
  budget; phones keep files tiny.
- **Multiple files, drag-and-drop/paste, PDF/DOCX text extraction** (still direct prompt, no
  RAG).
- **A streaming/OPFS model loader** to avoid the double model buffer and enable larger or
  better models on 2 GB phones.
- **WebGPU worker with watchdog-safe prefill** if the Adreno driver crash can be avoided; an
  explicit backend selector for Android.
- Streaming markdown, message editing/regenerate, conversation export.
- **TLS polish:** optional LAN HTTP→HTTPS redirect; broader iPhone coverage.

## Credits & licenses

- **cera 0.7.6** (`cera-wasm`) — Rust inference engine with WebGPU/wgpu backend, Apache-2.0 OR
  MIT — <https://github.com/hyeons-lab/cera>. Built with `--features wgpu`; license files in
  `web/vendor/cera/`.
- **SmolLM2 135M/360M Instruct** and **Qwen2.5 0.5B Instruct** GGUF quantizations by bartowski
  (Hugging Face), Apache-2.0.
- UI built with `wasm-bindgen`, `web-sys`, `js-sys`, `serde`; server with `axum`,
  `tower-http`, `tokio`, `clap`.
