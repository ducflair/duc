import { zlibSync } from "fflate";
import tinycolor from "tinycolor2";

/** Straight-alpha RGBA. */
export interface Pixels {
  pixels: Uint8Array;
  width: number;
  height: number;
}

/** Puts a CSS color behind straight-alpha pixels. */
export const fillBehind = ({ pixels }: Pixels, color: string): void => {
  const parsed = tinycolor(color);
  if (!parsed.isValid()) throw new Error(`Unsupported background color: ${color}`);
  const { r, g, b, a } = parsed.toRgb();
  const behind = [r, g, b];
  for (let i = 0; i < pixels.length; i += 4) {
    const front = pixels[i + 3] / 255;
    const rest = a * (1 - front);
    const alpha = front + rest;
    if (alpha <= 0) continue;
    for (let channel = 0; channel < 3; channel++) {
      pixels[i + channel] = Math.round((pixels[i + channel] * front + behind[channel] * rest) / alpha);
    }
    pixels[i + 3] = Math.round(alpha * 255);
  }
};

const CRC_TABLE = Uint32Array.from({ length: 256 }, (_, n) => {
  let value = n;
  for (let bit = 0; bit < 8; bit++) value = value & 1 ? 0xedb88320 ^ (value >>> 1) : value >>> 1;
  return value;
});

const crc32 = (bytes: Uint8Array) => {
  let crc = 0xffffffff;
  for (const byte of bytes) crc = CRC_TABLE[(crc ^ byte) & 0xff] ^ (crc >>> 8);
  return (crc ^ 0xffffffff) >>> 0;
};

const chunk = (type: string, data: Uint8Array) => {
  const result = new Uint8Array(data.length + 12);
  const view = new DataView(result.buffer);
  view.setUint32(0, data.length);
  result.set(new TextEncoder().encode(type), 4);
  result.set(data, 8);
  view.setUint32(data.length + 8, crc32(result.subarray(4, data.length + 8)));
  return result;
};

export const encodePng = ({ pixels, width, height }: Pixels): Uint8Array => {
  const header = new Uint8Array(13);
  const view = new DataView(header.buffer);
  view.setUint32(0, width);
  view.setUint32(4, height);
  header.set([8, 6, 0, 0, 0], 8);
  const stride = width * 4;
  // Each row stores its difference from the row above (filter 2), which suits flat shading.
  const rows = new Uint8Array((stride + 1) * height);
  for (let y = 0; y < height; y++) {
    const start = y * (stride + 1);
    rows[start] = 2;
    for (let x = 0; x < stride; x++) {
      rows[start + 1 + x] = pixels[y * stride + x] - (y ? pixels[(y - 1) * stride + x] : 0);
    }
  }
  const parts = [
    Uint8Array.of(137, 80, 78, 71, 13, 10, 26, 10),
    chunk("IHDR", header),
    chunk("IDAT", zlibSync(rows)),
    chunk("IEND", new Uint8Array()),
  ];
  const png = new Uint8Array(parts.reduce((length, part) => length + part.length, 0));
  parts.reduce((offset, part) => (png.set(part, offset), offset + part.length), 0);
  return png;
};
