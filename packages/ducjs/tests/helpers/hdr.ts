/** A Radiance HDR file of one color. Large sizes keep only the header, as a hostile file would. */
export const hdr = (width: number, height: number, { header = "FORMAT=32-bit_rle_rgbe\n", size = `-Y ${height} +X ${width}\n` } = {}) => {
  const text = new TextEncoder().encode(`#?RADIANCE\n${header}\n${size}`);
  const count = width * height > 1e6 ? 1 : width * height;
  const bytes = new Uint8Array(text.length + count * 4);
  bytes.set(text);
  for (let i = 0; i < count; i++) bytes.set([128, 64, 32, 129], text.length + i * 4);
  return bytes;
};
