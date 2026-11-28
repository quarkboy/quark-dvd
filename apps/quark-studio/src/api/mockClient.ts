/** Browser-preview mock implementation of `QuarkClient` (no Tauri runtime required). */

import { DEFAULT_PROJECT, normalizeProject } from "../domain/project";
import { FALLBACK_MATRIX_PRESETS } from "../domain/quantMatrices";
import type { QuarkClient } from "./client";
import type { PstdTelemetryPoint, VmSnapshot } from "./types";

let mockVmBtn = 1;
let mockVmKind: "menu" | "title" = "menu";

function makeMockVmSnapshot(traceLine: string): VmSnapshot {
  return {
    domain: mockVmKind === "menu" ? "Vtsm" : "VtsTitle",
    status:
      mockVmKind === "menu"
        ? { kind: "menu", vts: 1, pgcn: 1, button: mockVmBtn }
        : { kind: "title", vts: 1, title: 1, pgcn: 1, cell: 1 },
    highlightedButton: mockVmBtn,
    gprm: Array(16).fill(0),
    sprm: Array(24).fill(0),
    trace: [traceLine],
  };
}

export const mockClient: QuarkClient = {
  verifyDisc: async () => {
    const samples: PstdTelemetryPoint[] = Array.from({ length: 40 }, (_, i) => {
      const t = i * 0.25;
      const wave = Math.sin(i * 0.45) * 1.4 + Math.cos(i * 0.22) * 0.9;
      const videoMbps = Math.max(2.2, Math.min(8.6, 5.8 + wave));
      const muxMbps = Math.min(9.6, videoMbps + 0.65);
      return {
        timeSec: Number(t.toFixed(2)),
        muxMbps: Number(muxMbps.toFixed(2)),
        videoMbps: Number(videoMbps.toFixed(2)),
        videoBufPct: Number((38 + Math.sin(i * 0.38) * 24).toFixed(1)),
        audioBufPct: Number((28 + Math.cos(i * 0.7) * 18).toFixed(1)),
        spuBufPct: i % 10 === 4 ? 16.5 : 2.0,
      };
    });
    return {
      ok: true,
      errors: 0,
      warnings: 1,
      diagnostics: [
        {
          severity: "warning",
          code: "DVD-HLI-008",
          location: "VTS_01_0.VOB/Cell(vob=1,cell=1)",
          message: "Preview mode: open in Tauri desktop app to run live Rust quark-verify on disk.",
        },
      ],
      pstdAnalysis: {
        totalPacks: 1420,
        peakMuxMbps: 8.62,
        peakVideoMbps: 7.97,
        peakVideoBufBytes: 147_290,
        peakAudioBufBytes: 1_884,
        peakSpuBufBytes: 8_780,
        underflowCount: 0,
        overflowCount: 0,
        samples,
      },
    };
  },

  listVerifyRules: async () => [],

  inspectDisc: async () => ({
    specVersion: "0x0011",
    provider: "QUARK-DVD MASTERING SUITE",
    vtsCount: 2,
    titles: [
      { index: 1, vts: 1, vtsTitle: 1, chapters: 8, angles: 1, startSector: 412 },
      { index: 2, vts: 2, vtsTitle: 1, chapters: 3, angles: 1, startSector: 142800 },
    ],
    vts: [
      {
        vts: 1,
        standard: "Ntsc",
        aspect: "Ratio16x9",
        audioStreams: 2,
        subpStreams: 3,
        pgcCount: 2,
        vobuCount: 1840,
      },
      {
        vts: 2,
        standard: "Ntsc",
        aspect: "Ratio16x9",
        audioStreams: 1,
        subpStreams: 1,
        pgcCount: 1,
        vobuCount: 410,
      },
    ],
  }),

  checkTitleAsset: async () => {
    throw new Error("Open this project in Studio Desktop to check its media files.");
  },
  probeAsset: async () => ({
    kind: "video",
    codec: "MPEG-2",
    standard: "Ntsc",
    width: 720,
    height: 480,
    bitrateKbps: 6000,
    gops: 6,
    frames: 72,
    compliant: true,
  }),

  compileDvdScript: async () => ({ commands: [] }),
  inspectQvm: async () => {
    throw new Error("Open Studio Desktop to compile QVM with the native compiler.");
  },
  debugQvm: async () => {
    throw new Error("Open Studio Desktop to run the native VM debugger.");
  },
  closeQvmDebug: async () => {},
  navigationStarts: async () => {
    throw new Error("Open Studio Desktop to read the navigation layout.");
  },

  closeRoute: async () => {},
  routeStep: async () => {
    throw new Error("Open Studio on the desktop to run playback routes.");
  },
  vmBoot: async () => {
    mockVmBtn = 1;
    mockVmKind = "menu";
    return makeMockVmSnapshot("Preview VM booted -> VTSM 1 PGC 1 (Button 1)");
  },

  vmPressDir: async (dir) => {
    mockVmBtn =
      dir === "down" || dir === "right" ? Math.min(2, mockVmBtn + 1) : Math.max(1, mockVmBtn - 1);
    return makeMockVmSnapshot(`Preview VM dir=${dir} -> Button ${mockVmBtn}`);
  },

  vmActivate: async () => {
    mockVmKind = "title";
    return makeMockVmSnapshot(`Preview VM activate Button ${mockVmBtn} -> Playing Title 1`);
  },

  vmAdvanceMenu: async () => {
    throw new Error("Menu playback requires Studio Desktop.");
  },
  vmFinishTitle: async () => {
    mockVmKind = "menu";
    return makeMockVmSnapshot("Preview VM title finished -> VTSM 1 PGC 1");
  },

  saveProjectFile: async (_path, project) => {
    localStorage.setItem("quark-project", JSON.stringify(project, null, 2));
  },

  loadProjectFile: async () => {
    const raw = localStorage.getItem("quark-project") ?? JSON.stringify(DEFAULT_PROJECT);
    return normalizeProject(JSON.parse(raw));
  },

  listDirEntries: async (path) => ({ path: path || "/", parent: "/", entries: [] }),

  getDefaultPaths: async () => ({
    documentsDir: ".",
    projectPath: "./project.quark.json",
    outputDir: "./authored-disc",
    isoPath: "./authored-disc.iso",
  }),

  listTemplates: async () => [
    {
      id: "01_feature_film_ntsc",
      name: "01 - Feature Film (NTSC 16:9)",
      description:
        "Motion Root Menu, 4-Chapter Scene Selection, Audio/Subtitle Setup, 3 AC-3 tracks, 2 SPU tracks.",
      standard: "NTSC",
      aspect: "16:9",
      path: "templates/01_feature_film_ntsc/project.quark.json",
    },
  ],

  loadTemplate: async () => structuredClone(DEFAULT_PROJECT),

  importDestination: async () => ({ occupied: false, projectPath: null }),
  importDisc: async (_discPath, targetDir) => ({
    ok: true,
    projectPath: `${targetDir}/project.quark.json`,
    assetsDir: `${targetDir}/assets`,
    menusImported: 1,
    titlesImported: 1,
    assetsExtracted: 2,
    project: structuredClone(DEFAULT_PROJECT),
  }),

  extractNavGraph: async () => ({
    vtsCount: 2,
    nodes: [
      {
        id: "FP",
        domain: "FP",
        vts: 0,
        pgcn: 0,
        label: "FP_PGC",
        subtitle: "First-Play",
        cells: 0,
        duration: "",
        pre: ["g0 = 1", "JumpSS VTSM vts=1, tt=1, menu=3"],
        post: [],
        cell: [],
        preQvm: "// FP_PGC Pre\ng0 = 1;\njump_ss_vtsm(1, 1, 3);\n",
        postQvm: "// (no commands)\n",
      },
      {
        id: "VMGM:1",
        domain: "VMGM",
        vts: 0,
        pgcn: 1,
        label: "VMGM Title Menu (PGC 1)",
        subtitle: "0 cell(s) · 00:00:00.00",
        cells: 0,
        duration: "00:00:00.00",
        pre: ["JumpSS VTSM vts=1, tt=1, menu=3"],
        post: [],
        cell: [],
        preQvm: "// VMGM Title Menu Pre\njump_ss_vtsm(1, 1, 3);\n",
        postQvm: "// (no commands)\n",
      },
      {
        id: "VTSM:1:1",
        domain: "VTSM",
        vts: 1,
        pgcn: 1,
        label: "VTS_01 Root Menu (PGC 1)",
        subtitle: "1 cell(s) · 00:00:30.00",
        cells: 1,
        duration: "00:00:30.00",
        pre: ["SetHL_BTN 1 (1024)"],
        post: ["LinkPGCN 1"],
        cell: [],
        preQvm: "// VTS_01 Root Menu Pre\nset_hl_btn(1);\n",
        postQvm: "// VTS_01 Root Menu Post\nlink_pgcn(1);\n",
      },
      {
        id: "VTST:1:1",
        domain: "VTST",
        vts: 1,
        pgcn: 1,
        label: "VTS_01 Title PGC 1",
        subtitle: "8 cell(s) · 01:32:14.00",
        cells: 8,
        duration: "01:32:14.00",
        pre: [],
        post: ["CallSS VTSM menu=3 (rsm=1)"],
        cell: [],
        preQvm: "// (no commands)\n",
        postQvm: "// VTS_01 Title PGC 1 Post\ncall_ss_vtsm(3, 1);\n",
      },
    ],
    edges: [
      { from: "FP", to: "VTSM:1:1", label: "JumpSS VTSM vts=1, tt=1, menu=3" },
      { from: "VMGM:1", to: "VTSM:1:1", label: "JumpSS VTSM vts=1, tt=1, menu=3" },
      { from: "VTSM:1:1", to: "VTST:1:1", label: "JumpVTS_TT 1" },
      { from: "VTST:1:1", to: "VTSM:1:1", label: "CallSS VTSM menu=3 (rsm=1)" },
    ],
  }),

  extractMenus: async () => ({ menus: [] }),
  readImageDataUrl: async () => "",
  readAudioDataUrl: async () => "",
  scanAssetFolder: async () => [],
  writeScenePages: async () => {
    throw new Error("Create scene artwork in the desktop application.");
  },
  decodeChapterStill: async () => "",
  decodeVideoFrame: async (_path, frameIndex) => ({
    frameIndex,
    gopIndex: 0,
    totalFrames: 1,
    fps: 29.97,
    width: 720,
    height: 480,
    dataUrl: "",
  }),
  decodeFlowStill: async () => "",
  decodeMpeg2Preview: async () => "",
  decodeSubtitlePreview: async () => null,
  subtitleTimeline: async () => [],
  decodeDiscMenuPreview: async () => "",
  chapterTimeline: async () => {
    throw new Error("Open the desktop app to index title video.");
  },
  snapChapters: async (_videoPath, _celltimesText, standard) => ({
    standard,
    totalGops: 1,
    totalFrames: 12,
    chapters: [],
  }),
  planLayerBreak: async () => ({ totalSectors: 0, isDvd9: false, plans: [] }),

  findRelinkCandidates: async () => {
    throw new Error("Locate project media in the desktop app.");
  },
  inspectBuildOutputs: async () => ({ folder: null, iso: null }),
  preflightProject: async () => ({ findings: [], revision: "preview", streamBytes: 0 }),
  testTitleEnd: async () => {
    throw new Error("Run this playback test in the desktop application.");
  },
  testBuiltButton: async () => {
    throw new Error("Run this playback test in the desktop application.");
  },
  menuBankChapters: async () => {
    throw new Error("Open Studio on the desktop to inspect imported navigation.");
  },
  buildStatus: async () => ({}),
  cancelBuild: async () => ({ accepted: false }),
  buildDisc: async (project) => ({
    ok: true,
    volumeId: project.settings.volumeId,
    videoTsDir: `${project.settings.outputDir}/VIDEO_TS`,
    isoPath: project.settings.isoPath || null,
    totalSectors: 512,
    verifyErrors: 0,
    verifyWarnings: 0,
    files: [
      "VIDEO_TS.IFO",
      "VIDEO_TS.BUP",
      "VTS_01_0.IFO",
      "VTS_01_0.VOB",
      "VTS_01_1.VOB",
      "VTS_01_0.BUP",
    ],
  }),

  getQuantMatrixPresets: async () =>
    FALLBACK_MATRIX_PRESETS.map((p) => ({ ...p, intra: [...p.intra], nonIntra: [...p.nonIntra] })),

  detectEncoderTools: async () => ({
    os: "linux",
    ffmpeg: { available: true, path: "ffmpeg", version: "ffmpeg version 6.1 (browser preview)" },
    vspipe: { available: false, path: "", version: "" },
  }),

  encodeAudio: async () => {
    throw new Error("Open the desktop app to encode a local WAV file.");
  },
  encodeMpeg2Video: async (req) => ({
    ok: true,
    outputPath: req.outputPath,
    framesEncoded: 240,
    iFrames: 20,
    pFrames: 60,
    bFrames: 160,
    sceneCuts: 2,
    totalBytes: Math.round((req.targetBitrateKbps * 1000 * 10) / 8),
    avgBitrateMbps: req.targetBitrateKbps / 1000,
    peak1sBitrateMbps: Math.min(req.maxBitrateKbps / 1000, (req.targetBitrateKbps / 1000) * 1.45),
    minVbvBits: 420_000,
    maxVbvBits: 1_835_008,
    vbvUnderflows: 0,
    vbvReencodes: 0,
    avgQScale: 4.8,
    avgPsnrY: 47.2,
    elapsedMs: 920.0,
    fps: 260.8,
    profile: req.profile
      ? {
          pass1WallMs: 280,
          pass2WallMs: 640,
          ioReadWallMs: 38,
          vbvReencodeWallMs: 0,
          autovlcWallMs: 72,
          meCpuMs: 790,
          mcFetchCpuMs: 52,
          quantDctCpuMs: 3100,
          trellisCpuMs: 2200,
          rdoCpuMs: 610,
          vlcWriteCpuMs: 68,
        }
      : undefined,
  }),

  injectLine21Cc: async (_m2vPath, _sccPath, outputPath) => ({
    ok: true,
    outputPath,
    captionPairs: 42,
    totalBytes: 128_000,
  }),

  extractLine21Cc: async (_m2vPath, outputSccPath) => ({
    ok: true,
    outputPath: outputSccPath,
    field1: true,
    field2: false,
    totalBytes: 512,
  }),

  saveTextFile: async () => {},

  readSubpictureSource: async () => ({ content: JSON.stringify({ version: 1, cues: [] }) }),

  prepareSubpictures: async <T = { bytes: number }>() => ({ bytes: 0 }) as T,

  menuOverlayProof: async <T = unknown>() =>
    ({ dataUrl: "", width: 0, height: 0, x: 0, y: 0 }) as T,

  titleOverlayProof: async <T = unknown>() =>
    ({ dataUrl: "", width: 0, height: 0, x: 0, y: 0 }) as T,

  exportDdp: async (req) => ({
    outputDir: req.outputDir,
    totalSectors: req.layer0Sectors || 2048,
    layer0Sectors: req.layer0Sectors || 2048,
    layer1Sectors: 0,
    trackPath: req.trackPath,
    mdsPath: req.mdsPath ?? "",
  }),

  muxAngles: async (anglePaths, outputPath) => ({
    outputPath,
    angles: anglePaths.length,
    sectors: 256,
    nvPacks: 12,
    bytes: 256 * 2048,
  }),

  injectBov: async (req) => ({
    outputPath: req.outputPath,
    patchedNvPacks: 8,
    startPtm: req.startPtm,
    endPtm: req.endPtm,
  }),

  prepareLpcm: async (_inputPath, outputPath) => ({
    outputPath,
    channels: 2,
    sampleRateHz: 48000,
    bitrateKbps: 1536,
    bytes: 192000,
  }),
};
