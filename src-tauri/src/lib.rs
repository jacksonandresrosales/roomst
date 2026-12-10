use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use url::Url;

#[cfg(windows)]
use winreg::{enums::HKEY_CURRENT_USER, RegKey};
#[cfg(windows)]
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
    COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
};
#[cfg(windows)]
use windows_core::Interface;

const PROTOCOL_SCHEMES: [&str; 2] = ["zoommtg", "zoomus"];
const APP_IDENTIFIER: &str = "com.roomst.zoomlight";
const MAX_LOOP_BASE64_LEN: usize = 20 * 1024 * 1024;
const MAX_BLUR_ASSET_BYTES: usize = 32 * 1024 * 1024;
const BLUR_ASSET_NAMES: [&str; 3] = [
    "vision_wasm_internal.js",
    "vision_wasm_internal.wasm",
    "selfie_segmenter.tflite",
];

struct PendingLaunchUrl(Mutex<Option<String>>);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredCameraLoop {
    mime_type: String,
    data_base64: String,
    size_bytes: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredCameraLoopMeta {
    mime_type: String,
    size_bytes: usize,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CameraLoopInfo {
    pub has_loop: bool,
    pub mime_type: Option<String>,
    pub size_bytes: usize,
    pub data_url: Option<String>,
}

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
    pub preferred_camera_id: Option<String>,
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
    let mut args: Vec<String> = vec![
        "--disable-background-networking".into(),
        "--disable-component-update".into(),
        "--disable-domain-reliability".into(),
        "--no-pings".into(),
    ];
    let mut disabled_features: Vec<&'static str> = vec![
        "Translate",
        "AutofillServerCommunication",
        "OptimizationHints",
    ];
    if settings.prevent_occlusion_throttle {
        args.push("--disable-background-timer-throttling".into());
        args.push("--disable-renderer-backgrounding".into());
        args.push("--disable-backgrounding-occluded-windows".into());
        disabled_features.push("CalculateNativeWinOcclusion");
    }
    args.push(format!("--disable-features={}", disabled_features.join(",")));
    if settings.hardware_video_accel {
        args.push("--enable-gpu-rasterization".into());
        args.push("--enable-features=WebRtcHwH264Encoding".into());
    }
    args.join(" ")
}

#[cfg(windows)]
fn set_window_memory_target_low(window: &tauri::WebviewWindow, low: bool) {
    let level = if low {
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
    } else {
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
    };
    let _ = window.with_webview(move |webview| unsafe {
        if let Ok(core) = webview.controller().CoreWebView2() {
            if let Ok(core19) = core.cast::<ICoreWebView2_19>() {
                let _ = core19.SetMemoryUsageTargetLevel(level);
            }
        }
    });
}

#[cfg(not(windows))]
fn set_window_memory_target_low(_window: &tauri::WebviewWindow, _low: bool) {}

#[tauri::command]
fn set_launcher_memory_mode(app: AppHandle, high_perf: bool) {
    if let Some(win) = app.get_webview_window("main") {
        set_window_memory_target_low(&win, !high_perf);
    }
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

fn camera_loop_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_local_data_dir()
        .map_err(|e| format!("No se pudo localizar app_local_data_dir: {e}"))?;
    Ok(dir.join("camera_loop.json"))
}

fn camera_loop_meta_path(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_local_data_dir()
        .map_err(|e| format!("No se pudo localizar app_local_data_dir: {e}"))?;
    Ok(dir.join("camera_loop_meta.json"))
}

fn load_stored_camera_loop(app: &AppHandle) -> Option<StoredCameraLoop> {
    let path = camera_loop_path(app).ok()?;
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str::<StoredCameraLoop>(&raw).ok()
}

fn load_stored_camera_loop_meta(app: &AppHandle) -> Option<StoredCameraLoopMeta> {
    let loop_path = camera_loop_path(app).ok()?;
    if !loop_path.is_file() {
        return None;
    }
    if let Ok(meta_path) = camera_loop_meta_path(app) {
        if let Ok(raw) = fs::read_to_string(&meta_path) {
            if let Ok(meta) = serde_json::from_str::<StoredCameraLoopMeta>(&raw) {
                if is_allowed_loop_mime(&meta.mime_type) && meta.size_bytes > 0 {
                    return Some(meta);
                }
            }
        }
    }
    // One-time migration for existing camera_loop.json files without sidecar metadata
    let stored = load_stored_camera_loop(app)?;
    if !is_allowed_loop_mime(&stored.mime_type) || stored.data_base64.is_empty() {
        return None;
    }
    let meta = StoredCameraLoopMeta {
        mime_type: stored.mime_type,
        size_bytes: stored.size_bytes,
    };
    if let Ok(meta_path) = camera_loop_meta_path(app) {
        if let Ok(serialized) = serde_json::to_string(&meta) {
            let _ = fs::write(meta_path, serialized);
        }
    }
    Some(meta)
}

fn decode_base64_standard(input: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity((input.len() / 4) * 3);
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;

    for b in input.bytes() {
        if b.is_ascii_whitespace() {
            continue;
        }
        if b == b'=' {
            break;
        }
        let val = match b {
            b'A'..=b'Z' => (b - b'A') as u32,
            b'a'..=b'z' => (b - b'a' + 26) as u32,
            b'0'..=b'9' => (b - b'0' + 52) as u32,
            b'+' => 62,
            b'/' => 63,
            _ => return Err("Base64 inválido.".into()),
        };
        buf = (buf << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

fn is_allowed_loop_mime(mime: &str) -> bool {
    matches!(mime.trim(), "video/webm" | "image/gif" | "image/webp")
}

#[tauri::command]
fn get_camera_loop_info(app: AppHandle, include_data: Option<bool>) -> CameraLoopInfo {
    if !include_data.unwrap_or(false) {
        return match load_stored_camera_loop_meta(&app) {
            Some(meta) => CameraLoopInfo {
                has_loop: true,
                mime_type: Some(meta.mime_type),
                size_bytes: meta.size_bytes,
                data_url: None,
            },
            None => CameraLoopInfo {
                has_loop: false,
                mime_type: None,
                size_bytes: 0,
                data_url: None,
            },
        };
    }

    match load_stored_camera_loop(&app) {
        Some(stored) if is_allowed_loop_mime(&stored.mime_type) && !stored.data_base64.is_empty() => {
            let data_url = format!("data:{};base64,{}", stored.mime_type, stored.data_base64);
            CameraLoopInfo {
                has_loop: true,
                mime_type: Some(stored.mime_type),
                size_bytes: stored.size_bytes,
                data_url: Some(data_url),
            }
        }
        _ => CameraLoopInfo {
            has_loop: false,
            mime_type: None,
            size_bytes: 0,
            data_url: None,
        },
    }
}

#[tauri::command]
fn save_camera_loop(
    app: AppHandle,
    mime_type: String,
    data_base64: String,
    size_bytes: usize,
) -> Result<CameraLoopInfo, String> {
    let mime = mime_type.trim().to_string();
    if !is_allowed_loop_mime(&mime) {
        return Err("Solo se admiten archivos WebM (.webm), GIF (.gif) o WebP (.webp).".into());
    }
    let clean_b64 = data_base64.trim().to_string();
    if clean_b64.is_empty() || clean_b64.len() > MAX_LOOP_BASE64_LEN {
        return Err("El archivo de loop está vacío o supera el límite de 15 MB.".into());
    }
    if !clean_b64
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/' || b == b'=')
    {
        return Err("Datos Base64 inválidos para el loop.".into());
    }

    let path = camera_loop_path(&app)?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("No se pudo crear carpeta para el loop: {e}"))?;
    }

    let payload = StoredCameraLoop {
        mime_type: mime.clone(),
        data_base64: clean_b64.clone(),
        size_bytes,
    };
    let serialized = serde_json::to_string(&payload)
        .map_err(|e| format!("Error serializando loop de cámara: {e}"))?;
    fs::write(&path, serialized).map_err(|e| format!("Error guardando loop: {e}"))?;

    if let Ok(meta_path) = camera_loop_meta_path(&app) {
        let meta = StoredCameraLoopMeta {
            mime_type: mime.clone(),
            size_bytes,
        };
        if let Ok(meta_json) = serde_json::to_string(&meta) {
            let _ = fs::write(meta_path, meta_json);
        }
    }

    Ok(CameraLoopInfo {
        has_loop: true,
        mime_type: Some(mime.clone()),
        size_bytes,
        data_url: Some(format!("data:{mime};base64,{clean_b64}")),
    })
}

#[tauri::command]
fn clear_camera_loop(app: AppHandle) -> Result<CameraLoopInfo, String> {
    let path = camera_loop_path(&app)?;
    if path.exists() {
        fs::remove_file(&path).map_err(|e| format!("No se pudo eliminar el loop: {e}"))?;
    }
    if let Ok(meta_path) = camera_loop_meta_path(&app) {
        if meta_path.exists() {
            let _ = fs::remove_file(meta_path);
        }
    }
    Ok(CameraLoopInfo {
        has_loop: false,
        mime_type: None,
        size_bytes: 0,
        data_url: None,
    })
}

#[tauri::command]
fn export_saved_camera_loop(app: AppHandle, filename: String) -> Result<String, String> {
    let stored = load_stored_camera_loop(&app)
        .ok_or_else(|| "No hay ningún loop guardado para exportar.".to_string())?;
    let bytes = decode_base64_standard(&stored.data_base64)?;
    export_camera_loop_file(app, bytes, filename)
}

#[tauri::command]
fn export_camera_loop_file(app: AppHandle, bytes: Vec<u8>, filename: String) -> Result<String, String> {
    let safe_name: String = filename
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_' || *c == '.')
        .collect();

    let is_webm = bytes.len() >= 4 && &bytes[..4] == b"\x1a\x45\xdf\xa3";
    let is_gif = bytes.len() >= 6 && &bytes[..4] == b"GIF8";
    if !is_webm && !is_gif {
        return Err("El archivo no tiene cabecera WebM ni GIF válida.".into());
    }

    let expected_ext = if is_webm { ".webm" } else { ".gif" };
    let final_name = if safe_name.ends_with(expected_ext) && safe_name.len() > expected_ext.len() {
        safe_name
    } else {
        format!("roomst-loop{expected_ext}")
    };

    let target_dir = app
        .path()
        .download_dir()
        .or_else(|_| app.path().desktop_dir())
        .map_err(|e| format!("No se encontró carpeta Descargas/Escritorio: {e}"))?;
    fs::create_dir_all(&target_dir)
        .map_err(|e| format!("No se pudo acceder a la carpeta destino: {e}"))?;

    let target_path = target_dir.join(final_name);
    fs::write(&target_path, bytes)
        .map_err(|e| format!("Error guardando el archivo: {e}"))?;
    Ok(target_path.to_string_lossy().into_owned())
}

fn is_allowed_blur_asset(name: &str) -> bool {
    BLUR_ASSET_NAMES.contains(&name)
}

fn blur_assets_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_local_data_dir()
        .map_err(|e| format!("No se pudo localizar app_local_data_dir: {e}"))?;
    Ok(dir.join("blur_assets"))
}

#[tauri::command]
fn has_blur_assets(app: AppHandle) -> bool {
    let Ok(dir) = blur_assets_dir(&app) else {
        return false;
    };
    BLUR_ASSET_NAMES
        .iter()
        .all(|name| dir.join(name).is_file())
}

#[tauri::command]
fn get_blur_asset(app: AppHandle, name: String) -> Result<tauri::ipc::Response, String> {
    if !is_allowed_blur_asset(&name) {
        return Err("Recurso de blur no permitido.".into());
    }
    let path = blur_assets_dir(&app)?.join(&name);
    let bytes = fs::read(&path)
        .map_err(|e| format!("No se pudo leer el recurso de blur {name}: {e}"))?;
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
fn save_blur_asset(app: AppHandle, request: tauri::ipc::Request<'_>) -> Result<(), String> {
    let name = request
        .headers()
        .get("x-asset-name")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.trim().to_string())
        .ok_or_else(|| "Falta cabecera x-asset-name.".to_string())?;
    if !is_allowed_blur_asset(&name) {
        return Err("Nombre de recurso de blur inválido.".into());
    }

    let owned_bytes: Vec<u8>;
    let bytes: &[u8] = match request.body() {
        tauri::ipc::InvokeBody::Raw(raw) => raw.as_slice(),
        tauri::ipc::InvokeBody::Json(serde_json::Value::Array(arr)) => {
            let mut parsed = Vec::with_capacity(arr.len());
            for val in arr {
                let n = val
                    .as_u64()
                    .and_then(|v| u8::try_from(v).ok())
                    .ok_or_else(|| "Byte inválido en recurso de blur.".to_string())?;
                parsed.push(n);
            }
            owned_bytes = parsed;
            owned_bytes.as_slice()
        }
        tauri::ipc::InvokeBody::Json(_) => {
            return Err("Formato inesperado para recurso de blur.".into());
        }
    };
    if bytes.is_empty() || bytes.len() > MAX_BLUR_ASSET_BYTES {
        return Err("Tamaño de recurso de blur fuera de rango.".into());
    }

    let dir = blur_assets_dir(&app)?;
    fs::create_dir_all(&dir)
        .map_err(|e| format!("No se pudo crear carpeta blur_assets: {e}"))?;
    fs::write(dir.join(&name), bytes)
        .map_err(|e| format!("No se pudo guardar {name}: {e}"))?;
    Ok(())
}

#[tauri::command]
fn take_pending_launch_url(state: State<'_, PendingLaunchUrl>) -> Option<String> {
    state.0.lock().ok().and_then(|mut guard| guard.take())
}

fn build_meeting_init_script(
    options: &MeetingWindowOptions,
    default_loop: Option<&StoredCameraLoop>,
) -> String {
    let minimal = if options.minimal_mode { "true" } else { "false" };
    let mute_audio = if options.mute_audio { "true" } else { "false" };
    let mute_video = if options.mute_video { "true" } else { "false" };
    let preferred_cam_json = serde_json::to_string(&options.preferred_camera_id)
        .unwrap_or_else(|_| "null".to_string());
    let loop_json = default_loop
        .and_then(|l| {
            serde_json::to_string(&serde_json::json!({
                "mimeType": l.mime_type,
                "base64": l.data_base64,
            }))
            .ok()
        })
        .unwrap_or_else(|| "null".to_string());

    format!(
        r#"(() => {{
  if (window.__ROOMST_INIT__) return;
  window.__ROOMST_INIT__ = true;
  const prefs = {{
    minimalMode: {minimal},
    muteAudio: {mute_audio},
    muteVideo: {mute_video},
    preferredCameraId: {preferred_cam_json}
  }};
  const DEFAULT_LOOP = {loop_json};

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

  // --- Virtual Camera (Live / Freeze / Infinite HD WebM or GIF Loop) ---
  const cam = {{
    mode: 'live', // 'live' | 'freeze' | 'gif'
    active: false,
    width: 640,
    height: 360,
    realTrack: null,
    realVideo: null,
    canvas: null,
    ctx: null,
    frozenCanvas: null,
    frozenCtx: null,
    timerId: null,
    loopVideo: null,
    loopVideoUrl: null,
    gifFrames: [],
    gifStreamDecoder: null,
    gifStreamCount: 0,
    gifIndex: 0,
    gifSourceKey: null
  }};

  function base64ToUint8(b64) {{
    const bin = atob(b64);
    const out = new Uint8Array(bin.length);
    for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
    return out;
  }}

  function clearGifCache() {{
    for (const f of cam.gifFrames) {{
      try {{ f.bitmap.close(); }} catch {{}}
    }}
    cam.gifFrames = [];
    if (cam.gifStreamDecoder) {{
      try {{ cam.gifStreamDecoder.close(); }} catch {{}}
      cam.gifStreamDecoder = null;
    }}
    cam.gifStreamCount = 0;
    cam.gifIndex = 0;
    if (cam.loopVideo) {{
      try {{ cam.loopVideo.pause(); cam.loopVideo.removeAttribute('src'); cam.loopVideo.load(); }} catch {{}}
    }}
    if (cam.loopVideoUrl) {{
      try {{ URL.revokeObjectURL(cam.loopVideoUrl); }} catch {{}}
      cam.loopVideoUrl = null;
    }}
  }}

  async function loadAnimatedData(bytes, mimeType, sourceKey) {{
    clearGifCache();
    if (mimeType && mimeType.startsWith('video/')) {{
      if (!cam.loopVideo) {{
        cam.loopVideo = document.createElement('video');
        cam.loopVideo.muted = true;
        cam.loopVideo.loop = true;
        cam.loopVideo.playsInline = true;
        cam.loopVideo.autoplay = true;
      }}
      const url = URL.createObjectURL(new Blob([bytes], {{ type: mimeType }}));
      cam.loopVideoUrl = url;
      cam.loopVideo.src = url;
      await new Promise((resolve, reject) => {{
        const onReady = () => {{ cleanup(); resolve(); }};
        const onErr = () => {{ cleanup(); reject(new Error('No se pudo cargar el video loop.')); }};
        const cleanup = () => {{
          cam.loopVideo.removeEventListener('loadeddata', onReady);
          cam.loopVideo.removeEventListener('error', onErr);
        }};
        cam.loopVideo.addEventListener('loadeddata', onReady);
        cam.loopVideo.addEventListener('error', onErr);
      }});
      await cam.loopVideo.play().catch(() => {{}});
      cam.gifSourceKey = sourceKey;
      return;
    }}

    if (typeof ImageDecoder === 'undefined') {{
      throw new Error('ImageDecoder no disponible en este WebView2.');
    }}
    const decoder = new ImageDecoder({{ data: bytes, type: mimeType }});
    await decoder.tracks.ready;
    const track = decoder.tracks.selectedTrack;
    const count = Math.max(1, track ? track.frameCount : 1);

    if (count <= 90) {{
      const frames = [];
      for (let i = 0; i < count; i++) {{
        const res = await decoder.decode({{ frameIndex: i }});
        const vf = res.image;
        const delayMs = Math.max(25, Math.round((vf.duration || 80000) / 1000));
        const bitmap = await createImageBitmap(vf);
        vf.close();
        frames.push({{ bitmap, delayMs }});
      }}
      decoder.close();
      cam.gifFrames = frames;
    }} else {{
      cam.gifStreamDecoder = decoder;
      cam.gifStreamCount = count;
    }}
    cam.gifIndex = 0;
    cam.gifSourceKey = sourceKey;
  }}

  function drawCover(ctx, source, sw, sh, dw, dh) {{
    if (!sw || !sh) return;
    const scale = Math.max(dw / sw, dh / sh);
    const rw = sw * scale;
    const rh = sh * scale;
    const dx = (dw - rw) * 0.5;
    const dy = (dh - rh) * 0.5;
    ctx.drawImage(source, dx, dy, rw, rh);
  }}

  function stopDrawLoop() {{
    if (cam.timerId !== null) {{
      clearTimeout(cam.timerId);
      cam.timerId = null;
    }}
  }}

  function captureFreezeSnapshot() {{
    if (!cam.canvas) return;
    if (!cam.frozenCanvas) {{
      cam.frozenCanvas = document.createElement('canvas');
      cam.frozenCtx = cam.frozenCanvas.getContext('2d', {{ alpha: false }});
    }}
    cam.frozenCanvas.width = cam.width;
    cam.frozenCanvas.height = cam.height;
    if (cam.mode === 'live' && cam.realVideo && cam.realVideo.readyState >= 2) {{
      drawCover(cam.frozenCtx, cam.realVideo, cam.realVideo.videoWidth || cam.width, cam.realVideo.videoHeight || cam.height, cam.width, cam.height);
    }} else {{
      cam.frozenCtx.drawImage(cam.canvas, 0, 0, cam.width, cam.height);
    }}
  }}

  async function renderTick() {{
    cam.timerId = null;
    if (!cam.active || !cam.ctx) return;
    let nextMs = 41;

    if (cam.mode === 'live') {{
      if (cam.realVideo && cam.realVideo.readyState >= 2) {{
        drawCover(
          cam.ctx,
          cam.realVideo,
          cam.realVideo.videoWidth || cam.width,
          cam.realVideo.videoHeight || cam.height,
          cam.width,
          cam.height
        );
      }}
      nextMs = 41;
    }} else if (cam.mode === 'freeze') {{
      if (cam.frozenCanvas) {{
        cam.ctx.drawImage(cam.frozenCanvas, 0, 0, cam.width, cam.height);
      }}
      nextMs = 500;
    }} else if (cam.mode === 'gif') {{
      if (cam.loopVideo && cam.loopVideoUrl) {{
        if (cam.loopVideo.paused) {{
          void cam.loopVideo.play().catch(() => {{}});
        }}
        if (cam.loopVideo.readyState >= 2) {{
          drawCover(
            cam.ctx,
            cam.loopVideo,
            cam.loopVideo.videoWidth || cam.width,
            cam.loopVideo.videoHeight || cam.height,
            cam.width,
            cam.height
          );
        }}
        nextMs = 41;
      }} else if (cam.gifFrames.length > 0) {{
        const frame = cam.gifFrames[cam.gifIndex % cam.gifFrames.length];
        drawCover(cam.ctx, frame.bitmap, frame.bitmap.width, frame.bitmap.height, cam.width, cam.height);
        cam.gifIndex = (cam.gifIndex + 1) % cam.gifFrames.length;
        nextMs = frame.delayMs;
      }} else if (cam.gifStreamDecoder && cam.gifStreamCount > 0) {{
        try {{
          const res = await cam.gifStreamDecoder.decode({{ frameIndex: cam.gifIndex % cam.gifStreamCount }});
          const vf = res.image;
          drawCover(cam.ctx, vf, vf.displayWidth || vf.codedWidth, vf.displayHeight || vf.codedHeight, cam.width, cam.height);
          nextMs = Math.max(25, Math.round((vf.duration || 80000) / 1000));
          vf.close();
          cam.gifIndex = (cam.gifIndex + 1) % cam.gifStreamCount;
        }} catch {{
          nextMs = 120;
        }}
      }}
    }}

    if (cam.active) {{
      cam.timerId = setTimeout(renderTick, nextMs);
    }}
  }}

  function startDrawLoop() {{
    stopDrawLoop();
    if (cam.mode !== 'gif' && cam.loopVideo && !cam.loopVideo.paused) {{
      try {{ cam.loopVideo.pause(); }} catch {{}}
    }}
    if (cam.active) {{
      void renderTick();
    }}
  }}

  function ensureGifFileInput() {{
    let input = document.getElementById('roomst-gif-picker');
    if (input) return input;
    input = document.createElement('input');
    input.id = 'roomst-gif-picker';
    input.type = 'file';
    input.accept = 'video/webm,image/gif,image/webp';
    input.style.display = 'none';
    input.addEventListener('change', async () => {{
      const file = input.files && input.files[0];
      input.value = '';
      if (!file) return;
      try {{
        const buf = await file.arrayBuffer();
        const lower = file.name.toLowerCase();
        const mime = file.type || (lower.endsWith('.webm') ? 'video/webm' : lower.endsWith('.webp') ? 'image/webp' : 'image/gif');
        await loadAnimatedData(new Uint8Array(buf), mime, 'file:' + file.name);
        cam.mode = 'gif';
        syncToolbar();
        startDrawLoop();
      }} catch (err) {{
        console.warn('Roomst loop load failed:', err);
      }}
    }});
    (document.body || document.documentElement).appendChild(input);
    return input;
  }}

  async function ensureDefaultGifLoaded() {{
    if (cam.loopVideoUrl || cam.gifFrames.length > 0 || cam.gifStreamDecoder) return true;
    if (!DEFAULT_LOOP || !DEFAULT_LOOP.base64) return false;
    try {{
      await loadAnimatedData(base64ToUint8(DEFAULT_LOOP.base64), DEFAULT_LOOP.mimeType, 'default');
      return true;
    }} catch (err) {{
      console.warn('Roomst default loop failed:', err);
      return false;
    }}
  }}

  function toggleFreeze() {{
    if (cam.mode === 'freeze') {{
      cam.mode = 'live';
    }} else {{
      captureFreezeSnapshot();
      cam.mode = 'freeze';
    }}
    syncToolbar();
    startDrawLoop();
  }}

  async function toggleGifMode() {{
    if (cam.mode === 'gif') {{
      cam.mode = 'live';
      syncToolbar();
      startDrawLoop();
      return;
    }}
    const ready = await ensureDefaultGifLoaded();
    if (!ready) {{
      ensureGifFileInput().click();
      return;
    }}
    cam.mode = 'gif';
    syncToolbar();
    startDrawLoop();
  }}

  if (navigator.mediaDevices && typeof navigator.mediaDevices.getUserMedia === 'function') {{
    const origGetUserMedia = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);
    navigator.mediaDevices.getUserMedia = async function(constraints) {{
      if (!constraints || !constraints.video) {{
        return origGetUserMedia(constraints);
      }}

      let finalConstraints = constraints;
      if (prefs.preferredCameraId) {{
        const v = constraints.video;
        const hasDeviceId = typeof v === 'object' && v !== null && 'deviceId' in v && v.deviceId;
        if (!hasDeviceId) {{
          finalConstraints = {{
            ...constraints,
            video: typeof v === 'object' && v !== null
              ? {{ ...v, deviceId: {{ ideal: prefs.preferredCameraId }} }}
              : {{ deviceId: {{ ideal: prefs.preferredCameraId }} }}
          }};
        }}
      }}

      const realStream = await origGetUserMedia(finalConstraints);
      const realTrack = realStream.getVideoTracks()[0];
      if (!realTrack) return realStream;

      stopDrawLoop();
      if (cam.realTrack && cam.realTrack !== realTrack) {{
        try {{ cam.realTrack.stop(); }} catch {{}}
      }}

      const settings = typeof realTrack.getSettings === 'function' ? realTrack.getSettings() : {{}};
      const rawW = Number(settings.width) || 640;
      const rawH = Number(settings.height) || 360;
      const scale = Math.min(1, 1280 / rawW, 720 / rawH);
      cam.width = Math.max(160, Math.round(rawW * scale));
      cam.height = Math.max(90, Math.round(rawH * scale));

      if (!cam.canvas) {{
        cam.canvas = document.createElement('canvas');
        cam.ctx = cam.canvas.getContext('2d', {{ alpha: false, desynchronized: true }});
      }}
      cam.canvas.width = cam.width;
      cam.canvas.height = cam.height;

      if (!cam.realVideo) {{
        cam.realVideo = document.createElement('video');
        cam.realVideo.muted = true;
        cam.realVideo.playsInline = true;
        cam.realVideo.autoplay = true;
      }}
      cam.realVideo.srcObject = new MediaStream([realTrack]);
      await cam.realVideo.play().catch(() => {{}});

      // Draw initial frame synchronously so Zoom never gets a blank track
      if (cam.mode === 'live' && cam.realVideo.readyState >= 2) {{
        drawCover(cam.ctx, cam.realVideo, cam.realVideo.videoWidth || cam.width, cam.realVideo.videoHeight || cam.height, cam.width, cam.height);
      }} else if (cam.mode === 'gif') {{
        await ensureDefaultGifLoaded();
      }}

      const synthStream = cam.canvas.captureStream(24);
      const synthTrack = synthStream.getVideoTracks()[0];
      if (!synthTrack) return realStream;

      cam.realTrack = realTrack;
      cam.active = true;

      try {{
        Object.defineProperty(synthTrack, 'label', {{
          value: realTrack.label || 'Roomst Virtual Camera',
          configurable: true
        }});
      }} catch {{}}

      synthTrack.getSettings = () => ({{
        ...settings,
        width: cam.width,
        height: cam.height,
        frameRate: 24
      }});
      if (typeof realTrack.getCapabilities === 'function') {{
        synthTrack.getCapabilities = () => realTrack.getCapabilities();
      }}

      const origStop = synthTrack.stop.bind(synthTrack);
      synthTrack.stop = () => {{
        if (cam.realTrack === realTrack) {{
          cam.active = false;
          stopDrawLoop();
          cam.realTrack = null;
          if (cam.realVideo) cam.realVideo.srcObject = null;
        }}
        try {{ realTrack.stop(); }} catch {{}}
        syncToolbar();
        return origStop();
      }};

      realTrack.addEventListener('ended', () => {{
        if (cam.realTrack === realTrack) {{
          cam.active = false;
          stopDrawLoop();
          cam.realTrack = null;
          syncToolbar();
        }}
      }}, {{ once: true }});

      if (cam.mode === 'freeze' && !cam.frozenCanvas) {{
        captureFreezeSnapshot();
      }}
      syncToolbar();
      startDrawLoop();

      const out = new MediaStream([synthTrack]);
      for (const audioTrack of realStream.getAudioTracks()) {{
        out.addTrack(audioTrack);
      }}
      return out;
    }};
  }}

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
    #roomst-bar {{
      position: fixed;
      top: 8px;
      left: 50%;
      transform: translateX(-50%);
      z-index: 2147483647;
      display: inline-flex;
      align-items: center;
      gap: 4px;
      background: rgba(11, 13, 17, 0.88);
      border: 1px solid rgba(255, 255, 255, 0.14);
      border-radius: 999px;
      padding: 4px 6px;
      opacity: 0.48;
      transition: opacity 0.15s ease;
      user-select: none;
      white-space: nowrap;
    }}
    #roomst-bar[data-cam-mode="freeze"],
    #roomst-bar[data-cam-mode="gif"] {{
      opacity: 0.94;
      border-color: rgba(45, 127, 249, 0.6);
    }}
    #roomst-bar:hover {{
      opacity: 0.99;
    }}
    #roomst-bar button {{
      border: none;
      background: transparent;
      color: #dbeafe;
      border-radius: 999px;
      padding: 5px 10px;
      font: 500 12px/1.2 "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif;
      cursor: pointer;
      white-space: nowrap;
    }}
    #roomst-bar button:hover {{
      background: rgba(255, 255, 255, 0.12);
    }}
    #roomst-bar button[data-active="true"] {{
      background: #2d7ff9;
      color: #ffffff;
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

  function syncToolbar() {{
    const bar = document.getElementById('roomst-bar');
    if (!bar) return;
    bar.setAttribute('data-cam-mode', cam.mode);
    const minBtn = document.getElementById('roomst-btn-min');
    const frzBtn = document.getElementById('roomst-btn-freeze');
    const gifBtn = document.getElementById('roomst-btn-gif');
    if (minBtn) {{
      minBtn.textContent = prefs.minimalMode ? 'Minimal' : 'Estándar';
      minBtn.setAttribute('data-active', String(prefs.minimalMode));
    }}
    if (frzBtn) {{
      frzBtn.textContent = cam.mode === 'freeze' ? '❄️ Congelada' : '❄️ Congelar';
      frzBtn.setAttribute('data-active', String(cam.mode === 'freeze'));
    }}
    if (gifBtn) {{
      gifBtn.textContent = cam.mode === 'gif' ? '🎞️ Loop ON' : '🎞️ Loop';
      gifBtn.setAttribute('data-active', String(cam.mode === 'gif'));
    }}
  }}

  function ensureToolbar() {{
    if (!document.body || document.getElementById('roomst-bar')) return;
    const bar = document.createElement('div');
    bar.id = 'roomst-bar';

    const minBtn = document.createElement('button');
    minBtn.id = 'roomst-btn-min';
    minBtn.type = 'button';
    minBtn.title = 'Alt+M: alternar Vista limpia';
    minBtn.addEventListener('click', () => {{
      prefs.minimalMode = !prefs.minimalMode;
      applyMinimalStyle(prefs.minimalMode);
      syncToolbar();
    }});

    const frzBtn = document.createElement('button');
    frzBtn.id = 'roomst-btn-freeze';
    frzBtn.type = 'button';
    frzBtn.title = 'Alt+F: congelar / descongelar cámara';
    frzBtn.addEventListener('click', toggleFreeze);

    const gifBtn = document.createElement('button');
    gifBtn.id = 'roomst-btn-gif';
    gifBtn.type = 'button';
    gifBtn.title = 'Alt+G: activar / quitar GIF en bucle';
    gifBtn.addEventListener('click', () => {{ void toggleGifMode(); }});

    const pickBtn = document.createElement('button');
    pickBtn.id = 'roomst-btn-pick';
    pickBtn.type = 'button';
    pickBtn.textContent = '📂';
    pickBtn.title = 'Cargar otro archivo .gif o .webp';
    pickBtn.addEventListener('click', () => {{ ensureGifFileInput().click(); }});

    bar.append(minBtn, frzBtn, gifBtn, pickBtn);
    document.body.appendChild(bar);
    syncToolbar();
  }}

  window.addEventListener('keydown', (e) => {{
    if (!e.altKey) return;
    const k = e.key.toLowerCase();
    if (k === 'm') {{
      prefs.minimalMode = !prefs.minimalMode;
      applyMinimalStyle(prefs.minimalMode);
      syncToolbar();
    }} else if (k === 'f') {{
      e.preventDefault();
      toggleFreeze();
    }} else if (k === 'g') {{
      e.preventDefault();
      void toggleGifMode();
    }}
  }});

  // Low-CPU pre-join helper: throttled and automatically stops after 25s
  let appliedAudioPref = !prefs.muteAudio;
  let appliedVideoPref = !prefs.muteVideo;
  let attempts = 0;

  function applyPreJoinPrefs() {{
    if (prefs.minimalMode) applyMinimalStyle(true);
    ensureToolbar();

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
    ensureToolbar();
    const timer = setInterval(() => {{
      attempts += 1;
      applyPreJoinPrefs();
      if ((appliedAudioPref && appliedVideoPref && document.getElementById('roomst-bar')) || attempts >= 50) {{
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
        preferred_cam_json = preferred_cam_json,
        loop_json = loop_json,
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

    let stored_loop = load_stored_camera_loop(&app);
    let init_script = build_meeting_init_script(&options, stored_loop.as_ref());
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
        .setup(|app| {
            if let Some(main_win) = app.get_webview_window("main") {
                set_window_memory_target_low(&main_win, true);
            }
            Ok(())
        })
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
            set_launcher_memory_mode,
            restart_app,
            get_camera_loop_info,
            save_camera_loop,
            clear_camera_loop,
            export_camera_loop_file,
            export_saved_camera_loop,
            has_blur_assets,
            get_blur_asset,
            save_blur_asset,
            take_pending_launch_url
        ])
        .run(tauri::generate_context!())
        .expect("error while running Roomst");
}

#[cfg(test)]
mod tests {
    use super::{
        build_webview2_args, decode_base64_standard, extract_zoom_arg, is_allowed_blur_asset,
        is_allowed_loop_mime, is_allowed_zoom_host, EngineSettings,
    };

    #[test]
    fn builds_expected_webview2_flags() {
        let all_on = build_webview2_args(&EngineSettings::default());
        assert!(all_on.contains("--disable-background-timer-throttling"));
        assert!(all_on.contains("CalculateNativeWinOcclusion"));
        assert!(all_on.contains("--enable-gpu-rasterization"));
        assert!(all_on.contains("--enable-features=WebRtcHwH264Encoding"));
        assert!(all_on.contains("--disable-background-networking"));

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
        assert!(!all_off.contains("CalculateNativeWinOcclusion"));
        assert!(!all_off.contains("--enable-gpu-rasterization"));
        assert!(all_off.contains("--disable-background-networking"));
    }

    #[test]
    fn decodes_standard_base64() {
        assert_eq!(decode_base64_standard("R0lGODlh").unwrap(), b"GIF89a");
        assert_eq!(decode_base64_standard("SGVsbG8=").unwrap(), b"Hello");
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
        assert!(is_allowed_loop_mime("video/webm"));
        assert!(is_allowed_loop_mime("image/gif"));
        assert!(is_allowed_loop_mime("image/webp"));
        assert!(!is_allowed_loop_mime("image/png"));
        assert!(is_allowed_blur_asset("selfie_segmenter.tflite"));
        assert!(!is_allowed_blur_asset("../secret.txt"));
    }
}
