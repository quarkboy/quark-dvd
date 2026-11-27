/** DVD-Video PGC 16-entry YCbCr CLUT palette & HLI button color scheme helpers. */

export const DEFAULT_PGC_CLUT: number[] = [
  0x00108080, 0x00eb8080, 0x00d29210, 0x00aa10a6, 0x0051f05a, 0x00912236, 0x00296ef0, 0x006bdeca,
  0x00408080, 0x00808080, 0x00c08080, 0x00b89c28, 0x00745cb8, 0x009c3848, 0x0066d464, 0x00988488,
];

export const DEFAULT_COLOR_SCHEMES: Array<[number, number]> = [
  [0x2130fff0, 0x5120fff0],
  [0x3120fff0, 0x1320fff0],
  [0xe120fff0, 0x21e0fff0],
];

export function ycbcrToCssHex(entry: number): string {
  const y = ((entry >> 16) & 0xff) - 16;
  const cr = ((entry >> 8) & 0xff) - 128;
  const cb = (entry & 0xff) - 128;
  const clamp = (v: number) => Math.max(0, Math.min(255, Math.round(v)));
  const r = clamp((298 * y + 409 * cr) / 256);
  const g = clamp((298 * y - 100 * cb - 208 * cr) / 256);
  const b = clamp((298 * y + 516 * cb) / 256);
  return `#${r.toString(16).padStart(2, "0")}${g.toString(16).padStart(2, "0")}${b.toString(16).padStart(2, "0")}`;
}

export function cssHexToYcbcr(hex: string): number {
  const clean = hex.replace("#", "");
  if (clean.length !== 6) return 0x00808080;
  const r = parseInt(clean.slice(0, 2), 16);
  const g = parseInt(clean.slice(2, 4), 16);
  const b = parseInt(clean.slice(4, 6), 16);
  const clamp = (v: number) => Math.max(0, Math.min(255, Math.round(v)));
  const y = clamp(16 + (65.481 * r + 128.553 * g + 24.966 * b) / 255);
  const cb = clamp(128 + (-37.797 * r - 74.203 * g + 112 * b) / 255);
  const cr = clamp(128 + (112 * r - 93.786 * g - 18.214 * b) / 255);
  return ((y << 16) | (cr << 8) | cb) >>> 0;
}

/** Extracts the 4-bit CLUT color index for pixel type (0..3) from an HLI scheme word. */
export function getSchemeColorIndex(word: number, pixelType: 0 | 1 | 2 | 3): number {
  const shift = 16 + pixelType * 4;
  return (word >>> shift) & 0xf;
}

/** Extracts the 4-bit contrast (0..15) for pixel type (0..3) from an HLI scheme word. */
export function getSchemeContrast(word: number, pixelType: 0 | 1 | 2 | 3): number {
  const shift = pixelType * 4;
  return (word >>> shift) & 0xf;
}

/** Sets the 4-bit CLUT color index for pixel type (0..3) in an HLI scheme word. */
export function setSchemeColorIndex(word: number, pixelType: 0 | 1 | 2 | 3, idx: number): number {
  const shift = 16 + pixelType * 4;
  const mask = ~(0xf << shift);
  return ((word & mask) | ((idx & 0xf) << shift)) >>> 0;
}

/** Sets the 4-bit contrast (0..15) for pixel type (0..3) in an HLI scheme word. */
export function setSchemeContrast(
  word: number,
  pixelType: 0 | 1 | 2 | 3,
  contrast: number
): number {
  const shift = pixelType * 4;
  const mask = ~(0xf << shift);
  return ((word & mask) | ((contrast & 0xf) << shift)) >>> 0;
}
