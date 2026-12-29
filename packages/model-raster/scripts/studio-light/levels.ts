/**
 * The blur levels kept from the viewer's studio light, sharpest first, in the order `light.rs`
 * reads them. The sharpest ones are for clear glass and polished metal.
 */
export const LEVELS = [
  { level: 1, size: 128 },
  { level: 2, size: 64 },
  { level: 3, size: 64 },
  { level: 4, size: 64 },
  { level: 5, size: 64 },
  { level: 6, size: 32 },
  { level: 7, size: 16 },
  { level: 8, size: 8 },
];
