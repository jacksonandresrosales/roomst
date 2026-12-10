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

export function uint8ToBase64(bytes: Uint8Array): string {
  const chunkSize = 0x8000;
  let binary = "";
  for (let i = 0; i < bytes.length; i += chunkSize) {
    const slice = bytes.subarray(i, i + chunkSize);
    binary += String.fromCharCode(...slice);
  }
  return btoa(binary);
}

/**
 * Capture frames from a live `<video>` element and encode them into a looping GIF89a.
 * Runs cleanly without external binaries or workers.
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

  const sw = source instanceof HTMLVideoElement ? source.videoWidth || width : source.width || width;
  const sh = source instanceof HTMLVideoElement ? source.videoHeight || height : source.height || height;
  const scale = Math.max(width / sw, height / sh);
  const rw = sw * scale;
  const rh = sh * scale;
  const dx = (width - rw) * 0.5;
  const dy = (height - rh) * 0.5;

  for (let i = 0; i < totalFrames; i++) {
    ctx.drawImage(source, dx, dy, rw, rh);
    const imgData = ctx.getImageData(0, 0, width, height);
    captured.push({ rgba: imgData.data, delayMs });
    onProgress?.((i + 1) / totalFrames, "capture");
    if (i < totalFrames - 1) {
      await new Promise((r) => window.setTimeout(r, delayMs));
    }
  }

  // Boomerang appends reversed middle frames for a seamless loop with zero jump cut
  const frames: GifFrameInput[] =
    boomerang && captured.length > 2
      ? [...captured, ...captured.slice(1, -1).reverse()]
      : captured;

  onProgress?.(0.5, "encode");
  // Yield one tick so the UI updates before synchronous LZW encoding
  await new Promise((r) => window.setTimeout(r, 16));

  const bytes = encodeAnimatedGif({ width, height, frames });
  onProgress?.(1, "encode");

  return {
    bytes,
    base64: uint8ToBase64(bytes),
    frameCount: frames.length,
  };
}
