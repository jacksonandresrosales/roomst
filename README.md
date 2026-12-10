<div align="center">

# Roomst

**Cliente minimalista y ultraligero de Zoom para Windows**

Entra a reuniones reales de Zoom con lo justo y necesario: un solo ejecutable portable de **3,2 MB**, sin instaladores, sin telemetría y con **0 MB en segundo plano** al cerrarlo.

<br />

<a href="https://github.com/jacksonandresrosales/roomst/releases/latest/download/Roomst.exe">
  <img src="https://img.shields.io/badge/⬇_DESCARGAR_ROOMST.EXE-3.3_MB_·_Portable-10b981?style=for-the-badge&logo=windows11&logoColor=white" alt="Descargar Roomst.exe" />
</a>
&nbsp;
<a href="https://github.com/jacksonandresrosales/roomst/releases/latest">
  <img src="https://img.shields.io/badge/VER_NOTAS_DEL_RELEASE-v0.3.0-1e293b?style=for-the-badge&logo=github&logoColor=white" alt="Ver notas del release" />
</a>

<br />
<br />

<!-- Badges informativos -->
<p>
  <a href="https://github.com/jacksonandresrosales/roomst/releases/latest">
    <img src="https://img.shields.io/github/v/release/jacksonandresrosales/roomst?style=flat-square&label=Versi%C3%B3n&color=3b82f6" alt="Versión" />
  </a>
  <a href="https://github.com/jacksonandresrosales/roomst/releases">
    <img src="https://img.shields.io/github/downloads/jacksonandresrosales/roomst/total?style=flat-square&label=Descargas&color=10b981" alt="Descargas totales" />
  </a>
  <img src="https://img.shields.io/badge/Sistema-Windows%2010%20%2F%2011-0078d4?style=flat-square&logo=windows&logoColor=white" alt="Windows 10/11" />
  <img src="https://img.shields.io/badge/Peso-3.28%20MB%20Portable-8b5cf6?style=flat-square" alt="3.28 MB Portable" />
  <img src="https://img.shields.io/badge/Al%20cerrar-0%20MB%20en%20segundo%20plano-22c55e?style=flat-square" alt="0 MB al cerrar" />
</p>

<p>
  <img src="https://img.shields.io/badge/Tauri-v2-ffc131?style=flat-square&logo=tauri&logoColor=111827" alt="Tauri v2" />
  <img src="https://img.shields.io/badge/Rust-Nativo-ea580c?style=flat-square&logo=rust&logoColor=white" alt="Rust" />
  <img src="https://img.shields.io/badge/Motor-Edge%20WebView2-0ea5e9?style=flat-square&logo=microsoftedge&logoColor=white" alt="Edge WebView2" />
  <img src="https://img.shields.io/badge/TypeScript-Vite%208-3178c6?style=flat-square&logo=typescript&logoColor=white" alt="TypeScript + Vite" />
</p>

</div>

---

## Descarga rápida

1. Haz clic en **[⬇ DESCARGAR ROOMST.EXE](https://github.com/jacksonandresrosales/roomst/releases/latest/download/Roomst.exe)** (descarga directa, sin instalador).
2. Guarda `Roomst.exe` donde prefieras (por ejemplo, en tu Escritorio) y ábrelo.
3. Pega cualquier enlace de Zoom o un ID de reunión y entra en segundos.

> **Nota sobre Windows SmartScreen:** Al ser un ejecutable independiente sin firma comercial de pago, Windows puede mostrar *"Windows protegió su PC"* la primera vez. Haz clic en **Más información → Ejecutar de todas formas**.

---

## ¿Por qué Roomst?

| Característica | Zoom oficial | Roomst |
|---|---|---|
| **Tamaño del binario** | ~250–350 MB instalado | **3,28 MB** (un solo `.exe` portable) |
| **Consumo en reposo (inicio)** | ~300–600 MB RAM | **~5 MB** (`Roomst.exe`) + **~90 MB** motor Edge WebView2 |
| **Al cerrar la app** | Mantiene procesos y actualizadores en segundo plano | **0 procesos · 0 MB RAM** |
| **Instalación / permisos admin** | Requiere instalador | **No requiere instalación** |
| **Abrir enlaces `zoommtg://`** | Sí | **Sí (activable con un clic, reversible)** |

> **¿Por qué en el Administrador de tareas puede marcar ~5 MB o ~95 MB?**
> `Roomst.exe` es una carcasa nativa en Rust que pesa ~5 MB en RAM y usa el motor Edge WebView2 que ya trae Windows (~90 MB para renderizar Zoom Web). Si miras solo `Roomst.exe` verás ~5 MB; si miras el grupo completo colapsado verás el total combinado (~95 MB), optimizado con modo `LOW` de WebView2 y carga bajo demanda.

---

## Funciones principales

- **Nuevo diseño Daylight Paper (Claro, Oscuro y Auto)**
  - Interfaz minimalista inspirada en Apple con ventana amplia (`920×680`), pestañas flotantes (**Salas · Cámara HD · Ajustes**) y conmutador instantáneo Claro / Oscuro sin costo extra de RAM.
  - Pega enlaces `https://*.zoom.us/j/...`, `/w/...`, `/wc/...`, `zoommtg://...`, `zoomus://...` o un ID de 9 a 11 dígitos con detección automática del código de acceso (`pwd`).
  - Bento de salas guardadas para entrar en un clic + tarjeta rápida de Cámara Virtual 24fps HD.
  - Preferencias rápidas antes de entrar: **Micrófono silenciado**, **Sin cámara** y **Vista limpia**.

- **Intercepta enlaces de Zoom directo hacia Roomst**
  - Activa el interruptor en el inicio para que al hacer clic en cualquier enlace de Zoom desde el navegador, Slack, WhatsApp o correo se abra directo en **Roomst**.
  - Guarda un respaldo automático del cliente anterior en `HKCU\Software\Classes` para restaurarlo cuando quieras, sin permisos de administrador.
  - Instancia única: abrir otro enlace reutiliza la ventana abierta sin duplicar procesos.

- **Cámara virtual integrada (sin OBS ni drivers externos)**
  - **Congelar cámara (`Alt + F`):** congela tu cuadro actual en tiempo real dentro de cualquier reunión.
  - **Loop HD infinito (`Alt + G`):** reproduce un video **WebM HD a 24 fps** (o `.gif` / `.webp`) en bucle infinito con transición suave (*crossfade*) para que parezca video en vivo natural.
  - **Grabador integrado:** graba tu propio loop HD desde Roomst eligiendo entre todas tus cámaras conectadas.
  - **Fondo con desenfoque (Blur IA):** segmentación de persona en tiempo real con MediaPipe, descargada y cargada **solo si activas el blur** (0 MB en el binario y 0 RAM cuando no se usa).

- **Fluidez al compartir pantalla**
  - Ajustes configurables para evitar que Windows/WebView2 baje los FPS cuando compartes pantalla detrás de otras ventanas (`CalculateNativeWinOcclusion`) y habilitar aceleración por hardware (`WebRtcHwH264Encoding` + rasterización GPU).

- **Optimización real de memoria**
  - Modo nativo `COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW` para la ventana de inicio.
  - Los servicios de cámara, audio y vista previa de video **no se inicializan al arrancar**: solo se cargan si abres el panel **Cámara** y se liberan por completo al cerrarlo o al entrar a una reunión.

---

## Atajos dentro de la reunión

| Atajo | Acción |
|---|---|
| `Alt + M` | Alternar **Vista limpia** (oculta banners y distracciones de Zoom Web) |
| `Alt + F` | **Congelar / descongelar** tu cámara actual |
| `Alt + G` | Activar / desactivar tu **loop HD o GIF** en cámara |

---

## Privacidad y almacenamiento local

Todo se guarda únicamente en tu PC bajo `%LOCALAPPDATA%\com.roomst.zoomlight\`:
- `engine_settings.json` — ajustes de rendimiento y GPU.
- `camera_loop.json` + `camera_loop_meta.json` — tu loop local (si grabas o importas uno).
- `blur_assets/` — caché local del modelo de desenfoque (solo si activas el blur alguna vez).
- `protocol_backup.json` — respaldo del cliente anterior de `zoommtg://` / `zoomus://`.

Sin servidores propios, sin cuentas externas y sin telemetría.

---

## Compilar desde el código fuente

### Requisitos (Windows 10 / 11)
- **Node.js** 20+
- **Rust** (`rustup` / `cargo`)
- **Visual Studio C++ Build Tools** (MSVC)
- **Microsoft Edge WebView2 Runtime** (preinstalado en Windows 10/11)

### Comandos

```powershell
# 1. Instalar dependencias de frontend
npm install

# 2. Ejecutar pruebas unitarias (parser + codificador GIF + backend Rust)
node --test tests/zoomParser.test.mjs tests/gifEncoder.test.mjs
cargo test --manifest-path src-tauri/Cargo.toml --lib

# 3. Compilar frontend y binario release portable (~3.3 MB, con interfaz incrustada)
npx tauri build --no-bundle
```

El ejecutable final queda en `src-tauri\target\release\roomst.exe`.
