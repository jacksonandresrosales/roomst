# Roomst

Cliente ligero de Zoom para Windows construido con **Tauri v2 (Rust)** y **Microsoft Edge WebView2**.

Diseñado para entrar a reuniones reales de Zoom con lo justo y necesario, sin procesos residentes en segundo plano, sin telemetría ni funciones extra del cliente oficial.

## Características

- **Ligero en disco y RAM:** binario único (~3.2 MB) apoyado en Edge WebView2 ya incluido en Windows.
- **Lanzador minimalista:** pega cualquier enlace (`https://*.zoom.us/j/...`, `/w/...`, `/wc/...`, `zoommtg://...`) o un ID de 9 a 11 dígitos con extracción automática de código de acceso.
- **Salas guardadas:** guarda tus reuniones frecuentes localmente para entrar en un clic.
- **Preferencias pre-unión:** silenciar micrófono al entrar, iniciar sin cámara y **Vista limpia** (`Alt + M` dentro de la sala para alternar).
- **Cámara virtual ligera (Congelar y GIF en bucle):** dentro de la sala puedes congelar tu cuadro actual (`Alt + F`) o reproducir un `.gif` / `.webp` en bucle infinito (`Alt + G`) sin OBS ni drivers externos; además incluye un **grabador de GIF con boomerang** directo en el lanzador.
- **Abrir enlaces de Zoom directo en Roomst:** interruptor en la app para registrar `zoommtg://` y `zoomus://` en `HKCU\Software\Classes` (con respaldo automático del cliente anterior para restaurarlo cuando quieras) e instancia única (`tauri-plugin-single-instance`).
- **Fluidez al compartir pantalla:** opciones configurables en Ajustes para evitar el estrangulamiento por ventana oculta en WebView2 y activar aceleración por hardware (`WebRtcHwH264Encoding` + rasterización GPU).

## Desarrollo y compilación

Requisitos en Windows 10/11:
- Node.js 22+
- Rust (`rustup` / `cargo`)
- Visual Studio C++ Build Tools (MSVC)
- Microsoft Edge WebView2 Runtime

```powershell
npm install
npm run test:parser
npm run build
npx tauri build --no-bundle
```
