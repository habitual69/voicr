//! Local config web UI, started alongside `voicr daemon`.
//!
//! Binds to 127.0.0.1 only — this is a developer convenience for editing config,
//! not something meant to be exposed on the network. Still, other processes on
//! the machine (and any page you open in a browser) share that interface, so
//! every request to `/` and `/api/*` must carry the access token: either the
//! `?token=` query parameter or an `Authorization: Bearer <token>` header.
//! `voicr ui` prints the full URL. The token persists in `ui_token` inside the
//! data directory so the URL survives daemon restarts. It is never logged.

use crate::config::{Config, WebConfig};
use crate::daemon::Daemon;
use crate::managers::model::{DownloadProgress, LID_MODEL_ID};
use crate::sync::LockExt;
use log::{error, info, warn};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tiny_http::{Header, Method, Request, Response, Server};
use tokio::runtime::Handle;

const UI_HTML: &str = include_str!("web_ui.html");
const ICON_PNG: &[u8] = include_bytes!("../icons/voicr.iconset/icon_128x128@2x.png");
const GROQ_SVG: &str = include_str!("../icons/groq.svg");
const OPENAI_SVG: &str = include_str!("../icons/openai.svg");
const SARVAM_SVG: &str = include_str!("../icons/sarvam.svg");

/// Placeholder in `web_ui.html` replaced with the real token when served.
const TOKEN_PLACEHOLDER: &str = "__VOICR_TOKEN__";

/// Placeholder in the UI HTML replaced with the crate version at serve time.
const VERSION_PLACEHOLDER: &str = "__VOICR_VERSION__";

/// Latest progress for each model currently downloading, keyed by model id.
/// Entries are removed once the download finishes (success or failure).
pub type DownloadProgressMap = Arc<Mutex<HashMap<String, DownloadProgress>>>;

/// Last download error for each model, keyed by model id. Cleared when a new
/// download starts or succeeds.
type DownloadErrorMap = Arc<Mutex<HashMap<String, String>>>;

/// Requests handled at the same time. One of them may be waiting for a cloud
/// provider or an audio driver, which must not make the page look dead.
const WORKERS: usize = 4;

/// Largest accepted request body.
const MAX_BODY_BYTES: u64 = 1024 * 1024;

struct WebUi {
    daemon: Arc<Daemon>,
    download_progress: DownloadProgressMap,
    download_errors: DownloadErrorMap,
    runtime: Handle,
    token: String,
    /// Changes with every start, so the page can tell when a restart is done.
    instance: String,
}

/// The address of the web UI including its access token, or `None` if it is
/// disabled. Anyone who has this URL can control voicr: show it to the user, but
/// never write it to the log.
pub fn ui_url(settings: &WebConfig) -> Option<String> {
    if !settings.enabled {
        return None;
    }
    let token = load_or_create_token()?;
    Some(format!(
        "http://127.0.0.1:{}/?token={}",
        settings.port, token
    ))
}

pub fn spawn(
    daemon: Arc<Daemon>,
    download_progress: DownloadProgressMap,
    runtime: Handle,
    port: u16,
) {
    let Some(token) = load_or_create_token() else {
        warn!("Web UI disabled: no access token (could not read/write the data directory)");
        return;
    };
    let addr = format!("127.0.0.1:{}", port);
    let server = match Server::http(&addr) {
        Ok(server) => Arc::new(server),
        Err(e) => {
            warn!("Web UI failed to bind {}: {}", addr, e);
            return;
        }
    };
    info!(
        "Web UI: http://{}/ (run `voicr ui` for the URL with its token)",
        addr
    );
    let started = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let ui = Arc::new(WebUi {
        daemon,
        download_progress,
        download_errors: DownloadErrorMap::default(),
        runtime,
        token,
        instance: format!("{}-{}", std::process::id(), started),
    });

    for _ in 0..WORKERS {
        let (server, ui) = (server.clone(), ui.clone());
        std::thread::spawn(move || {
            for request in server.incoming_requests() {
                let handled =
                    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| ui.handle(request)));
                match handled {
                    Ok(Ok(())) => {}
                    Ok(Err(e)) => warn!("Web UI request failed: {}", e),
                    Err(_) => error!("Web UI request handler panicked"),
                }
            }
        });
    }
}

impl WebUi {
    fn start_download(&self, id: &str, on_success: impl FnOnce(&str) + Send + 'static) {
        let id = id.to_string();
        let models = self.daemon.models.clone();
        let progress = self.download_progress.clone();
        let errors = self.download_errors.clone();
        errors.locked().remove(&id);
        self.runtime.spawn(async move {
            let result = models.download_model(&id).await;
            progress.locked().remove(&id);
            match result {
                Ok(()) => on_success(&id),
                // What the user asked for is not a failure.
                Err(e) if e.to_string() == crate::managers::model::CANCELLED => {
                    info!("Download of {} cancelled", id)
                }
                Err(e) => {
                    error!("Download of {} failed: {:#}", id, e);
                    errors.locked().insert(id, format!("{:#}", e));
                }
            }
        });
    }

    fn handle(&self, mut request: Request) -> std::io::Result<()> {
        let config = &self.daemon.config;
        let model_manager = &self.daemon.models;
        let method = request.method().clone();
        let url = request.url().to_string();
        let (path, query_token) = split_query(&url);
        let query = url.split_once('?').map(|(_, query)| query).unwrap_or("");

        // Static assets carry no secrets. Everything else (the UI page and all API
        // routes) needs the token — the query parameter or a Bearer header both count.
        let is_api = path.starts_with("/api/");
        if (is_api || path == "/") && !authorized(&request, &self.token, query_token) {
            return if is_api {
                respond_json(
                    request,
                    401,
                    &serde_json::json!({"error": "Missing or invalid web UI token. Open the URL printed by `voicr ui`, or send Authorization: Bearer <token>."}),
                )
            } else {
                respond_token_required(request)
            };
        }

        if method == Method::Get && path == "/api/history" {
            return list_history(request, config, query);
        }
        if let Some(rest) = path.strip_prefix("/api/history/") {
            return handle_history_item(request, method.clone(), rest, config);
        }

        match (&method, path) {
            (Method::Get, "/") => {
                // The page gets the token baked in so its own fetches are authorized.
                let html = UI_HTML
                    .replace(TOKEN_PLACEHOLDER, &self.token)
                    .replace(VERSION_PLACEHOLDER, env!("CARGO_PKG_VERSION"));
                respond_html(request, &html)
            }
            (Method::Get, "/icon.png") => respond_png(request, ICON_PNG),
            (Method::Get, "/icons/groq.svg") => respond_svg(request, GROQ_SVG),
            (Method::Get, "/icons/openai.svg") => respond_svg(request, OPENAI_SVG),
            (Method::Get, "/icons/sarvam.svg") => respond_svg(request, SARVAM_SVG),
            (Method::Get, "/api/config") => {
                let cfg = config.locked().clone();
                respond_json(request, 200, &cfg)
            }
            (Method::Put, "/api/config") => {
                let body = read_body(&mut request)?;
                // Fields the request leaves out keep their value, so an old browser
                // tab cannot undo what was changed elsewhere since it was opened.
                let result = serde_json::from_str::<serde_json::Value>(&body)
                    .map_err(anyhow::Error::from)
                    .and_then(|patch| {
                        crate::config::update_config(config, |cfg| {
                            cfg.merge_json(&patch)?;
                            cfg.validate()
                        })
                    });
                match result {
                    Ok(cfg) => respond_json(request, 200, &cfg),
                    Err(e) => respond_json(
                        request,
                        400,
                        &serde_json::json!({"error": format!("Invalid config: {}", e)}),
                    ),
                }
            }
            (Method::Get, "/api/models") => {
                let selected = config.locked().model.selected.clone();
                let models = model_manager.get_available_models();
                let progress = self.download_progress.locked();
                let errors = self.download_errors.locked();
                let out: Vec<_> = models
                    .into_iter()
                    .map(|m| {
                        let pct = progress.get(&m.id).map(|p| p.percentage);
                        serde_json::json!({
                            "id": m.id,
                            "name": m.name,
                            "description": m.description,
                            "size_mb": m.size_mb,
                            "is_downloaded": m.is_downloaded,
                            "is_downloading": m.is_downloading,
                            "download_percentage": pct,
                            "download_error": errors.get(&m.id).cloned(),
                            "is_recommended": m.is_recommended,
                            "selected": m.id == selected,
                        })
                    })
                    .collect();
                respond_json(request, 200, &out)
            }
            (Method::Post, "/api/models/download") => {
                let Some(id) = body_id(&mut request)? else {
                    return respond_missing_id(request);
                };
                let Some(info) = model_manager.get_model_info(&id) else {
                    return respond_json(
                        request,
                        404,
                        &serde_json::json!({"error": format!("Unknown model: {}", id)}),
                    );
                };
                if info.is_downloading {
                    return respond_already_downloading(request);
                }

                // Return immediately; the web UI polls GET /api/models for progress.
                let daemon = self.daemon.clone();
                self.start_download(&id, move |id| {
                    if let Err(e) = daemon.models.set_active_model(id) {
                        error!("Failed to auto-select {}: {}", id, e);
                    } else {
                        daemon.preload_model();
                    }
                });
                respond_json(request, 202, &serde_json::json!({"ok": true}))
            }
            (Method::Post, "/api/models/cancel") => {
                let Some(id) = body_id(&mut request)? else {
                    return respond_missing_id(request);
                };
                let cancelled = model_manager.cancel_download(&id);
                respond_json(request, 200, &serde_json::json!({"ok": cancelled}))
            }
            (Method::Post, "/api/models/select") => {
                let Some(id) = body_id(&mut request)? else {
                    return respond_missing_id(request);
                };
                match model_manager.set_active_model(&id) {
                    Ok(()) => {
                        // The first take after switching should not have to wait.
                        self.daemon.preload_model();
                        respond_json(request, 200, &serde_json::json!({"ok": true}))
                    }
                    Err(e) => {
                        respond_json(request, 400, &serde_json::json!({"error": e.to_string()}))
                    }
                }
            }
            (Method::Get, "/api/ping") => respond_json(
                request,
                200,
                &serde_json::json!({"instance": self.instance}),
            ),
            (Method::Get, "/api/status") => {
                let state = self.daemon.state().as_str();
                let cfg = config.locked().clone();
                let loaded = self.daemon.transcriber.get_current_model();
                respond_json(
                    request,
                    200,
                    &serde_json::json!({
                        "state": state,
                        "model": loaded,
                        "primary": cfg.model.selected,
                        "loading": self.daemon.transcriber.is_model_loading(),
                        "cloud": cfg.cloud.active(),
                        "auto_route": cfg.transcription.auto_route,
                        "tray": cfg.tray.enabled,
                        "hotkey": cfg.hotkey.combo,
                    }),
                )
            }
            (Method::Get, "/api/lid") => {
                let info = model_manager.get_lid_model();
                let progress = self.download_progress.locked().get(LID_MODEL_ID).cloned();
                let error = self.download_errors.locked().get(LID_MODEL_ID).cloned();

                respond_json(
                    request,
                    200,
                    &serde_json::json!({
                        "downloaded": info.as_ref().map(|m| m.is_downloaded).unwrap_or(false),
                        "is_downloading": info.as_ref().map(|m| m.is_downloading).unwrap_or(false),
                        "size_mb": info.as_ref().map(|m| m.size_mb).unwrap_or(0),
                        "percentage": progress.map(|p| p.percentage).unwrap_or(0.0),
                        "error": error,
                    }),
                )
            }
            (Method::Post, "/api/lid/download") => {
                if model_manager
                    .get_lid_model()
                    .is_some_and(|m| m.is_downloading)
                {
                    return respond_already_downloading(request);
                }
                self.start_download(LID_MODEL_ID, |_| {});
                respond_json(request, 202, &serde_json::json!({"ok": true}))
            }
            (Method::Get, "/api/cloud_models") => {
                let cfg = config.locked().clone();

                if cfg.cloud.provider == crate::config::CloudProvider::SarvamAI {
                    let models = ["saaras:v4", "saaras:v3"];
                    return respond_json(request, 200, &models);
                }

                let (api_key, base_url) = match cfg.cloud.provider {
                    crate::config::CloudProvider::Groq => (
                        cfg.cloud.groq_api_key.clone(),
                        "https://api.groq.com/openai/v1".to_string(),
                    ),
                    crate::config::CloudProvider::OpenAI => (
                        cfg.cloud.openai_api_key.clone(),
                        "https://api.openai.com/v1".to_string(),
                    ),
                    crate::config::CloudProvider::Custom => (
                        cfg.cloud.custom_api_key.clone(),
                        cfg.cloud.custom_base_url.clone().unwrap_or_default(),
                    ),
                    crate::config::CloudProvider::SarvamAI => unreachable!(),
                };

                if let Some(key) = api_key {
                    let client = match reqwest::blocking::Client::builder()
                        .connect_timeout(std::time::Duration::from_secs(10))
                        .timeout(std::time::Duration::from_secs(30))
                        .build()
                    {
                        Ok(client) => client,
                        Err(e) => {
                            return respond_json(
                                request,
                                500,
                                &serde_json::json!({"error": e.to_string()}),
                            )
                        }
                    };
                    let url = format!("{}/models", base_url.trim_end_matches('/'));
                    match client.get(&url).bearer_auth(key).send() {
                        Ok(resp) => {
                            if let Ok(json) = resp.json::<serde_json::Value>() {
                                let mut models = vec![];
                                if let Some(data) = json.get("data").and_then(|d| d.as_array()) {
                                    for m in data {
                                        if let Some(id) = m.get("id").and_then(|i| i.as_str()) {
                                            models.push(id.to_string());
                                        }
                                    }
                                }
                                // Custom servers may name their models anything.
                                if cfg.cloud.provider != crate::config::CloudProvider::Custom {
                                    models.retain(|m| m.contains("whisper"));
                                }
                                respond_json(request, 200, &models)
                            } else {
                                respond_json(
                                    request,
                                    500,
                                    &serde_json::json!({"error": "Invalid response from provider"}),
                                )
                            }
                        }
                        Err(e) => {
                            respond_json(request, 500, &serde_json::json!({"error": e.to_string()}))
                        }
                    }
                } else {
                    respond_json(
                        request,
                        400,
                        &serde_json::json!({"error": "API key not set for this provider"}),
                    )
                }
            }
            (Method::Post, "/api/restart") => {
                info!("Restart requested from web UI");
                respond_json(request, 200, &serde_json::json!({"ok": true}))?;
                restart_process();
            }
            (Method::Get, "/api/audio_devices") => {
                let devices = crate::audio_toolkit::list_input_devices().unwrap_or_default();
                let out: Vec<_> = devices
                    .into_iter()
                    .map(|d| {
                        serde_json::json!({
                            "name": d.name,
                            "is_default": d.is_default
                        })
                    })
                    .collect();
                respond_json(request, 200, &out)
            }
            (Method::Get, "/api/autostart") => {
                let enabled = crate::autostart::is_enabled();
                respond_json(request, 200, &serde_json::json!({ "enabled": enabled }))
            }
            (Method::Post, "/api/autostart") => {
                let body = read_body(&mut request)?;
                let enabled = serde_json::from_str::<serde_json::Value>(&body)
                    .ok()
                    .and_then(|v| v.get("enabled").and_then(|e| e.as_bool()))
                    .unwrap_or(false);

                let res = if enabled {
                    crate::autostart::enable()
                } else {
                    crate::autostart::disable()
                };

                match res {
                    Ok(()) => respond_json(
                        request,
                        200,
                        &serde_json::json!({ "enabled": crate::autostart::is_enabled() }),
                    ),
                    Err(e) => {
                        respond_json(request, 500, &serde_json::json!({ "error": e.to_string() }))
                    }
                }
            }
            _ => request.respond(Response::from_string("Not found").with_status_code(404)),
        }
    }
}

/// The "id" field of a JSON request body.
fn body_id(request: &mut Request) -> std::io::Result<Option<String>> {
    let body = read_body(request)?;
    Ok(serde_json::from_str::<serde_json::Value>(&body)
        .ok()
        .and_then(|v| Some(v.get("id")?.as_str()?.to_string())))
}

fn respond_missing_id(request: Request) -> std::io::Result<()> {
    respond_json(
        request,
        400,
        &serde_json::json!({"error": "Missing \"id\" field"}),
    )
}

fn respond_already_downloading(request: Request) -> std::io::Result<()> {
    respond_json(
        request,
        409,
        &serde_json::json!({"error": "This model is already being downloaded"}),
    )
}

// ── History API ───────────────────────────────────────────────────────────────

fn history_manager(
    config: &Arc<Mutex<Config>>,
) -> anyhow::Result<crate::managers::history::HistoryManager> {
    let settings = config.locked().history.clone();
    crate::managers::history::HistoryManager::open(&crate::paths::data_dir()?, &settings)
}

fn list_history(request: Request, config: &Arc<Mutex<Config>>, query: &str) -> std::io::Result<()> {
    let manager = match history_manager(config) {
        Ok(manager) => manager,
        Err(e) => return respond_json(request, 500, &serde_json::json!({"error": e.to_string()})),
    };
    let search = percent_decode(query_param(query, "q").unwrap_or(""));
    let limit = query_param(query, "limit")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(100)
        .min(500);
    match manager.search(&search, limit) {
        Ok(entries) => respond_json(request, 200, &entries),
        Err(e) => respond_json(request, 500, &serde_json::json!({"error": e.to_string()})),
    }
}

fn handle_history_item(
    request: Request,
    method: Method,
    rest: &str,
    config: &Arc<Mutex<Config>>,
) -> std::io::Result<()> {
    let mut parts = rest.split('/');
    let id_part = parts.next().unwrap_or("");
    let action = parts.next();
    let id = match id_part.parse::<i64>() {
        Ok(id) => id,
        Err(_) => {
            return respond_json(
                request,
                400,
                &serde_json::json!({"error": "invalid history id"}),
            )
        }
    };

    let manager = match history_manager(config) {
        Ok(manager) => manager,
        Err(e) => return respond_json(request, 500, &serde_json::json!({"error": e.to_string()})),
    };

    match (method, action) {
        (Method::Delete, None) => match manager.delete_entry(id) {
            Ok(()) => respond_json(request, 200, &serde_json::json!({"ok": true})),
            Err(e) => respond_json(request, 500, &serde_json::json!({"error": e.to_string()})),
        },
        (Method::Post, Some("save")) => match manager.toggle_saved_status(id) {
            Ok(()) => respond_json(request, 200, &serde_json::json!({"ok": true})),
            Err(e) => respond_json(request, 500, &serde_json::json!({"error": e.to_string()})),
        },
        (Method::Get, Some("audio")) => {
            let entry = match manager.get_entry_by_id(id) {
                Ok(Some(entry)) => entry,
                Ok(None) => {
                    return respond_json(
                        request,
                        404,
                        &serde_json::json!({"error": "history entry not found"}),
                    )
                }
                Err(e) => {
                    return respond_json(request, 500, &serde_json::json!({"error": e.to_string()}))
                }
            };

            // Only serve files recorded by voicr, never arbitrary paths.
            if entry.file_name.contains('/') || entry.file_name.contains('\\') {
                return respond_json(
                    request,
                    400,
                    &serde_json::json!({"error": "invalid recording file name"}),
                );
            }

            let data_dir = match crate::paths::data_dir() {
                Ok(dir) => dir,
                Err(e) => {
                    return respond_json(request, 500, &serde_json::json!({"error": e.to_string()}))
                }
            };

            match std::fs::read(data_dir.join("recordings").join(&entry.file_name)) {
                Ok(bytes) => respond_wav(request, bytes),
                Err(_) => respond_json(
                    request,
                    404,
                    &serde_json::json!({"error": "recording not found"}),
                ),
            }
        }
        _ => respond_json(request, 404, &serde_json::json!({"error": "not found"})),
    }
}

/// Re-run the same binary with the same args in place of this process.
/// Same PID on Unix (via execve), so the PID file stays valid. The socket, its
/// lock and the web port are closed by the exec.
fn restart_process() -> ! {
    let exe = std::env::current_exe().expect("current_exe");
    let args: Vec<String> = std::env::args().skip(1).collect();

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = std::process::Command::new(&exe).args(&args).exec();
        error!("Restart failed: {}", err);
        std::process::exit(1);
    }

    // Windows has no exec(); spawn a detached replacement. `CREATE_NO_WINDOW`
    // and `DETACHED_PROCESS` are essential when the daemon is already detached:
    // without them Windows creates a fresh console window for the child, which
    // is the window that flashes up when clicking "Restart daemon". The new
    // process waits for this one to release the control pipe.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Stdio;

        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const DETACHED_PROCESS: u32 = 0x0000_0008;

        let _ = std::process::Command::new(&exe)
            .args(&args)
            .env(crate::daemon::ipc::RESTART_ENV, "1")
            .stdin(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW | DETACHED_PROCESS)
            .spawn();
        std::process::exit(0);
    }

    #[cfg(not(any(unix, windows)))]
    {
        let _ = std::process::Command::new(&exe).args(&args).spawn();
        std::process::exit(0);
    }
}

// ── Access token ──────────────────────────────────────────────────────────────
//
// The token is generated once and stored in `ui_token` inside the data
// directory with 0600 permissions. Persisting it means the `?token=` URL the
// daemon printed keeps working across `/api/restart` (which re-execs the same
// binary) and across daemon restarts.

/// Loads the access token, creating one if the file is missing or unusable.
/// Returns `None` when the data directory can't be used — the caller fails
/// closed and disables the web UI rather than serving it unauthenticated.
fn load_or_create_token() -> Option<String> {
    let path = match crate::paths::data_dir() {
        Ok(dir) => dir.join("ui_token"),
        Err(e) => {
            warn!(
                "Web UI token unavailable: cannot locate data directory: {}",
                e
            );
            return None;
        }
    };

    if let Ok(existing) = std::fs::read_to_string(&path) {
        let existing = existing.trim();
        if existing.len() >= 16 {
            return Some(existing.to_string());
        }
        // Too short to be one of ours (empty/corrupt) — fall through and regenerate.
    }

    let token = generate_token();
    if let Some(parent) = path.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            warn!(
                "Web UI token unavailable: cannot create {}: {}",
                parent.display(),
                e
            );
            return None;
        }
    }
    if write_private_file(&path, &token).is_none() {
        warn!("Web UI token unavailable: cannot write {}", path.display());
        return None;
    }
    Some(token)
}

/// Writes the token file with owner-only permissions on Unix.
fn write_private_file(path: &std::path::Path, contents: &str) -> Option<()> {
    use std::io::Write;
    #[cfg(unix)]
    use std::os::unix::fs::OpenOptionsExt;

    #[allow(unused_mut)]
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    opts.mode(0o600);

    let mut file = opts.open(path).ok()?;
    file.write_all(contents.as_bytes()).ok()?;
    Some(())
}

/// 32 random bytes mapped onto an unambiguous alphanumeric charset.
/// Prefers the OS CSPRNG; falls back to per-process randomly-seeded hashing
/// (adequate for a localhost-only token, and Windows has no /dev/urandom).
fn generate_token() -> String {
    const CHARSET: &[u8] = b"abcdefghjkmnpqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut bytes = [0u8; 32];

    #[cfg(unix)]
    {
        use std::io::Read;
        if let Ok(mut urandom) = std::fs::File::open("/dev/urandom") {
            if urandom.read_exact(&mut bytes).is_ok() {
                return charset_encode(&bytes, CHARSET);
            }
        }
    }

    use std::hash::{BuildHasher, Hasher, RandomState};
    let mut seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    for (i, chunk) in bytes.chunks_mut(8).enumerate() {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u64(seed);
        hasher.write_u64(std::process::id() as u64);
        hasher.write_usize(i);
        seed = hasher.finish();
        for (j, byte) in chunk.iter_mut().enumerate() {
            *byte = (seed >> (8 * j)) as u8;
        }
    }
    charset_encode(&bytes, CHARSET)
}

fn charset_encode(bytes: &[u8], charset: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| charset[(*b as usize) % charset.len()] as char)
        .collect()
}

fn split_query(url: &str) -> (&str, Option<&str>) {
    match url.split_once('?') {
        Some((path, query)) => (path, query_param(query, "token")),
        None => (url, None),
    }
}

fn query_param<'a>(query: &'a str, name: &'a str) -> Option<&'a str> {
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        if key == name {
            Some(value)
        } else {
            None
        }
    })
}

/// Minimal percent-decoding for query values (`%20`, `+`, UTF-8 sequences).
/// Tokens are alphanumeric, but the history search box sends encoded text.
fn percent_decode(value: &str) -> String {
    fn hex(byte: u8) -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    }

    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' if index + 2 < bytes.len() => {
                if let (Some(high), Some(low)) = (hex(bytes[index + 1]), hex(bytes[index + 2])) {
                    out.push(high * 16 + low);
                    index += 3;
                    continue;
                }
                out.push(bytes[index]);
                index += 1;
            }
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Check both accepted token carriers: `?token=` on the URL (used by the
/// login-less page URL) and `Authorization: Bearer <token>` (used by the
/// page's fetches and by curl).
fn authorized(request: &Request, token: &str, query_token: Option<&str>) -> bool {
    if let Some(query_token) = query_token {
        if query_token == token {
            return true;
        }
    }
    match bearer_header(request) {
        Some(provided) => provided == token,
        None => false,
    }
}

fn bearer_header(request: &Request) -> Option<&str> {
    for header in request.headers() {
        let name = header.field.as_str().to_ascii_lowercase();
        if name == "authorization" {
            if let Some(bearer) = header.value.as_str().strip_prefix("Bearer ") {
                return Some(bearer.trim());
            }
        }
    }
    None
}

/// Plain-text 401 for the browser landing page, pointing at the token URL.
fn respond_token_required(request: Request) -> std::io::Result<()> {
    let body = "voicr web UI requires its access token.\n\n\
        Run `voicr ui` and open the URL it prints, e.g.\n  \
        http://127.0.0.1:7898/?token=…\n\n\
        The token is stored in 'ui_token' in the voicr data directory.\n";
    let header_ct = Header::from_bytes(&b"Content-Type"[..], &b"text/plain; charset=utf-8"[..])
        .expect("valid header");
    request.respond(
        Response::from_string(body)
            .with_header(header_ct)
            .with_status_code(401),
    )
}

fn read_body(request: &mut Request) -> std::io::Result<String> {
    use std::io::Read as _;

    let mut body = String::new();
    let read = request
        .as_reader()
        .take(MAX_BODY_BYTES)
        .read_to_string(&mut body)?;
    if read as u64 == MAX_BODY_BYTES {
        return Err(std::io::Error::other("request body too large"));
    }
    Ok(body)
}

fn respond_html(request: Request, html: &str) -> std::io::Result<()> {
    let header_ct = Header::from_bytes(&b"Content-Type"[..], &b"text/html; charset=utf-8"[..])
        .expect("valid header");
    let header_cc = Header::from_bytes(
        &b"Cache-Control"[..],
        &b"no-cache, no-store, must-revalidate"[..],
    )
    .expect("valid header");
    request.respond(
        Response::from_string(html)
            .with_header(header_ct)
            .with_header(header_cc),
    )
}

fn respond_png(request: Request, bytes: &[u8]) -> std::io::Result<()> {
    let header_ct =
        Header::from_bytes(&b"Content-Type"[..], &b"image/png"[..]).expect("valid header");
    let header_cc = Header::from_bytes(
        &b"Cache-Control"[..],
        &b"no-cache, no-store, must-revalidate"[..],
    )
    .expect("valid header");
    request.respond(
        Response::from_data(bytes)
            .with_header(header_ct)
            .with_header(header_cc),
    )
}

fn respond_wav(request: Request, bytes: Vec<u8>) -> std::io::Result<()> {
    let header_ct =
        Header::from_bytes(&b"Content-Type"[..], &b"audio/wav"[..]).expect("valid header");
    let header_cc =
        Header::from_bytes(&b"Cache-Control"[..], &b"no-store"[..]).expect("valid header");
    request.respond(
        Response::from_data(bytes)
            .with_header(header_ct)
            .with_header(header_cc),
    )
}

fn respond_svg(request: Request, svg: &str) -> std::io::Result<()> {
    let header_ct =
        Header::from_bytes(&b"Content-Type"[..], &b"image/svg+xml"[..]).expect("valid header");
    let header_cc = Header::from_bytes(&b"Cache-Control"[..], &b"public, max-age=86400"[..])
        .expect("valid header");
    request.respond(
        Response::from_string(svg)
            .with_header(header_ct)
            .with_header(header_cc),
    )
}

fn respond_json<T: serde::Serialize>(
    request: Request,
    status: u16,
    value: &T,
) -> std::io::Result<()> {
    let body = serde_json::to_string(value).unwrap_or_else(|_| "null".to_string());
    let header_ct =
        Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..]).expect("valid header");
    let header_cc = Header::from_bytes(
        &b"Cache-Control"[..],
        &b"no-cache, no-store, must-revalidate"[..],
    )
    .expect("valid header");
    let response = Response::from_string(body)
        .with_header(header_ct)
        .with_header(header_cc)
        .with_status_code(status);
    request.respond(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "ab3Cdef6gh2jklmn4pqrst";

    #[test]
    fn split_query_extracts_token() {
        let (path, token) = split_query("/api/config?token=ab3Cdef6gh2jklmn4pqrst&x=1");
        assert_eq!(path, "/api/config");
        assert_eq!(token, Some(TOKEN));

        let (path, token) = split_query("/");
        assert_eq!(path, "/");
        assert_eq!(token, None);
    }

    #[test]
    fn percent_decode_handles_query_values() {
        assert_eq!(percent_decode("hello%20world"), "hello world");
        assert_eq!(percent_decode("a+b"), "a b");
        assert_eq!(percent_decode("%E2%80%9E"), "„");
        assert_eq!(percent_decode("100%"), "100%");
    }

    #[test]
    fn token_generation_is_long_and_alnum() {
        let first = generate_token();
        let second = generate_token();
        assert_eq!(first.len(), second.len());
        assert_ne!(first, second, "consecutive tokens must differ");
        assert!(first.len() >= 32);
        assert!(first.chars().all(|c| c.is_ascii_alphanumeric()));
        assert!(
            !first.contains("__"),
            "token must be safe to inline into HTML/JS"
        );
    }

    #[test]
    fn ui_html_placeholders_are_replaced() {
        let html = UI_HTML
            .replace(TOKEN_PLACEHOLDER, TOKEN)
            .replace(VERSION_PLACEHOLDER, env!("CARGO_PKG_VERSION"));
        assert!(!html.contains(TOKEN_PLACEHOLDER));
        assert!(!html.contains(VERSION_PLACEHOLDER));
        assert!(html.contains(env!("CARGO_PKG_VERSION")));
    }
}
