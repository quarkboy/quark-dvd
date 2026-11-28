import { DEFAULT_VIDEO_FILTERS, type VideoFilterConfig } from "../api/types";

export interface EncoderPresetSettings {
  standard: "ntsc" | "pal" | "film";
  aspect: "16:9" | "4:3";
  resolution: "full" | "cropped" | "half_d1" | "sif";
  scaleMode: "stretch" | "letterbox" | "crop";
  bt709ToBt601: boolean;
  targetBitrateKbps: number;
  maxBitrateKbps: number;
  strictBuffer: boolean;
  muxReserveKbps: number;
  gopSize: number;
  bFrames: number;
  closedGop: boolean;
  tune: "standard" | "anime" | "film";
  interlace: "progressive" | "tff" | "bff";
  matrixPreset: string;
  useCustomMatrix: boolean;
  customIntra: number[];
  customNonIntra: number[];
  aqStrength: number;
  twoPass: boolean;
  trellis: boolean;
  psyTrellis: number;
  mbtree: boolean;
  jointBiMe: boolean;
  spectralCqm: boolean;
  intraVlc: "auto" | "b14" | "b15";
  adaptiveBFrames: boolean;
  adaptiveMatrix: boolean;
  intraDcPrecision: 0 | 1 | 2;
  sceneChangeThreshold: number;
  searchRange: number;
  profile: boolean;
  filters: VideoFilterConfig;
}

export interface SavedEncoderPreset {
  id: string;
  name: string;
  savedAt: string;
  settings: EncoderPresetSettings;
}

const STORAGE_KEY = "quark-studio.encoder-presets.v1";

export function loadSavedEncoderPresets(): SavedEncoderPreset[] {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return [];
    const parsed = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    return parsed.filter(
      (item): item is SavedEncoderPreset =>
        item &&
        typeof item === "object" &&
        typeof item.id === "string" &&
        typeof item.name === "string" &&
        item.settings &&
        typeof item.settings === "object"
    );
  } catch {
    return [];
  }
}

export function persistEncoderPresets(presets: SavedEncoderPreset[]): void {
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(presets));
  } catch {
    // Ignore storage quota or private-mode restrictions.
  }
}

export function normalizeEncoderPresetSettings(
  raw: Partial<EncoderPresetSettings>,
  fallback: EncoderPresetSettings
): EncoderPresetSettings {
  return {
    ...fallback,
    ...raw,
    customIntra:
      Array.isArray(raw.customIntra) && raw.customIntra.length === 64
        ? raw.customIntra.map((n) => Math.max(8, Math.min(255, Number(n) || 16)))
        : [...fallback.customIntra],
    customNonIntra:
      Array.isArray(raw.customNonIntra) && raw.customNonIntra.length === 64
        ? raw.customNonIntra.map((n) => Math.max(8, Math.min(255, Number(n) || 16)))
        : [...fallback.customNonIntra],
    filters: {
      ...DEFAULT_VIDEO_FILTERS,
      ...(fallback.filters ?? {}),
      ...(raw.filters ?? {}),
    },
  };
}

export function parseImportedEncoderPresets(
  jsonText: string,
  fallback: EncoderPresetSettings
): SavedEncoderPreset[] {
  const parsed = JSON.parse(jsonText) as unknown;
  const rows = Array.isArray(parsed)
    ? parsed
    : parsed && typeof parsed === "object"
      ? [parsed]
      : [];
  const out: SavedEncoderPreset[] = [];
  for (const row of rows) {
    if (!row || typeof row !== "object") continue;
    const obj = row as Record<string, unknown>;
    const rawSettings =
      obj.settings && typeof obj.settings === "object"
        ? (obj.settings as Partial<EncoderPresetSettings>)
        : (obj as Partial<EncoderPresetSettings>);
    const name =
      typeof obj.name === "string" && obj.name.trim()
        ? obj.name.trim()
        : `Imported Preset ${out.length + 1}`;
    out.push({
      id: typeof obj.id === "string" && obj.id ? obj.id : `preset-${Date.now()}-${out.length}`,
      name,
      savedAt: typeof obj.savedAt === "string" ? obj.savedAt : new Date().toISOString(),
      settings: normalizeEncoderPresetSettings(rawSettings, fallback),
    });
  }
  return out;
}
