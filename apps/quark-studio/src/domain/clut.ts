/** DVD-Video PGC 16-entry YCbCr CLUT palette & HLI button color scheme helpers. */

export const DEFAULT_PGC_CLUT: number[] = [
  0x00108080, 0x00eb8080, 0x00d21092, 0x00aaa610,
  0x00515af0, 0x00913622, 0x0029f06e, 0x006bcade,
  0x00408080, 0x00808080, 0x00c08080, 0x00b8289c,
  0x0074b85c, 0x009c4838, 0x006664d4, 0x00988884,
];

export const DEFAULT_COLOR_SCHEMES: Array<[number, number]> = [
  [0x2130ff00, 0x5120ff00],
  [0x3120ff00, 0x1320ff00],
  [0xe120ff00, 0x21e0ff00],
];

export function ycbcrToCssHex(entry: number): string {
  const y = (entry >> 16) & 0xff;
  const cr = ((entry >> 8) & 0xff) - 128;
  const cb = (entry & 0xff) - 128;
  const clamp = (v: number) => Math.max(0, Math.min(255, Math.round(v)));
  const r = clamp(y + 1.402 * cr);
  const g = clamp(y - 0.344136 * cb - 0.714136 * cr);
  const b = clamp(y + 1.772 * cb);
  return `#${r.toString(16).padStart(2, "0")}${g.toString(16).padStart(2, "0")}${b.toString(16).padStart(2, "0")}`;
}

export function cssHexToYcbcr(hex: string): number {
  const clean = hex.replace("#", "");
  if (clean.length !== 6) return 0x00808080;
  const r = parseInt(clean.slice(0, 2), 16);
  const g = parseInt(clean.slice(2, 4), 16);
  const b = parseInt(clean.slice(4, 6), 16);
  const clamp = (v: number) => Math.max(0, Math.min(255, Math.round(v)));
  const y = clamp(0.299 * r + 0.587 * g + 0.114 * b);
  const cb = clamp(128 - 0.168736 * r - 0.331264 * g + 0.5 * b);
  const cr = clamp(128 + 0.5 * r - 0.418688 * g - 0.081312 * b);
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
export function setSchemeContrast(word: number, pixelType: 0 | 1 | 2 | 3, contrast: number): number {
  const shift = pixelType * 4;
  const mask = ~(0xf << shift);
  return ((word & mask) | ((contrast & 0xf) << shift)) >>> 0;
}
