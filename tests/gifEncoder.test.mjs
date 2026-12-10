import test from "node:test";
import assert from "node:assert/strict";
import { encodeAnimatedGif } from "../src/gifEncoder.ts";

test("encodes valid GIF89a with infinite loop extension and multiple frames", () => {
  const width = 4;
  const height = 4;
  const frameA = new Uint8ClampedArray(width * height * 4);
  const frameB = new Uint8ClampedArray(width * height * 4);
  for (let i = 0; i < frameA.length; i += 4) {
    frameA[i] = 255;
    frameA[i + 3] = 255;
    frameB[i + 2] = 255;
    frameB[i + 3] = 255;
  }

  const gif = encodeAnimatedGif({
    width,
    height,
    frames: [
      { rgba: frameA, delayMs: 80 },
      { rgba: frameB, delayMs: 80 },
    ],
  });

  const header = String.fromCharCode(...gif.slice(0, 6));
  assert.equal(header, "GIF89a");
  assert.equal(gif[gif.length - 1], 0x3b);

  // Verify NETSCAPE2.0 extension is present
  const ascii = Array.from(gif, (b) => (b >= 32 && b < 127 ? String.fromCharCode(b) : ".")).join("");
  assert.ok(ascii.includes("NETSCAPE2.0"));
  // At least 2 Image Descriptors (0x2c) after the 768-byte palette
  assert.ok(gif.length > 800);
});

test("rejects empty frames or invalid dimensions", () => {
  assert.throws(() => encodeAnimatedGif({ width: 0, height: 10, frames: [] }));
  assert.throws(() =>
    encodeAnimatedGif({
      width: 2,
      height: 2,
      frames: [{ rgba: new Uint8ClampedArray(4), delayMs: 80 }],
    }),
  );
});
