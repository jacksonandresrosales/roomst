import { encodeAnimatedGif, type GifFrameInput } from "./gifEncoder";

export interface RecordGifOptions {
  source: HTMLVideoElement | HTMLCanvasElement;
  durationSeconds: number;
  boomerang: boolean;
  fps?: number;
  width?: number;
  height?: number;
  onProgress?: (fraction: number, phase: "capture" | "encode") => void;
}

export interface RecordedGifResult {
  bytes: Uint8Array;
  base64: string;
  frameCount: number;
}

export interface RecordWebmLoopOptions {
  source: HTMLVideoElement | HTMLCanvasElement;
  durationSeconds: number;
  crossfade: boolean;
  fps?: number;
  onProgress?: (fraction: number, phase: "capture" | "encode") => void;
}

export interface RecordedWebmResult {
  bytes: Uint8Array;
  base64: string;
  mimeType: string;
}

export function uint8ToBase64(bytes: Uint8Array): string {
  const chunkSize = 0x8000;
  let binary = "";
  for (let i = 0; i < bytes.length; i += chunkSize) {
    const slice = bytes.subarray(i, i + chunkSize);
    binary += String.fromCharCode(...slice);
  }
  return btoa(binary);
}

function getSourceDimensions(source: HTMLVideoElement | HTMLCanvasElement): { sw: number; sh: number } {
  if (source instanceof HTMLVideoElement) {
    return {
      sw: source.videoWidth || 1280,
      sh: source.videoHeight || 720,
    };
  }
  return {
    sw: source.width || 960,
    sh: source.height || 540,
  };
}

function drawCover(
  ctx: CanvasRenderingContext2D,
  source: CanvasImageSource,
  sw: number,
  sh: number,
  dw: number,
  dh: number,
): void {
  const scale = Math.max(dw / sw, dh / sh);
  const rw = sw * scale;
  const rh = sh * scale;
  const dx = (dw - rw) * 0.5;
  const dy = (dh - rh) * 0.5;
  ctx.drawImage(source, dx, dy, rw, rh);
}

function pickWebmMimeType(): string {
  const candidates = [
    "video/webm;codecs=vp9",
    "video/webm;codecs=vp8",
    "video/webm",
  ];
  for (const mime of candidates) {
    if (typeof MediaRecorder !== "undefined" && MediaRecorder.isTypeSupported(mime)) {
      return mime;
    }
  }
  return "video/webm";
}

/**
 * Record a true-color HD WebM loop (24 fps) using MediaRecorder.
 * When `crossfade` is enabled, buffers only the first ~0.45s as ImageBitmaps and
 * alpha-dissolves the end of the clip into those opening frames so all motion
 * remains strictly forward in time without robotic reverse motion.
 */
export async function recordVideoToWebmLoop(
  options: RecordWebmLoopOptions,
): Promise<RecordedWebmResult> {
  const { source, durationSeconds, crossfade, fps = 24, onProgress } = options;

  if (source instanceof HTMLVideoElement && source.readyState < 2) {
    throw new Error("La cámara aún no está lista.");
  }

  const { sw, sh } = getSourceDimensions(source);
  const outW = Math.min(sw, 1280);
  const outH = Math.max(360, Math.round((sh / sw) * outW));

  const canvas = document.createElement("canvas");
  canvas.width = outW;
  canvas.height = outH;
  const ctx = canvas.getContext("2d", { alpha: false });
  if (!ctx) {
    throw new Error("No se pudo crear el canvas de grabación.");
  }

  // Draw initial frame before starting MediaRecorder
  drawCover(ctx, source, sw, sh, outW, outH);

  const mimeType = pickWebmMimeType();
  const stream = canvas.captureStream(fps);
  const recorder = new MediaRecorder(stream, {
    mimeType,
    videoBitsPerSecond: 1_800_000,
  });

  const chunks: BlobPart[] = [];
  recorder.ondataavailable = (e) => {
    if (e.data && e.data.size > 0) chunks.push(e.data);
  };

  const stoppedPromise = new Promise<Blob>((resolve, reject) => {
    recorder.onstop = () => resolve(new Blob(chunks, { type: "video/webm" }));
    recorder.onerror = () => reject(new Error("Error codificando el video WebM."));
  });

  const frameMs = 1000 / fps;
  const totalFrames = Math.max(24, Math.round(durationSeconds * fps));
  const fadeFrames = crossfade ? Math.min(11, Math.floor(totalFrames / 4)) : 0;
  const headBitmaps: ImageBitmap[] = [];

  recorder.start(250);

  try {
    for (let i = 0; i < totalFrames; i++) {
      const tickStart = performance.now();
      const { sw: curW, sh: curH } = getSourceDimensions(source);

      ctx.globalAlpha = 1;
      drawCover(ctx, source, curW, curH, outW, outH);

      if (fadeFrames > 0 && i < fadeFrames) {
        const snap = await createImageBitmap(canvas);
        headBitmaps.push(snap);
      } else if (fadeFrames > 0 && i >= totalFrames - fadeFrames) {
        const idx = i - (totalFrames - fadeFrames);
        const head = headBitmaps[idx];
        if (head) {
          const alpha = (idx + 1) / (fadeFrames + 1);
          ctx.globalAlpha = alpha;
          ctx.drawImage(head, 0, 0, outW, outH);
          ctx.globalAlpha = 1;
        }
      }

      onProgress?.((i + 1) / totalFrames, "capture");
      if (i < totalFrames - 1) {
        const elapsed = performance.now() - tickStart;
        const waitMs = Math.max(4, Math.round(frameMs - elapsed));
        await new Promise((r) => window.setTimeout(r, waitMs));
      }
    }
  } finally {
    for (const bmp of headBitmaps) {
      try {
        bmp.close();
      } catch {
        // Ignore already-closed bitmaps
      }
    }
  }

  onProgress?.(0.5, "encode");
  recorder.stop();
  for (const t of stream.getTracks()) {
    t.stop();
  }

  const blob = await stoppedPromise;
  const bytes = new Uint8Array(await blob.arrayBuffer());
  onProgress?.(1, "encode");

  return {
    bytes,
    base64: uint8ToBase64(bytes),
    mimeType: "video/webm",
  };
}

/**
 * Capture frames from a live `<video>` or `<canvas>` element and encode them into a looping GIF89a.
 */
export async function recordVideoToGif(options: RecordGifOptions): Promise<RecordedGifResult> {
  const {
    source,
    durationSeconds,
    boomerang,
    fps = 12,
    width = 480,
    height = 270,
    onProgress,
  } = options;

  if (source instanceof HTMLVideoElement && source.readyState < 2) {
    throw new Error("La cámara aún no está lista.");
  }

  const canvas = document.createElement("canvas");
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext("2d", { willReadFrequently: true, alpha: false });
  if (!ctx) {
    throw new Error("No se pudo crear el contexto de captura.");
  }

  const delayMs = Math.round(1000 / fps);
  const totalFrames = Math.max(4, Math.round(durationSeconds * fps));
  const captured: GifFrameInput[] = [];

  const { sw, sh } = getSourceDimensions(source);

  for (let i = 0; i < totalFrames; i++) {
    drawCover(ctx, source, sw, sh, width, height);
    const imgData = ctx.getImageData(0, 0, width, height);
    captured.push({ rgba: imgData.data, delayMs });
    onProgress?.((i + 1) / totalFrames, "capture");
    if (i < totalFrames - 1) {
      await new Promise((r) => window.setTimeout(r, delayMs));
    }
  }

  const frames: GifFrameInput[] =
    boomerang && captured.length > 2
      ? [...captured, ...captured.slice(1, -1).reverse()]
      : captured;

  onProgress?.(0.5, "encode");
  await new Promise((r) => window.setTimeout(r, 16));

  const bytes = encodeAnimatedGif({ width, height, frames });
  onProgress?.(1, "encode");

  return {
    bytes,
    base64: uint8ToBase64(bytes),
    frameCount: frames.length,
  };
}
