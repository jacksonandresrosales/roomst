use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use url::Url;

#[cfg(windows)]
use winreg::{enums::HKEY_CURRENT_USER, RegKey};

const PROTOCOL_SCHEMES: [&str; 2] = ["zoommtg", "zoomus"];
const APP_IDENTIFIER: &str = "com.roomst.zoomlight";

struct PendingLaunchUrl(Mutex<Option<String>>);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineSettings {
    pub prevent_occlusion_throttle: bool,
    pub hardware_video_accel: bool,
}

impl Default for EngineSettings {
    fn default() -> Self {
        Self {
            prevent_occlusion_throttle: true,
            hardware_video_accel: true,
        }
    }
}

struct EngineRuntimeState {
    active: EngineSettings,
    saved: Mutex<EngineSettings>,
    active_flags: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineSettingsResponse {
    pub saved: EngineSettings,
    pub active: EngineSettings,
    pub restart_required: bool,
    pub active_flags: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MeetingWindowOptions {
    pub url: String,
    pub title: String,
    pub minimal_mode: bool,
    pub mute_audio: bool,
    pub mute_video: bool,
}

#[derive(Debug, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct ProtocolBackup {
    zoommtg: Option<String>,
    zoomus: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtocolHandlerStatus {
    pub supported: bool,
    /// "active" | "stale_path" | "inactive" | "unsupported"
    pub state: String,
    pub current_exe: String,
    pub registered_command: Option<String>,
    pub has_backup: bool,
}

fn is_allowed_zoom_host(host: &str) -> bool {
    let normalized = host.trim().to_ascii_lowercase();
    normalized == "zoom.us" || normalized.ends_with(".zoom.us")
}

/// Extract a Zoom link (`zoommtg://`, `zoomus://`, or `https://*.zoom.us/...`) from CLI arguments.
fn extract_zoom_arg<I, S>(args: I) -> Option<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    for raw in args {
        let trimmed = raw.as_ref().trim();
        let candidate = trimmed
            .strip_prefix("--url=")
            .or_else(|| trimmed.strip_prefix("--URL="))
            .unwrap_or(trimmed)
            .trim_matches('"');
        let lower = candidate.to_ascii_lowercase();
        if lower.starts_with("zoommtg://")
            || lower.starts_with("zoomus://")
            || ((lower.starts_with("https://") || lower.starts_with("http://"))
                && Url::parse(candidate)
                    .ok()
                    .and_then(|u| u.host_str().map(is_allowed_zoom_host))
                    .unwrap_or(false))
        {
            return Some(candidate.to_string());
        }
    }
    None
}

fn protocol_backup_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_local_data_dir()
        .map_err(|e| format!("No se pudo localizar app_local_data_dir: {e}"))?;
    Ok(dir.join("protocol_backup.json"))
}

#[cfg(windows)]
fn read_hkcu_protocol_command(scheme: &str) -> Option<String> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let subkey = format!(r"Software\Classes\{scheme}\shell\open\command");
    let key = hkcu.open_subkey(&subkey).ok()?;
    key.get_value::<String, _>("").ok()
}

#[cfg(windows)]
fn is_roomst_command(cmd: &str) -> bool {
    cmd.to_ascii_lowercase().contains("roomst")
}

#[cfg(windows)]
fn expected_roomst_command(exe_path: &str) -> String {
    format!("\"{exe_path}\" \"%1\"")
}

#[cfg(windows)]
fn write_hkcu_protocol(scheme: &str, exe_path: &str) -> Result<(), String> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let base_path = format!(r"Software\Classes\{scheme}");
    let (base_key, _) = hkcu
        .create_subkey(&base_path)
        .map_err(|e| format!("No se pudo escribir HKCU\\{base_path}: {e}"))?;
    base_key
        .set_value("", &format!("URL:Zoom Meeting ({scheme}) — Roomst"))
        .map_err(|e| format!("Error guardando descripción de protocolo: {e}"))?;
    base_key
        .set_value("URL Protocol", &"")
        .map_err(|e| format!("Error guardando URL Protocol: {e}"))?;

    let (icon_key, _) = base_key
        .create_subkey("DefaultIcon")
        .map_err(|e| format!("Error creando DefaultIcon: {e}"))?;
    let _ = icon_key.set_value("", &format!("\"{exe_path}\",0"));

    let (cmd_key, _) = base_key
        .create_subkey(r"shell\open\command")
        .map_err(|e| format!("Error creando shell\\open\\command: {e}"))?;
    cmd_key
        .set_value("", &expected_roomst_command(exe_path))
        .map_err(|e| format!("Error registrando comando de protocolo: {e}"))?;

    Ok(())
}

#[cfg(windows)]
fn restore_or_remove_hkcu_protocol(scheme: &str, backed_up: Option<&str>) -> Result<(), String> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Some(original_cmd) = backed_up.filter(|c| !c.trim().is_empty()) {
        let base_path = format!(r"Software\Classes\{scheme}");
        let (base_key, _) = hkcu
            .create_subkey(&base_path)
            .map_err(|e| format!("Error abriendo HKCU\\{base_path}: {e}"))?;
        let _ = base_key.set_value("URL Protocol", &"");
        let (cmd_key, _) = base_key
            .create_subkey(r"shell\open\command")
            .map_err(|e| format!("Error restaurando comando para {scheme}: {e}"))?;
        cmd_key
            .set_value("", &original_cmd)
            .map_err(|e| format!("Error escribiendo respaldo para {scheme}: {e}"))?;
    } else {
        let subkey = format!(r"Software\Classes\{scheme}");
        let _ = hkcu.delete_subkey_all(&subkey);
    }
    Ok(())
}

fn current_exe_string() -> Result<String, String> {
    let path = std::env::current_exe()
        .map_err(|e| format!("No se pudo determinar la ruta del ejecutable actual: {e}"))?;
    Ok(path.to_string_lossy().into_owned())
}

#[tauri::command]
fn get_zoom_protocol_status(app: AppHandle) -> Result<ProtocolHandlerStatus, String> {
    #[cfg(not(windows))]
    {
        let _ = app;
        return Ok(ProtocolHandlerStatus {
            supported: false,
            state: "unsupported".into(),
            current_exe: current_exe_string().unwrap_or_default(),
            registered_command: None,
            has_backup: false,
        });
    }

    #[cfg(windows)]
    {
        let exe = current_exe_string()?;
        let expected = expected_roomst_command(&exe);
        let mtg = read_hkcu_protocol_command("zoommtg");
        let us = read_hkcu_protocol_command("zoomus");
        let backup_exists = protocol_backup_path(&app)
            .map(|p| p.exists())
            .unwrap_or(false);

        let mtg_exact = mtg
            .as_deref()
            .map(|c| c.eq_ignore_ascii_case(&expected))
            .unwrap_or(false);
        let us_exact = us
            .as_deref()
            .map(|c| c.eq_ignore_ascii_case(&expected))
            .unwrap_or(false);

        let state = if mtg_exact && us_exact {
            "active"
        } else if mtg.as_deref().map(is_roomst_command).unwrap_or(false)
            || us.as_deref().map(is_roomst_command).unwrap_or(false)
        {
            "stale_path"
        } else {
            "inactive"
        };

        Ok(ProtocolHandlerStatus {
            supported: true,
            state: state.into(),
            current_exe: exe,
            registered_command: mtg.or(us),
            has_backup: backup_exists,
        })
    }
}

#[tauri::command]
fn set_zoom_protocol_handler(app: AppHandle, enabled: bool) -> Result<ProtocolHandlerStatus, String> {
    #[cfg(not(windows))]
    {
        let _ = (app, enabled);
        return Err("La intercepción automática de enlaces Zoom solo está disponible en Windows.".into());
    }

    #[cfg(windows)]
    {
        let backup_file = protocol_backup_path(&app)?;
        if enabled {
            // Preserve non-Roomst handlers once so disabling restores Zoom cleanly.
            if !backup_file.exists() {
                let existing_mtg = read_hkcu_protocol_command("zoommtg")
                    .filter(|c| !is_roomst_command(c));
                let existing_us = read_hkcu_protocol_command("zoomus")
                    .filter(|c| !is_roomst_command(c));
                if existing_mtg.is_some() || existing_us.is_some() {
                    if let Some(parent) = backup_file.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    let backup = ProtocolBackup {
                        zoommtg: existing_mtg,
                        zoomus: existing_us,
                    };
                    if let Ok(serialized) = serde_json::to_string_pretty(&backup) {
                        let _ = fs::write(&backup_file, serialized);
                    }
                }
            }

            let exe = current_exe_string()?;
            for scheme in PROTOCOL_SCHEMES {
                write_hkcu_protocol(scheme, &exe)?;
            }
        } else {
            let backup: ProtocolBackup = fs::read_to_string(&backup_file)
                .ok()
                .and_then(|raw| serde_json::from_str(&raw).ok())
                .unwrap_or_default();

            restore_or_remove_hkcu_protocol("zoommtg", backup.zoommtg.as_deref())?;
            restore_or_remove_hkcu_protocol("zoomus", backup.zoomus.as_deref())?;
            if backup_file.exists() {
                let _ = fs::remove_file(&backup_file);
            }
        }

        get_zoom_protocol_status(app)
    }
}

fn engine_settings_path_early() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA")
            .map(|dir| PathBuf::from(dir).join(APP_IDENTIFIER).join("engine_settings.json"))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

fn engine_settings_path(app: &AppHandle) -> Result<PathBuf, String> {
    if let Some(p) = engine_settings_path_early() {
        return Ok(p);
    }
    let dir = app
        .path()
        .app_local_data_dir()
        .map_err(|e| format!("No se pudo localizar app_local_data_dir: {e}"))?;
    Ok(dir.join("engine_settings.json"))
}

fn load_engine_settings_from_path(path: Option<PathBuf>) -> EngineSettings {
    path.and_then(|p| fs::read_to_string(p).ok())
        .and_then(|raw| serde_json::from_str::<EngineSettings>(&raw).ok())
        .unwrap_or_default()
}

fn build_webview2_args(settings: &EngineSettings) -> String {
    let mut args: Vec<&'static str> = Vec::new();
    if settings.prevent_occlusion_throttle {
        args.push("--disable-background-timer-throttling");
        args.push("--disable-renderer-backgrounding");
        args.push("--disable-backgrounding-occluded-windows");
        args.push("--disable-features=CalculateNativeWinOcclusion");
    }
    if settings.hardware_video_accel {
        args.push("--enable-gpu-rasterization");
        args.push("--enable-features=WebRtcHwH264Encoding");
    }
    args.join(" ")
}

#[tauri::command]
fn get_engine_settings(state: State<'_, EngineRuntimeState>) -> EngineSettingsResponse {
    let saved = state
        .saved
        .lock()
        .map(|g| g.clone())
        .unwrap_or_else(|_| state.active.clone());
    let restart_required = saved != state.active;
    EngineSettingsResponse {
        saved,
        active: state.active.clone(),
        restart_required,
        active_flags: state.active_flags.clone(),
    }
}

#[tauri::command]
fn set_engine_settings(
    app: AppHandle,
    state: State<'_, EngineRuntimeState>,
    settings: EngineSettings,
) -> Result<EngineSettingsResponse, String> {
    let path = engine_settings_path(&app)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("No se pudo crear carpeta de ajustes: {e}"))?;
    }
    let serialized = serde_json::to_string_pretty(&settings)
        .map_err(|e| format!("Error serializando ajustes del motor: {e}"))?;
    fs::write(&path, serialized)
        .map_err(|e| format!("Error guardando ajustes del motor: {e}"))?;

    if let Ok(mut guard) = state.saved.lock() {
        *guard = settings.clone();
    }

    let restart_required = settings != state.active;
    Ok(EngineSettingsResponse {
        saved: settings,
        active: state.active.clone(),
        restart_required,
        active_flags: state.active_flags.clone(),
    })
}

#[tauri::command]
fn restart_app(app: AppHandle) {
    if let Some(win) = app.get_webview_window("meeting") {
        let _ = win.close();
    }
    app.restart();
}

#[tauri::command]
fn take_pending_launch_url(state: State<'_, PendingLaunchUrl>) -> Option<String> {
    state.0.lock().ok().and_then(|mut guard| guard.take())
}

fn build_meeting_init_script(options: &MeetingWindowOptions) -> String {
    let minimal = if options.minimal_mode { "true" } else { "false" };
    let mute_audio = if options.mute_audio { "true" } else { "false" };
    let mute_video = if options.mute_video { "true" } else { "false" };

    format!(
        r#"(() => {{
  if (window.__ROOMST_INIT__) return;
  window.__ROOMST_INIT__ = true;
  const prefs = {{
    minimalMode: {minimal},
    muteAudio: {mute_audio},
    muteVideo: {mute_video}
  }};

  const BLOCKED_SCHEMES = ['zoommtg:', 'zoomus:', 'intent:'];
  const isBlockedProtocol = (href) => {{
    if (typeof href !== 'string') return false;
    const lower = href.trim().toLowerCase();
    return BLOCKED_SCHEMES.some((s) => lower.startsWith(s));
  }};

  // Prevent Zoom Web from triggering desktop client protocol popups
  document.addEventListener('click', (e) => {{
    const anchor = e.target && e.target.closest ? e.target.closest('a[href]') : null;
    if (anchor && isBlockedProtocol(anchor.getAttribute('href'))) {{
      e.preventDefault();
      e.stopPropagation();
    }}
  }}, true);

  const origOpen = window.open;
  window.open = function(url, target, features) {{
    if (isBlockedProtocol(url)) return null;
    return origOpen ? origOpen.call(window, url, target, features) : null;
  }};

  const MINIMAL_CSS = `
    [class*="download-banner"],
    [class*="app-banner"],
    [class*="upsell"],
    [class*="ai-companion-banner"],
    a[href^="zoommtg:"],
    a[href^="zoomus:"],
    iframe[src^="zoommtg:"],
    iframe[src^="zoomus:"] {{
      display: none !important;
    }}
    #roomst-chip {{
      position: fixed;
      top: 8px;
      right: 12px;
      z-index: 2147483647;
      background: rgba(11, 13, 17, 0.82);
      color: #dbeafe;
      border: 1px solid rgba(255, 255, 255, 0.14);
      border-radius: 999px;
      padding: 4px 10px;
      font: 500 11px/1.2 "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif;
      cursor: pointer;
      opacity: 0.38;
      transition: opacity 0.15s ease;
      user-select: none;
    }}
    #roomst-chip:hover {{
      opacity: 0.96;
    }}
  `;

  function applyMinimalStyle(enabled) {{
    let style = document.getElementById('roomst-minimal-css');
    if (enabled) {{
      if (!style && document.head) {{
        style = document.createElement('style');
        style.id = 'roomst-minimal-css';
        style.textContent = MINIMAL_CSS;
        document.head.appendChild(style);
      }}
    }} else if (style) {{
      style.remove();
    }}
  }}

  function ensureChip() {{
    if (!document.body || document.getElementById('roomst-chip')) return;
    const chip = document.createElement('button');
    chip.id = 'roomst-chip';
    chip.type = 'button';
    chip.title = 'Alt+M: alternar Modo Minimalista';
    const syncLabel = () => {{
      chip.textContent = prefs.minimalMode ? 'Roomst · Minimal' : 'Roomst · Estándar';
    }};
    syncLabel();
    chip.addEventListener('click', () => {{
      prefs.minimalMode = !prefs.minimalMode;
      applyMinimalStyle(prefs.minimalMode);
      syncLabel();
    }});
    document.body.appendChild(chip);
  }}

  window.addEventListener('keydown', (e) => {{
    if (e.altKey && (e.key === 'm' || e.key === 'M')) {{
      prefs.minimalMode = !prefs.minimalMode;
      applyMinimalStyle(prefs.minimalMode);
      const chip = document.getElementById('roomst-chip');
      if (chip) {{
        chip.textContent = prefs.minimalMode ? 'Roomst · Minimal' : 'Roomst · Estándar';
      }}
    }}
  }});

  // Low-CPU pre-join helper: throttled and automatically stops after 25s
  let appliedAudioPref = !prefs.muteAudio;
  let appliedVideoPref = !prefs.muteVideo;
  let attempts = 0;

  function applyPreJoinPrefs() {{
    if (prefs.minimalMode) applyMinimalStyle(true);
    ensureChip();

    if (!appliedAudioPref) {{
      const micBtn = document.querySelector('button[aria-label*="Mute" i], button[aria-label*="Silenciar" i]');
      if (micBtn && !/unmute|reactivar/i.test(micBtn.getAttribute('aria-label') || '')) {{
        appliedAudioPref = true;
        micBtn.click();
      }}
    }}
    if (!appliedVideoPref) {{
      const camBtn = document.querySelector('button[aria-label*="Stop Video" i], button[aria-label*="Detener vídeo" i], button[aria-label*="Detener video" i]');
      if (camBtn) {{
        appliedVideoPref = true;
        camBtn.click();
      }}
    }}
  }}

  const boot = () => {{
    applyMinimalStyle(prefs.minimalMode);
    ensureChip();
    const timer = setInterval(() => {{
      attempts += 1;
      applyPreJoinPrefs();
      if ((appliedAudioPref && appliedVideoPref && document.getElementById('roomst-chip')) || attempts >= 50) {{
        clearInterval(timer);
      }}
    }}, 500);
  }};

  if (document.readyState === 'loading') {{
    document.addEventListener('DOMContentLoaded', boot, {{ once: true }});
  }} else {{
    boot();
  }}
}})();"#,
        minimal = minimal,
        mute_audio = mute_audio,
        mute_video = mute_video,
    )
}

#[tauri::command]
async fn open_meeting_window(
    app: AppHandle,
    options: MeetingWindowOptions,
) -> Result<(), String> {
    let parsed = Url::parse(&options.url).map_err(|e| format!("URL inválida: {e}"))?;
    if parsed.scheme() != "https" {
        return Err("Solo se permiten URLs HTTPS de Zoom.".into());
    }
    let host = parsed.host_str().unwrap_or_default();
    if !is_allowed_zoom_host(host) {
        return Err(format!("Dominio no permitido para reuniones: {host}"));
    }

    if let Some(existing) = app.get_webview_window("meeting") {
        let _ = existing.close();
    }

    let init_script = build_meeting_init_script(&options);
    let app_handle = app.clone();

    let window = WebviewWindowBuilder::new(&app, "meeting", WebviewUrl::External(parsed))
        .title(&options.title)
        .inner_size(1160.0, 740.0)
        .min_inner_size(760.0, 520.0)
        .center()
        .initialization_script(&init_script)
        .on_navigation(|nav_url| {
            let scheme = nav_url.scheme();
            if scheme == "zoommtg" || scheme == "zoomus" || scheme == "intent" {
                return false;
            }
            scheme == "https" || scheme == "about" || scheme == "blob" || scheme == "data"
        })
        .build()
        .map_err(|e| format!("Error creando ventana de reunión: {e}"))?;

    let _ = window.set_focus();

    window.on_window_event(move |event| {
        if let WindowEvent::Destroyed = event {
            let _ = app_handle.emit("meeting-window-closed", ());
        }
    });

    Ok(())
}

#[tauri::command]
async fn focus_meeting_window(app: AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("meeting") {
        let _ = win.unminimize();
        win.set_focus().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
async fn close_meeting_window(app: AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("meeting") {
        win.close().map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
async fn is_meeting_window_open(app: AppHandle) -> Result<bool, String> {
    Ok(app.get_webview_window("meeting").is_some())
}

#[tauri::command]
async fn reset_webview_permissions(app: AppHandle) -> Result<String, String> {
    let data_dir = app
        .path()
        .app_local_data_dir()
        .map_err(|e| format!("No se pudo localizar app_local_data_dir: {e}"))?;
    let prefs_path = data_dir.join("EBWebView").join("Default").join("Preferences");

    if !prefs_path.exists() {
        return Ok("No había permisos bloqueados guardados todavía.".into());
    }

    let raw = fs::read_to_string(&prefs_path)
        .map_err(|e| format!("No se pudo leer Preferences de WebView2: {e}"))?;
    let mut json: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|e| format!("Formato inesperado en Preferences de WebView2: {e}"))?;

    if let Some(exceptions) = json
        .pointer_mut("/profile/content_settings/exceptions")
        .and_then(|v| v.as_object_mut())
    {
        exceptions.remove("media_stream_mic");
        exceptions.remove("media_stream_camera");
    }

    let updated = serde_json::to_string(&json)
        .map_err(|e| format!("Error serializando Preferences: {e}"))?;
    fs::write(&prefs_path, updated)
        .map_err(|e| format!("No se pudo guardar Preferences (cierra la reunión activa primero): {e}"))?;

    Ok("Permisos de cámara y micrófono reseteados.".into())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let startup_settings = load_engine_settings_from_path(engine_settings_path_early());
    let active_flags = build_webview2_args(&startup_settings);

    #[cfg(windows)]
    {
        if active_flags.is_empty() {
            std::env::remove_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS");
        } else {
            std::env::set_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", &active_flags);
        }
    }

    let initial_url = extract_zoom_arg(std::env::args().skip(1));

    tauri::Builder::default()
        .manage(PendingLaunchUrl(Mutex::new(initial_url)))
        .manage(EngineRuntimeState {
            active: startup_settings.clone(),
            saved: Mutex::new(startup_settings),
            active_flags,
        })
        .plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            if let Some(zoom_url) = extract_zoom_arg(args.iter().skip(1)) {
                if let Some(state) = app.try_state::<PendingLaunchUrl>() {
                    if let Ok(mut guard) = state.0.lock() {
                        *guard = Some(zoom_url);
                    }
                }
                let _ = app.emit("incoming-zoom-link", ());
            } else if let Some(win) = app
                .get_webview_window("meeting")
                .or_else(|| app.get_webview_window("main"))
            {
                let _ = win.unminimize();
                let _ = win.set_focus();
            }
        }))
        .invoke_handler(tauri::generate_handler![
            open_meeting_window,
            focus_meeting_window,
            close_meeting_window,
            is_meeting_window_open,
            reset_webview_permissions,
            get_zoom_protocol_status,
            set_zoom_protocol_handler,
            get_engine_settings,
            set_engine_settings,
            restart_app,
            take_pending_launch_url
        ])
        .run(tauri::generate_context!())
        .expect("error while running Roomst");
}

#[cfg(test)]
mod tests {
    use super::{build_webview2_args, extract_zoom_arg, is_allowed_zoom_host, EngineSettings};

    #[test]
    fn builds_expected_webview2_flags() {
        let all_on = build_webview2_args(&EngineSettings::default());
        assert!(all_on.contains("--disable-background-timer-throttling"));
        assert!(all_on.contains("--disable-features=CalculateNativeWinOcclusion"));
        assert!(all_on.contains("--enable-gpu-rasterization"));
        assert!(all_on.contains("--enable-features=WebRtcHwH264Encoding"));

        let only_occlusion = build_webview2_args(&EngineSettings {
            prevent_occlusion_throttle: true,
            hardware_video_accel: false,
        });
        assert!(only_occlusion.contains("--disable-backgrounding-occluded-windows"));
        assert!(!only_occlusion.contains("--enable-gpu-rasterization"));

        let all_off = build_webview2_args(&EngineSettings {
            prevent_occlusion_throttle: false,
            hardware_video_accel: false,
        });
        assert!(all_off.is_empty());
    }

    #[test]
    fn extracts_zoommtg_and_url_flag() {
        assert_eq!(
            extract_zoom_arg(["zoommtg://zoom.us/join?confno=81234567890&pwd=abc"]),
            Some("zoommtg://zoom.us/join?confno=81234567890&pwd=abc".to_string())
        );
        assert_eq!(
            extract_zoom_arg(["--url=zoomus://zoom.us/join?confno=9988776655"]),
            Some("zoomus://zoom.us/join?confno=9988776655".to_string())
        );
        assert_eq!(
            extract_zoom_arg(["https://us02web.zoom.us/j/81234567890?pwd=xyz"]),
            Some("https://us02web.zoom.us/j/81234567890?pwd=xyz".to_string())
        );
    }

    #[test]
    fn ignores_non_zoom_args() {
        assert_eq!(extract_zoom_arg(["--foo", "https://example.com/j/1234567890"]), None);
        assert!(!is_allowed_zoom_host("notzoom.us"));
        assert!(is_allowed_zoom_host("us06web.zoom.us"));
    }
}
