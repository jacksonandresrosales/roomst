import { invoke } from "@tauri-apps/api/core";
import type { ImageSegmenter } from "@mediapipe/tasks-vision";

const ASSET_URLS = {
  "vision_wasm_internal.js":
    "https://cdn.jsdelivr.net/npm/@mediapipe/tasks-vision@1.3.0/wasm/vision_wasm_internal.js",
  "vision_wasm_internal.wasm":
    "https://cdn.jsdelivr.net/npm/@mediapipe/tasks-vision@1.3.0/wasm/vision_wasm_internal.wasm",
  "selfie_segmenter.tflite":
    "https://storage.googleapis.com/mediapipe-models/image_segmenter/selfie_segmenter/float16/latest/selfie_segmenter.tflite",
} as const;

type AssetName = keyof typeof ASSET_URLS;

async function fetchAndCacheAsset(name: AssetName): Promise<Uint8Array> {
  const resp = await fetch(ASSET_URLS[name]);
  if (!resp.ok) {
    throw new Error(`No se pudo descargar ${name} (HTTP ${resp.status}).`);
  }
  const buf = new Uint8Array(await resp.arrayBuffer());
  try {
    await invoke("save_blur_asset", buf, {
      headers: { "x-asset-name": name },
    });
  } catch (err) {
    console.warn(`Roomst blur cache warning (${name}):`, err);
  }
  return buf;
}

async function loadAssetBytes(name: AssetName, fromCache: boolean): Promise<Uint8Array> {
  if (fromCache) {
    try {
      const cached = await invoke<ArrayBuffer>("get_blur_asset", { name });
      if (cached && cached.byteLength > 0) {
        return new Uint8Array(cached);
      }
    } catch {
      // Fallback to network download if cache entry is missing or unreadable
    }
  }
  return fetchAndCacheAsset(name);
}

function smoothstep(edge0: number, edge1: number, x: number): number {
  const t = Math.max(0, Math.min(1, (x - edge0) / (edge1 - edge0)));
  return t * t * (3 - 2 * t);
}

export class BackgroundBlurProcessor {
  private segmenter: ImageSegmenter | null = null;
  private blobUrls: string[] = [];
  private timerId: number | null = null;
  private running = false;
  private blurPx = 14;

  private maskCanvas = document.createElement("canvas");
  private maskCtx = this.maskCanvas.getContext("2d", { willReadFrequently: true });
  private maskImageData: ImageData | null = null;

  private fgCanvas = document.createElement("canvas");
  private fgCtx = this.fgCanvas.getContext("2d");

  setBlurStrength(px: number): void {
    this.blurPx = Math.max(4, Math.min(32, px));
  }

  async init(onStatus?: (msg: string) => void): Promise<void> {
    if (this.segmenter) return;

    const cached = await invoke<boolean>("has_blur_assets").catch(() => false);
    onStatus?.(
      cached
        ? "Iniciando motor de desenfoque…"
        : "Descargando modelo de desenfoque (solo la primera vez)…",
    );

    const [wasmJs, wasmBin, modelBytes] = await Promise.all([
      loadAssetBytes("vision_wasm_internal.js", cached),
      loadAssetBytes("vision_wasm_internal.wasm", cached),
      loadAssetBytes("selfie_segmenter.tflite", cached),
    ]);

    const jsUrl = URL.createObjectURL(
      new Blob([wasmJs.slice().buffer], { type: "application/javascript" }),
    );
    const wasmUrl = URL.createObjectURL(
      new Blob([wasmBin.slice().buffer], { type: "application/wasm" }),
    );
    this.blobUrls.push(jsUrl, wasmUrl);

    const { ImageSegmenter: SegmenterCtor } = await import("@mediapipe/tasks-vision");
    const fileset = { wasmLoaderPath: jsUrl, wasmBinaryPath: wasmUrl };

    try {
      this.segmenter = await SegmenterCtor.createFromOptions(fileset, {
        baseOptions: {
          modelAssetBuffer: modelBytes,
          delegate: "GPU",
        },
        runningMode: "VIDEO",
        outputConfidenceMasks: true,
        outputCategoryMask: false,
      });
    } catch {
      this.segmenter = await SegmenterCtor.createFromOptions(fileset, {
        baseOptions: {
          modelAssetBuffer: modelBytes.slice(),
          delegate: "CPU",
        },
        runningMode: "VIDEO",
        outputConfidenceMasks: true,
        outputCategoryMask: false,
      });
    }
  }

  start(video: HTMLVideoElement, outputCanvas: HTMLCanvasElement): void {
    this.stop();
    const outCtx = outputCanvas.getContext("2d", { alpha: false });
    if (!outCtx || !this.segmenter) return;

    this.running = true;
    let lastTimestamp = -1;

    const tick = () => {
      if (!this.running || !this.segmenter) return;

      if (video.readyState >= 2) {
        const vw = video.videoWidth || 1280;
        const vh = video.videoHeight || 720;
        const targetW = Math.min(vw, 960);
        const targetH = Math.max(180, Math.round((vh / vw) * targetW));
        if (outputCanvas.width !== targetW || outputCanvas.height !== targetH) {
          outputCanvas.width = targetW;
          outputCanvas.height = targetH;
          this.fgCanvas.width = targetW;
          this.fgCanvas.height = targetH;
        }

        const now = Math.max(lastTimestamp + 1, Math.round(performance.now()));
        lastTimestamp = now;

        let result: ReturnType<ImageSegmenter["segmentForVideo"]> | null = null;
        try {
          result = this.segmenter.segmentForVideo(video, now);
          const confMask = result.confidenceMasks?.[0];
          if (confMask && this.maskCtx && this.fgCtx) {
            const mw = confMask.width;
            const mh = confMask.height;
            if (this.maskCanvas.width !== mw || this.maskCanvas.height !== mh) {
              this.maskCanvas.width = mw;
              this.maskCanvas.height = mh;
              this.maskImageData = this.maskCtx.createImageData(mw, mh);
            }

            const floats = confMask.getAsFloat32Array();
            const data = this.maskImageData!.data;
            for (let i = 0; i < floats.length; i++) {
              const alpha = Math.round(smoothstep(0.18, 0.72, floats[i]) * 255);
              const p = i * 4;
              data[p] = 255;
              data[p + 1] = 255;
              data[p + 2] = 255;
              data[p + 3] = alpha;
            }
            this.maskCtx.putImageData(this.maskImageData!, 0, 0);

            // 1. Blurred background (slightly overscaled to prevent dark Gaussian edges)
            const overscan = 1.05;
            const bw = targetW * overscan;
            const bh = targetH * overscan;
            outCtx.save();
            outCtx.filter = `blur(${this.blurPx}px)`;
            outCtx.drawImage(video, (targetW - bw) * 0.5, (targetH - bh) * 0.5, bw, bh);
            outCtx.restore();

            // 2. Sharp foreground cutout with feathered mask
            this.fgCtx.clearRect(0, 0, targetW, targetH);
            this.fgCtx.save();
            this.fgCtx.filter = "blur(2px)";
            this.fgCtx.drawImage(this.maskCanvas, 0, 0, targetW, targetH);
            this.fgCtx.restore();

            this.fgCtx.globalCompositeOperation = "source-in";
            this.fgCtx.drawImage(video, 0, 0, targetW, targetH);
            this.fgCtx.globalCompositeOperation = "source-over";

            // 3. Composite person over blurred background
            outCtx.drawImage(this.fgCanvas, 0, 0, targetW, targetH);
          } else {
            outCtx.drawImage(video, 0, 0, targetW, targetH);
          }
        } catch {
          outCtx.drawImage(video, 0, 0, targetW, targetH);
        } finally {
          result?.close();
        }
      }

      if (this.running) {
        // ~24 fps preview/capture cadence keeps CPU & GPU usage very light
        this.timerId = window.setTimeout(tick, 40);
      }
    };

    tick();
  }

  stop(): void {
    this.running = false;
    if (this.timerId !== null) {
      window.clearTimeout(this.timerId);
      this.timerId = null;
    }
  }

  dispose(): void {
    this.stop();
    if (this.segmenter) {
      try {
        this.segmenter.close();
      } catch {
        // Ignore close errors
      }
      this.segmenter = null;
    }
    for (const url of this.blobUrls) {
      URL.revokeObjectURL(url);
    }
    this.blobUrls = [];
    this.maskImageData = null;
  }
}
