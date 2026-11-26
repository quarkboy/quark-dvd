/** Fallback 8x8 MPEG-2 quantization matrices (single frontend copy for browser preview). */

import type { QuantMatrixPresetDef } from "../api/types";

export const FALLBACK_INTRA_QM: number[] = [
  8, 16, 19, 22, 26, 27, 29, 34,
  16, 16, 22, 24, 27, 29, 34, 37,
  19, 22, 26, 27, 29, 34, 34, 38,
  22, 22, 26, 27, 29, 34, 37, 40,
  22, 26, 27, 29, 32, 35, 40, 48,
  26, 27, 29, 32, 35, 40, 48, 58,
  26, 27, 29, 34, 38, 46, 56, 69,
  27, 29, 35, 38, 46, 56, 69, 83,
];

export const FALLBACK_NON_INTRA_QM: number[] = [
  16, 17, 18, 19, 20, 21, 22, 23,
  17, 18, 19, 20, 21, 22, 23, 24,
  18, 19, 20, 21, 22, 23, 24, 25,
  19, 20, 21, 22, 23, 24, 26, 27,
  20, 21, 22, 23, 25, 26, 27, 28,
  21, 22, 23, 24, 26, 27, 28, 30,
  22, 23, 24, 26, 27, 28, 30, 31,
  23, 24, 25, 27, 28, 30, 31, 33,
];

export const FALLBACK_MATRIX_PRESETS: QuantMatrixPresetDef[] = [
  {
    id: "hc-mpeg",
    label: "Quark Balanced (Default)",
    description: "Standard intra + gentle 16..33 non-intra roll-off; best all-around 2–8 Mbps.",
    intra: [...FALLBACK_INTRA_QM],
    nonIntra: [...FALLBACK_NON_INTRA_QM],
  },
  {
    id: "mpeg-default",
    label: "MPEG-2 Standard (ISO 13818-2)",
    description: "ISO/IEC 13818-2 standard intra matrix and flat-16 non-intra matrix.",
    intra: [...FALLBACK_INTRA_QM],
    nonIntra: Array(64).fill(16),
  },
];
