import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { BackgroundBlurProcessor } from "./backgroundBlur";
import { recordVideoToWebmLoop, uint8ToBase64 } from "./gifRecorder";
import {
  buildZoomWebClientUrl,
  formatMeetingId,
  parseZoomInput,
  type ParsedZoomInput,
} from "./zoomParser";

interface SavedRoom {
  id: string;
  label: string;
  meetingId: string;
  passcode: string;
  host: string;
}

interface StoredPrefs {
  displayName: string;
  minimalMode: boolean;
  muteAudio: boolean;
  muteVideo: boolean;
  preferredCameraId: string;
}

interface ProtocolHandlerStatus {
  supported: boolean;
  state: "active" | "stale_path" | "inactive" | "unsupported";
  currentExe: string;
  registeredCommand: string | null;
  hasBackup: boolean;
}

interface EngineSettings {
  preventOcclusionThrottle: boolean;
  hardwareVideoAccel: boolean;
}

interface EngineSettingsResponse {
  saved: EngineSettings;
  active: EngineSettings;
  restartRequired: boolean;
  activeFlags: string;
}

interface CameraLoopInfo {
  hasLoop: boolean;
  mimeType: string | null;
  sizeBytes: number;
  dataUrl: string | null;
}

const ROOMS_KEY = "roomst.savedRooms.v1";
const PREFS_KEY = "roomst.prefs.v1";

const form = document.getElementById("join-form") as HTMLFormElement;
const meetingInput = document.getElementById("meeting-input") as HTMLInputElement;
const pasteBtn = document.getElementById("paste-btn") as HTMLButtonElement;
const passcodeInput = document.getElementById("passcode-input") as HTMLInputElement;
const nameInput = document.getElementById("name-input") as HTMLInputElement;

const detectedBar = document.getElementById("detected-bar") as HTMLDivElement;
const detectedId = document.getElementById("detected-id") as HTMLSpanElement;
const detectedMeta = document.getElementById("detected-meta") as HTMLSpanElement;
const openSaveBtn = document.getElementById("open-save-btn") as HTMLButtonElement;

const saveInline = document.getElementById("save-inline") as HTMLDivElement;
const saveLabelInput = document.getElementById("save-label-input") as HTMLInputElement;
const confirmSaveBtn = document.getElementById("confirm-save-btn") as HTMLButtonElement;
const cancelSaveBtn = document.getElementById("cancel-save-btn") as HTMLButtonElement;

const chipMuteAudio = document.getElementById("chip-mute-audio") as HTMLButtonElement;
const chipMuteVideo = document.getElementById("chip-mute-video") as HTMLButtonElement;
const chipMinimal = document.getElementById("chip-minimal") as HTMLButtonElement;

const protocolDot = document.getElementById("protocol-dot") as HTMLSpanElement;
const protocolDesc = document.getElementById("protocol-desc") as HTMLParagraphElement;
const protocolSwitch = document.getElementById("protocol-switch") as HTMLButtonElement;
const protocolRepairBtn = document.getElementById("protocol-repair-btn") as HTMLButtonElement;

const settingsToggleBtn = document.getElementById("settings-toggle-btn") as HTMLButtonElement;
const settingsDrawer = document.getElementById("settings-drawer") as HTMLElement;
const cameraToggleBtn = document.getElementById("camera-toggle-btn") as HTMLButtonElement;
const cameraDrawer = document.getElementById("camera-drawer") as HTMLElement;
const loopBadgeDot = document.getElementById("loop-badge-dot") as HTMLSpanElement;
const importGifInput = document.getElementById("import-gif-input") as HTMLInputElement;
const importGifBtn = document.getElementById("import-gif-btn") as HTMLButtonElement;
const savedLoopCard = document.getElementById("saved-loop-card") as HTMLDivElement;
const savedLoopImg = document.getElementById("saved-loop-img") as HTMLImageElement;
const savedLoopVideo = document.getElementById("saved-loop-video") as HTMLVideoElement;
const savedLoopMeta = document.getElementById("saved-loop-meta") as HTMLDivElement;
const exportLoopBtn = document.getElementById("export-loop-btn") as HTMLButtonElement;
const clearLoopBtn = document.getElementById("clear-loop-btn") as HTMLButtonElement;
const recCameraSelect = document.getElementById("rec-camera-select") as HTMLSelectElement;
const camPreviewToggleBtn = document.getElementById("cam-preview-toggle-btn") as HTMLButtonElement;
const recorderBox = document.getElementById("recorder-box") as HTMLDivElement;
const recPreview = document.getElementById("rec-preview") as HTMLVideoElement;
const recBlurCanvas = document.getElementById("rec-blur-canvas") as HTMLCanvasElement;
const recBlurStatus = document.getElementById("rec-blur-status") as HTMLDivElement;
const recDuration = document.getElementById("rec-duration") as HTMLSelectElement;
const recCrossfade = document.getElementById("rec-crossfade") as HTMLInputElement;
const recBlurToggle = document.getElementById("rec-blur-toggle") as HTMLInputElement;
const recBlurStrength = document.getElementById("rec-blur-strength") as HTMLSelectElement;
const recProgressWrap = document.getElementById("rec-progress-wrap") as HTMLDivElement;
const recProgressBar = document.getElementById("rec-progress-bar") as HTMLDivElement;
const startRecBtn = document.getElementById("start-rec-btn") as HTMLButtonElement;
const switchOcclusion = document.getElementById("switch-occlusion") as HTMLButtonElement;
const switchGpuAccel = document.getElementById("switch-gpu-accel") as HTMLButtonElement;
const restartBanner = document.getElementById("restart-banner") as HTMLDivElement;
const restartAppBtn = document.getElementById("restart-app-btn") as HTMLButtonElement;
const exePathMeta = document.getElementById("exe-path-meta") as HTMLSpanElement;
const resetPermsBtn = document.getElementById("reset-perms-btn") as HTMLButtonElement;

const formError = document.getElementById("form-error") as HTMLDivElement;
const roomsList = document.getElementById("rooms-list") as HTMLDivElement;
const roomsCount = document.getElementById("rooms-count") as HTMLSpanElement;
const meetingPill = document.getElementById("meeting-pill") as HTMLDivElement;
const focusMeetingBtn = document.getElementById("focus-meeting-btn") as HTMLButtonElement;
const closeMeetingBtn = document.getElementById("close-meeting-btn") as HTMLButtonElement;
const toastEl = document.getElementById("toast") as HTMLDivElement;

let prefs: StoredPrefs = loadPrefs();
let engineSettings: EngineSettings = {
  preventOcclusionThrottle: true,
  hardwareVideoAccel: true,
};
let recorderStream: MediaStream | null = null;
let blurProcessor: BackgroundBlurProcessor | null = null;
let loopPreviewObjectUrl: string | null = null;
let lastLoopMime: string | null = null;
let deviceChangeAttached = false;
let toastTimer: number | null = null;
let lastParsed: ParsedZoomInput | null = null;

function loadPrefs(): StoredPrefs {
  try {
    const raw = localStorage.getItem(PREFS_KEY);
    if (!raw) {
      return {
        displayName: "",
        minimalMode: true,
        muteAudio: true,
        muteVideo: false,
        preferredCameraId: "",
      };
    }
    const parsed = JSON.parse(raw) as Partial<StoredPrefs>;
    return {
      displayName: parsed.displayName ?? "",
      minimalMode: parsed.minimalMode ?? true,
      muteAudio: parsed.muteAudio ?? true,
      muteVideo: parsed.muteVideo ?? false,
      preferredCameraId: parsed.preferredCameraId ?? "",
    };
  } catch {
    return {
      displayName: "",
      minimalMode: true,
      muteAudio: true,
      muteVideo: false,
      preferredCameraId: "",
    };
  }
}

function savePrefs(): void {
  prefs.displayName = nameInput.value.trim();
  localStorage.setItem(PREFS_KEY, JSON.stringify(prefs));
}

function syncChips(): void {
  chipMuteAudio.setAttribute("aria-pressed", String(prefs.muteAudio));
  chipMuteVideo.setAttribute("aria-pressed", String(prefs.muteVideo));
  chipMinimal.setAttribute("aria-pressed", String(prefs.minimalMode));
}

function loadRooms(): SavedRoom[] {
  try {
    const raw = localStorage.getItem(ROOMS_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    return Array.isArray(parsed) ? (parsed as SavedRoom[]) : [];
  } catch {
    return [];
  }
}

function saveRooms(rooms: SavedRoom[]): void {
  localStorage.setItem(ROOMS_KEY, JSON.stringify(rooms));
}

function showToast(message: string): void {
  toastEl.textContent = message;
  toastEl.classList.remove("hidden");
  if (toastTimer !== null) {
    window.clearTimeout(toastTimer);
  }
  toastTimer = window.setTimeout(() => {
    toastEl.classList.add("hidden");
    toastTimer = null;
  }, 3200);
}

function showError(message: string): void {
  if (!message) {
    formError.classList.add("hidden");
    formError.textContent = "";
    return;
  }
  formError.textContent = message;
  formError.classList.remove("hidden");
}

function updateDetectedState(): void {
  showError("");
  const parsed = parseZoomInput(meetingInput.value);
  lastParsed = parsed;

  if (!parsed) {
    detectedBar.classList.add("hidden");
    saveInline.classList.add("hidden");
    return;
  }

  if (parsed.passcode && !passcodeInput.value.trim()) {
    passcodeInput.value = parsed.passcode;
  }
  if (parsed.displayNameFromUrl && !nameInput.value.trim()) {
    nameInput.value = parsed.displayNameFromUrl;
  }

  detectedId.textContent = formatMeetingId(parsed.meetingId);
  const parts: string[] = [];
  if (parsed.host !== "app.zoom.us") parts.push(parsed.host);
  if (parsed.passcode) parts.push("código incluido");
  detectedMeta.textContent = parts.length > 0 ? `· ${parts.join(" · ")}` : "";
  detectedBar.classList.remove("hidden");
}

async function joinMeeting(
  meetingId: string,
  passcode: string,
  host: string,
  label?: string,
): Promise<void> {
  savePrefs();
  showError("");

  const url = buildZoomWebClientUrl({
    meetingId,
    passcode,
    displayName: nameInput.value.trim(),
    host,
  });

  try {
    closeCameraDrawer();
    await invoke("open_meeting_window", {
      options: {
        url,
        title: label ? `Roomst · ${label}` : `Roomst · ${formatMeetingId(meetingId)}`,
        minimalMode: prefs.minimalMode,
        muteAudio: prefs.muteAudio,
        muteVideo: prefs.muteVideo,
        preferredCameraId: prefs.preferredCameraId || null,
      },
    });
    meetingPill.classList.remove("hidden");
  } catch (err) {
    showError(`No se pudo abrir la sala: ${String(err)}`);
  }
}

async function handleIncomingZoomLink(rawLink: string): Promise<void> {
  const parsed = parseZoomInput(rawLink);
  if (!parsed) {
    showToast("El enlace de Zoom recibido no tiene un ID de sala válido.");
    return;
  }

  meetingInput.value = rawLink;
  passcodeInput.value = parsed.passcode;
  if (parsed.displayNameFromUrl && !nameInput.value.trim()) {
    nameInput.value = parsed.displayNameFromUrl;
  }
  updateDetectedState();
  showToast(`Abriendo sala ${formatMeetingId(parsed.meetingId)}…`);
  await joinMeeting(parsed.meetingId, parsed.passcode, parsed.host);
}

function renderProtocolStatus(status: ProtocolHandlerStatus): void {
  protocolDot.classList.remove("status-live", "status-warn", "status-accent");
  protocolRepairBtn.classList.add("hidden");
  exePathMeta.textContent = status.currentExe;
  exePathMeta.title = status.currentExe;

  if (!status.supported) {
    protocolSwitch.disabled = true;
    protocolSwitch.setAttribute("aria-checked", "false");
    protocolDesc.textContent = "Disponible solo en Windows.";
    return;
  }

  protocolSwitch.disabled = false;

  if (status.state === "active") {
    protocolDot.classList.add("status-live");
    protocolSwitch.setAttribute("aria-checked", "true");
    protocolDesc.textContent = "Activo · Los enlaces de Zoom abren directo aquí";
  } else if (status.state === "stale_path") {
    protocolDot.classList.add("status-warn");
    protocolSwitch.setAttribute("aria-checked", "true");
    protocolDesc.textContent = "Apunta a otra copia de Roomst · Actualiza la ruta";
    protocolRepairBtn.classList.remove("hidden");
  } else {
    protocolSwitch.setAttribute("aria-checked", "false");
    protocolDesc.textContent = "Desactivado · Los enlaces abren el cliente oficial";
  }
}

async function refreshProtocolStatus(): Promise<void> {
  try {
    const status = await invoke<ProtocolHandlerStatus>("get_zoom_protocol_status");
    renderProtocolStatus(status);
  } catch {
    protocolSwitch.disabled = true;
    protocolDesc.textContent = "Disponible al ejecutar la app de escritorio.";
  }
}

async function toggleProtocolHandler(enable: boolean): Promise<void> {
  protocolSwitch.disabled = true;
  try {
    const status = await invoke<ProtocolHandlerStatus>("set_zoom_protocol_handler", {
      enabled: enable,
    });
    renderProtocolStatus(status);
    showToast(
      enable
        ? "Listo: los enlaces de Zoom ahora abrirán en Roomst."
        : "Restaurado: los enlaces de Zoom vuelven al cliente anterior.",
    );
  } catch (err) {
    showError(`No se pudo actualizar el registro de enlaces: ${String(err)}`);
    await refreshProtocolStatus();
  }
}

function renderEngineSettings(resp: EngineSettingsResponse): void {
  engineSettings = { ...resp.saved };
  switchOcclusion.setAttribute("aria-checked", String(resp.saved.preventOcclusionThrottle));
  switchGpuAccel.setAttribute("aria-checked", String(resp.saved.hardwareVideoAccel));
  restartBanner.classList.toggle("hidden", !resp.restartRequired);
}

async function refreshEngineSettings(): Promise<void> {
  try {
    const resp = await invoke<EngineSettingsResponse>("get_engine_settings");
    renderEngineSettings(resp);
  } catch {
    switchOcclusion.disabled = true;
    switchGpuAccel.disabled = true;
  }
}

async function updateEngineSettings(next: EngineSettings): Promise<void> {
  switchOcclusion.disabled = true;
  switchGpuAccel.disabled = true;
  try {
    const resp = await invoke<EngineSettingsResponse>("set_engine_settings", {
      settings: next,
    });
    renderEngineSettings(resp);
    showToast(
      resp.restartRequired
        ? "Guardado. Reinicia Roomst para aplicar el cambio."
        : "Ajuste sincronizado con el motor activo.",
    );
  } catch (err) {
    showError(`No se pudieron guardar los ajustes del motor: ${String(err)}`);
    await refreshEngineSettings();
  } finally {
    switchOcclusion.disabled = false;
    switchGpuAccel.disabled = false;
  }
}

function revokeLoopPreviewUrl(): void {
  if (loopPreviewObjectUrl) {
    URL.revokeObjectURL(loopPreviewObjectUrl);
    loopPreviewObjectUrl = null;
  }
}

function unloadLoopPreviewMedia(): void {
  savedLoopImg.classList.add("hidden");
  savedLoopImg.removeAttribute("src");
  savedLoopVideo.classList.add("hidden");
  savedLoopVideo.pause();
  savedLoopVideo.removeAttribute("src");
  savedLoopVideo.load();
  revokeLoopPreviewUrl();
}

function dataUrlToBlobUrl(dataUrl: string, fallbackMime: string): string {
  const commaIdx = dataUrl.indexOf(",");
  const b64 = commaIdx >= 0 ? dataUrl.slice(commaIdx + 1) : dataUrl;
  const bytes = base64ToUint8(b64);
  const blob = new Blob([bytes.buffer as ArrayBuffer], { type: fallbackMime });
  return URL.createObjectURL(blob);
}

function renderLoopInfo(info: CameraLoopInfo): void {
  loopBadgeDot.classList.toggle("hidden", !info.hasLoop);
  loopBadgeDot.classList.toggle("status-live", info.hasLoop);
  if (!info.hasLoop) {
    savedLoopCard.classList.add("hidden");
    unloadLoopPreviewMedia();
    exportLoopBtn.classList.add("hidden");
    lastLoopMime = null;
    return;
  }

  lastLoopMime = info.mimeType;
  const kb = Math.max(1, Math.round(info.sizeBytes / 1024));
  const typeLabel =
    info.mimeType === "video/webm"
      ? "Video HD (WebM)"
      : info.mimeType === "image/webp"
        ? "WebP animado"
        : "GIF89a";
  savedLoopMeta.textContent = `${typeLabel} · ${kb} KB`;
  exportLoopBtn.classList.toggle(
    "hidden",
    info.mimeType !== "video/webm" && info.mimeType !== "image/gif",
  );
  savedLoopCard.classList.remove("hidden");

  // Only decode/play media when the camera drawer is open and dataUrl was requested
  const drawerVisible = !cameraDrawer.classList.contains("hidden");
  if (!drawerVisible || !info.dataUrl) {
    unloadLoopPreviewMedia();
    return;
  }

  unloadLoopPreviewMedia();
  const mime = info.mimeType || "video/webm";
  const blobUrl = dataUrlToBlobUrl(info.dataUrl, mime);
  loopPreviewObjectUrl = blobUrl;

  if (mime.startsWith("video/")) {
    savedLoopVideo.src = blobUrl;
    savedLoopVideo.classList.remove("hidden");
    void savedLoopVideo.play().catch(() => {});
  } else {
    savedLoopImg.src = blobUrl;
    savedLoopImg.classList.remove("hidden");
  }
}

async function refreshLoopInfo(includeData = false): Promise<void> {
  try {
    const info = await invoke<CameraLoopInfo>("get_camera_loop_info", { includeData });
    renderLoopInfo(info);
  } catch {
    // Plain browser preview outside Tauri
  }
}

const handleDeviceChange = (): void => {
  void refreshCameraDevices();
};

function setDeviceChangeSubscription(active: boolean): void {
  if (!navigator.mediaDevices || typeof navigator.mediaDevices.addEventListener !== "function") {
    return;
  }
  if (active && !deviceChangeAttached) {
    navigator.mediaDevices.addEventListener("devicechange", handleDeviceChange);
    deviceChangeAttached = true;
  } else if (!active && deviceChangeAttached) {
    navigator.mediaDevices.removeEventListener("devicechange", handleDeviceChange);
    deviceChangeAttached = false;
  }
}

function closeCameraDrawer(): void {
  cameraToggleBtn.setAttribute("aria-expanded", "false");
  cameraDrawer.classList.add("hidden");
  setDeviceChangeSubscription(false);
  stopRecorderCamera();
  unloadLoopPreviewMedia();
}

async function refreshCameraDevices(): Promise<void> {
  if (!navigator.mediaDevices || typeof navigator.mediaDevices.enumerateDevices !== "function") {
    recCameraSelect.replaceChildren();
    const opt = document.createElement("option");
    opt.value = "";
    opt.textContent = "Cámara no disponible";
    recCameraSelect.appendChild(opt);
    recCameraSelect.disabled = true;
    return;
  }

  try {
    const devices = await navigator.mediaDevices.enumerateDevices();
    const cams = devices.filter((d) => d.kind === "videoinput");
    recCameraSelect.replaceChildren();

    if (cams.length === 0) {
      const opt = document.createElement("option");
      opt.value = "";
      opt.textContent = "Sin cámaras detectadas";
      recCameraSelect.appendChild(opt);
      recCameraSelect.disabled = true;
      return;
    }

    recCameraSelect.disabled = false;
    cams.forEach((cam, idx) => {
      const opt = document.createElement("option");
      opt.value = cam.deviceId;
      opt.textContent = cam.label?.trim() || `Cámara ${idx + 1} (abre vista previa para ver nombre)`;
      recCameraSelect.appendChild(opt);
    });

    const hasPreferred = cams.some((c) => c.deviceId && c.deviceId === prefs.preferredCameraId);
    if (hasPreferred) {
      recCameraSelect.value = prefs.preferredCameraId;
    } else if (cams[0].deviceId) {
      recCameraSelect.value = cams[0].deviceId;
      prefs.preferredCameraId = cams[0].deviceId;
      savePrefs();
    }
  } catch {
    recCameraSelect.disabled = true;
  }
}

function stopBlurEffect(): void {
  if (blurProcessor) {
    blurProcessor.dispose();
    blurProcessor = null;
  }
  recBlurCanvas.width = 0;
  recBlurCanvas.height = 0;
  recBlurCanvas.classList.add("hidden");
  recPreview.classList.remove("hidden");
  recBlurStatus.classList.add("hidden");
}

async function applyRecorderBlurState(): Promise<void> {
  const enabled = recBlurToggle.checked;
  recBlurStrength.classList.toggle("hidden", !enabled);

  if (!enabled || !recorderStream) {
    stopBlurEffect();
    return;
  }

  recBlurToggle.disabled = true;
  startRecBtn.disabled = true;
  recBlurStatus.textContent = "Cargando desenfoque de fondo…";
  recBlurStatus.classList.remove("hidden");

  try {
    if (!blurProcessor) {
      const { BackgroundBlurProcessor: BlurCtor } = await import("./backgroundBlur");
      blurProcessor = new BlurCtor();
      await blurProcessor.init((msg) => {
        recBlurStatus.textContent = msg;
      });
    }
    if (!recBlurToggle.checked || !recorderStream) {
      stopBlurEffect();
      return;
    }
    blurProcessor.setBlurStrength(Number(recBlurStrength.value) || 14);
    blurProcessor.start(recPreview, recBlurCanvas);
    recPreview.classList.add("hidden");
    recBlurCanvas.classList.remove("hidden");
    recBlurStatus.classList.add("hidden");
  } catch (err) {
    recBlurToggle.checked = false;
    recBlurStrength.classList.add("hidden");
    stopBlurEffect();
    showError(`No se pudo activar el fondo blur: ${String(err)}`);
  } finally {
    recBlurToggle.disabled = false;
    startRecBtn.disabled = false;
  }
}

function stopRecorderCamera(): void {
  stopBlurEffect();
  if (recorderStream) {
    for (const t of recorderStream.getTracks()) {
      t.stop();
    }
    recorderStream = null;
  }
  recPreview.pause();
  recPreview.srcObject = null;
  recorderBox.classList.add("hidden");
  camPreviewToggleBtn.textContent = "Abrir vista previa";
  void invoke("set_launcher_memory_mode", { highPerf: false }).catch(() => {});
}

async function openRecorderCamera(): Promise<void> {
  stopRecorderCamera();
  void invoke("set_launcher_memory_mode", { highPerf: true }).catch(() => {});
  const selectedId = recCameraSelect.value || prefs.preferredCameraId;
  const videoConstraints: MediaTrackConstraints = selectedId
    ? { deviceId: { exact: selectedId }, width: { ideal: 1280 }, height: { ideal: 720 } }
    : { width: { ideal: 1280 }, height: { ideal: 720 } };

  try {
    const stream = await navigator.mediaDevices.getUserMedia({
      video: videoConstraints,
      audio: false,
    });
    recorderStream = stream;
    recPreview.srcObject = stream;
    await recPreview.play();
    recorderBox.classList.remove("hidden");
    camPreviewToggleBtn.textContent = "Cerrar cámara";

    const activeTrack = stream.getVideoTracks()[0];
    const activeDeviceId = activeTrack?.getSettings?.().deviceId;
    if (activeDeviceId) {
      prefs.preferredCameraId = activeDeviceId;
      savePrefs();
    }
    await refreshCameraDevices();
    if (recBlurToggle.checked) {
      await applyRecorderBlurState();
    }
  } catch (err) {
    showError(`No se pudo abrir la cámara seleccionada: ${String(err)}`);
  }
}

function base64ToUint8(b64: string): Uint8Array {
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

function renderRooms(): void {
  const rooms = loadRooms();
  roomsCount.textContent = String(rooms.length);
  roomsList.replaceChildren();

  if (rooms.length === 0) {
    const empty = document.createElement("div");
    empty.className = "room-empty";
    empty.textContent = "Guarda tus salas frecuentes para entrar en un clic.";
    roomsList.appendChild(empty);
    return;
  }

  for (const room of rooms) {
    const row = document.createElement("div");
    row.className = "room-item";
    row.tabIndex = 0;
    row.setAttribute("role", "button");
    row.setAttribute("aria-label", `Entrar a ${room.label}`);

    const left = document.createElement("div");
    left.className = "room-left";

    const avatar = document.createElement("div");
    avatar.className = "room-avatar";
    avatar.setAttribute("aria-hidden", "true");
    const initials = room.label
      .trim()
      .split(/\s+/)
      .slice(0, 2)
      .map((part) => part[0] ?? "")
      .join("") || "Z";
    avatar.textContent = initials;

    const meta = document.createElement("div");
    meta.className = "room-meta";

    const title = document.createElement("div");
    title.className = "room-title";
    title.textContent = room.label;

    const sub = document.createElement("div");
    sub.className = "room-sub";
    sub.textContent = `${formatMeetingId(room.meetingId)}${room.passcode ? " · con código" : ""}`;

    meta.append(title, sub);
    left.append(avatar, meta);

    const actions = document.createElement("div");
    actions.className = "room-actions";

    const enterBtn = document.createElement("button");
    enterBtn.type = "button";
    enterBtn.className = "btn-subtle";
    enterBtn.textContent = "Entrar";
    enterBtn.addEventListener("click", (e) => {
      e.stopPropagation();
      void joinMeeting(room.meetingId, room.passcode, room.host, room.label);
    });

    const delBtn = document.createElement("button");
    delBtn.type = "button";
    delBtn.className = "room-del";
    delBtn.title = "Eliminar sala";
    delBtn.setAttribute("aria-label", `Eliminar ${room.label}`);
    delBtn.innerHTML =
      '<svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/></svg>';
    delBtn.addEventListener("click", (e) => {
      e.stopPropagation();
      saveRooms(loadRooms().filter((r) => r.id !== room.id));
      renderRooms();
      showToast(`Sala «${room.label}» eliminada.`);
    });

    row.addEventListener("click", () => {
      void joinMeeting(room.meetingId, room.passcode, room.host, room.label);
    });
    row.addEventListener("keydown", (e) => {
      if (e.key === "Enter" || e.key === " ") {
        e.preventDefault();
        void joinMeeting(room.meetingId, room.passcode, room.host, room.label);
      }
    });

    actions.append(enterBtn, delBtn);
    row.append(left, actions);
    roomsList.appendChild(row);
  }
}

/* Events */
form.addEventListener("submit", (event) => {
  event.preventDefault();
  const parsed = parseZoomInput(meetingInput.value);
  if (!parsed) {
    showError("Introduce un enlace válido de Zoom o un ID de 9 a 11 dígitos.");
    meetingInput.focus();
    return;
  }
  const passcode = passcodeInput.value.trim() || parsed.passcode;
  void joinMeeting(parsed.meetingId, passcode, parsed.host);
});

meetingInput.addEventListener("input", updateDetectedState);
nameInput.addEventListener("input", savePrefs);

pasteBtn.addEventListener("click", async () => {
  try {
    const text = (await navigator.clipboard.readText()).trim();
    if (!text) {
      showToast("El portapapeles está vacío.");
      return;
    }
    meetingInput.value = text;
    updateDetectedState();
    meetingInput.focus();
  } catch {
    showToast("Usa Ctrl+V para pegar el enlace.");
    meetingInput.focus();
  }
});

openSaveBtn.addEventListener("click", () => {
  if (!lastParsed) return;
  saveLabelInput.value = "";
  saveInline.classList.remove("hidden");
  saveLabelInput.focus();
});

function commitSavedRoom(): void {
  if (!lastParsed) return;
  const label = saveLabelInput.value.trim() || `Sala ${formatMeetingId(lastParsed.meetingId)}`;
  const rooms = loadRooms();
  rooms.unshift({
    id: crypto.randomUUID(),
    label,
    meetingId: lastParsed.meetingId,
    passcode: passcodeInput.value.trim() || lastParsed.passcode,
    host: lastParsed.host,
  });
  saveRooms(rooms);
  saveInline.classList.add("hidden");
  renderRooms();
  showToast(`Sala «${label}» guardada.`);
}

confirmSaveBtn.addEventListener("click", commitSavedRoom);
cancelSaveBtn.addEventListener("click", () => {
  saveInline.classList.add("hidden");
});
saveLabelInput.addEventListener("keydown", (e) => {
  if (e.key === "Enter") {
    e.preventDefault();
    commitSavedRoom();
  } else if (e.key === "Escape") {
    saveInline.classList.add("hidden");
  }
});

chipMuteAudio.addEventListener("click", () => {
  prefs.muteAudio = !prefs.muteAudio;
  syncChips();
  savePrefs();
});

chipMuteVideo.addEventListener("click", () => {
  prefs.muteVideo = !prefs.muteVideo;
  syncChips();
  savePrefs();
});

chipMinimal.addEventListener("click", () => {
  prefs.minimalMode = !prefs.minimalMode;
  syncChips();
  savePrefs();
});

protocolSwitch.addEventListener("click", () => {
  const currentlyOn = protocolSwitch.getAttribute("aria-checked") === "true";
  void toggleProtocolHandler(!currentlyOn);
});

protocolRepairBtn.addEventListener("click", () => {
  void toggleProtocolHandler(true);
});

settingsToggleBtn.addEventListener("click", () => {
  const expanded = settingsToggleBtn.getAttribute("aria-expanded") === "true";
  settingsToggleBtn.setAttribute("aria-expanded", String(!expanded));
  settingsDrawer.classList.toggle("hidden", expanded);
  if (!expanded) {
    closeCameraDrawer();
  }
});

cameraToggleBtn.addEventListener("click", () => {
  const expanded = cameraToggleBtn.getAttribute("aria-expanded") === "true";
  if (!expanded) {
    cameraToggleBtn.setAttribute("aria-expanded", "true");
    cameraDrawer.classList.remove("hidden");
    settingsToggleBtn.setAttribute("aria-expanded", "false");
    settingsDrawer.classList.add("hidden");
    setDeviceChangeSubscription(true);
    void refreshCameraDevices();
    void refreshLoopInfo(true);
  } else {
    closeCameraDrawer();
  }
});

camPreviewToggleBtn.addEventListener("click", () => {
  if (recorderStream) {
    stopRecorderCamera();
  } else {
    void openRecorderCamera();
  }
});

recCameraSelect.addEventListener("change", () => {
  prefs.preferredCameraId = recCameraSelect.value;
  savePrefs();
  if (recorderStream) {
    void openRecorderCamera();
  }
});

recBlurToggle.addEventListener("change", () => {
  void applyRecorderBlurState();
});

recBlurStrength.addEventListener("change", () => {
  blurProcessor?.setBlurStrength(Number(recBlurStrength.value) || 14);
});

importGifBtn.addEventListener("click", () => {
  importGifInput.click();
});

importGifInput.addEventListener("change", async () => {
  const file = importGifInput.files?.[0];
  importGifInput.value = "";
  if (!file) return;
  try {
    const buf = new Uint8Array(await file.arrayBuffer());
    const lower = file.name.toLowerCase();
    const mime = lower.endsWith(".webm") || file.type.startsWith("video/webm")
      ? "video/webm"
      : file.type === "image/webp" || lower.endsWith(".webp")
        ? "image/webp"
        : "image/gif";
    const info = await invoke<CameraLoopInfo>("save_camera_loop", {
      mimeType: mime,
      dataBase64: uint8ToBase64(buf),
      sizeBytes: buf.byteLength,
    });
    renderLoopInfo(info);
    showToast("Loop guardado. Disponible con Alt+G dentro de tus reuniones.");
  } catch (err) {
    showError(`No se pudo importar el archivo: ${String(err)}`);
  }
});

startRecBtn.addEventListener("click", async () => {
  if (!recorderStream) return;
  startRecBtn.disabled = true;
  camPreviewToggleBtn.disabled = true;
  recCameraSelect.disabled = true;
  recProgressBar.style.width = "0%";
  recProgressWrap.classList.remove("hidden");

  try {
    const durationSeconds = Number(recDuration.value) || 5;
    const captureSource =
      recBlurToggle.checked && !recBlurCanvas.classList.contains("hidden")
        ? recBlurCanvas
        : recPreview;
    const result = await recordVideoToWebmLoop({
      source: captureSource,
      durationSeconds,
      crossfade: recCrossfade.checked,
      onProgress: (fraction, phase) => {
        const pct = phase === "capture" ? fraction * 88 : 88 + fraction * 12;
        recProgressBar.style.width = `${Math.round(pct)}%`;
      },
    });
    const info = await invoke<CameraLoopInfo>("save_camera_loop", {
      mimeType: result.mimeType,
      dataBase64: result.base64,
      sizeBytes: result.bytes.byteLength,
    });
    renderLoopInfo(info);
    stopRecorderCamera();
    const kb = Math.max(1, Math.round(result.bytes.byteLength / 1024));
    showToast(`Loop HD grabado (${kb} KB). Úsalo en sala con Alt+G.`);
  } catch (err) {
    showError(`Error grabando el loop HD: ${String(err)}`);
  } finally {
    startRecBtn.disabled = false;
    camPreviewToggleBtn.disabled = false;
    recCameraSelect.disabled = false;
    recProgressWrap.classList.add("hidden");
  }
});

exportLoopBtn.addEventListener("click", async () => {
  try {
    const ext = lastLoopMime === "video/webm" ? "webm" : "gif";
    const stamp = new Date().toISOString().slice(0, 19).replace(/[:T]/g, "-");
    const savedPath = await invoke<string>("export_saved_camera_loop", {
      filename: `roomst-loop-${stamp}.${ext}`,
    });
    showToast(`Archivo guardado en ${savedPath}`);
  } catch (err) {
    showError(`No se pudo exportar el archivo: ${String(err)}`);
  }
});

clearLoopBtn.addEventListener("click", async () => {
  try {
    const info = await invoke<CameraLoopInfo>("clear_camera_loop");
    renderLoopInfo(info);
    showToast("Loop eliminado.");
  } catch (err) {
    showError(`No se pudo quitar el loop: ${String(err)}`);
  }
});

switchOcclusion.addEventListener("click", () => {
  void updateEngineSettings({
    ...engineSettings,
    preventOcclusionThrottle: !engineSettings.preventOcclusionThrottle,
  });
});

switchGpuAccel.addEventListener("click", () => {
  void updateEngineSettings({
    ...engineSettings,
    hardwareVideoAccel: !engineSettings.hardwareVideoAccel,
  });
});

restartAppBtn.addEventListener("click", () => {
  void invoke("restart_app");
});

focusMeetingBtn.addEventListener("click", () => {
  void invoke("focus_meeting_window");
});

closeMeetingBtn.addEventListener("click", () => {
  void invoke("close_meeting_window").then(() => {
    meetingPill.classList.add("hidden");
  });
});

resetPermsBtn.addEventListener("click", async () => {
  try {
    const result = await invoke<string>("reset_webview_permissions");
    showToast(result);
  } catch (err) {
    showError(`No se pudieron resetear los permisos: ${String(err)}`);
  }
});

async function init(): Promise<void> {
  nameInput.value = prefs.displayName;
  syncChips();
  renderRooms();

  try {
    const [active] = await Promise.all([
      invoke<boolean>("is_meeting_window_open"),
      refreshProtocolStatus(),
      refreshEngineSettings(),
      refreshLoopInfo(false),
    ]);
    meetingPill.classList.toggle("hidden", !active);

    await listen("meeting-window-closed", () => {
      meetingPill.classList.add("hidden");
    });

    const drainPendingLaunchUrl = async (): Promise<void> => {
      const pending = await invoke<string | null>("take_pending_launch_url");
      if (pending) {
        await handleIncomingZoomLink(pending);
      }
    };

    await listen("incoming-zoom-link", () => {
      void drainPendingLaunchUrl();
    });

    await drainPendingLaunchUrl();
  } catch {
    // Plain browser preview outside Tauri
  }
}

void init();
