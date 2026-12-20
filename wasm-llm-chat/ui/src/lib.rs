//! Rust/WASM chat screen for the local WebGPU LLM.
//!
//! The UI is rendered and driven from Rust (compiled to wasm32) through web-sys.
//! Model download, caching, WebGPU upload and token generation go through
//! `/bridge.js`, which wraps the cera wasm engine (also Rust, WebGPU via wgpu).
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::{spawn_local, JsFuture};
use web_sys::{
    window, Document, Event, HtmlButtonElement, HtmlElement, HtmlInputElement, HtmlTextAreaElement,
    KeyboardEvent, Response,
};

// ───────────────────────────── bridge (JS glue) ─────────────────────────────
#[wasm_bindgen(module = "/bridge.js")]
extern "C" {
    #[wasm_bindgen(js_name = initEngine, catch)]
    async fn bridge_init_engine() -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_name = loadModel, catch)]
    async fn bridge_load_model(
        url: &str,
        context_size: u32,
        use_turbo: bool,
        on_progress: &js_sys::Function,
    ) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_name = generate, catch)]
    async fn bridge_generate(
        messages_json: &str,
        opts_json: &str,
        on_token: &js_sys::Function,
        on_progress: &js_sys::Function,
    ) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_name = cancelGenerate)]
    fn bridge_cancel_generate();

    #[wasm_bindgen(js_name = cacheStatus, catch)]
    async fn bridge_cache_status(url: &str) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_name = storageEstimate, catch)]
    async fn bridge_storage_estimate() -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_name = fitText, catch)]
    async fn bridge_fit_text(text: &str, max_tokens: u32) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(js_name = analyzeFile)]
    fn bridge_analyze_file(text: &str, max_facts_chars: u32) -> JsValue;
}

// ───────────────────────────── data models ─────────────────────────────
#[derive(Deserialize, Clone, Default, Debug)]
struct Catalog {
    #[serde(default)]
    default: String,
    #[serde(default)]
    models: Vec<ModelInfo>,
}

#[derive(Deserialize, Clone, Default, Debug)]
struct ModelInfo {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    file: String,
    #[serde(default)]
    size_bytes: u64,
    #[serde(default)]
    params: String,
    #[serde(default)]
    quant: String,
    #[serde(default)]
    context: u32,
    #[serde(default)]
    max_tokens: u32,
    #[serde(default)]
    license: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    recommended: bool,
}

#[derive(Deserialize, Default, Debug)]
struct EngineInfo {
    #[serde(default)]
    webgpu: bool,
    #[serde(default)]
    gpu: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Deserialize, Default, Debug)]
struct LoadResult {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    adapter: String,
    #[serde(default)]
    kv: String,
    #[serde(default)]
    bytes: u64,
    #[serde(default)]
    cached: bool,
    #[serde(default)]
    load_ms: u64,
}

#[derive(Deserialize, Default, Debug)]
struct GenResult {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    text: String,
    #[serde(default)]
    tokens: u32,
    #[serde(default)]
    ms: u64,
    #[serde(default)]
    tps: f64,
    #[serde(default)]
    cancelled: bool,
    #[serde(default)]
    prompt_tokens: u32,
    #[serde(default)]
    prefill_ms: u64,
}

#[derive(Deserialize, Default, Debug)]
struct CacheStatus {
    #[serde(default)]
    cached: bool,
}

#[derive(Deserialize, Default, Debug)]
struct StorageEst {
    #[serde(default)]
    usage: u64,
    #[serde(default)]
    quota: u64,
}

#[derive(Deserialize, Default, Debug)]
struct FitResult {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    text: String,
    #[serde(default)]
    tokens: u32,
    #[serde(default)]
    total_tokens: u32,
    #[serde(default)]
    total_chars: usize,
    #[serde(default)]
    shown_chars: usize,
    #[serde(default)]
    truncated: bool,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Clone)]
struct AttachedFile {
    name: String,
    size: u64,
    text: String,
    chars: usize,
}

#[derive(Deserialize, Default, Debug)]
struct DataAnalysis {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    report_lines: Vec<String>,
    #[serde(default)]
    excerpt: String,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Serialize, Clone)]
struct ApiMessage {
    role: &'static str,
    content: String,
}

#[derive(Clone)]
struct LoadedState {
    model: ModelInfo,
    adapter: String,
    kv: String,
    cached: bool,
    load_ms: u64,
    ctx: u32,
}

#[derive(Clone)]
struct Msg {
    role: &'static str, // "user" | "assistant"
    content: String,
    meta: Option<String>,
    error: bool,
    streaming: bool,
    has_file: bool,
}

struct Ui {
    catalog: Catalog,
    engine: Option<EngineInfo>,
    selected_model: String,
    loaded: Option<LoadedState>,
    loading: bool,
    generating: bool,
    messages: Vec<Msg>,
    cached: HashMap<String, bool>,
    stream_idx: Option<usize>,
    stream_content: Option<HtmlElement>,
    stream_meta: Option<HtmlElement>,
    stream_bubble: Option<HtmlElement>,
    attached: Option<AttachedFile>,
    is_mobile: bool,
    is_android: bool,
    pending_report: bool,
    report_prev_model: Option<String>,

    // DOM handles
    model_panel: HtmlElement,
    model_list: HtmlElement,
    engine_notice: HtmlElement,
    model_error: HtmlElement,
    progress_box: HtmlElement,
    progress_fill: HtmlElement,
    progress_label: HtmlElement,
    progress_pct: HtmlElement,
    progress_sub: HtmlElement,
    storage_line: HtmlElement,
    btn_load: HtmlButtonElement,
    btn_attach: HtmlButtonElement,
    btn_attach_remove: HtmlButtonElement,
    btn_file_report: HtmlButtonElement,
    btn_models: HtmlButtonElement,
    btn_clear: HtmlButtonElement,
    btn_close: HtmlButtonElement,
    btn_send: HtmlButtonElement,
    btn_stop: HtmlButtonElement,
    input: HtmlTextAreaElement,
    file_input: HtmlInputElement,
    attach_row: HtmlElement,
    attach_name: HtmlElement,
    attach_meta: HtmlElement,
    backend_badge: HtmlElement,
    status_left: HtmlElement,
    status_right: HtmlElement,
    chat_scroll: HtmlElement,
    messages_el: HtmlElement,
    empty_state: HtmlElement,
    suggestions: HtmlElement,
    model_backdrop: HtmlElement,
    toast: HtmlElement,
    temp_opts: HtmlElement,
    maxtok_opts: HtmlElement,
    temp_idx: usize,
    maxtok_idx: usize,
}

const TEMP_PRESETS: [(&str, f32); 3] = [("Precise", 0.0), ("Balanced", 0.7), ("Creative", 1.0)];
const MAXTOK_PRESETS: [u32; 3] = [96, 192, 384];

/// Phones keep a smaller KV cache (prefill costs ~1.2 s/token on the Galaxy A11).
const MOBILE_CTX: u32 = 1024;
/// Attached text files are read whole up to this size, then trimmed to fit the model context.
const MAX_ATTACH_BYTES: u64 = 512 * 1024;
/// Pressing the Report button / typing this asks the local LLM for a summary report.
const REPORT_REQUEST: &str = "Write a summary report.";
/// On Android the Report button auto-loads this stronger small model when another model is loaded.
const REPORT_MODEL_ID: &str = "smollm2-360m-q4";
const SUGGESTIONS: [&str; 4] = [
    "Explain WebGPU in two sentences",
    "Write a haiku about a tiny phone",
    "Give me 3 tips to save battery",
    "What is 17 × 24?",
];

fn doc() -> Document {
    window().expect("no window").document().expect("no document")
}

fn by_id(id: &str) -> HtmlElement {
    doc()
        .get_element_by_id(id)
        .unwrap_or_else(|| panic!("missing element #{id}"))
        .dyn_into::<HtmlElement>()
        .expect("element is not HtmlElement")
}

fn by_id_textarea(id: &str) -> HtmlTextAreaElement {
    doc()
        .get_element_by_id(id)
        .unwrap_or_else(|| panic!("missing element #{id}"))
        .dyn_into::<HtmlTextAreaElement>()
        .expect("element is not textarea")
}

fn by_id_input(id: &str) -> HtmlInputElement {
    doc()
        .get_element_by_id(id)
        .unwrap_or_else(|| panic!("missing element #{id}"))
        .dyn_into::<HtmlInputElement>()
        .expect("element is not HtmlInputElement")
}

fn by_id_button(id: &str) -> HtmlButtonElement {
    doc()
        .get_element_by_id(id)
        .unwrap_or_else(|| panic!("missing element #{id}"))
        .dyn_into::<HtmlButtonElement>()
        .expect("element is not button")
}

fn new_div(class: &str) -> HtmlElement {
    let e = doc().create_element("div").expect("create div");
    let _ = e.set_attribute("class", class);
    e.dyn_into::<HtmlElement>().expect("div is HtmlElement")
}

fn new_span(class: &str) -> HtmlElement {
    let e = doc().create_element("span").expect("create span");
    let _ = e.set_attribute("class", class);
    e.dyn_into::<HtmlElement>().expect("span is HtmlElement")
}

fn js_to_string(v: JsValue) -> String {
    v.as_string().unwrap_or_default()
}

fn js_err(v: &JsValue) -> String {
    if let Some(s) = v.as_string() {
        return s;
    }
    if let Ok(msg) = js_sys::Reflect::get(v, &JsValue::from_str("message")) {
        if let Some(s) = msg.as_string() {
            return s;
        }
    }
    format!("{v:?}")
}

fn fmt_size(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1_000_000_000.0 {
        format!("{:.2} GB", b / 1_000_000_000.0)
    } else if b >= 1_000_000.0 {
        format!("{:.1} MB", b / 1_000_000.0)
    } else if b >= 1000.0 {
        format!("{:.0} KB", b / 1000.0)
    } else {
        format!("{bytes} B")
    }
}

fn add_class(el: &HtmlElement, c: &str) {
    let _ = el.class_list().add_1(c);
}

fn remove_class(el: &HtmlElement, c: &str) {
    let _ = el.class_list().remove_1(c);
}

fn has_class(el: &HtmlElement, c: &str) -> bool {
    el.class_list().contains(c)
}

fn short_adapter(adapter: &str) -> String {
    let s = adapter.trim();
    if s.is_empty() {
        return "WebGPU".into();
    }
    let cleaned = s.replace(" · ", " ");
    if cleaned.chars().count() > 30 {
        let cut: String = cleaned.chars().take(29).collect();
        format!("{cut}…")
    } else {
        cleaned
    }
}

/// Lightweight content rendering: fenced code blocks -> <pre>, `inline` -> <code>.
/// Everything is inserted with text_content / text nodes, so model output is safe.
fn render_content(el: &HtmlElement, text: &str) {
    let d = doc();
    el.set_inner_html("");
    for (i, part) in text.split("```").enumerate() {
        if i % 2 == 1 {
            let body = match part.find('\n') {
                Some(pos) => {
                    let head = part[..pos].trim();
                    if !head.is_empty() && head.len() <= 14 && !head.contains(' ') {
                        &part[pos + 1..]
                    } else {
                        part
                    }
                }
                None => part,
            };
            let pre = d.create_element("pre").expect("create pre");
            pre.set_text_content(Some(body.trim_end_matches('\n')));
            let _ = el.append_child(&pre);
        } else if !part.is_empty() {
            for (j, seg) in part.split('`').enumerate() {
                if seg.is_empty() {
                    continue;
                }
                if j % 2 == 1 {
                    let code = d.create_element("code").expect("create code");
                    let _ = code.set_attribute("class", "inline");
                    code.set_text_content(Some(seg));
                    let _ = el.append_child(&code);
                } else {
                    let txt = d.create_text_node(seg);
                    let _ = el.append_child(&txt);
                }
            }
        }
    }
}

// ───────────────────────────── fetch helper ─────────────────────────────
async fn fetch_text(url: &str) -> Result<String, String> {
    let win = window().ok_or_else(|| "no window".to_string())?;
    let resp_val = JsFuture::from(win.fetch_with_str(url))
        .await
        .map_err(|e| js_err(&e))?;
    let resp: Response = resp_val
        .dyn_into()
        .map_err(|_| "fetch did not return a Response".to_string())?;
    if !resp.ok() {
        return Err(format!("HTTP {} for {}", resp.status(), url));
    }
    let text_promise = resp.text().map_err(|e| js_err(&e))?;
    let text = JsFuture::from(text_promise)
        .await
        .map_err(|e| js_err(&e))?;
    Ok(text.as_string().unwrap_or_default())
}

// ───────────────────────────── Ui impl ─────────────────────────────
impl Ui {
    fn new() -> Ui {
        Ui {
            catalog: Catalog::default(),
            engine: None,
            selected_model: String::new(),
            loaded: None,
            loading: false,
            generating: false,
            messages: Vec::new(),
            cached: HashMap::new(),
            stream_idx: None,
            stream_content: None,
            stream_meta: None,
            stream_bubble: None,
            attached: None,
            is_mobile: false,
            is_android: false,
            pending_report: false,
            report_prev_model: None,
            model_panel: by_id("model-panel"),
            model_list: by_id("model-list"),
            engine_notice: by_id("engine-notice"),
            model_error: by_id("model-error"),
            progress_box: by_id("progress-box"),
            progress_fill: by_id("progress-fill"),
            progress_label: by_id("progress-label"),
            progress_pct: by_id("progress-pct"),
            progress_sub: by_id("progress-sub"),
            storage_line: by_id("storage-line"),
            btn_load: by_id_button("btn-load"),
            btn_attach: by_id_button("btn-attach"),
            btn_attach_remove: by_id_button("btn-attach-remove"),
            btn_file_report: by_id_button("btn-file-report"),
            btn_models: by_id_button("btn-models"),
            btn_clear: by_id_button("btn-clear"),
            btn_close: by_id_button("btn-model-close"),
            btn_send: by_id_button("btn-send"),
            btn_stop: by_id_button("btn-stop"),
            input: by_id_textarea("prompt-input"),
            file_input: by_id_input("file-input"),
            attach_row: by_id("attach-row"),
            attach_name: by_id("attach-name"),
            attach_meta: by_id("attach-meta"),
            backend_badge: by_id("backend-badge"),
            status_left: by_id("status-left"),
            status_right: by_id("status-right"),
            chat_scroll: by_id("chat-scroll"),
            messages_el: by_id("messages"),
            empty_state: by_id("empty-state"),
            suggestions: by_id("suggestions"),
            model_backdrop: by_id("model-backdrop"),
            toast: by_id("toast"),
            temp_opts: by_id("temp-opts"),
            maxtok_opts: by_id("maxtok-opts"),
            temp_idx: 0,
            maxtok_idx: 1,
        }
    }

    fn is_busy(&self) -> bool {
        self.loading || self.generating
    }

    /// The web UI has no log view; keep a sink so diagnostic lines compile cheaply.
    #[allow(unused)]
    fn log_line(&mut self, _line: impl Into<String>) {}


    fn selected(&self) -> Option<&ModelInfo> {
        self.catalog.models.iter().find(|m| m.id == self.selected_model)
    }

    fn apply_engine_ui(&mut self) {
        let Some(info) = &self.engine else { return };
        if info.webgpu {
            self.backend_badge.set_class_name("badge badge-gpu");
            self.backend_badge.set_text_content(Some("● WebGPU ready"));
            self.backend_badge
                .set_title(&format!("{} · cera {}", info.gpu, info.version));
            add_class(&self.engine_notice, "hidden");
        } else {
            self.backend_badge.set_class_name("badge badge-warn");
            self.backend_badge.set_text_content(Some("no WebGPU"));
            self.backend_badge.set_title(info.error.as_deref().unwrap_or("WebGPU unavailable"));
            let msg = format!(
                "WebGPU is not available in this browser context.{} Android: Chrome 121+ over http://localhost:8080 (adb reverse) or HTTPS. iPhone/iPad: Safari on iOS/iPadOS 26+ over trusted HTTPS (iOS 18: Settings > Safari > Advanced > Feature Flags > WebGPU). Plain http://<LAN-IP> is not a secure context, so WebGPU stays off there.",
                info.error
                    .as_ref()
                    .map(|e| format!(" ({e})"))
                    .unwrap_or_default()
            );
            self.engine_notice.set_text_content(Some(&msg));
            remove_class(&self.engine_notice, "hidden");
        }
        self.update_status_bar();
    }

    fn update_badge_loaded(&mut self) {
        if let Some(l) = &self.loaded {
            self.backend_badge.set_class_name("badge badge-gpu");
            let cpu = l.adapter.to_lowercase().contains("wasm");
            self.backend_badge
                .set_text_content(Some(if cpu { "● CPU" } else { "● WebGPU" }));
            self.backend_badge.set_title(&format!(
                "{} · cera {} · KV {}",
                l.adapter,
                self.engine.as_ref().map(|e| e.version.as_str()).unwrap_or(""),
                l.kv
            ));
        } else if let Some(info) = &self.engine {
            if info.webgpu {
                self.backend_badge.set_class_name("badge badge-gpu");
                self.backend_badge.set_text_content(Some("WebGPU ready"));
                self.backend_badge
                    .set_title(&format!("{} · cera {}", info.gpu, info.version));
            }
        }
    }

    fn update_status_bar(&self) {
        if self.loading {
            self.status_left.set_text_content(Some("Loading model…"));
            return;
        }
        match &self.loaded {
            Some(l) => {
                let left = format!(
                    "{} · {} · ctx {}",
                    l.model.name, l.model.quant, l.ctx
                );
                self.status_left.set_text_content(Some(&left));
                if self.generating {
                    let cpu = l.adapter.to_lowercase().contains("wasm");
                    self.status_right.set_text_content(Some(if cpu {
                        "generating on phone CPU…"
                    } else {
                        "generating on WebGPU…"
                    }));
                } else {
                    let source = if l.cached { "browser cache" } else { "downloaded" };
                    let backend = if l.adapter.to_lowercase().contains("wasm") {
                        "CPU worker"
                    } else {
                        "WebGPU"
                    };
                    self.status_right.set_text_content(Some(&format!(
                        "{} · {} · {}",
                        backend,
                        short_adapter(&l.adapter),
                        source
                    )));
                }
            }
            None => {
                self.status_left
                    .set_text_content(Some("No model loaded — choose one in Models to start."));
                match &self.engine {
                    Some(e) if e.webgpu => {
                        self.status_right
                            .set_text_content(Some("WebGPU adapter available"));
                    }
                    Some(_) => {
                        self.status_right
                            .set_text_content(Some("WebGPU unavailable in this context"));
                    }
                    None => {
                        self.status_right
                            .set_text_content(Some("probing WebGPU…"));
                    }
                }
            }
        }
    }

    fn hide_model_error(&mut self) {
        add_class(&self.model_error, "hidden");
        self.model_error.set_text_content(Some(""));
    }

    fn show_model_error(&mut self, msg: &str) {
        self.model_error.set_text_content(Some(msg));
        remove_class(&self.model_error, "hidden");
    }

    fn show_toast(&self, msg: &str) {
        let _ = msg;
        // Kept as a no-op slot: feedback is shown in the status bar / inline notices.
        add_class(&self.toast, "hidden");
    }

    fn close_model_panel_if_possible(&mut self) {
        if self.loaded.is_some() && !self.is_busy() {
            add_class(&self.model_panel, "hidden");
        }
    }

    fn autosize_input(&self) {
        let st = self.input.style();
        let _ = st.set_property("height", "auto");
        let h = self.input.scroll_height().clamp(28, 132);
        let _ = st.set_property("height", &format!("{h}px"));
    }

    fn scroll_to_bottom(&self) {
        self.chat_scroll.set_scroll_top(self.chat_scroll.scroll_height());
    }

    fn scroll_if_near_bottom(&self) {
        let top = self.chat_scroll.scroll_top();
        let ch = self.chat_scroll.client_height();
        let sh = self.chat_scroll.scroll_height();
        if top + ch >= sh - 180 {
            self.chat_scroll.set_scroll_top(sh);
        }
    }

    fn set_empty_visible(&mut self) {
        if self.messages.is_empty() {
            remove_class(&self.empty_state, "hidden");
        } else {
            add_class(&self.empty_state, "hidden");
        }
    }

    /// Append one message bubble to #messages. Returns (bubble, meta).
    fn append_bubble(&self, msg: &Msg) -> (HtmlElement, HtmlElement) {
        let row = new_div(&format!("msg {}", msg.role));
        let avatar = new_div("avatar");
        avatar.set_text_content(Some(if msg.role == "user" { "You" } else { "◆" }));
        let wrap = new_div("bubble-wrap");
        let bubble = new_div("bubble");
        if msg.streaming {
            add_class(&bubble, "cursor");
        }
        if msg.error {
            add_class(&bubble, "error");
        }
        if msg.role == "user" {
            bubble.set_text_content(Some(&msg.content));
        } else if msg.streaming {
            if !msg.content.is_empty() {
                bubble.set_text_content(Some(&msg.content));
            }
        } else {
            render_content(&bubble, &msg.content);
        }
        let meta = new_div("meta");
        if let Some(m) = &msg.meta {
            meta.set_text_content(Some(m));
        }
        let _ = wrap.append_child(&bubble);
        let _ = wrap.append_child(&meta);
        let _ = row.append_child(&avatar);
        let _ = row.append_child(&wrap);
        let _ = self.messages_el.append_child(&row);
        (bubble.clone(), meta)
    }

    fn render_all_messages(&mut self) {
        self.messages_el.set_inner_html("");
        self.stream_content = None;
        self.stream_meta = None;
        self.stream_bubble = None;
        let msgs = self.messages.clone();
        for (i, m) in msgs.iter().enumerate() {
            let (bubble, meta) = self.append_bubble(m);
            if m.streaming && i == msgs.len() - 1 {
                self.stream_content = Some(bubble.clone());
                self.stream_meta = Some(meta);
                self.stream_bubble = Some(bubble);
            }
        }
    }

    fn finalize_stream(&mut self, text: &str, meta: Option<String>, error: bool) {
        if let Some(bubble) = self.stream_bubble.take() {
            remove_class(&bubble, "cursor");
            if error {
                add_class(&bubble, "error");
            }
            render_content(&bubble, text);
        }
        if let Some(meta_el) = self.stream_meta.take() {
            meta_el.set_text_content(meta.as_deref());
        }
        self.stream_content = None;
        self.stream_idx = None;
    }

    fn clear_chat(&mut self) {
        self.messages.clear();
        self.messages_el.set_inner_html("");
        self.stream_idx = None;
        self.stream_content = None;
        self.stream_meta = None;
        self.stream_bubble = None;
        self.set_empty_visible();
        self.update_status_bar();
    }

    fn render_attachment(&self) {
        if let Some(f) = &self.attached {
            remove_class(&self.attach_row, "hidden");
            self.attach_name.set_text_content(Some(&f.name));
            self.attach_meta.set_text_content(Some(&format!(
                "{} · {} chars · included in prompt",
                fmt_size(f.size),
                f.chars
            )));
        } else {
            add_class(&self.attach_row, "hidden");
            self.attach_name.set_text_content(Some(""));
            self.attach_meta.set_text_content(Some(""));
        }
    }
}

// ───────────────────────────── associated UI builders ─────────────────────────────
impl Ui {
    fn render_gen_controls(state: &Rc<RefCell<Ui>>) {
        let (temp_el, maxtok_el, t_idx, m_idx, busy) = {
            let ui = state.borrow();
            (
                ui.temp_opts.clone(),
                ui.maxtok_opts.clone(),
                ui.temp_idx,
                ui.maxtok_idx,
                ui.is_busy(),
            )
        };
        temp_el.set_inner_html("");
        for (i, (label, _v)) in TEMP_PRESETS.iter().enumerate() {
            let btn = doc().create_element("button").expect("create seg btn");
            let _ = btn.set_attribute("type", "button");
            let _ = btn.set_attribute(
                "class",
                if i == t_idx { "seg-btn active" } else { "seg-btn" },
            );
            btn.set_text_content(Some(label));
            if let Some(b) = btn.dyn_ref::<HtmlButtonElement>() {
                b.set_disabled(busy);
            }
            let st = state.clone();
            let cb = Closure::<dyn FnMut()>::wrap(Box::new(move || {
                if !st.borrow().is_busy() {
                    st.borrow_mut().temp_idx = i;
                    Ui::render_gen_controls(&st);
                }
            }));
            let _ = btn.add_event_listener_with_callback("click", cb.as_ref().unchecked_ref());
            cb.forget();
            let _ = temp_el.append_child(&btn);
        }
        maxtok_el.set_inner_html("");
        for (i, v) in MAXTOK_PRESETS.iter().enumerate() {
            let btn = doc().create_element("button").expect("create seg btn");
            let _ = btn.set_attribute("type", "button");
            let _ = btn.set_attribute(
                "class",
                if i == m_idx { "seg-btn active" } else { "seg-btn" },
            );
            btn.set_text_content(Some(&format!("{v}")));
            if let Some(b) = btn.dyn_ref::<HtmlButtonElement>() {
                b.set_disabled(busy);
            }
            let st = state.clone();
            let cb = Closure::<dyn FnMut()>::wrap(Box::new(move || {
                if !st.borrow().is_busy() {
                    st.borrow_mut().maxtok_idx = i;
                    Ui::render_gen_controls(&st);
                }
            }));
            let _ = btn.add_event_listener_with_callback("click", cb.as_ref().unchecked_ref());
            cb.forget();
            let _ = maxtok_el.append_child(&btn);
        }
    }

    fn render_suggestions(state: &Rc<RefCell<Ui>>) {
        let (el, can) = {
            let ui = state.borrow();
            (
                ui.suggestions.clone(),
                ui.loaded.is_some()
                    && !ui.is_busy()
                    && !ui.messages.iter().any(|m| m.role == "user"),
            )
        };
        el.set_inner_html("");
        if !can {
            return;
        }
        for text in SUGGESTIONS {
            let btn = doc().create_element("button").expect("create chip");
            let _ = btn.set_attribute("type", "button");
            let _ = btn.set_attribute("class", "chip");
            btn.set_text_content(Some(text));
            let st = state.clone();
            let cb = Closure::<dyn FnMut()>::wrap(Box::new(move || {
                let ok = {
                    let ui = st.borrow();
                    ui.loaded.is_some() && !ui.is_busy()
                };
                if ok {
                    spawn_local(send_message(st.clone(), Some(text.to_string())));
                }
            }));
            let _ = btn.add_event_listener_with_callback("click", cb.as_ref().unchecked_ref());
            cb.forget();
            let _ = el.append_child(&btn);
        }
    }

    fn render_models(state: &Rc<RefCell<Ui>>) {
        let (list, models, selected, busy, cached, loaded_id, engine_ok, loading) = {
            let ui = state.borrow();
            (
                ui.model_list.clone(),
                ui.catalog.models.clone(),
                ui.selected_model.clone(),
                ui.is_busy(),
                ui.cached.clone(),
                ui.loaded.as_ref().map(|l| l.model.id.clone()),
                ui.engine.as_ref().map(|e| e.webgpu).unwrap_or(false),
                ui.loading,
            )
        };
        list.set_inner_html("");
        for m in &models {
            let card = doc().create_element("button").expect("create card");
            let _ = card.set_attribute("type", "button");
            let mut cls = String::from("model-card");
            if m.id == selected {
                cls.push_str(" selected");
            }
            let _ = card.set_attribute("class", &cls);
            if let Some(btn) = card.dyn_ref::<HtmlButtonElement>() {
                btn.set_disabled(busy || !engine_ok);
            }

            let info = new_div("model-info");
            let name = new_div("model-name");
            let name_txt = new_span("");
            name_txt.set_text_content(Some(&m.name));
            let _ = name.append_child(&name_txt);
            if m.recommended {
                let t = new_span("tag tag-good");
                t.set_text_content(Some("Recommended"));
                let _ = name.append_child(&t);
            }
            if loaded_id.as_deref() == Some(m.id.as_str()) {
                let t = new_span("tag tag-good");
                t.set_text_content(Some("Loaded"));
                let _ = name.append_child(&t);
            }
            if cached.get(&m.file).copied().unwrap_or(false) {
                let t = new_span("tag tag-cache");
                t.set_text_content(Some("Cached in browser"));
                let _ = name.append_child(&t);
            }
            let desc = new_div("model-desc");
            desc.set_text_content(Some(&m.description));
            let tags = new_div("model-tags");
            for tag in [
                format!("{} params", m.params),
                m.quant.clone(),
                format!("ctx {}", m.context),
                m.license.clone(),
            ] {
                let t = new_span("tag");
                t.set_text_content(Some(&tag));
                let _ = tags.append_child(&t);
            }
            let _ = info.append_child(&name);
            let _ = info.append_child(&desc);
            let _ = info.append_child(&tags);
            let _ = card.append_child(&info);

            let right = new_div("model-size");
            right.set_text_content(Some(&fmt_size(m.size_bytes)));
            let small = doc().create_element("small").expect("create small");
            small.set_text_content(Some(if cached.get(&m.file).copied().unwrap_or(false) {
                "in cache"
            } else {
                "one-time download"
            }));
            let _ = right.append_child(&small);
            let _ = card.append_child(&right);

            let st = state.clone();
            let id = m.id.clone();
            let cb = Closure::<dyn FnMut()>::wrap(Box::new(move || {
                let allowed = {
                    let ui = st.borrow();
                    !ui.is_busy()
                };
                if allowed {
                    st.borrow_mut().selected_model = id.clone();
                    Ui::render_models(&st);
                    Ui::refresh_controls(&st);
                }
            }));
            let _ = card.add_event_listener_with_callback("click", cb.as_ref().unchecked_ref());
            cb.forget();
            let _ = list.append_child(&card);
        }
        if loading {
            // cards disabled while loading (already handled by busy)
        }
    }

    fn sync_controls(ui: &mut Ui) {
        let busy = ui.is_busy();
        ui.btn_models.set_disabled(busy);
        ui.btn_clear.set_disabled(busy);
        ui.btn_close.set_disabled(busy);
        ui.btn_attach.set_disabled(busy);
        ui.btn_file_report
            .set_disabled(busy || ui.attached.is_none() || ui.loaded.is_none());
        let engine_ok = ui.engine.as_ref().map(|e| e.webgpu).unwrap_or(false);
        ui.input.set_disabled(ui.loaded.is_none() || ui.loading);
        let can_send = ui.loaded.is_some()
            && !busy
            && (!ui.input.value().trim().is_empty() || ui.attached.is_some());
        if ui.generating {
            add_class(&ui.btn_send, "hidden");
            remove_class(&ui.btn_stop, "hidden");
        } else {
            remove_class(&ui.btn_send, "hidden");
            add_class(&ui.btn_stop, "hidden");
        }
        if !ui.generating {
            ui.btn_send.set_disabled(!can_send);
        }
        // Load button state + label
        let selected = ui.catalog.models.iter().find(|m| m.id == ui.selected_model);
        let load_disabled = busy || !engine_ok || selected.is_none();
        ui.btn_load.set_disabled(load_disabled);
        let label = if ui.loading {
            "Working…".to_string()
        } else if let Some(m) = selected {
            let is_cached = ui.cached.get(&m.file).copied().unwrap_or(false);
            let is_same_loaded = ui
                .loaded
                .as_ref()
                .map(|l| l.model.id == m.id)
                .unwrap_or(false);
            if is_same_loaded {
                "Reload model".to_string()
            } else if is_cached {
                format!("Load cached model · {}", fmt_size(m.size_bytes))
            } else {
                format!("Download & load · {}", fmt_size(m.size_bytes))
            }
        } else {
            "Choose a model".to_string()
        };
        ui.btn_load.set_text_content(Some(&label));
        // Close button only when something is loaded
        if ui.loaded.is_some() {
            remove_class(&ui.btn_close, "hidden");
        } else {
            add_class(&ui.btn_close, "hidden");
        }
        if let Some(m) = selected {
            if !ui.loaded.as_ref().map(|l| l.model.id == m.id).unwrap_or(false)
                && !ui.loading
            {
                // keep a useful placeholder while a model is loaded
            }
        }
        ui.update_badge_loaded();
        ui.update_status_bar();
    }

    fn refresh_controls(state: &Rc<RefCell<Ui>>) {
        let mut ui = state.borrow_mut();
        Self::sync_controls(&mut ui);
    }
}

// ───────────────────────────── async flows ─────────────────────────────
async fn refresh_storage(state: &Rc<RefCell<Ui>>) {
    let line = match bridge_storage_estimate().await {
        Ok(v) => {
            let est: StorageEst = serde_json::from_str(&js_to_string(v)).unwrap_or_default();
            if est.quota > 0 {
                format!(
                    "Browser storage: {} used of {} available · downloaded models stay cached here",
                    fmt_size(est.usage),
                    fmt_size(est.quota)
                )
            } else {
                "Downloaded models stay cached in your browser.".to_string()
            }
        }
        Err(_) => "Downloaded models stay cached in your browser.".to_string(),
    };
    let el = { state.borrow().storage_line.clone() };
    el.set_text_content(Some(&line));
}

async fn refresh_cache_statuses(state: &Rc<RefCell<Ui>>) {
    let files: Vec<String> = {
        state
            .borrow()
            .catalog
            .models
            .iter()
            .map(|m| m.file.clone())
            .collect()
    };
    for f in files {
        if let Ok(v) = bridge_cache_status(&f).await {
            if let Ok(cs) = serde_json::from_str::<CacheStatus>(&js_to_string(v)) {
                state.borrow_mut().cached.insert(f, cs.cached);
            }
        }
    }
}

async fn stage_engine(state: Rc<RefCell<Ui>>) {
    let json = match bridge_init_engine().await {
        Ok(v) => js_to_string(v),
        Err(e) => {
            let err_json = serde_json::to_string(&js_err(&e)).unwrap_or_else(|_| "\"init failed\"".into());
            format!(
                "{{\"webgpu\":false,\"gpu\":\"none\",\"version\":\"error\",\"error\":{err_json}}}"
            )
        }
    };
    let info: EngineInfo = serde_json::from_str(&json).unwrap_or_else(|_| EngineInfo {
        webgpu: false,
        gpu: "none".into(),
        version: "error".into(),
        error: Some("could not parse engine info".into()),
    });
    {
        let mut ui = state.borrow_mut();
        ui.engine = Some(info);
        ui.apply_engine_ui();
    }
    refresh_cache_statuses(&state).await;
    refresh_storage(&state).await;
    Ui::render_models(&state);
    Ui::render_gen_controls(&state);
    Ui::refresh_controls(&state);
}

async fn load_selected(state: Rc<RefCell<Ui>>) {
    let (model, engine_ok, busy_flag, already_loaded) = {
        let ui = state.borrow();
        (
            ui.selected().cloned(),
            ui.engine.as_ref().map(|e| e.webgpu).unwrap_or(false),
            ui.is_busy(),
            ui.loaded.as_ref().map(|l| l.model.id.clone()),
        )
    };
    let Some(model) = model else { return };
    if busy_flag {
        return;
    }
    if !engine_ok {
        let mut ui = state.borrow_mut();
        ui.show_model_error(
            "WebGPU is required. Open this page from http://localhost:8080 via `adb reverse tcp:8080 tcp:8080`, or over HTTPS, in Chrome 121+ on Android 12+.",
        );
        return;
    }
    {
        let mut ui = state.borrow_mut();
        ui.loading = true;
        ui.hide_model_error();
        remove_class(&ui.progress_box, "hidden");
        let _ = ui.progress_fill.style().set_property("width", "0%");
        ui.progress_label
            .set_text_content(Some(if ui.cached.get(&model.file).copied().unwrap_or(false) {
                "Reading cached model…"
            } else {
                "Downloading model…"
            }));
        ui.progress_pct.set_text_content(Some("0%"));
        ui.progress_sub
            .set_text_content(Some(&format!("{} · {} · {}", model.name, model.quant, fmt_size(model.size_bytes))));
    }
    Ui::render_models(&state);
    Ui::refresh_controls(&state);

    let st_cb = state.clone();
    let total_hint = model.size_bytes as f64;
    let on_progress = Closure::<dyn FnMut(f64, f64, bool, String)>::wrap(Box::new(
        move |loaded: f64, total: f64, cached: bool, stage: String| {
            if let Ok(ui) = st_cb.try_borrow() {
                let total_eff = if total > 0.0 { total } else { total_hint };
                let pct = if total_eff > 0.0 {
                    (loaded / total_eff * 100.0).clamp(0.0, 100.0)
                } else {
                    0.0
                };
                let _ = ui
                    .progress_fill
                    .style()
                    .set_property("width", &format!("{pct:.1}%"));
                match stage.as_str() {
                    "cpu" => {
                        ui.progress_label
                            .set_text_content(Some("Loading model into CPU worker…"));
                        ui.progress_pct.set_text_content(Some("100%"));
                        ui.progress_sub.set_text_content(Some(&format!(
                            "{} · Android phone: WASM CPU worker (avoids Adreno WebGPU crashes)",
                            fmt_size(loaded as u64)
                        )));
                    }
                    "gpu" => {
                        ui.progress_label
                            .set_text_content(Some("Uploading weights to WebGPU…"));
                        ui.progress_pct.set_text_content(Some("100%"));
                        ui.progress_sub.set_text_content(Some(&format!(
                            "{} · creating GPU buffers and uploading model tensors",
                            fmt_size(loaded as u64)
                        )));
                    }
                    "ready" => {
                        ui.progress_label.set_text_content(Some("Model ready on GPU"));
                        ui.progress_pct.set_text_content(Some("100%"));
                    }
                    "cache" => {
                        ui.progress_label
                            .set_text_content(Some("Reading model from browser cache…"));
                        ui.progress_pct.set_text_content(Some("100%"));
                        ui.progress_sub.set_text_content(Some(&format!(
                            "{} loaded from Cache Storage (no network needed)",
                            fmt_size(loaded as u64)
                        )));
                    }
                    _ => {
                        let label = if cached {
                            "Reading cached model…".to_string()
                        } else {
                            "Downloading model from this PC…".to_string()
                        };
                        ui.progress_label.set_text_content(Some(&label));
                        ui.progress_pct
                            .set_text_content(Some(&format!("{pct:.0}%")));
                        ui.progress_sub.set_text_content(Some(&format!(
                            "{} / {} · streamed into this tab, cached for next time",
                            fmt_size(loaded as u64),
                            fmt_size(total_eff as u64)
                        )));
                    }
                }
            }
        },
    ));
    // TurboQuant (cera 0.7.6) is reliable for SmolLM2 Q8_0 but garbles Q4_0 and Qwen2 output.
    let use_turbo = matches!(model.quant.as_str(), "Q8_0" | "F16" | "F32" | "BF16")
        && !model.id.starts_with("qwen");
    let cb_fn: &js_sys::Function = on_progress.as_ref().unchecked_ref();
    let is_mobile = state.borrow().is_mobile;
    let ctx = if is_mobile { model.context.min(MOBILE_CTX) } else { model.context };
    let res = bridge_load_model(&model.file, ctx, use_turbo, cb_fn).await;
    drop(on_progress);

    match res {
        Ok(v) => {
            let out: LoadResult = serde_json::from_str(&js_to_string(v)).unwrap_or_default();
            if out.ok && !out.adapter.is_empty() {
                let generic_adapter = out.adapter.is_empty()
                    || out.adapter == "WebGPU"
                    || out.adapter.contains("BrowserWebGpu");
                let display_adapter = if generic_adapter {
                    state
                        .borrow()
                        .engine
                        .as_ref()
                        .map(|e| e.gpu.clone())
                        .filter(|g| !g.is_empty() && g != "none")
                        .unwrap_or_else(|| "WebGPU".to_string())
                } else {
                    out.adapter.clone()
                };
                {
                    let mut ui = state.borrow_mut();
                    ui.loading = false;
                    ui.loaded = Some(LoadedState {
                        model: model.clone(),
                        adapter: display_adapter.clone(),
                        kv: out.kv.clone(),
                        cached: out.cached,
                        load_ms: out.load_ms,
                        ctx,
                    });
                    ui.cached.insert(model.file.clone(), true);
                    add_class(&ui.progress_box, "hidden");
                    add_class(&ui.model_panel, "hidden");
                    ui.hide_model_error();
                    ui.input.set_disabled(false);
                    ui.input
                        .set_placeholder(&format!("Message {}…", model.name));
                    ui.autosize_input();
                    // Greeting from the freshly loaded model (only once per load if chat empty)
                    if ui.messages.is_empty() {
                        let backend = if display_adapter.to_lowercase().contains("wasm") {
                            "the CPU worker (WASM)"
                        } else {
                            "WebGPU"
                        };
                        let greeting = format!(
                            "Hi! I'm {} running locally in this browser tab on {} ({} · {}). Ask me anything — or tap a suggestion above.",
                            model.name, backend, model.quant, model.params
                        );
                        let meta = format!(
                            "{} · ctx {} · {} · {}",
                            short_adapter(&display_adapter),
                            ctx,
                            if out.cached { "loaded from browser cache" } else { "downloaded once" },
                            format!("{}ms", out.load_ms)
                        );
                        ui.messages.push(Msg {
                            role: "assistant",
                            content: greeting,
                            meta: Some(meta),
                            error: false,
                            streaming: false,
                            has_file: false,
                        });
                        ui.render_all_messages();
                        ui.set_empty_visible();
                        ui.scroll_to_bottom();
                    }
                    ui.update_status_bar();
                }
                Ui::render_models(&state);
                Ui::refresh_controls(&state);
                Ui::render_suggestions(&state);
                refresh_storage(&state).await;
            } else {
                let mut ui = state.borrow_mut();
                ui.loading = false;
                ui.pending_report = false;
                ui.report_prev_model = None;
                add_class(&ui.progress_box, "hidden");
                ui.show_model_error("The model engine returned an empty load result.");
                Ui::render_models(&state);
            }
        }
        Err(e) => {
            let msg = format!("Could not load model: {}", js_err(&e));
            let mut ui = state.borrow_mut();
            ui.loading = false;
            ui.pending_report = false;
            ui.report_prev_model = None;
            add_class(&ui.progress_box, "hidden");
            ui.show_model_error(&msg);
            drop(ui);
            Ui::render_models(&state);
        }
    }
    Ui::render_models(&state);
    Ui::render_gen_controls(&state);
    Ui::refresh_controls(&state);
    Ui::render_suggestions(&state);
    // If the Report button queued a report behind this load, start it once the report model is ready.
    let kick_report = {
        let mut ui = state.borrow_mut();
        if ui.pending_report {
            ui.pending_report = false;
            ui.loaded
                .as_ref()
                .map(|l| l.model.id == REPORT_MODEL_ID)
                .unwrap_or(false)
        } else {
            false
        }
    };
    if kick_report {
        spawn_local(send_message(state.clone(), Some(REPORT_REQUEST.to_string())));
    }
    let _ = already_loaded;
}

async fn send_message(state: Rc<RefCell<Ui>>, text_override: Option<String>) {
    let typed = match &text_override {
        Some(t) => t.trim().to_string(),
        None => state.borrow().input.value().trim().to_string(),
    };
    let attached_opt = state.borrow().attached.clone();
    let typed_empty = typed.is_empty();
    let question = if typed_empty {
        if attached_opt.is_some() {
            "Summarize this file.".to_string()
        } else {
            return;
        }
    } else {
        typed
    };
    let report_requested = if attached_opt.is_some() {
        let l = question.to_lowercase();
        typed_empty
            || l.contains("summary report")
            || l.starts_with("summarize")
            || l.starts_with("summary")
    } else {
        false
    };
    let (ready, loaded_name, base_max_tokens, temperature, ctx, history, is_mobile) = {
        let ui = state.borrow();
        (
            ui.loaded.is_some() && !ui.loading && !ui.generating,
            ui.loaded.as_ref().map(|l| l.model.name.clone()).unwrap_or_default(),
            MAXTOK_PRESETS[ui.maxtok_idx.min(MAXTOK_PRESETS.len() - 1)],
            TEMP_PRESETS[ui.temp_idx.min(TEMP_PRESETS.len() - 1)].1,
            ui.loaded.as_ref().map(|l| l.ctx).unwrap_or(1024),
            ui.messages.clone(),
            ui.is_mobile,
        )
    };
    if !ready {
        return;
    }
    let mut generation_max_tokens = base_max_tokens;
    let mut report_mode = false;
    let mut report_file_name = String::new();

    // ⚠ Must not borrow `state` across any await below.

    // Show the user's message + a streaming assistant placeholder right away.
    let user_meta = attached_opt
        .as_ref()
        .map(|f| format!("📎 {} · {}", f.name, fmt_size(f.size)));
    let has_file = attached_opt.is_some();
    {
        let mut ui = state.borrow_mut();
        if text_override.is_none() {
            ui.input.set_value("");
            ui.input.style().set_property("height", "auto").ok();
        }
        ui.generating = true;
        ui.hide_model_error();
        ui.attached = None;
        ui.render_attachment();
        ui.messages.push(Msg {
            role: "user",
            content: question.clone(),
            meta: user_meta,
            error: false,
            streaming: false,
            has_file,
        });
        ui.messages.push(Msg {
            role: "assistant",
            content: String::new(),
            meta: None,
            error: false,
            streaming: true,
            has_file: false,
        });
        let idx = ui.messages.len() - 1;
        ui.stream_idx = Some(idx);
        ui.render_all_messages();
        ui.set_empty_visible();
        ui.suggestions.set_inner_html("");
        ui.status_left
            .set_text_content(Some(&format!("{loaded_name} is thinking…")));
        ui.status_right.set_text_content(Some(if is_mobile {
            "prefill + decode on device…"
        } else {
            "prefill + decode on WebGPU…"
        }));
    }
    Ui::refresh_controls(&state);
    state.borrow().scroll_to_bottom();

    // ── Attached file: direct prompt (no RAG) ──────────────────────────────────────────
    // • Report mode (Report button, empty Send, or "summarize …"): the local analyzer turns
    //   the file into short factual lines (totals, averages, min/max, key lines) and the
    //   local LLM writes the summary report from them.
    // • Question mode: the file text itself (fitted to the context by the model's tokenizer)
    //   is included in the prompt and the model answers the question.
    let mut file_block: Option<String> = None;
    let mut attached_name = String::new();
    if let Some(file) = attached_opt {
        attached_name = file.name.clone();
        {
            let ui = state.borrow();
            ui.status_left.set_text_content(Some(&format!(
                "Preparing {} for the local LLM…",
                file.name
            )));
        }
        let (candidate, budget, report_kind, report_line_count) = if report_requested {
            report_mode = true;
            report_file_name = file.name.clone();
            let max_chars = if is_mobile { 124u32 } else { 1900u32 };
            let analysis: DataAnalysis = serde_json::from_str(&js_to_string(
                bridge_analyze_file(&file.text, max_chars),
            ))
            .unwrap_or_default();
            let mut cand = String::new();
            if analysis.ok && !analysis.report_lines.is_empty() {
                if !is_mobile {
                    cand.push_str("Facts from the file:\n");
                }
                for line in &analysis.report_lines {
                    cand.push_str("- ");
                    cand.push_str(line.trim());
                    cand.push('\n');
                }
                // Structured data is fully covered by the fact lines; raw CSV/JSON excerpts only
                // confuse tiny models, so the excerpt is added on desktop for text documents.
                if !is_mobile && analysis.kind == "text" && !analysis.excerpt.trim().is_empty() {
                    cand.push_str("\nExcerpt:\n");
                    cand.push_str(analysis.excerpt.trim());
                    cand.push('\n');
                }
            } else {
                cand = file.text.clone();
            }
            // Phone reports are capped so the A11 finishes in a reasonable time; desktop reports
            // get enough tokens for a title + several bullets.
            let report_max = if is_mobile {
                base_max_tokens.min(64)
            } else {
                base_max_tokens.max(160).min(320)
            };
            generation_max_tokens = report_max;
            let input_limit = if is_mobile {
                50u32
            } else {
                ctx.saturating_sub(report_max.saturating_add(260))
            };
            (cand, input_limit, analysis.kind, analysis.report_lines.len())
        } else {
            // Reserve room for the reply, chat template, system prompt and the user's question.
            let reserve = base_max_tokens.saturating_add(220);
            let limit = ctx.saturating_sub(reserve).max(96);
            (file.text.clone(), limit, String::new(), 0usize)
        };
        let fit = match bridge_fit_text(&candidate, budget).await {
            Ok(v) => match serde_json::from_str::<FitResult>(&js_to_string(v)) {
                Ok(r) => r,
                Err(e) => FitResult {
                    ok: false,
                    error: Some(format!("bad fit response: {e}")),
                    ..Default::default()
                },
            },
            Err(e) => FitResult {
                ok: false,
                error: Some(js_err(&e)),
                ..Default::default()
            },
        };
        if !fit.ok {
            let msg = fit
                .error
                .unwrap_or_else(|| "could not fit the file into the context".into());
            finish_stream_error(&state, &format!("Could not prepare the attached file: {msg}"));
            return;
        }
        let note = if report_mode {
            let src = if report_line_count == 0 {
                "raw text fallback".to_string()
            } else {
                format!("{} analysis, {} lines", report_kind, report_line_count)
            };
            format!(
                "📎 {} · {} · LLM summary report · input {} tokens ({})",
                file.name,
                fmt_size(file.size),
                fit.tokens,
                src
            )
        } else if fit.truncated {
            format!(
                "📎 {} · {} · showing first {} of {} chars ({} of {} tokens — truncated to fit)",
                file.name,
                fmt_size(file.size),
                fit.shown_chars,
                fit.total_chars,
                fit.tokens,
                budget
            )
        } else {
            format!(
                "📎 {} · {} · {} chars ({} tokens) included in prompt",
                file.name,
                fmt_size(file.size),
                fit.total_chars,
                fit.tokens
            )
        };
        file_block = Some(fit.text);
        {
            let mut ui = state.borrow_mut();
            let n = ui.messages.len();
            if n >= 2 {
                ui.messages[n - 2].meta = Some(note);
            }
            ui.render_all_messages();
        }
        state.borrow().scroll_to_bottom();
        {
            let ui = state.borrow();
            ui.status_left
                .set_text_content(Some(&format!("{loaded_name} is thinking…")));
            ui.status_right.set_text_content(Some(if is_mobile {
                "prefill + decode on device…"
            } else {
                "prefill + decode on WebGPU…"
            }));
        }
    }

    // ── Build prompt: system (+ file instructions), recent history, new user turn ──
    let system_prompt = if report_mode {
        if is_mobile {
            "Write 2 complete bullet points from these facts. Copy every number and name exactly. Output only \"- \" bullets."
        } else {
            "Write a plain-text summary report from these facts. Output 4 to 6 bullet sentences, each starting with \"- \". Each bullet must be a complete fact copied from the input, keeping all labels, names and numbers exact. Do not output bare numbers. No title, no headings, no markdown."
        }
    } else if file_block.is_some() {
        if is_mobile {
            "Answer questions about the attached file using only its contents. If the answer is not in the file, say so. Be brief."
        } else {
            "You are a helpful local AI assistant. The user attached a text file; answer questions about it using ONLY the file contents. If the answer is not in the file, say you cannot find it in the file. Be concise."
        }
    } else if is_mobile {
        "You are a concise assistant."
    } else {
        "You are a helpful, concise AI assistant running locally in a browser. Keep answers short and clear."
    }
    .to_string();
    let mut api_messages: Vec<ApiMessage> = vec![ApiMessage {
        role: "system",
        content: system_prompt,
    }];
    // History: phones send none (every prefilled token costs ~1.2 s on the A11). Desktop keeps
    // up to 4 recent messages (2 when a file is attached); prior file-bearing messages are
    // skipped because the file text is not resent — attach the file again for another question.
    let mut usable: Vec<Msg> = history
        .iter()
        .filter(|m| {
            !m.error
                && !m.has_file
                && !(m.role == "assistant" && m.content.trim().is_empty())
                && !(m.role == "assistant"
                    && m.content.starts_with("Hi! I'm ")
                    && m.content.contains("running locally"))
        })
        .cloned()
        .collect();
    if is_mobile {
        usable.clear();
    }
    let max_hist = if file_block.is_some() { 2 } else { 4 };
    if !is_mobile && usable.len() > max_hist {
        usable = usable[usable.len() - max_hist..].to_vec();
    }
    let mut kept_rev: Vec<Msg> = Vec::new();
    if !is_mobile {
        let mut used_chars = 0usize;
        for m in usable.iter().rev() {
            let trimmed = truncate_chars(m.content.trim(), 1400);
            let len = trimmed.chars().count();
            if used_chars + len > 4000 {
                break;
            }
            used_chars += len;
            let mut c = m.clone();
            c.content = trimmed;
            kept_rev.push(c);
        }
        kept_rev.reverse();
    }
    for m in kept_rev {
        api_messages.push(ApiMessage {
            role: if m.role == "user" { "user" } else { "assistant" },
            content: m.content,
        });
    }
    let user_content = if report_mode {
        if is_mobile {
            format!("File: {}\n{}", attached_name, file_block.as_deref().unwrap_or(""))
        } else {
            format!(
                "File: {}\n{}\nWrite the summary report.",
                attached_name,
                file_block.as_deref().unwrap_or("")
            )
        }
    } else if let Some(text) = &file_block {
        format!(
            "Attached file \"{}\":\n<<<FILE\n{}\nFILE>>>\n\nQuestion: {}",
            attached_name, text, question
        )
    } else {
        question
    };
    api_messages.push(ApiMessage {
        role: "user",
        content: user_content,
    });

    let st_tok = state.clone();
    let on_token = Closure::<dyn FnMut(String)>::wrap(Box::new(move |piece: String| {
        if let Ok(mut ui) = st_tok.try_borrow_mut() {
            let Some(idx) = ui.stream_idx else { return };
            if let Some(m) = ui.messages.get_mut(idx) {
                m.content.push_str(&piece);
                let text = m.content.clone();
                if let Some(el) = &ui.stream_content {
                    el.set_text_content(Some(&text));
                }
            }
            let sc = ui.chat_scroll.clone();
            let top = sc.scroll_top();
            let ch = sc.client_height();
            let sh = sc.scroll_height();
            if top + ch >= sh - 200 {
                sc.set_scroll_top(sh);
            }
        }
    }));

    // The CPU worker reports prefill progress (tokens processed / total) so the status bar
    // shows that a long phone prefill is moving instead of looking stuck.
    let prog_label = if report_mode {
        "Writing report — prefill"
    } else if file_block.is_some() {
        "Reading attached file — prefill"
    } else {
        "Prefill"
    };
    let st_prog = state.clone();
    let on_progress = Closure::<dyn FnMut(u32, u32)>::wrap(Box::new(move |done: u32, total: u32| {
        if let Ok(ui) = st_prog.try_borrow() {
            if ui.generating && total > 0 {
                ui.status_left
                    .set_text_content(Some(&format!("{prog_label} {done}/{total} tokens")));
            }
        }
    }));

    let opts = serde_json::json!({
        "max_tokens": generation_max_tokens,
        "temperature": temperature,
        "top_p": 0.95,
        "top_k": 40
    });
    let api_json = serde_json::to_string(&api_messages).unwrap_or_else(|_| "[]".into());
    let cb_fn: &js_sys::Function = on_token.as_ref().unchecked_ref();
    let prog_fn: &js_sys::Function = on_progress.as_ref().unchecked_ref();
    let res = bridge_generate(&api_json, &opts.to_string(), cb_fn, prog_fn).await;
    drop(on_token);
    drop(on_progress);

    match res {
        Ok(v) => {
            let g: GenResult = serde_json::from_str(&js_to_string(v)).unwrap_or_default();
            let mut ui = state.borrow_mut();
            let adapter = ui
                .loaded
                .as_ref()
                .map(|l| short_adapter(&l.adapter))
                .unwrap_or_else(|| "WebGPU".into());
            let mut final_text = if g.text.trim().is_empty() {
                let idx = ui.stream_idx.unwrap_or(usize::MAX);
                ui.messages
                    .get(idx)
                    .map(|m| m.content.clone())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "(the model returned an empty reply — try a different prompt)".into())
            } else {
                g.text.trim().to_string()
            };
            let mut meta = format!(
                "{} tok · {:.1} tok/s · {:.1}s · {}{}",
                g.tokens,
                g.tps,
                g.ms as f64 / 1000.0,
                if g.cancelled { "stopped · " } else { "" },
                adapter
            );
            if report_mode {
                let cleaned = clean_report_text(&final_text);
                let body = if cleaned.is_empty() { final_text.clone() } else { cleaned };
                final_text = format!("Summary Report — {}\n\n{}", report_file_name, body);
                let prompt_note = if g.prompt_tokens > 0 {
                    format!(" · {} in", g.prompt_tokens)
                } else {
                    String::new()
                };
                meta = format!(
                    "LLM report · {} tok{}{} · {:.1} tok/s · {:.1}s · {}",
                    g.tokens,
                    prompt_note,
                    if g.cancelled { " · stopped" } else { "" },
                    g.tps,
                    g.ms as f64 / 1000.0,
                    adapter
                );
            }
            if let Some(idx) = ui.stream_idx {
                if let Some(m) = ui.messages.get_mut(idx) {
                    m.streaming = false;
                    m.content = final_text.clone();
                    m.meta = Some(meta.clone());
                }
            }
            ui.finalize_stream(&final_text, Some(meta), false);
            ui.generating = false;
            ui.set_empty_visible();
            ui.update_status_bar();
            drop(ui);
            Ui::render_models(&state);
            Ui::render_gen_controls(&state);
            Ui::refresh_controls(&state);
            Ui::render_suggestions(&state);
            state.borrow().scroll_to_bottom();
            maybe_restore_report_model(&state);
        }
        Err(e) => {
            let msg = format!("Generation failed: {}", js_err(&e));
            let mut ui = state.borrow_mut();
            let err_text = format!("⚠️ {msg}");
            let meta = "error · see browser console for details".to_string();
            if let Some(idx) = ui.stream_idx {
                if let Some(m) = ui.messages.get_mut(idx) {
                    m.streaming = false;
                    m.error = true;
                    m.content = err_text.clone();
                    m.meta = Some(meta.clone());
                }
            }
            ui.finalize_stream(&err_text, Some(meta), true);
            ui.generating = false;
            ui.update_status_bar();
            drop(ui);
            Ui::render_models(&state);
            Ui::render_gen_controls(&state);
            Ui::refresh_controls(&state);
            Ui::render_suggestions(&state);
            maybe_restore_report_model(&state);
        }
    }
}

/// After an auto-switched phone report, reload the model the user was chatting with before.
fn maybe_restore_report_model(state: &Rc<RefCell<Ui>>) {
    let prev = { state.borrow_mut().report_prev_model.take() };
    let Some(prev_id) = prev else { return };
    let should = {
        let ui = state.borrow();
        ui.is_android
            && ui
                .loaded
                .as_ref()
                .map(|l| l.model.id == REPORT_MODEL_ID)
                .unwrap_or(false)
            && ui.catalog.models.iter().any(|m| m.id == prev_id)
    };
    if !should {
        return;
    }
    {
        let mut ui = state.borrow_mut();
        ui.selected_model = prev_id;
        ui.hide_model_error();
    }
    Ui::render_models(state);
    Ui::render_gen_controls(state);
    Ui::refresh_controls(state);
    spawn_local(load_selected(state.clone()));
}

/// Finalize the pending assistant bubble as an error (used when a file cannot be prepared).
fn finish_stream_error(state: &Rc<RefCell<Ui>>, msg: &str) {
    let mut ui = state.borrow_mut();
    let err_text = format!("⚠️ {msg}");
    let meta = "error · file was not sent".to_string();
    if let Some(idx) = ui.stream_idx {
        if let Some(m) = ui.messages.get_mut(idx) {
            m.streaming = false;
            m.error = true;
            m.content = err_text.clone();
            m.meta = Some(meta.clone());
        }
    }
    ui.finalize_stream(&err_text, Some(meta), true);
    ui.generating = false;
    ui.update_status_bar();
    drop(ui);
    Ui::render_models(state);
    Ui::render_gen_controls(state);
    Ui::refresh_controls(state);
    Ui::render_suggestions(state);
    maybe_restore_report_model(state);
}

/// Read the picked text file into memory and show it as a removable attachment chip.
async fn handle_file_picked(state: Rc<RefCell<Ui>>) {
    let input = state.borrow().file_input.clone();
    let Some(files) = input.files() else { return };
    let Some(file) = files.get(0) else { return };
    let name = file.name();
    let size = file.size() as u64;
    let _ = input.set_value("");
    if size > MAX_ATTACH_BYTES {
        state.borrow().status_left.set_text_content(Some(&format!(
            "File too large: {} ({}) — max {} text file",
            name,
            fmt_size(size),
            fmt_size(MAX_ATTACH_BYTES)
        )));
        return;
    }
    let text = match JsFuture::from(file.text()).await {
        Ok(v) => v.as_string().unwrap_or_default(),
        Err(_) => {
            state
                .borrow()
                .status_left
                .set_text_content(Some(&format!("Could not read {}", name)));
            return;
        }
    };
    if text.contains('\0') {
        state
            .borrow()
            .status_left
            .set_text_content(Some(&format!("{} is not a text file", name)));
        return;
    }
    let chars = text.chars().count();
    {
        let mut ui = state.borrow_mut();
        ui.attached = Some(AttachedFile {
            name,
            size,
            text,
            chars,
        });
        ui.render_attachment();
    }
    Ui::refresh_controls(&state);
}

/// Char-safe truncation, preferring a word boundary when one is close to the limit.
fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max).collect();
    if let Some(pos) = cut.rfind(' ') {
        if pos * 5 >= max * 3 {
            return format!("{}…", cut[..pos].trim_end());
        }
    }
    format!("{}…", cut.trim_end())
}

/// Clean a locally generated report: strip stray leading `<`/backticks and drop repeated
/// sentences (small models tend to loop "The X is … The X is …" or repeat a whole field list).
fn clean_report_text(text: &str) -> String {
    use std::collections::HashSet;
    let mut seen: HashSet<String> = HashSet::new();
    let mut out_lines: Vec<String> = Vec::new();
    for raw in text.lines() {
        let line = raw
            .trim()
            .trim_start_matches(|c| c == '<' || c == '`')
            .trim();
        if line.is_empty() {
            if !out_lines.is_empty() && !out_lines.last().map(|s| s.is_empty()).unwrap_or(true) {
                out_lines.push(String::new());
            }
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        let mut parts: Vec<String> = Vec::new();
        let mut cur = String::new();
        for (i, &ch) in chars.iter().enumerate() {
            cur.push(ch);
            let end = (ch == '.' || ch == '!' || ch == '?')
                && (i + 1 == chars.len() || chars[i + 1].is_whitespace());
            if end {
                parts.push(cur.trim().to_string());
                cur.clear();
            }
        }
        if !cur.trim().is_empty() {
            parts.push(cur.trim().to_string());
        }
        let mut kept: Vec<String> = Vec::new();
        for part in parts {
            let norm: String = part
                .to_lowercase()
                .chars()
                .map(|c| if c.is_alphanumeric() { c } else { ' ' })
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            if norm.is_empty() {
                continue;
            }
            if seen.insert(norm) {
                kept.push(part);
            }
        }
        let joined = kept.join(" ").trim().to_string();
        if !joined.is_empty() {
            out_lines.push(joined);
        }
    }
    while out_lines.last().map(|s| s.trim().is_empty()).unwrap_or(false) {
        out_lines.pop();
    }
    // If the model emitted bullet points, drop any preamble/headings and normalise to "- " bullets.
    let bullet_start = out_lines.iter().position(|l| {
        let t = l.trim_start();
        t.starts_with("- ") || t.starts_with("• ") || t.starts_with("* ")
    });
    if let Some(bs) = bullet_start {
        let mut bullets: Vec<String> = Vec::new();
        for l in out_lines.iter().skip(bs) {
            let t = l.trim();
            if t.is_empty() {
                continue;
            }
            if t.starts_with("- ") || t.starts_with("• ") || t.starts_with("* ") {
                let body = t[2..].trim().trim_start_matches(['-', '•', '*']).trim();
                if !body.is_empty() {
                    bullets.push(body.to_string());
                }
            } else if let Some(last) = bullets.last_mut() {
                last.push(' ');
                last.push_str(t);
            }
        }
        if !bullets.is_empty() {
            return bullets
                .iter()
                .map(|b| format!("- {b}"))
                .collect::<Vec<_>>()
                .join("\n");
        }
    }
    out_lines.join("\n").trim().to_string()
}

fn wire_handlers(state: &Rc<RefCell<Ui>>) {
    // Load / download model button
    {
        let st = state.clone();
        let cb = Closure::<dyn FnMut()>::wrap(Box::new(move || {
            let busy = st.borrow().is_busy();
            if !busy {
                spawn_local(load_selected(st.clone()));
            }
        }));
        let _ = state.borrow().btn_load.set_onclick(Some(cb.as_ref().unchecked_ref()));
        cb.forget();
    }
    // Send button
    {
        let st = state.clone();
        let cb = Closure::<dyn FnMut()>::wrap(Box::new(move || {
            let can = {
                let ui = st.borrow();
                ui.loaded.is_some()
                    && !ui.is_busy()
                    && (!ui.input.value().trim().is_empty() || ui.attached.is_some())
            };
            if can {
                spawn_local(send_message(st.clone(), None));
            }
        }));
        let _ = state.borrow().btn_send.set_onclick(Some(cb.as_ref().unchecked_ref()));
        cb.forget();
    }
    // Stop generation
    {
        let st = state.clone();
        let cb = Closure::<dyn FnMut()>::wrap(Box::new(move || {
            if st.borrow().generating {
                bridge_cancel_generate();
                st.borrow()
                    .status_left
                    .set_text_content(Some("Stopping after current token…"));
            }
        }));
        let _ = state.borrow().btn_stop.set_onclick(Some(cb.as_ref().unchecked_ref()));
        cb.forget();
    }
    // Input: Enter to send, Shift+Enter newline; auto-grow + send button state
    {
        let st = state.clone();
        let cb = Closure::<dyn FnMut(KeyboardEvent)>::wrap(Box::new(move |ev: KeyboardEvent| {
            if ev.key() == "Enter" && !ev.shift_key() {
                ev.prevent_default();
                let can = {
                    let ui = st.borrow();
                    ui.loaded.is_some()
                        && !ui.is_busy()
                        && (!ui.input.value().trim().is_empty() || ui.attached.is_some())
                };
                if can {
                    spawn_local(send_message(st.clone(), None));
                }
            }
        }));
        let _ = state.borrow().input.set_onkeydown(Some(cb.as_ref().unchecked_ref()));
        cb.forget();
    }
    {
        let st = state.clone();
        let cb = Closure::<dyn FnMut(Event)>::wrap(Box::new(move |_ev: Event| {
            {
                let ui = st.borrow();
                ui.autosize_input();
            }
            Ui::refresh_controls(&st);
        }));
        let _ = state.borrow().input.set_oninput(Some(cb.as_ref().unchecked_ref()));
        cb.forget();
    }
    // Attach file button opens the hidden file picker
    {
        let st = state.clone();
        let cb = Closure::<dyn FnMut()>::wrap(Box::new(move || {
            if !st.borrow().is_busy() {
                st.borrow().file_input.click();
            }
        }));
        let _ = state.borrow().btn_attach.set_onclick(Some(cb.as_ref().unchecked_ref()));
        cb.forget();
    }
    // File picker: read the chosen text file
    {
        let st = state.clone();
        let cb = Closure::<dyn FnMut(Event)>::wrap(Box::new(move |_ev: Event| {
            spawn_local(handle_file_picked(st.clone()));
        }));
        let _ = state.borrow().file_input.set_onchange(Some(cb.as_ref().unchecked_ref()));
        cb.forget();
    }
    // Remove attachment chip
    {
        let st = state.clone();
        let cb = Closure::<dyn FnMut()>::wrap(Box::new(move || {
            {
                let mut ui = st.borrow_mut();
                ui.attached = None;
                ui.render_attachment();
            }
            Ui::refresh_controls(&st);
        }));
        let _ = state
            .borrow()
            .btn_attach_remove
            .set_onclick(Some(cb.as_ref().unchecked_ref()));
        cb.forget();
    }
    // Report button: the local LLM writes a summary report about the attached file.
    // On Android, if a weaker chat model (135M) is loaded, auto-load SmolLM2 360M Q4_0 first
    // (230 MB, accurate numbers, slower) and switch back to the previous model after the report.
    {
        let st = state.clone();
        let cb = Closure::<dyn FnMut()>::wrap(Box::new(move || {
            let (ok, needs_switch, prev_id) = {
                let ui = st.borrow();
                let ok = ui.loaded.is_some() && !ui.is_busy() && ui.attached.is_some();
                let cur = ui.loaded.as_ref().map(|l| l.model.id.clone()).unwrap_or_default();
                let has_report_model = ui.catalog.models.iter().any(|m| m.id == REPORT_MODEL_ID);
                let needs_switch = ui.is_android && cur != REPORT_MODEL_ID && has_report_model;
                (ok, needs_switch, cur)
            };
            if !ok {
                return;
            }
            if needs_switch {
                {
                    let mut ui = st.borrow_mut();
                    ui.pending_report = true;
                    ui.report_prev_model = Some(prev_id);
                    ui.selected_model = REPORT_MODEL_ID.to_string();
                    ui.hide_model_error();
                    remove_class(&ui.model_panel, "hidden");
                }
                Ui::render_models(&st);
                Ui::render_gen_controls(&st);
                Ui::refresh_controls(&st);
                spawn_local(load_selected(st.clone()));
            } else {
                spawn_local(send_message(st.clone(), Some(REPORT_REQUEST.to_string())));
            }
        }));
        let _ = state
            .borrow()
            .btn_file_report
            .set_onclick(Some(cb.as_ref().unchecked_ref()));
        cb.forget();
    }
    // Models button: open sheet, refresh cache statuses + storage
    {
        let st = state.clone();
        let cb = Closure::<dyn FnMut()>::wrap(Box::new(move || {
            if st.borrow().is_busy() {
                return;
            }
            {
                let mut ui = st.borrow_mut();
                ui.hide_model_error();
                remove_class(&ui.model_panel, "hidden");
            }
            Ui::render_models(&st);
            Ui::render_gen_controls(&st);
            Ui::refresh_controls(&st);
            let st2 = st.clone();
            spawn_local(async move {
                refresh_cache_statuses(&st2).await;
                refresh_storage(&st2).await;
                Ui::render_models(&st2);
                Ui::render_gen_controls(&st2);
                Ui::refresh_controls(&st2);
            });
        }));
        let _ = state
            .borrow()
            .btn_models
            .set_onclick(Some(cb.as_ref().unchecked_ref()));
        cb.forget();
    }
    // Close sheet (only when a model is already loaded)
    {
        let st = state.clone();
        let cb = Closure::<dyn FnMut()>::wrap(Box::new(move || {
            st.borrow_mut().close_model_panel_if_possible();
        }));
        let _ = state
            .borrow()
            .btn_close
            .set_onclick(Some(cb.as_ref().unchecked_ref()));
        cb.forget();
    }
    {
        let st = state.clone();
        let cb = Closure::<dyn FnMut()>::wrap(Box::new(move || {
            st.borrow_mut().close_model_panel_if_possible();
        }));
        let _ = state
            .borrow()
            .model_backdrop
            .set_onclick(Some(cb.as_ref().unchecked_ref()));
        cb.forget();
    }
    // Clear conversation
    {
        let st = state.clone();
        let cb = Closure::<dyn FnMut()>::wrap(Box::new(move || {
            let allowed = {
                let ui = st.borrow();
                !ui.is_busy()
            };
            if allowed {
                {
                    let mut ui = st.borrow_mut();
                    ui.clear_chat();
                }
                Ui::render_suggestions(&st);
                Ui::refresh_controls(&st);
            }
        }));
        let _ = state
            .borrow()
            .btn_clear
            .set_onclick(Some(cb.as_ref().unchecked_ref()));
        cb.forget();
    }
}

// ───────────────────────────── entry point ─────────────────────────────
async fn app_main() {
    let state = Rc::new(RefCell::new(Ui::new()));
    wire_handlers(&state);

    // Phones (Android Chrome / iPhone / iPad): smaller prompt + KV budgets, 96-token default reply.
    let ua = window()
        .and_then(|w| w.navigator().user_agent().ok())
        .unwrap_or_default();
    let is_mobile = ua.contains("Android") || ua.contains("iPhone") || ua.contains("iPad");
    let is_android = ua.contains("Android");
    {
        let mut ui = state.borrow_mut();
        ui.is_mobile = is_mobile;
        ui.is_android = is_android;
        if is_mobile {
            ui.maxtok_idx = 0;
        }
    }

    match fetch_text("/models/catalog.json").await {
        Ok(txt) => match serde_json::from_str::<Catalog>(&txt) {
            Ok(cat) => {
                let mut ui = state.borrow_mut();
                ui.catalog = cat;
                ui.selected_model = if !ui.catalog.default.is_empty() {
                    ui.catalog.default.clone()
                } else {
                    ui.catalog
                        .models
                        .first()
                        .map(|m| m.id.clone())
                        .unwrap_or_default()
                };
            }
            Err(e) => {
                let mut ui = state.borrow_mut();
                ui.show_model_error(&format!("Could not parse /models/catalog.json: {e}"));
            }
        },
        Err(e) => {
            let mut ui = state.borrow_mut();
            ui.show_model_error(&format!(
                "Could not load the model catalog from the PC server ({e}). Is the server still running?"
            ));
        }
    }

    Ui::render_models(&state);
    Ui::render_gen_controls(&state);
    Ui::refresh_controls(&state);
    Ui::render_suggestions(&state);

    // Probe WebGPU + engine (loads the cera wasm module), then cache statuses/storage.
    spawn_local(stage_engine(state.clone()));
}

#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
    spawn_local(app_main());
}
