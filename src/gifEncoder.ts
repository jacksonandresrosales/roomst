export interface GifFrameInput {
  rgba: Uint8ClampedArray;
  delayMs: number;
}

export interface EncodeGifOptions {
  width: number;
  height: number;
  frames: GifFrameInput[];
}

// 4x4 Bayer matrix normalized around 0 (-0.5..+0.5) scaled for 6-level channels
const BAYER_4X4 = [
  -0.46875, 0.03125, -0.34375, 0.15625,
  0.28125, -0.21875, 0.40625, -0.09375,
  -0.28125, 0.21875, -0.40625, 0.09375,
  0.46875, -0.03125, 0.34375, -0.15625,
];

/**
 * Build a 256-color Global Color Table:
 * - Indices 0..215: 6x6x6 RGB cube (steps 0, 51, 102, 153, 204, 255)
 * - Indices 216..255: 40 extra neutral gray shades
 */
function buildPalette(): Uint8Array {
  const palette = new Uint8Array(256 * 3);
  let idx = 0;
  for (let r = 0; r < 6; r++) {
    for (let g = 0; g < 6; g++) {
      for (let b = 0; b < 6; b++) {
        palette[idx++] = r * 51;
        palette[idx++] = g * 51;
        palette[idx++] = b * 51;
      }
    }
  }
  for (let i = 0; i < 40; i++) {
    const v = Math.round(((i + 0.5) / 40) * 255);
    palette[idx++] = v;
    palette[idx++] = v;
    palette[idx++] = v;
  }
  return palette;
}

const PALETTE = buildPalette();

function quantizeFrame(rgba: Uint8ClampedArray, width: number, height: number): Uint8Array {
  const out = new Uint8Array(width * height);
  const step = 51;
  for (let y = 0; y < height; y++) {
    const rowShift = (y & 3) << 2;
    for (let x = 0; x < width; x++) {
      const p = (y * width + x) * 4;
      const d = BAYER_4X4[rowShift | (x & 3)] * step;
      const r = Math.max(0, Math.min(5, Math.round((rgba[p] + d) / step)));
      const g = Math.max(0, Math.min(5, Math.round((rgba[p + 1] + d) / step)));
      const b = Math.max(0, Math.min(5, Math.round((rgba[p + 2] + d) / step)));
      out[y * width + x] = r * 36 + g * 6 + b;
    }
  }
  return out;
}

function lzwEncode(indices: Uint8Array, minCodeSize: number): Uint8Array {
  const clearCode = 1 << minCodeSize;
  const eoiCode = clearCode + 1;

  // Flat hash table for (prefix << 8 | suffix) -> code (12-bit max = 4096 entries)
  const tableSize = 8192;
  const keys = new Int32Array(tableSize);
  const vals = new Int16Array(tableSize);

  const resetTable = () => {
    keys.fill(-1);
  };

  const chunks: number[] = [];
  let bitBuf = 0;
  let bitCount = 0;

  const emitCode = (code: number, width: number) => {
    bitBuf |= code << bitCount;
    bitCount += width;
    while (bitCount >= 8) {
      chunks.push(bitBuf & 0xff);
      bitBuf >>= 8;
      bitCount -= 8;
    }
  };

  resetTable();
  let codeWidth = minCodeSize + 1;
  let nextCode = eoiCode + 1;

  emitCode(clearCode, codeWidth);

  let prefix = indices[0];
  for (let i = 1; i < indices.length; i++) {
    const k = indices[i];
    const combined = (prefix << 8) | k;
    let slot = ((combined * 2654435761) >>> 0) & (tableSize - 1);

    let found = -1;
    while (keys[slot] !== -1) {
      if (keys[slot] === combined) {
        found = vals[slot];
        break;
      }
      slot = (slot + 1) & (tableSize - 1);
    }

    if (found !== -1) {
      prefix = found;
    } else {
      emitCode(prefix, codeWidth);
      if (nextCode < 4096) {
        keys[slot] = combined;
        vals[slot] = nextCode++;
        if (nextCode > 1 << codeWidth && codeWidth < 12) {
          codeWidth++;
        }
      } else {
        emitCode(clearCode, codeWidth);
        resetTable();
        codeWidth = minCodeSize + 1;
        nextCode = eoiCode + 1;
      }
      prefix = k;
    }
  }

  emitCode(prefix, codeWidth);
  emitCode(eoiCode, codeWidth);

  if (bitCount > 0) {
    chunks.push(bitBuf & 0xff);
  }

  return Uint8Array.from(chunks);
}

/** Encode RGBA frames into a looping GIF89a byte buffer without external dependencies. */
export function encodeAnimatedGif(options: EncodeGifOptions): Uint8Array {
  const { width, height, frames } = options;
  if (width <= 0 || height <= 0 || width > 65535 || height > 65535) {
    throw new Error("Dimensiones de GIF inválidas.");
  }
  if (frames.length === 0) {
    throw new Error("Se necesita al menos un cuadro para generar el GIF.");
  }

  const out: number[] = [];
  const pushBytes = (...bytes: number[]) => {
    for (const b of bytes) out.push(b & 0xff);
  };
  const pushU16 = (v: number) => {
    out.push(v & 0xff, (v >> 8) & 0xff);
  };
  const pushAscii = (s: string) => {
    for (let i = 0; i < s.length; i++) out.push(s.charCodeAt(i));
  };

  // Header
  pushAscii("GIF89a");

  // Logical Screen Descriptor (Global Color Table, 256 colors -> packed = 0xF7)
  pushU16(width);
  pushU16(height);
  pushBytes(0xf7, 0x00, 0x00);

  // Global Color Table (768 bytes)
  for (let i = 0; i < PALETTE.length; i++) {
    out.push(PALETTE[i]);
  }

  // Netscape 2.0 Application Extension for infinite looping (loop count = 0)
  pushBytes(0x21, 0xff, 0x0b);
  pushAscii("NETSCAPE2.0");
  pushBytes(0x03, 0x01, 0x00, 0x00, 0x00);

  const minCodeSize = 8;
  for (const frame of frames) {
    if (frame.rgba.length !== width * height * 4) {
      throw new Error("Tamaño de buffer RGBA no coincide con el ancho y alto del GIF.");
    }

    // Graphic Control Extension
    const delayCentiseconds = Math.max(2, Math.round(frame.delayMs / 10));
    pushBytes(0x21, 0xf9, 0x04, 0x00);
    pushU16(delayCentiseconds);
    pushBytes(0x00, 0x00);

    // Image Descriptor
    pushBytes(0x2c);
    pushU16(0);
    pushU16(0);
    pushU16(width);
    pushU16(height);
    pushBytes(0x00); // No local color table

    // LZW Image Data
    pushBytes(minCodeSize);
    const indexed = quantizeFrame(frame.rgba, width, height);
    const compressed = lzwEncode(indexed, minCodeSize);
    for (let offset = 0; offset < compressed.length; offset += 255) {
      const len = Math.min(255, compressed.length - offset);
      out.push(len);
      for (let j = 0; j < len; j++) {
        out.push(compressed[offset + j]);
      }
    }
    pushBytes(0x00); // Block terminator
  }

  // GIF Trailer
  pushBytes(0x3b);
  return Uint8Array.from(out);
}
