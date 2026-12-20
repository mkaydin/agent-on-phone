//! llm-chat-server — serves the Rust/WASM chat page and GGUF model files from this PC.
//!
//! Two listeners:
//!   • HTTP  on --port        (default 8080) — for the PC and Android phones via `adb reverse` (localhost is secure)
//!   • HTTPS on --https-port  (default 8443) — for iPhone/iPad/LAN, using the local CA in certs/ (scripts/gen-certs.sh)
//!
//! The page runs 100% locally in the device's browser (Rust UI wasm + cera WebGPU wasm).
//! This server only delivers static assets, the CA profile and the model download.
use anyhow::Context;
use axum::{
    extract::Request,
    http::{header, HeaderValue},
    middleware::{self, Next},
    response::Response,
    routing::get,
    Router,
};
use clap::Parser;
use std::{
    io::BufReader,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    sync::Arc,
};
use tower_http::services::{ServeDir, ServeFile};

#[derive(Parser, Debug)]
#[command(
    name = "llm-chat-server",
    about = "Serve the local WebGPU LLM chat app + GGUF models to this PC, Android phones and iPhones"
)]
struct Args {
    /// Interface to bind (0.0.0.0 makes it reachable from the LAN)
    #[arg(long, default_value = "0.0.0.0")]
    host: String,
    /// HTTP port (localhost / adb reverse / LAN)
    #[arg(long, short, default_value_t = 8080)]
    port: u16,
    /// HTTPS port for LAN devices (iPhone needs trusted HTTPS for WebGPU)
    #[arg(long, default_value_t = 8443)]
    https_port: u16,
    /// Web assets directory (index.html, style.css, bridge.js, pkg/, vendor/)
    #[arg(long)]
    web: Option<PathBuf>,
    /// Models directory (catalog.json + *.gguf)
    #[arg(long)]
    models: Option<PathBuf>,
    /// PEM certificate chain for HTTPS (default: <project>/certs/server.crt)
    #[arg(long)]
    tls_cert: Option<PathBuf>,
    /// PEM private key for HTTPS (default: <project>/certs/server.key)
    #[arg(long)]
    tls_key: Option<PathBuf>,
    /// Disable the HTTPS listener
    #[arg(long)]
    no_https: bool,
    /// Offer HTTP/2 on the HTTPS listener (default: HTTP/1.1 only — maximum Safari/iOS compatibility)
    #[arg(long)]
    https_http2: bool,
}

fn project_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(|p| p.to_path_buf())
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Build the rustls config ourselves so we control ALPN (Safari-friendly HTTP/1.1 by default).
fn load_tls_config(cert_path: &Path, key_path: &Path, allow_h2: bool) -> anyhow::Result<axum_server::tls_rustls::RustlsConfig> {
    let cert_file = std::fs::File::open(cert_path).with_context(|| format!("opening {}", cert_path.display()))?;
    let certs: Vec<rustls::pki_types::CertificateDer<'static>> =
        rustls_pemfile::certs(&mut BufReader::new(cert_file)).collect::<Result<Vec<_>, _>>()?;
    let key_file = std::fs::File::open(key_path).with_context(|| format!("opening {}", key_path.display()))?;
    let key: rustls::pki_types::PrivateKeyDer<'static> = rustls_pemfile::private_key(&mut BufReader::new(key_file))?
        .ok_or_else(|| anyhow::anyhow!("no private key found in {}", key_path.display()))?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_no_client_auth()
        .with_single_cert(certs, key)?;
    config.alpn_protocols = if allow_h2 {
        vec![b"h2".to_vec(), b"http/1.1".to_vec()]
    } else {
        vec![b"http/1.1".to_vec()]
    };
    Ok(axum_server::tls_rustls::RustlsConfig::from_config(Arc::new(config)))
}

async fn add_headers(req: Request, next: Next) -> Response {
    let path = req.uri().path().to_string();
    let method = req.method().clone();
    let ua = req
        .headers()
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("-")
        .chars()
        .take(110)
        .collect::<String>();
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    // Cross-origin isolation headers (ready for threaded builds; harmless single-threaded).
    h.insert("Cross-Origin-Opener-Policy", HeaderValue::from_static("same-origin"));
    h.insert("Cross-Origin-Embedder-Policy", HeaderValue::from_static("require-corp"));
    h.insert("Cross-Origin-Resource-Policy", HeaderValue::from_static("same-origin"));
    h.insert("X-Content-Type-Options", HeaderValue::from_static("nosniff"));
    h.insert("Referrer-Policy", HeaderValue::from_static("no-referrer"));
    let cache = if path.starts_with("/models/") && path.ends_with(".gguf") {
        "public, max-age=86400"
    } else {
        "no-cache"
    };
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    // Guarantee MIME types WebAssembly streaming, model downloads and iOS profiles rely on.
    if path.ends_with(".wasm") {
        h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/wasm"));
    } else if path.ends_with(".gguf") {
        h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/octet-stream"));
    } else if path.ends_with(".mobileconfig") {
        h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/x-apple-aspen-config"));
    } else if path.ends_with(".crt") {
        h.insert(header::CONTENT_TYPE, HeaderValue::from_static("application/x-x509-ca-cert"));
    }
    let status = res.status().as_u16();
    println!("[req] {method} {path} -> {status} | ua={ua}");
    res
}

fn is_virtual_iface(name: &str) -> bool {
    name.starts_with("docker") || name.starts_with("br-") || name.starts_with("veth") || name.starts_with("tailscale")
}

/// (ip, interface name, is_virtual), physical LAN interfaces first.
fn collect_ips() -> Vec<(String, String, bool)> {
    let mut ips: Vec<(String, String, bool)> = Vec::new();
    match local_ip_address::list_afinet_netifas() {
        Ok(ifaces) => {
            for (name, ip) in ifaces {
                if ip.is_loopback() || ip.is_unspecified() {
                    continue;
                }
                if let IpAddr::V4(v4) = ip {
                    ips.push((v4.to_string(), name.clone(), is_virtual_iface(&name)));
                }
            }
        }
        Err(e) => eprintln!("  (could not enumerate LAN interfaces: {e})"),
    }
    // physical interfaces first, Wi-Fi-style 192.168.x addresses before others
    ips.sort_by_key(|(ip, name, virt)| (*virt, !ip.starts_with("192.168."), name.clone()));
    ips.dedup_by(|a, b| a.0 == b.0);
    ips
}

fn print_catalog(models_dir: &Path) {
    let cat_path = models_dir.join("catalog.json");
    let text = match std::fs::read_to_string(&cat_path) {
        Ok(t) => t,
        Err(e) => {
            println!("  ! Could not read {}: {e}", cat_path.display());
            return;
        }
    };
    let json: serde_json::Value = match serde_json::from_str(&text) {
        Ok(v) => v,
        Err(e) => {
            println!("  ! Invalid catalog.json: {e}");
            return;
        }
    };
    let default_id = json.get("default").and_then(|v| v.as_str()).unwrap_or("");
    if let Some(models) = json.get("models").and_then(|v| v.as_array()) {
        println!("  Models in catalogue:");
        for m in models {
            let id = m.get("id").and_then(|v| v.as_str()).unwrap_or("?");
            let name = m.get("name").and_then(|v| v.as_str()).unwrap_or("?");
            let file = m.get("file").and_then(|v| v.as_str()).unwrap_or("");
            let rel = file.trim_start_matches('/').trim_start_matches("models/");
            let path = models_dir.join(rel);
            let mark = if path.exists() {
                match std::fs::metadata(&path) {
                    Ok(md) => format!("ok, {:.1} MB", md.len() as f64 / 1e6),
                    Err(_) => "unreadable".to_string(),
                }
            } else {
                "MISSING — run scripts/get-models.sh".to_string()
            };
            let star = if id == default_id { " *default*" } else { "" };
            println!("    - {name} [{id}]{star}: {mark}");
        }
    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let root = project_root();
    let web_dir = args.web.clone().unwrap_or_else(|| root.join("web"));
    let models_dir = args.models.clone().unwrap_or_else(|| root.join("models"));

    anyhow::ensure!(
        web_dir.join("index.html").exists(),
        "web assets not found in {} — run scripts/build-ui.sh first (or pass --web)",
        web_dir.display()
    );
    anyhow::ensure!(
        models_dir.exists(),
        "models directory not found: {} (or pass --models)",
        models_dir.display()
    );

    let index_file = web_dir.join("index.html");
    let web_service = ServeDir::new(&web_dir).not_found_service(ServeFile::new(&index_file));
    let models_service = ServeDir::new(&models_dir).append_index_html_on_directories(false);

    let app = Router::new()
        .route("/healthz", get(|| async { ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], "ok\n") }))
        .nest_service("/models", models_service)
        .fallback_service(web_service)
        .layer(middleware::from_fn(add_headers));

    let addr: SocketAddr = format!("{}:{}", args.host, args.port)
        .parse()
        .with_context(|| format!("invalid bind address {}:{}", args.host, args.port))?;
    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .with_context(|| format!("could not bind {addr} (port {} already in use?)", args.port))?;
    let bound = listener.local_addr()?;
    let port = bound.port();

    // ── optional HTTPS listener (LAN / iPhone) ────────────────────────────
    let tls_cert = args.tls_cert.clone().unwrap_or_else(|| root.join("certs/server.crt"));
    let tls_key = args.tls_key.clone().unwrap_or_else(|| root.join("certs/server.key"));
    let mut https_active = false;
    let mut https_error: Option<String> = None;
    if !args.no_https && tls_cert.exists() && tls_key.exists() {
        match load_tls_config(&tls_cert, &tls_key, args.https_http2) {
            Ok(cfg) => {
                let https_addr: SocketAddr = format!("{}:{}", args.host, args.https_port)
                    .parse()
                    .with_context(|| format!("invalid HTTPS bind address {}:{}", args.host, args.https_port))?;
                let https_app = app.clone();
                tokio::spawn(async move {
                    if let Err(e) = axum_server::bind_rustls(https_addr, cfg)
                        .serve(https_app.into_make_service())
                        .await
                    {
                        eprintln!("  ! HTTPS server error on {https_addr}: {e}");
                    }
                });
                https_active = true;
            }
            Err(e) => https_error = Some(format!("could not load {} / {}: {e}", tls_cert.display(), tls_key.display())),
        }
    }

    let ips = collect_ips();
    let primary_ip = ips
        .iter()
        .find(|(ip, _, virt)| !*virt && ip.starts_with("192.168."))
        .or_else(|| ips.iter().find(|(_, _, virt)| !*virt))
        .or_else(|| ips.first())
        .map(|(ip, _, _)| ip.clone());

    println!();
    println!("  Local LLM Chat server");
    println!("  web    : {}", web_dir.display());
    println!("  models : {}", models_dir.display());
    println!();
    println!("  This PC                          : http://localhost:{port}");
    println!("  Android phone over USB (Chrome)  : http://localhost:{port}   (adb reverse tcp:{port} tcp:{port})");
    println!();
    if https_active {
        let https_port = args.https_port;
        println!("  iPhone / iPad & LAN (HTTPS — WebGPU works once the CA is trusted):");
        for (ip, name, _) in ips.iter().filter(|(_, _, virt)| !*virt) {
            println!("      https://{ip}:{https_port}   ({name})");
        }
        if ips.iter().all(|(_, _, virt)| *virt) {
            for (ip, name, _) in &ips {
                println!("      https://{ip}:{https_port}   ({name})");
            }
        }
        let host_ip = primary_ip.clone().unwrap_or_else(|| "<PC-LAN-IP>".into());
        println!();
        println!("  iPhone first-time setup (Safari; WebGPU needs iOS/iPadOS 26+, or iOS 18 with");
        println!("  Settings > Safari > Advanced > Feature Flags > WebGPU enabled):");
        println!("    1) On the iPhone open: http://{host_ip}:{port}/certs/ca.mobileconfig");
        println!("       (raw certificate alternative: http://{host_ip}:{port}/certs/ca.crt)");
        println!("    2) Settings > Profile Downloaded > Install");
        println!("    3) Settings > General > About > Certificate Trust Settings > enable full trust");
        println!("       for \"Local LLM Chat Root CA\"");
        println!("    4) Open https://{host_ip}:{https_port} in Safari");
        println!("  The iPhone must be on the same Wi-Fi/LAN as this PC. If this PC's IP changes,");
        println!("  re-run scripts/gen-certs.sh and restart the server (the trusted CA stays the same).");
    } else if let Some(err) = &https_error {
        println!("  LAN HTTPS is OFF — {err}");
        println!("  Fix certs with scripts/gen-certs.sh and restart for iPhone over Wi-Fi.");
    } else if args.no_https {
        println!("  LAN HTTPS is disabled (--no-https). iPhone over Wi-Fi needs HTTPS for WebGPU.");
    } else {
        println!("  LAN HTTPS is not configured — iPhone over Wi-Fi needs HTTPS for WebGPU.");
        println!("  Run scripts/gen-certs.sh, then restart the server.");
    }
    println!();
    println!("  Notes: Android Chrome needs http://localhost (adb reverse) or HTTPS for WebGPU;");
    println!("  plain http://<LAN-IP> is not a secure context. HTTPS ALPN: {}.",
        if args.https_http2 { "h2 + http/1.1" } else { "http/1.1 only (Safari-safe)" });
    println!("  Quick iPhone checks: http://<PC-IP>:8080/healthz (LAN reachability) and https://<PC-IP>:8443/healthz (TLS).");
    println!("  Requests are logged below as [req] METHOD PATH -> STATUS | ua=…");
    println!();
    print_catalog(&models_dir);
    println!();
    println!(
        "  HTTP serving on {bound}{} — Ctrl+C to stop.",
        if https_active {
            format!(" · HTTPS on {}:{}", args.host, args.https_port)
        } else {
            String::new()
        }
    );
    println!();

    let shutdown = async {
        let _ = tokio::signal::ctrl_c().await;
        println!("\n  Shutting down…");
    };
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown)
        .await
        .context("server error")?;
    Ok(())
}
