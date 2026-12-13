use base64::engine::general_purpose::{URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_dialog::DialogExt;
use url::Url;

static LOGIN_WIN_SEQ: AtomicU64 = AtomicU64::new(1);

const PKG_PHOTON: &str = "com.interdime.photon";
const PREFS_REL: &str = "shared_prefs/com.interdime.photon.v2.playerprefs.xml";
const PHOTON_START_URL: &str = "https://photon-xr.com/auth/android/start";
const PHOTON_WEB_URL: &str = "https://photon-xr.com/";
const PHOTON_EXCHANGE_URL: &str = "https://api.photon-xr.com/api/v1/creator/meta/web";
const INTERNAL_CAPTURE_HOST: &str = "psp-capture.internal";

// Injected into the embedded login WebView. Never grants Tauri IPC to remote origins;
// instead hands captured data to Rust's native on_navigation hook via a cancelled synthetic URL.
const CAPTURE_INIT_JS: &str = r#"
(function() {
  if (window !== window.top) return;
  if (window.__pspCaptureHooked) return;
  window.__pspCaptureHooked = true;
  var sent = false;

  function toBase64Url(str) {
    var bytes = new TextEncoder().encode(str);
    var bin = "";
    for (var i = 0; i < bytes.length; i++) bin += String.fromCharCode(bytes[i]);
    return btoa(bin).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
  }

  function handoff(payload) {
    if (sent) return;
    sent = true;
    try {
      var encoded = toBase64Url(JSON.stringify(payload));
      window.location.replace("https://psp-capture.internal/handoff#" + encoded);
    } catch (_) {
      sent = false;
    }
  }

  function hasTokensObj(obj) {
    if (!obj || typeof obj !== "object") return false;
    if (obj.state && obj.state.tokens && obj.state.tokens.accessToken && obj.state.tokens.refreshToken) return true;
    if (obj.tokens && obj.tokens.accessToken && obj.tokens.refreshToken) return true;
    if (obj.data && (obj.data.accessToken || obj.data.access_token) && (obj.data.refreshToken || obj.data.refresh_token)) return true;
    if ((obj.accessToken || obj.access_token) && (obj.refreshToken || obj.refresh_token)) return true;
    return false;
  }

  function checkUrl() {
    if (sent) return;
    var href = String(window.location.href || "");
    if (!href || href.indexOf("psp-capture.internal") !== -1) return;
    var hasCode = href.indexOf("code=") !== -1 && href.indexOf("org_scoped_id=") !== -1;
    var hasDirectTok = (href.indexOf("accessToken=") !== -1 || href.indexOf("access_token=") !== -1);
    if (hasCode || hasDirectTok) {
      handoff({ kind: "callback_url", url: href });
    }
  }

  function scanStorage(store, label) {
    if (!store || sent) return false;
    try {
      var bear = store.getItem("bear-storage");
      if (bear) {
        var parsed = JSON.parse(bear);
        if (typeof parsed === "string") parsed = JSON.parse(parsed);
        if (hasTokensObj(parsed)) {
          handoff({ kind: "local_storage", key: label + ":bear-storage", raw: bear });
          return true;
        }
      }
      for (var i = 0; i < store.length; i++) {
        var k = store.key(i);
        if (!k || k === "bear-storage") continue;
        var v = store.getItem(k);
        if (!v || (v.indexOf("accessToken") === -1 && v.indexOf("access_token") === -1)) continue;
        try {
          var p = JSON.parse(v);
          if (typeof p === "string") p = JSON.parse(p);
          if (hasTokensObj(p)) {
            handoff({ kind: "local_storage", key: label + ":" + k, raw: v });
            return true;
          }
        } catch (_) {}
      }
    } catch (_) {}
    return false;
  }

  function checkStorage() {
    if (sent) return;
    var host = String(window.location.hostname || "");
    if (host.indexOf("photon-xr.com") === -1) return;
    if (scanStorage(window.localStorage, "localStorage")) return;
    scanStorage(window.sessionStorage, "sessionStorage");
  }

  // Non-invasive fetch hook for Photon API login responses
  try {
    var origFetch = window.fetch;
    if (typeof origFetch === "function") {
      window.fetch = function(input, init) {
        return origFetch.apply(this, arguments).then(function(resp) {
          try {
            var u = typeof input === "string" ? input : (input && input.url ? input.url : "");
            if (!sent && u.indexOf("photon-xr.com") !== -1) {
              var ct = resp.headers && resp.headers.get ? (resp.headers.get("content-type") || "") : "";
              if (ct.indexOf("json") !== -1) {
                resp.clone().text().then(function(txt) {
                  if (sent || !txt) return;
                  if (txt.indexOf("accessToken") === -1 && txt.indexOf("access_token") === -1) return;
                  try {
                    var j = JSON.parse(txt);
                    if (hasTokensObj(j)) {
                      handoff({ kind: "network_json", raw: txt });
                    }
                  } catch (_) {}
                }).catch(function() {});
              }
            }
          } catch (_) {}
          return resp;
        });
      };
    }
  } catch (_) {}

  // Keep OAuth popups (window.open / target="_blank") inside the same login WebView
  try {
    window.open = function(u) {
      if (typeof u === "string" && (u.indexOf("http://") === 0 || u.indexOf("https://") === 0)) {
        window.location.href = u;
      }
      return window;
    };
  } catch (_) {}

  // Hook SPA history mutations & hash changes
  try {
    var origPush = history.pushState;
    history.pushState = function() {
      var r = origPush.apply(this, arguments);
      setTimeout(checkUrl, 20);
      return r;
    };
    var origRep = history.replaceState;
    history.replaceState = function() {
      var r = origRep.apply(this, arguments);
      setTimeout(checkUrl, 20);
      return r;
    };
  } catch (_) {}

  window.addEventListener("hashchange", checkUrl, false);
  window.addEventListener("popstate", checkUrl, false);
  window.addEventListener("storage", checkStorage, false);
  window.addEventListener("DOMContentLoaded", function() {
    checkUrl();
    checkStorage();
  }, false);

  checkUrl();
  checkStorage();
  setInterval(function() {
    if (sent) return;
    checkUrl();
    checkStorage();
  }, 400);
})();
"#;

#[derive(Serialize, Deserialize, Clone)]
struct CapturedSession {
    access_token: String,
    refresh_token: String,
    source: String,
    captured_at: u64,
}

#[derive(Serialize, Deserialize, Default)]
struct LocalSettings {
    save_to_disk: bool,
}

#[derive(Default)]
struct AppState {
    expected_state: Option<String>,
    session: Option<CapturedSession>,
    capturing: bool,
    save_to_disk: bool,
    saved_on_disk: bool,
}

#[derive(Serialize, Clone)]
struct SessionSummary {
    has_session: bool,
    source: String,
    access_len: usize,
    refresh_len: usize,
    captured_at: u64,
    save_to_disk: bool,
    saved_on_disk: bool,
    saved_dir: String,
}

#[derive(Serialize, Clone)]
struct PhotonAppStatus {
    installed: bool,
    debuggable: bool,
    version_name: String,
    detail: String,
}

#[derive(Serialize, Clone)]
struct ApkInstallResult {
    cancelled: bool,
    apk_name: String,
    message: String,
    photon_status: Option<PhotonAppStatus>,
}

#[derive(Serialize, Clone)]
struct CaptureEvent {
    stage: String,
    message: String,
    summary: Option<SessionSummary>,
}

#[derive(Serialize, Clone)]
struct AdbDevice {
    serial: String,
    model: String,
    device: String,
    is_pico: bool,
}

#[derive(Deserialize)]
struct JsHandoffPayload {
    kind: String,
    url: Option<String>,
    raw: Option<String>,
    key: Option<String>,
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn generate_oauth_state() -> String {
    let mut buf = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut buf);
    URL_SAFE_NO_PAD.encode(buf)
}

fn data_dir_path(app: &AppHandle) -> Option<PathBuf> {
    app.path().app_local_data_dir().ok()
}

fn saved_session_path(app: &AppHandle) -> Option<PathBuf> {
    Some(data_dir_path(app)?.join("saved_session.json"))
}

fn settings_path(app: &AppHandle) -> Option<PathBuf> {
    Some(data_dir_path(app)?.join("settings.json"))
}

fn write_private_file(path: &PathBuf, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建本地数据目录失败: {}", e))?;
    }
    fs::write(path, bytes).map_err(|e| format!("写入本地文件失败: {}", e))?;
    #[cfg(unix)]
    {
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn persist_settings(app: &AppHandle, save_to_disk: bool) {
    if let Some(path) = settings_path(app) {
        if let Ok(bytes) = serde_json::to_vec_pretty(&LocalSettings { save_to_disk }) {
            let _ = write_private_file(&path, &bytes);
        }
    }
}

fn persist_session_to_disk(app: &AppHandle, sess: &CapturedSession) -> Result<(), String> {
    let path = saved_session_path(app).ok_or_else(|| "无法获取本机应用数据目录".to_string())?;
    let bytes = serde_json::to_vec_pretty(sess).map_err(|e| format!("序列化会话失败: {}", e))?;
    write_private_file(&path, &bytes)
}

fn remove_saved_session_file(app: &AppHandle) {
    if let Some(path) = saved_session_path(app) {
        if path.exists() {
            let _ = fs::remove_file(path);
        }
    }
}

fn load_persisted_state(app: &AppHandle) {
    let mut save_pref = false;
    if let Some(sp) = settings_path(app) {
        if let Ok(raw) = fs::read_to_string(&sp) {
            if let Ok(cfg) = serde_json::from_str::<LocalSettings>(&raw) {
                save_pref = cfg.save_to_disk;
            }
        }
    }
    let mut loaded_sess: Option<CapturedSession> = None;
    if let Some(path) = saved_session_path(app) {
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(sess) = serde_json::from_str::<CapturedSession>(&raw) {
                if !sess.access_token.is_empty() && !sess.refresh_token.is_empty() {
                    loaded_sess = Some(sess);
                    save_pref = true;
                }
            }
        }
    }
    let st = app.state::<Mutex<AppState>>();
    let mut guard = st.lock().unwrap();
    guard.save_to_disk = save_pref;
    guard.saved_on_disk = loaded_sess.is_some();
    guard.session = loaded_sess;
}

fn summarize_state(app: &AppHandle, guard: &AppState) -> SessionSummary {
    let saved_dir = data_dir_path(app)
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    match &guard.session {
        Some(s) => SessionSummary {
            has_session: true,
            source: s.source.clone(),
            access_len: s.access_token.len(),
            refresh_len: s.refresh_token.len(),
            captured_at: s.captured_at,
            save_to_disk: guard.save_to_disk,
            saved_on_disk: guard.saved_on_disk,
            saved_dir,
        },
        None => SessionSummary {
            has_session: false,
            source: String::new(),
            access_len: 0,
            refresh_len: 0,
            captured_at: 0,
            save_to_disk: guard.save_to_disk,
            saved_on_disk: guard.saved_on_disk,
            saved_dir,
        },
    }
}

fn emit_event(app: &AppHandle, stage: &str, message: impl Into<String>, summary: Option<SessionSummary>) {
    let _ = app.emit(
        "capture-event",
        CaptureEvent {
            stage: stage.to_string(),
            message: message.into(),
            summary,
        },
    );
}

fn parse_query_and_fragment(raw_url: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    if let Ok(parsed) = Url::parse(raw_url.trim()) {
        for (k, v) in parsed.query_pairs() {
            map.insert(k.into_owned(), v.into_owned());
        }
        if let Some(frag) = parsed.fragment() {
            let frag_clean = frag.trim_start_matches('?').trim_start_matches('/');
            for (k, v) in url::form_urlencoded::parse(frag_clean.as_bytes()) {
                map.insert(k.into_owned(), v.into_owned());
            }
        }
    }
    map
}

fn extract_tokens_from_json_value(val: &serde_json::Value) -> Option<(String, String)> {
    let unwrapped = if let Some(s) = val.as_str() {
        serde_json::from_str::<serde_json::Value>(s).ok()?
    } else {
        val.clone()
    };
    let obj = unwrapped.as_object()?;

    let extract_pair = |m: &serde_json::Map<String, serde_json::Value>| -> Option<(String, String)> {
        let a = m
            .get("accessToken")
            .or_else(|| m.get("access_token"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        let r = m
            .get("refreshToken")
            .or_else(|| m.get("refresh_token"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if !a.is_empty() && !r.is_empty() {
            Some((a.to_string(), r.to_string()))
        } else {
            None
        }
    };

    if let Some(st) = obj.get("state").and_then(|v| v.as_object()) {
        if let Some(toks) = st.get("tokens").and_then(|v| v.as_object()) {
            if let Some(pair) = extract_pair(toks) {
                return Some(pair);
            }
        }
    }
    if let Some(toks) = obj.get("tokens").and_then(|v| v.as_object()) {
        if let Some(pair) = extract_pair(toks) {
            return Some(pair);
        }
    }
    if let Some(data) = obj.get("data").and_then(|v| v.as_object()) {
        if let Some(pair) = extract_pair(data) {
            return Some(pair);
        }
    }
    extract_pair(obj)
}

async fn exchange_photon_oauth_code(code: &str, org_scoped_id: &str) -> Result<(String, String), String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|e| format!("初始化 HTTP 客户端失败: {}", e))?;

    let body = serde_json::json!({
        "code": code,
        "org_scoped_id": org_scoped_id,
    });

    let resp = client
        .post(PHOTON_EXCHANGE_URL)
        .header("User-Agent", "PhotonAndroid/1.0.1")
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("请求换票接口失败: {}", e))?;

    let status = resp.status();
    let json_val: serde_json::Value = resp
        .json()
        .await
        .map_err(|e| format!("解析换票响应失败 (HTTP {}): {}", status.as_u16(), e))?;

    if !status.is_success() {
        return Err(format!("换票接口返回 HTTP {}", status.as_u16()));
    }

    extract_tokens_from_json_value(&json_val)
        .ok_or_else(|| "换票响应中未包含有效的 accessToken / refreshToken 字段".to_string())
}

fn close_login_window(app: &AppHandle) {
    for (label, win) in app.webview_windows() {
        if label == "login-webview" || label.starts_with("login-webview-") {
            let _ = win.close();
        }
    }
}

fn finalize_captured_tokens(app: &AppHandle, access: String, refresh: String, source: String) {
    let sess = CapturedSession {
        access_token: access,
        refresh_token: refresh,
        source: source.clone(),
        captured_at: now_epoch_secs(),
    };
    let should_save = {
        let state = app.state::<Mutex<AppState>>();
        let v = state.lock().unwrap().save_to_disk;
        v
    };
    let mut saved_ok = false;
    let mut save_err: Option<String> = None;
    if should_save {
        match persist_session_to_disk(app, &sess) {
            Ok(()) => saved_ok = true,
            Err(e) => save_err = Some(e),
        }
    }
    let summary = {
        let state = app.state::<Mutex<AppState>>();
        let mut guard = state.lock().unwrap();
        guard.capturing = false;
        guard.session = Some(sess);
        if should_save {
            guard.saved_on_disk = saved_ok;
        }
        summarize_state(app, &guard)
    };
    close_login_window(app);
    let msg = if let Some(err) = save_err {
        format!("捕获成功（来源：{}），但保存到本机失败：{}", source, err)
    } else if saved_ok {
        format!("捕获成功（来源：{}），会话已保存到本机电脑（下次自动加载，日志已脱敏）", source)
    } else {
        format!("捕获成功（来源：{}），会话仅保存在本机内存（未落盘，值已脱敏）", source)
    };
    emit_event(app, "captured", msg, Some(summary));
}

fn process_callback_url_async(app: AppHandle, raw_url: String, source_label: String) {
    tauri::async_runtime::spawn(async move {
        let params = parse_query_and_fragment(&raw_url);

        // Case 1: Direct token fields in URL
        if let (Some(a), Some(r)) = (
            params.get("accessToken").or_else(|| params.get("access_token")),
            params.get("refreshToken").or_else(|| params.get("refresh_token")),
        ) {
            if !a.is_empty() && !r.is_empty() {
                finalize_captured_tokens(&app, a.clone(), r.clone(), source_label);
                return;
            }
        }

        // Case 2: Photon Meta OAuth callback (code + org_scoped_id) -> exchange via backend
        let code = params.get("code").cloned().unwrap_or_default();
        let org_id = params.get("org_scoped_id").cloned().unwrap_or_default();
        let ret_state = params.get("state").cloned().unwrap_or_default();

        if code.is_empty() || org_id.is_empty() {
            emit_event(
                &app,
                "error",
                "拦截到回调地址，但未解析出 code 或 org_scoped_id",
                None,
            );
            return;
        }

        let expected = {
            let st = app.state::<Mutex<AppState>>();
            let guard = st.lock().unwrap();
            guard.expected_state.clone()
        };
        if let Some(exp) = expected {
            if !ret_state.is_empty() && ret_state != exp {
                emit_event(&app, "info", "回调 state 与本地 nonce 不一致，继续尝试换票...", None);
            }
        }

        close_login_window(&app);
        emit_event(
            &app,
            "exchanging",
            "已拦截 Meta OAuth 回调，正在向 api.photon-xr.com 换取 Photon 会话...",
            None,
        );

        match exchange_photon_oauth_code(&code, &org_id).await {
            Ok((access, refresh)) => {
                finalize_captured_tokens(&app, access, refresh, format!("{} -> Meta OAuth 换票", source_label));
            }
            Err(err) => {
                let st = app.state::<Mutex<AppState>>();
                st.lock().unwrap().capturing = false;
                emit_event(&app, "error", err, None);
            }
        }
    });
}

fn process_handoff_fragment(app: AppHandle, frag: &str) {
    let decoded_bytes = URL_SAFE_NO_PAD
        .decode(frag)
        .or_else(|_| URL_SAFE.decode(frag));
    let Ok(bytes) = decoded_bytes else {
        emit_event(&app, "error", "解码 WebView 捕获数据失败", None);
        return;
    };
    let Ok(payload) = serde_json::from_slice::<JsHandoffPayload>(&bytes) else {
        emit_event(&app, "error", "解析 WebView 捕获结构失败", None);
        return;
    };

    match payload.kind.as_str() {
        "callback_url" => {
            if let Some(u) = payload.url {
                process_callback_url_async(app, u, "WebView JS URL 捕获".to_string());
            }
        }
        "local_storage" | "network_json" => {
            let src = if payload.kind == "local_storage" {
                format!("WebView localStorage[{}]", payload.key.unwrap_or_else(|| "bear-storage".into()))
            } else {
                "WebView Fetch 响应拦截".to_string()
            };
            if let Some(raw) = payload.raw {
                match serde_json::from_str::<serde_json::Value>(&raw)
                    .ok()
                    .and_then(|v| extract_tokens_from_json_value(&v))
                {
                    Some((access, refresh)) => finalize_captured_tokens(&app, access, refresh, src),
                    None => emit_event(&app, "error", "捕获到 JSON 但未找到有效会话字段", None),
                }
            }
        }
        other => {
            emit_event(&app, "info", format!("忽略未知捕获类型: {}", other), None);
        }
    }
}

fn sanitize_url_for_log(url: &Url) -> String {
    let host = url.host_str().unwrap_or("");
    let path = url.path();
    format!("{}://{}{}", url.scheme(), host, path)
}

#[allow(unused_mut)]
fn adb_cmd(adb: &PathBuf) -> Command {
    let mut cmd = Command::new(adb);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn find_adb_binary(app: &AppHandle) -> Result<PathBuf, String> {
    let bin_name = if cfg!(windows) { "adb.exe" } else { "adb" };

    // 1. Prefer bundled ADB inside Tauri resources (zero-config distribution)
    if let Ok(res_dir) = app.path().resource_dir() {
        for sub in [res_dir.join("resources").join(bin_name), res_dir.join(bin_name)] {
            if sub.exists() {
                return Ok(sub);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for sub in [
                dir.join("resources").join(bin_name),
                dir.join(bin_name),
                dir.join("../Resources/resources").join(bin_name),
                dir.join("../Resources").join(bin_name),
            ] {
                if sub.exists() {
                    return Ok(sub);
                }
            }
        }
    }

    // 2. Fallback to env / local Android SDK / system PATH
    if let Ok(p) = std::env::var("ADB_PATH") {
        let pb = PathBuf::from(p);
        if pb.exists() {
            return Ok(pb);
        }
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(home) = std::env::var("HOME") {
        let h = PathBuf::from(home);
        candidates.push(h.join(".gemini/antigravity/scratch/pico-quest-port/PSPPortApp/Resources/tools/adb"));
        candidates.push(h.join("Library/Android/sdk/platform-tools/adb"));
        candidates.push(h.join("Android/Sdk/platform-tools/adb"));
    }
    if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
        candidates.push(PathBuf::from(local_app).join("Android\\Sdk\\platform-tools\\adb.exe"));
    }
    candidates.push(PathBuf::from("/Applications/PSPPort.app/Contents/Resources/tools/adb"));
    candidates.push(PathBuf::from("/opt/homebrew/bin/adb"));
    candidates.push(PathBuf::from("/usr/local/bin/adb"));

    for c in candidates {
        if c.exists() {
            return Ok(c);
        }
    }

    if adb_cmd(&PathBuf::from(bin_name)).arg("version").output().is_ok() {
        return Ok(PathBuf::from(bin_name));
    }

    Err("未找到 adb 可执行文件，请安装 Android Platform-Tools 或使用内置 adb 的发行包".to_string())
}

// MUST be `async fn` so WebviewWindowBuilder::build() does not deadlock WebView2 COM init on Windows.
#[tauri::command]
async fn open_login_webview(
    app: AppHandle,
    state: State<'_, Mutex<AppState>>,
    mode: String,
    custom_url: Option<String>,
) -> Result<String, String> {
    close_login_window(&app);

    let oauth_state = generate_oauth_state();
    let target_str = match mode.as_str() {
        "meta_oauth" => format!("{}?v=2&provider=meta&state={}", PHOTON_START_URL, oauth_state),
        "web_portal" => PHOTON_WEB_URL.to_string(),
        "custom" => {
            let u = custom_url.unwrap_or_default().trim().to_string();
            if !u.starts_with("http://") && !u.starts_with("https://") {
                return Err("自定义 URL 必须以 http:// 或 https:// 开头".to_string());
            }
            u
        }
        _ => return Err(format!("不支持的模式: {}", mode)),
    };

    let target_url = Url::parse(&target_str).map_err(|e| format!("无效 URL: {}", e))?;

    {
        let mut guard = state.lock().unwrap();
        guard.expected_state = Some(oauth_state);
        guard.capturing = true;
    }

    let handled_flag = Arc::new(AtomicBool::new(false));
    let app_for_nav = app.clone();
    let handled_for_nav = handled_flag.clone();
    let app_for_load = app.clone();
    let win_label = format!("login-webview-{}", LOGIN_WIN_SEQ.fetch_add(1, Ordering::SeqCst));

    #[allow(unused_mut)]
    let mut builder = WebviewWindowBuilder::new(&app, &win_label, WebviewUrl::External(target_url.clone()))
        .title("登录窗口（登录完成后将自动捕获并关闭）")
        .inner_size(540.0, 760.0)
        .center()
        .initialization_script(CAPTURE_INIT_JS)
        .on_page_load(move |_win, payload| {
            let safe = sanitize_url_for_log(payload.url());
            if payload.url().host_str() == Some(INTERNAL_CAPTURE_HOST) {
                return;
            }
            match payload.event() {
                PageLoadEvent::Started => {
                    emit_event(&app_for_load, "navigating", format!("开始加载: {}", safe), None);
                }
                PageLoadEvent::Finished => {
                    emit_event(&app_for_load, "navigating", format!("加载完成: {}", safe), None);
                }
            }
        })
        .on_navigation(move |url| {
            // 1. Synthetic local handoff URL from injected JS -> cancel immediately before any DNS/network call
            if url.host_str() == Some(INTERNAL_CAPTURE_HOST) {
                if !handled_for_nav.swap(true, Ordering::SeqCst) {
                    if let Some(frag) = url.fragment() {
                        process_handoff_fragment(app_for_nav.clone(), frag);
                    }
                }
                return false;
            }

            // 2. Direct OAuth redirect capture (server-side 302 to complete or custom scheme)
            let raw = url.as_str();
            let is_complete = url
                .host_str()
                .map(|h| h.ends_with("photon-xr.com"))
                .unwrap_or(false)
                && url.path().contains("/auth/android/complete");
            let is_custom_scheme = url.scheme() != "http"
                && url.scheme() != "https"
                && url.scheme() != "about"
                && url.scheme() != "data"
                && url.scheme() != "blob";

            if is_complete || is_custom_scheme {
                let params = parse_query_and_fragment(raw);
                if (params.contains_key("code") && params.contains_key("org_scoped_id"))
                    || params.contains_key("accessToken")
                    || params.contains_key("access_token")
                {
                    if !handled_for_nav.swap(true, Ordering::SeqCst) {
                        process_callback_url_async(
                            app_for_nav.clone(),
                            raw.to_string(),
                            "WebView 原生导航拦截".to_string(),
                        );
                    }
                    return false;
                }
            }

            emit_event(
                &app_for_nav,
                "navigating",
                format!("页面跳转: {}", sanitize_url_for_log(url)),
                None,
            );
            true
        });

    // Only set custom Safari UA on macOS; on Windows let WebView2 use its genuine Edge/Chromium UA
    #[cfg(target_os = "macos")]
    {
        builder = builder.user_agent(
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.6 Safari/605.1.15",
        );
    }

    let win = builder
        .build()
        .map_err(|e| format!("打开内嵌登录窗口失败: {}", e))?;

    let app_for_close = app.clone();
    win.on_window_event(move |ev| {
        if let tauri::WindowEvent::Destroyed = ev {
            let st = app_for_close.state::<Mutex<AppState>>();
            let mut guard = st.lock().unwrap();
            if guard.capturing {
                guard.capturing = false;
                emit_event(&app_for_close, "closed", "登录窗口已关闭", None);
            }
        }
    });

    let safe_display = sanitize_url_for_log(&target_url);
    emit_event(&app, "opened", format!("已打开内嵌 WebView: {}", safe_display), None);
    Ok(safe_display)
}

#[tauri::command]
async fn close_login_webview(app: AppHandle, state: State<'_, Mutex<AppState>>) -> Result<(), String> {
    close_login_window(&app);
    state.lock().unwrap().capturing = false;
    emit_event(&app, "closed", "已关闭登录窗口", None);
    Ok(())
}

#[tauri::command]
fn get_session_summary(app: AppHandle, state: State<Mutex<AppState>>) -> SessionSummary {
    let guard = state.lock().unwrap();
    summarize_state(&app, &guard)
}

fn extract_xml_string_entry(xml: &str, name: &str) -> Option<String> {
    let tag_start = format!("<string name=\"{}\">", name);
    let start_idx = xml.find(&tag_start)? + tag_start.len();
    let end_rel = xml[start_idx..].find("</string>")?;
    let raw = xml[start_idx..start_idx + end_rel].trim();
    if raw.is_empty() {
        return None;
    }
    let decoded = urlencoding::decode(raw).ok()?.into_owned();
    let trimmed = decoded.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn read_session_from_device_sync(adb: &PathBuf, serial: &str) -> Option<CapturedSession> {
    let cur = adb_cmd(adb)
        .args(["-s", serial, "shell", "run-as", PKG_PHOTON, "cat", PREFS_REL])
        .output()
        .ok()?;
    if !cur.status.success() {
        return None;
    }
    let xml = String::from_utf8_lossy(&cur.stdout);
    let access = extract_xml_string_entry(&xml, "accessToken")?;
    let refresh = extract_xml_string_entry(&xml, "refreshToken")?;
    Some(CapturedSession {
        access_token: access,
        refresh_token: refresh,
        source: format!("从头显读取 ({})", serial),
        captured_at: now_epoch_secs(),
    })
}

#[tauri::command]
async fn set_save_to_disk(
    app: AppHandle,
    state: State<'_, Mutex<AppState>>,
    enabled: bool,
    serial: Option<String>,
) -> Result<SessionSummary, String> {
    persist_settings(&app, enabled);
    let sess_opt = {
        let mut guard = state.lock().unwrap();
        guard.save_to_disk = enabled;
        guard.session.clone()
    };

    if enabled {
        // 1. If session is already in memory, persist immediately
        if let Some(sess) = sess_opt {
            persist_session_to_disk(&app, &sess)?;
            let summary = {
                let mut guard = state.lock().unwrap();
                guard.saved_on_disk = true;
                summarize_state(&app, &guard)
            };
            emit_event(
                &app,
                "info",
                "已开启本机保存，并立即将当前会话保存到电脑（仅本用户可读，值已脱敏）",
                Some(summary.clone()),
            );
            return Ok(summary);
        }

        // 2. If memory is empty and a headset is connected with logged-in Photon, pull & save immediately
        if let Some(ser) = serial.filter(|s| !s.trim().is_empty()) {
            if let Ok(adb) = find_adb_binary(&app) {
                let ser_bg = ser.clone();
                let pulled = tauri::async_runtime::spawn_blocking(move || {
                    read_session_from_device_sync(&adb, &ser_bg)
                })
                .await
                .ok()
                .flatten();

                if let Some(sess) = pulled {
                    persist_session_to_disk(&app, &sess)?;
                    let summary = {
                        let mut guard = state.lock().unwrap();
                        guard.session = Some(sess);
                        guard.saved_on_disk = true;
                        summarize_state(&app, &guard)
                    };
                    emit_event(
                        &app,
                        "captured",
                        format!("已从头显 {} 读取现有 Photon 登录信息并保存到电脑（下次自动加载，值已脱敏）", ser),
                        Some(summary.clone()),
                    );
                    return Ok(summary);
                }
            }
        }

        let summary = {
            let guard = state.lock().unwrap();
            summarize_state(&app, &guard)
        };
        emit_event(
            &app,
            "info",
            "已开启本机保存（当前内存与头显均未检测到已有登录态，登录捕获成功后将自动保存到电脑）",
            Some(summary.clone()),
        );
        Ok(summary)
    } else {
        remove_saved_session_file(&app);
        let summary = {
            let mut guard = state.lock().unwrap();
            guard.saved_on_disk = false;
            summarize_state(&app, &guard)
        };
        emit_event(
            &app,
            "info",
            "已关闭本机保存并清理电脑上已保存的会话文件（内存会话保留至退出）",
            Some(summary.clone()),
        );
        Ok(summary)
    }
}

#[tauri::command]
fn clear_session(app: AppHandle, state: State<Mutex<AppState>>, delete_saved: Option<bool>) {
    let del_disk = delete_saved.unwrap_or(true);
    if del_disk {
        remove_saved_session_file(&app);
    }
    let summary = {
        let mut guard = state.lock().unwrap();
        guard.session = None;
        guard.expected_state = None;
        guard.capturing = false;
        if del_disk {
            guard.saved_on_disk = false;
        }
        summarize_state(&app, &guard)
    };
    let msg = if del_disk {
        "已清空内存与电脑本地保存的会话"
    } else {
        "已清空内存中的捕获会话"
    };
    emit_event(&app, "cleared", msg, Some(summary));
}

fn check_photon_installed_sync(adb: &PathBuf, serial: &str) -> Result<PhotonAppStatus, String> {
    let pm = adb_cmd(adb)
        .args(["-s", serial, "shell", "pm", "path", PKG_PHOTON])
        .output()
        .map_err(|e| format!("检测 Photon 安装状态失败: {}", e))?;
    let pm_out = String::from_utf8_lossy(&pm.stdout);
    let installed = pm.status.success() && pm_out.contains("package:");
    if !installed {
        return Ok(PhotonAppStatus {
            installed: false,
            debuggable: false,
            version_name: String::new(),
            detail: "未检测到 Photon，请先安装适配版 APK".to_string(),
        });
    }

    // Parse versionName from dumpsys package
    let mut version_name = String::new();
    if let Ok(dump) = adb_cmd(adb)
        .args(["-s", serial, "shell", "dumpsys", "package", PKG_PHOTON])
        .output()
    {
        let txt = String::from_utf8_lossy(&dump.stdout);
        for line in txt.lines() {
            let t = line.trim();
            if let Some(rest) = t.strip_prefix("versionName=") {
                version_name = rest.trim().to_string();
                break;
            }
        }
    }

    // Check run-as debuggable support
    let ra = adb_cmd(adb)
        .args(["-s", serial, "shell", "run-as", PKG_PHOTON, "id"])
        .output();
    let debuggable = ra.map(|o| o.status.success()).unwrap_or(false);

    let detail = if debuggable {
        if version_name.is_empty() {
            "已安装 Photon（支持写入登录）".to_string()
        } else {
            format!("已安装 Photon v{}（支持写入登录）", version_name)
        }
    } else if version_name.is_empty() {
        "已安装 Photon，但未开启 debuggable（需覆盖安装适配版 APK）".to_string()
    } else {
        format!("已安装 Photon v{}，但未开启 debuggable（需覆盖安装适配版 APK）", version_name)
    };

    Ok(PhotonAppStatus {
        installed: true,
        debuggable,
        version_name,
        detail,
    })
}

#[tauri::command]
async fn check_photon_installed(app: AppHandle, serial: String) -> Result<PhotonAppStatus, String> {
    let adb = find_adb_binary(&app)?;
    tauri::async_runtime::spawn_blocking(move || check_photon_installed_sync(&adb, &serial))
        .await
        .map_err(|e| format!("检测 Photon 状态任务异常: {}", e))?
}

#[tauri::command]
async fn pick_and_install_apk(app: AppHandle, serial: String) -> Result<ApkInstallResult, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title("选择 Photon 安装包 (.apk)")
        .add_filter("Android APK", &["apk"])
        .pick_file(move |fp| {
            let _ = tx.send(fp);
        });

    let picked = rx
        .await
        .map_err(|_| "文件选择对话框意外中断".to_string())?;
    let Some(file_path) = picked else {
        return Ok(ApkInstallResult {
            cancelled: true,
            apk_name: String::new(),
            message: "已取消选择 APK".to_string(),
            photon_status: None,
        });
    };

    let apk_path = file_path
        .into_path()
        .map_err(|e| format!("无效的文件路径: {}", e))?;
    let apk_name = apk_path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| apk_path.to_string_lossy().to_string());

    let adb = find_adb_binary(&app)?;
    emit_event(
        &app,
        "installing",
        format!("正在通过 ADB 安装 {} 到设备 {}（覆盖安装，保留已有数据）...", apk_name, serial),
        None,
    );

    let app_for_emit = app.clone();
    let apk_name_ret = apk_name.clone();
    let serial_clone = serial.clone();
    let status = tauri::async_runtime::spawn_blocking(move || -> Result<PhotonAppStatus, String> {
        let out = adb_cmd(&adb)
            .args([
                "-s",
                &serial_clone,
                "install",
                "-r",
                "--no-incremental",
                &apk_path.to_string_lossy(),
            ])
            .output()
            .map_err(|e| format!("执行 adb install 失败: {}", e))?;
        let combined = format!(
            "{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        if !out.status.success() || !combined.contains("Success") {
            let reason = combined
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .last()
                .unwrap_or("未知安装错误");
            return Err(format!("APK 安装失败: {}", reason));
        }
        check_photon_installed_sync(&adb, &serial_clone)
    })
    .await
    .map_err(|e| format!("安装任务异常: {}", e))??;

    let msg = format!("已成功安装 {} 到设备 {}（{}）", apk_name_ret, serial, status.detail);
    emit_event(&app_for_emit, "installed", msg.clone(), None);
    Ok(ApkInstallResult {
        cancelled: false,
        apk_name: apk_name_ret,
        message: msg,
        photon_status: Some(status),
    })
}

#[tauri::command]
async fn list_adb_devices(app: AppHandle) -> Result<Vec<AdbDevice>, String> {
    let adb = find_adb_binary(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let out = adb_cmd(&adb)
            .args(["devices", "-l"])
            .output()
            .map_err(|e| format!("执行 adb devices 失败: {}", e))?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        let mut devs = Vec::new();
        for line in stdout.lines().skip(1) {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('*') {
                continue;
            }
            let parts: Vec<&str> = trimmed.split_whitespace().collect();
            if parts.len() < 2 || parts[1] != "device" {
                continue;
            }
            let serial = parts[0].to_string();
            let mut model = String::new();
            let mut device = String::new();
            for p in &parts[2..] {
                if let Some(m) = p.strip_prefix("model:") {
                    model = m.to_string();
                } else if let Some(d) = p.strip_prefix("device:") {
                    device = d.to_string();
                }
            }
            let is_pico = model.contains("B3110")
                || model.to_lowercase().contains("pico")
                || device.contains("swan")
                || serial.starts_with("PB");
            devs.push(AdbDevice {
                serial,
                model,
                device,
                is_pico,
            });
        }
        devs.sort_by_key(|d| !d.is_pico);
        Ok(devs)
    })
    .await
    .map_err(|e| format!("ADB 检测任务异常: {}", e))?
}

fn upsert_xml_string_entry(xml: &str, name: &str, encoded_val: &str) -> String {
    let tag_start = format!("<string name=\"{}\">", name);
    let new_entry = format!("    <string name=\"{}\">{}</string>", name, encoded_val);
    if let Some(start_idx) = xml.find(&tag_start) {
        if let Some(end_rel) = xml[start_idx..].find("</string>") {
            let end_idx = start_idx + end_rel + "</string>".len();
            let mut updated = String::with_capacity(xml.len() + new_entry.len());
            updated.push_str(&xml[..start_idx]);
            updated.push_str(&format!("<string name=\"{}\">{}</string>", name, encoded_val));
            updated.push_str(&xml[end_idx..]);
            return updated;
        }
    }
    if let Some(close_idx) = xml.rfind("</map>") {
        let mut updated = String::with_capacity(xml.len() + new_entry.len() + 2);
        updated.push_str(&xml[..close_idx]);
        updated.push_str(&new_entry);
        updated.push('\n');
        updated.push_str(&xml[close_idx..]);
        return updated;
    }
    format!(
        "<?xml version='1.0' encoding='utf-8' standalone='yes' ?>\n<map>\n{}\n</map>\n",
        new_entry
    )
}

#[tauri::command]
async fn sync_session_to_pico(
    app: AppHandle,
    state: State<'_, Mutex<AppState>>,
    serial: String,
    launch_app: bool,
) -> Result<String, String> {
    let (access_token, refresh_token) = {
        let guard = state.lock().unwrap();
        let sess = guard
            .session
            .as_ref()
            .ok_or_else(|| "当前没有已捕获的会话，请先完成网页登录".to_string())?;
        (sess.access_token.clone(), sess.refresh_token.clone())
    };

    let adb = find_adb_binary(&app)?;
    let app_clone = app.clone();

    tauri::async_runtime::spawn_blocking(move || {
        // Verify run-as availability
        let chk = adb_cmd(&adb)
            .args(["-s", &serial, "shell", "run-as", PKG_PHOTON, "id"])
            .output()
            .map_err(|e| format!("ADB 执行失败: {}", e))?;
        if !chk.status.success() {
            return Err(format!(
                "run-as {} 不可用（请确认设备已安装带 debuggable 的 Photon APK）",
                PKG_PHOTON
            ));
        }

        let _ = adb_cmd(&adb)
            .args(["-s", &serial, "shell", "am", "force-stop", PKG_PHOTON])
            .output();

        // Read existing PlayerPrefs XML if present
        let cur = adb_cmd(&adb)
            .args(["-s", &serial, "shell", "run-as", PKG_PHOTON, "cat", PREFS_REL])
            .output()
            .map_err(|e| format!("读取设备 PlayerPrefs 失败: {}", e))?;
        let mut xml = if cur.status.success() {
            let s = String::from_utf8_lossy(&cur.stdout).trim().to_string();
            if s.contains("<map") {
                s
            } else {
                "<?xml version='1.0' encoding='utf-8' standalone='yes' ?>\n<map>\n</map>\n".to_string()
            }
        } else {
            "<?xml version='1.0' encoding='utf-8' standalone='yes' ?>\n<map>\n</map>\n".to_string()
        };

        if xml.contains("<map />") || xml.contains("<map/>") {
            xml = xml
                .replace("<map />", "<map>\n</map>")
                .replace("<map/>", "<map>\n</map>");
        }

        let enc_access = urlencoding::encode(&access_token);
        let enc_refresh = urlencoding::encode(&refresh_token);
        xml = upsert_xml_string_entry(&xml, "accessToken", &enc_access);
        xml = upsert_xml_string_entry(&xml, "refreshToken", &enc_refresh);

        let mkdir_status = adb_cmd(&adb)
            .args(["-s", &serial, "shell", &format!("run-as {} mkdir -p shared_prefs", PKG_PHOTON)])
            .status()
            .map_err(|e| format!("创建 shared_prefs 目录失败: {}", e))?;
        if !mkdir_status.success() {
            return Err("创建 shared_prefs 目录失败".to_string());
        }

        let mut child = adb_cmd(&adb)
            .args([
                "-s",
                &serial,
                "shell",
                &format!("run-as {} sh -c 'cat > {}'", PKG_PHOTON, PREFS_REL),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("写入 PlayerPrefs 进程启动失败: {}", e))?;

        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(xml.as_bytes())
                .map_err(|e| format!("写入 PlayerPrefs 数据失败: {}", e))?;
        }
        let write_out = child
            .wait_with_output()
            .map_err(|e| format!("等待写入结果失败: {}", e))?;
        if !write_out.status.success() {
            return Err("写入 PlayerPrefs 失败".to_string());
        }

        if launch_app {
            let _ = adb_cmd(&adb)
                .args([
                    "-s",
                    &serial,
                    "shell",
                    "monkey",
                    "-p",
                    PKG_PHOTON,
                    "-c",
                    "android.intent.category.LAUNCHER",
                    "1",
                ])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .output();
        }

        let msg = if launch_app {
            format!("已同步会话到设备 {} 并启动 Photon", serial)
        } else {
            format!("已同步会话到设备 {}", serial)
        };
        emit_event(&app_clone, "synced", msg.clone(), None);
        Ok(msg)
    })
    .await
    .map_err(|e| format!("写入头显任务异常: {}", e))?
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(Mutex::new(AppState::default()))
        .setup(|app| {
            load_persisted_state(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            open_login_webview,
            close_login_webview,
            get_session_summary,
            set_save_to_disk,
            clear_session,
            list_adb_devices,
            check_photon_installed,
            pick_and_install_apk,
            sync_session_to_pico,
        ])
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app_handle, event| {
            #[cfg(windows)]
            if let tauri::RunEvent::Exit = event {
                if let Ok(adb) = find_adb_binary(app_handle) {
                    let _ = adb_cmd(&adb).arg("kill-server").output();
                }
            }
            #[cfg(not(windows))]
            let _ = (app_handle, event);
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_fragment_oauth_callback() {
        let u = "https://photon-xr.com/auth/android/complete#code=abc123&org_scoped_id=987654&state=xyz";
        let m = parse_query_and_fragment(u);
        assert_eq!(m.get("code").map(String::as_str), Some("abc123"));
        assert_eq!(m.get("org_scoped_id").map(String::as_str), Some("987654"));
        assert_eq!(m.get("state").map(String::as_str), Some("xyz"));
    }

    #[test]
    fn test_extract_bear_storage_tokens() {
        let raw = r#"{"state":{"tokens":{"accessToken":"tokA","refreshToken":"tokR"}},"version":0}"#;
        let v: serde_json::Value = serde_json::from_str(raw).unwrap();
        assert_eq!(
            extract_tokens_from_json_value(&v),
            Some(("tokA".to_string(), "tokR".to_string()))
        );
    }

    #[test]
    fn test_extract_data_tokens() {
        let raw = r#"{"data":{"access_token":"tokA2","refresh_token":"tokR2"}}"#;
        let v: serde_json::Value = serde_json::from_str(raw).unwrap();
        assert_eq!(
            extract_tokens_from_json_value(&v),
            Some(("tokA2".to_string(), "tokR2".to_string()))
        );
    }

    #[test]
    fn test_upsert_xml_entry() {
        let base = "<?xml version='1.0' encoding='utf-8' standalone='yes' ?>\n<map>\n    <string name=\"accessToken\">old</string>\n</map>\n";
        let out = upsert_xml_string_entry(base, "accessToken", "newA%2B1");
        let out = upsert_xml_string_entry(&out, "refreshToken", "newR%2F2");
        assert!(out.contains("<string name=\"accessToken\">newA%2B1</string>"));
        assert!(out.contains("<string name=\"refreshToken\">newR%2F2</string>"));
        assert!(!out.contains(">old<"));
        assert_eq!(extract_xml_string_entry(&out, "accessToken").as_deref(), Some("newA+1"));
        assert_eq!(extract_xml_string_entry(&out, "refreshToken").as_deref(), Some("newR/2"));
    }
}
