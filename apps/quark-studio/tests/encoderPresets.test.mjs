import assert from "node:assert/strict";
import { after, test } from "node:test";
import { createServer } from "vite";

const vite = await createServer({
  configFile: false,
  optimizeDeps: { noDiscovery: true, include: [] },
  server: { middlewareMode: true, hmr: false },
});
after(() => vite.close());

const { DEFAULT_VIDEO_FILTERS } = await vite.ssrLoadModule("/src/api/types.ts");
const { normalizeEncoderPresetSettings, parseImportedEncoderPresets } = await vite.ssrLoadModule(
  "/src/domain/encoderPresets.ts"
);

const FALLBACK = {
  standard: "film",
  aspect: "16:9",
  resolution: "full",
  scaleMode: "stretch",
  bt709ToBt601: true,
  targetBitrateKbps: 4000,
  maxBitrateKbps: 8500,
  strictBuffer: false,
  muxReserveKbps: 1500,
  gopSize: 12,
  bFrames: 2,
  closedGop: true,
  tune: "standard",
  interlace: "progressive",
  matrixPreset: "hc-mpeg",
  useCustomMatrix: false,
  customIntra: Array(64).fill(16),
  customNonIntra: Array(64).fill(16),
  aqStrength: 0.75,
  twoPass: true,
  trellis: true,
  psyTrellis: 0.4,
  mbtree: true,
  jointBiMe: true,
  spectralCqm: false,
  intraVlc: "auto",
  adaptiveBFrames: true,
  adaptiveMatrix: true,
  intraDcPrecision: 2,
  sceneChangeThreshold: 0.35,
  searchRange: 16,
  profile: true,
  filters: { ...DEFAULT_VIDEO_FILTERS },
};

test("normalizeEncoderPresetSettings clamps matrices and merges partial filters", () => {
  const normalized = normalizeEncoderPresetSettings(
    {
      resolution: "half_d1",
      targetBitrateKbps: 2200,
      customIntra: Array(64).fill(999),
      customNonIntra: Array(10).fill(5), // invalid length -> falls back
      filters: { degrainEnabled: true, degrainThSad: 450 },
    },
    FALLBACK
  );
  assert.equal(normalized.resolution, "half_d1");
  assert.equal(normalized.targetBitrateKbps, 2200);
  assert.equal(normalized.customIntra.length, 64);
  assert.equal(normalized.customIntra[0], 255);
  assert.deepEqual(normalized.customNonIntra, FALLBACK.customNonIntra);
  assert.equal(normalized.filters.degrainEnabled, true);
  assert.equal(normalized.filters.degrainThSad, 450);
  assert.equal(normalized.filters.broadcastLimiter, false);
});

test("parseImportedEncoderPresets handles single objects, arrays, and raw settings", () => {
  const single = parseImportedEncoderPresets(
    JSON.stringify({
      id: "ep-batch",
      name: "Anime Episodes",
      settings: { tune: "anime", targetBitrateKbps: 3600 },
    }),
    FALLBACK
  );
  assert.equal(single.length, 1);
  assert.equal(single[0].id, "ep-batch");
  assert.equal(single[0].name, "Anime Episodes");
  assert.equal(single[0].settings.tune, "anime");
  assert.equal(single[0].settings.targetBitrateKbps, 3600);

  const batch = parseImportedEncoderPresets(
    JSON.stringify([
      { name: "VHS Half-D1", settings: { resolution: "half_d1", interlace: "tff" } },
      { resolution: "cropped", tune: "film" },
    ]),
    FALLBACK
  );
  assert.equal(batch.length, 2);
  assert.equal(batch[0].settings.resolution, "half_d1");
  assert.equal(batch[0].settings.interlace, "tff");
  assert.equal(batch[1].name, "Imported Preset 2");
  assert.equal(batch[1].settings.resolution, "cropped");
  assert.equal(batch[1].settings.tune, "film");

  assert.throws(() => parseImportedEncoderPresets("{not valid json", FALLBACK));
});
