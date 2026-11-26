/** Hardware DVD-Video Book Part 3 constants and limit helpers. */

export const FRAME_W = 720;
export const FRAME_H_NTSC = 480;
export const FRAME_H_PAL = 576;

export const MAX_HLI_BUTTONS = 36;
export const MAX_AUDIO_STREAMS = 8;
export const MAX_SUBP_STREAMS = 32;

export const VIDEO_MAX_KBPS = 9800;
export const MUX_MAX_MBPS = 10.08;
export const SPU_BUFFER_BYTES = 53_248; // 52 KiB hardware SPU buffer

export function frameHeight(standard: "NTSC" | "PAL" | "ntsc" | "pal" | "film"): number {
  return standard === "PAL" || standard === "pal" ? FRAME_H_PAL : FRAME_H_NTSC;
}

export function gopCap(standard: "ntsc" | "pal" | "film"): number {
  if (standard === "pal") return 15;
  if (standard === "film") return 12;
  return 18;
}

export function letterboxBarHeight(standard: "NTSC" | "PAL"): number {
  return standard === "PAL" ? 72 : 60;
}
