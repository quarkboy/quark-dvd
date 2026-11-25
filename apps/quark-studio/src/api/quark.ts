import { invoke } from "@tauri-apps/api/core";

export interface Diagnostic {
  severity: "info" | "warning" | "error";
  code: string;
  location: string;
  message: string;
}

export interface PstdTelemetryPoint {
  timeSec: number;
  muxMbps: number;
  videoMbps: number;
  videoBufPct: number;
  audioBufPct: number;
  spuBufPct: number;
}

export interface PstdAnalysis {
  totalPacks: number;
  peakMuxMbps: number;
  peakVideoMbps: number;
  peakVideoBufBytes: number;
  peakAudioBufBytes: number;
  peakSpuBufBytes: number;
  underflowCount: number;
  overflowCount: number;
  samples: PstdTelemetryPoint[];
}

export interface VerifyReport {
  ok: boolean;
  errors: number;
  warnings: number;
  diagnostics: Diagnostic[];
  pstdAnalysis?: PstdAnalysis;
}

export interface DiscInspect {
  specVersion: string;
  provider: string;
  vtsCount: number;
  titles: Array<{
    index: number;
    vts: number;
    vtsTitle: number;
    chapters: number;
    angles: number;
    startSector: number;
  }>;
  vts: Array<{
    vts: number;
    standard: string;
    aspect: string;
    audioStreams: number;
    subpStreams: number;
    pgcCount: number;
    vobuCount: number;
  }>;
}

export interface CompiledScriptResult {
  commands: Array<{ line: number; hex: string; disasm: string }>;
}

export interface VmSnapshot {
  domain: string;
  status:
    | { kind: "stopped" }
    | { kind: "menu"; vts: number; pgcn: number; button: number }
    | { kind: "title"; vts: number; title: number; pgcn: number; cell: number };
  highlightedButton: number;
  gprm: number[];
  sprm: number[];
  trace: string[];
}

export type AssetCategory =
  | "video"
  | "audio"
  | "subp"
  | "menu_bg"
  | "button_img"
  | "spu_overlay";

export interface ProjectAsset {
  id: string;
  name: string;
  path: string;
  category: AssetCategory;
  size: number;
  notes?: string;
  probe?: AssetProbe;
}

export interface NamedScript {
  id: string;
  name: string;
  domain: "fp" | "vmgm" | "vtsm" | "vtst";
  notes: string;
  source: string;
}

export interface MenuBtn {
  id: number;
  name?: string;
  label: string;
  x1: number;
  y1: number;
  x2: number;
  y2: number;
  scheme: 1 | 2 | 3;
  up: number;
  down: number;
  left: number;
  right: number;
  command: string;
  imagePath?: string;
  notes?: string;
}

export interface ProjectMenu {
  id: string;
  name: string;
  domain: "VMGM" | "VTSM";
  vts: number;
  menuId: number;
  stillTime: number;
  videoPath: string;
  backgroundImagePath: string;
  overlayImagePath: string;
  preScript: string;
  postScript: string;
  notes: string;
  clut: number[];
  colorSchemes: Array<[number, number]>;
  buttons: MenuBtn[];
}

export interface TrackRef {
  label: string;
  language: string;
  path: string;
}

export interface NamedChapter {
  name: string;
  gopIndex: number;
}

export interface ProjectTitle {
  id: string;
  name: string;
  vts: number;
  videoPath: string;
  audioTracks: TrackRef[];
  subtitleTracks: TrackRef[];
  chapters: NamedChapter[];
  clut?: number[];
  preScript: string;
  postScript: string;
  notes: string;
}

export interface ProjectLinkAnnotation {
  id: string;
  fromNode: string;
  toNode: string;
  label: string;
  notes: string;
}

export interface QuarkProject {
  schemaVersion: 2;
  meta: {
    name: string;
    author: string;
    description: string;
    notes: string;
  };
  settings: {
    volumeId: string;
    providerId: string;
    standard: "NTSC" | "PAL";
    aspect: "16:9" | "4:3";
    targetMedia: "DVD-5" | "DVD-9";
    defaultLanguage: string;
    firstPlayScript: string;
    outputDir: string;
    isoPath: string;
  };
  assets: ProjectAsset[];
  scripts: NamedScript[];
  menus: ProjectMenu[];
  titles: ProjectTitle[];
  links: ProjectLinkAnnotation[];
}

export interface BuildDiscReport {
  ok: boolean;
  volumeId: string;
  videoTsDir: string;
  isoPath: string | null;
  totalSectors: number;
  verifyErrors: number;
  verifyWarnings: number;
  files: string[];
}

export interface DirEntry {
  name: string;
  path: string;
  isDir: boolean;
  size: number;
}

export interface DirListing {
  path: string;
  parent: string;
  entries: DirEntry[];
}

export interface AssetProbe {
  kind: "video" | "audio" | "subp" | "image";
  codec: string;
  standard?: string;
  width?: number;
  height?: number;
  sampleRateHz?: number;
  channels?: number;
  bitrateKbps?: number;
  gops?: number;
  frames?: number;
  events?: number;
  bytes?: number;
  dvdResolutionMatch?: boolean;
  line21CcField1?: boolean;
  line21CcField2?: boolean;
  compliant: boolean;
}

export interface ScannedAssetEntry {
  name: string;
  path: string;
  category: "video" | "audio" | "subp" | "image";
  size: number;
}

export interface NavGraphNode {
  id: string;
  domain: "FP" | "VMGM" | "VTSM" | "VTST";
  vts: number;
  pgcn: number;
  label: string;
  subtitle: string;
  cells: number;
  duration: string;
  pre: string[];
  post: string[];
  cell: string[];
  preQvm?: string;
  postQvm?: string;
}

export interface NavGraphEdge {
  from: string;
  to: string;
  label: string;
}

export interface NavGraphData {
  vtsCount: number;
  nodes: NavGraphNode[];
  edges: NavGraphEdge[];
}

export interface ExtractedMenuPage {
  id: string;
  label: string;
  domain: "VMGM" | "VTSM";
  vts: number;
  vobId: number;
  cellId: number;
  standard: "NTSC" | "PAL";
  buttons: MenuBtn[];
}

export interface ExtractedMenusResult {
  menus: ExtractedMenuPage[];
}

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

export const DEFAULT_PROJECT: QuarkProject = {
  schemaVersion: 2,
  meta: {
    name: "Untitled DVD Project",
    author: "",
    description: "",
    notes: "",
  },
  settings: {
    volumeId: "QUARK_STUDIO_DISC",
    providerId: "QUARK-DVD STUDIO",
    standard: "NTSC",
    aspect: "16:9",
    targetMedia: "DVD-5",
    defaultLanguage: "en",
    firstPlayScript: "jump_ss_vtsm(1, 1, 3);",
    outputDir: "./authored-disc",
    isoPath: "./authored-disc.iso",
  },
  assets: [],
  scripts: [
    {
      id: "script_fp",
      name: "First-Play Boot",
      domain: "fp",
      notes: "Entry script executed when disc is inserted.",
      source: "jump_ss_vtsm(1, 1, 3);",
    },
  ],
  menus: [
    {
      id: "menu_root",
      name: "Main Root Menu",
      domain: "VTSM",
      vts: 1,
      menuId: 3,
      stillTime: 255,
      videoPath: "",
      backgroundImagePath: "",
      overlayImagePath: "",
      preScript: "set_hl_btn(1);",
      postScript: "link_pgcn(1);",
      notes: "",
      clut: [...DEFAULT_PGC_CLUT],
      colorSchemes: DEFAULT_COLOR_SCHEMES.map(([a, b]) => [a, b]),
      buttons: [
        {
          id: 1,
          name: "btn_play",
          label: "Play Feature",
          x1: 120,
          y1: 150,
          x2: 360,
          y2: 204,
          scheme: 1,
          up: 2,
          down: 2,
          left: 1,
          right: 1,
          command: "JumpVTS_TT 1",
        },
        {
          id: 2,
          name: "btn_restart",
          label: "Restart Menu",
          x1: 120,
          y1: 230,
          x2: 360,
          y2: 284,
          scheme: 1,
          up: 1,
          down: 1,
          left: 2,
          right: 2,
          command: "LinkPGCN 1",
        },
      ],
    },
  ],
  titles: [
    {
      id: "title_1",
      name: "Main Feature",
      vts: 1,
      videoPath: "",
      audioTracks: [],
      subtitleTracks: [],
      chapters: [{ name: "Chapter 1", gopIndex: 0 }],
      clut: [...DEFAULT_PGC_CLUT],
      preScript: "",
      postScript: "call_ss_vtsm(3, 1);",
      notes: "",
    },
  ],
  links: [],
};

function isTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export async function verifyDisc(path: string): Promise<VerifyReport> {
  if (!isTauri()) {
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
  }
  return JSON.parse(await invoke<string>("verify_disc", { path })) as VerifyReport;
}

export async function inspectDisc(path: string): Promise<DiscInspect> {
  if (!isTauri()) {
    return {
      specVersion: "0x0011",
      provider: "QUARK-DVD MASTERING SUITE",
      vtsCount: 2,
      titles: [
        { index: 1, vts: 1, vtsTitle: 1, chapters: 8, angles: 1, startSector: 412 },
        { index: 2, vts: 2, vtsTitle: 1, chapters: 3, angles: 1, startSector: 142800 },
      ],
      vts: [
        { vts: 1, standard: "Ntsc", aspect: "Ratio16x9", audioStreams: 2, subpStreams: 3, pgcCount: 2, vobuCount: 1840 },
        { vts: 2, standard: "Ntsc", aspect: "Ratio16x9", audioStreams: 1, subpStreams: 1, pgcCount: 1, vobuCount: 410 },
      ],
    };
  }
  return JSON.parse(await invoke<string>("inspect_disc", { path })) as DiscInspect;
}

export async function probeAsset(path: string): Promise<AssetProbe> {
  if (!isTauri()) {
    return { kind: "video", codec: "MPEG-2", standard: "Ntsc", width: 720, height: 480, bitrateKbps: 6000, gops: 6, frames: 72, compliant: true };
  }
  return JSON.parse(await invoke<string>("probe_asset", { path })) as AssetProbe;
}

export async function compileDvdScript(source: string, domain: string): Promise<CompiledScriptResult> {
  if (!isTauri()) {
    return { commands: [] };
  }
  return JSON.parse(await invoke<string>("compile_dvd_script", { source, domain })) as CompiledScriptResult;
}

export async function vmBoot(path: string): Promise<VmSnapshot> {
  return JSON.parse(await invoke<string>("vm_boot", { path })) as VmSnapshot;
}

export async function vmPressDir(dir: "up" | "down" | "left" | "right"): Promise<VmSnapshot> {
  return JSON.parse(await invoke<string>("vm_press_dir", { dir })) as VmSnapshot;
}

export async function vmActivate(): Promise<VmSnapshot> {
  return JSON.parse(await invoke<string>("vm_activate")) as VmSnapshot;
}

export async function vmFinishTitle(): Promise<VmSnapshot> {
  return JSON.parse(await invoke<string>("vm_finish_title")) as VmSnapshot;
}

export async function saveProjectFile(path: string, project: QuarkProject): Promise<void> {
  const content = JSON.stringify(project, null, 2);
  if (!isTauri()) {
    localStorage.setItem("quark-project", content);
    return;
  }
  await invoke("save_project_file", { path, content });
}

export async function loadProjectFile(path: string): Promise<QuarkProject> {
  const raw = isTauri()
    ? await invoke<string>("load_project_file", { path })
    : localStorage.getItem("quark-project") ?? JSON.stringify(DEFAULT_PROJECT);
  const parsed = JSON.parse(raw) as Partial<QuarkProject> & Record<string, unknown>;
  if (parsed.schemaVersion === 2 && parsed.settings && parsed.menus && parsed.titles) {
    return {
      ...DEFAULT_PROJECT,
      ...parsed,
      meta: { ...DEFAULT_PROJECT.meta, ...(parsed.meta ?? {}) },
      settings: { ...DEFAULT_PROJECT.settings, ...(parsed.settings ?? {}) },
      menus: parsed.menus.map((m) => ({
        ...DEFAULT_PROJECT.menus[0],
        ...m,
        clut: m.clut?.length === 16 ? m.clut : [...DEFAULT_PGC_CLUT],
        colorSchemes:
          m.colorSchemes?.length === 3
            ? m.colorSchemes
            : DEFAULT_COLOR_SCHEMES.map(([a, b]) => [a, b]),
      })),
    };
  }
  // Migrate legacy v1 project JSON transparently
  const v1 = parsed as Record<string, unknown>;
  const migrated: QuarkProject = structuredClone(DEFAULT_PROJECT);
  if (typeof v1.volumeId === "string") migrated.settings.volumeId = v1.volumeId;
  if (v1.standard === "PAL" || v1.standard === "NTSC") migrated.settings.standard = v1.standard;
  if (typeof v1.outputDir === "string") migrated.settings.outputDir = v1.outputDir;
  if (typeof v1.isoPath === "string") migrated.settings.isoPath = v1.isoPath;
  if (typeof v1.videoPath === "string") migrated.titles[0].videoPath = v1.videoPath;
  if (typeof v1.audioPath === "string" && v1.audioPath) {
    migrated.titles[0].audioTracks = [{ label: "Audio 1", language: "en", path: v1.audioPath }];
  }
  if (typeof v1.subpPath === "string" && v1.subpPath) {
    migrated.titles[0].subtitleTracks = [{ label: "Subp 1", language: "en", path: v1.subpPath }];
  }
  if (typeof v1.menuVideoPath === "string") migrated.menus[0].videoPath = v1.menuVideoPath;
  if (typeof v1.menuBackgroundImage === "string") migrated.menus[0].backgroundImagePath = v1.menuBackgroundImage;
  if (typeof v1.menuOverlayImage === "string") migrated.menus[0].overlayImagePath = v1.menuOverlayImage;
  if (Array.isArray(v1.buttons)) migrated.menus[0].buttons = v1.buttons as MenuBtn[];
  if (Array.isArray(v1.assets)) migrated.assets = v1.assets as ProjectAsset[];
  return migrated;
}

export async function listDirEntries(path: string): Promise<DirListing> {
  if (!isTauri()) {
    return { path: path || "/", parent: "/", entries: [] };
  }
  return JSON.parse(await invoke<string>("list_dir_entries", { path })) as DirListing;
}

export async function extractNavGraph(path: string): Promise<NavGraphData> {
  if (!isTauri()) {
    return {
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
          id: "VTSM:1:2",
          domain: "VTSM",
          vts: 1,
          pgcn: 2,
          label: "VTS_01 PTT Menu (PGC 2)",
          subtitle: "1 cell(s) · 00:00:15.00",
          cells: 1,
          duration: "00:00:15.00",
          pre: ["SetHL_BTN 1 (1024)"],
          post: ["LinkPGCN 2"],
          cell: [],
          preQvm: "// VTS_01 PTT Menu Pre\nset_hl_btn(1);\n",
          postQvm: "// VTS_01 PTT Menu Post\nlink_pgcn(2);\n",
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
        {
          id: "VTST:2:1",
          domain: "VTST",
          vts: 2,
          pgcn: 1,
          label: "VTS_02 Title PGC 1",
          subtitle: "3 cell(s) · 00:18:45.00",
          cells: 3,
          duration: "00:18:45.00",
          pre: [],
          post: ["CallSS VMGM menu=2 (rsm=1)"],
          cell: [],
          preQvm: "// (no commands)\n",
          postQvm: "// VTS_02 Title PGC 1 Post\ncall_ss_vmgm(2, 1);\n",
        },
      ],
      edges: [
        { from: "FP", to: "VTSM:1:1", label: "JumpSS VTSM vts=1, tt=1, menu=3" },
        { from: "VMGM:1", to: "VTSM:1:1", label: "JumpSS VTSM vts=1, tt=1, menu=3" },
        { from: "VTSM:1:1", to: "VTST:1:1", label: "JumpVTS_TT 1" },
        { from: "VTSM:1:1", to: "VTSM:1:2", label: "LinkPGCN 2" },
        { from: "VTSM:1:2", to: "VTSM:1:1", label: "LinkPGCN 1" },
        { from: "VTST:1:1", to: "VTSM:1:1", label: "CallSS VTSM menu=3 (rsm=1)" },
        { from: "VTST:2:1", to: "VMGM:1", label: "CallSS VMGM menu=2 (rsm=1)" },
      ],
    };
  }
  return JSON.parse(await invoke<string>("extract_nav_graph", { path })) as NavGraphData;
}

export async function extractMenus(path: string): Promise<ExtractedMenusResult> {
  if (!isTauri()) {
    return { menus: [] };
  }
  return JSON.parse(await invoke<string>("extract_menus", { path })) as ExtractedMenusResult;
}

export async function readImageDataUrl(path: string): Promise<string> {
  if (!isTauri() || !path.trim()) {
    return "";
  }
  return invoke<string>("read_image_data_url", { path });
}

export async function scanAssetFolder(path: string): Promise<ScannedAssetEntry[]> {
  if (!isTauri()) {
    return [];
  }
  const raw = await invoke<string>("scan_asset_folder", { path });
  return (JSON.parse(raw) as { assets: ScannedAssetEntry[] }).assets;
}

export interface SnappedChapter {
  index: number;
  requestedFrame: number;
  requestedTc: string;
  gopIndex: number;
  iframeNumber: number;
  snappedTc: string;
  deltaFrames: number;
  closedGop: boolean;
}

export interface SnapChaptersResult {
  standard: string;
  totalGops: number;
  totalFrames: number;
  chapters: SnappedChapter[];
}

export interface LayerBreakPlanItem {
  label: string;
  l0Sectors: number;
  l1Sectors: number;
  preGapPadSectors: number;
  eccAligned: boolean;
}

export interface LayerBreakReport {
  totalSectors: number;
  isDvd9: boolean;
  plans: LayerBreakPlanItem[];
}

export interface SubtitlePreviewResult {
  eventCount: number;
  eventIndex: number;
  ptsMs: number;
  x: number;
  y: number;
  width: number;
  height: number;
  colors: [number, number, number, number];
  contrast: [number, number, number, number];
  forced: boolean;
  pngDataUrl: string;
}

export async function decodeMpeg2Preview(path: string, iframeIndex = 0): Promise<string> {
  if (!isTauri() || !path.trim()) return "";
  return invoke<string>("decode_mpeg2_preview", { path, iframeIndex });
}

export async function decodeSubtitlePreview(
  subPath: string,
  eventIndex: number,
  clut: number[]
): Promise<SubtitlePreviewResult | null> {
  if (!isTauri() || !subPath.trim()) return null;
  const raw = await invoke<string>("decode_subtitle_preview", {
    subPath,
    eventIndex,
    clut,
  });
  return JSON.parse(raw) as SubtitlePreviewResult;
}

export async function decodeDiscMenuPreview(
  discPath: string,
  vtsNr: number,
  vobId: number,
  cellId: number
): Promise<string> {
  if (!isTauri() || !discPath.trim()) return "";
  return invoke<string>("decode_disc_menu_preview", { discPath, vtsNr, vobId, cellId });
}

export async function snapChapters(
  videoPath: string,
  celltimesText: string,
  standard: "NTSC" | "PAL"
): Promise<SnapChaptersResult> {
  if (!isTauri()) {
    return { standard, totalGops: 1, totalFrames: 12, chapters: [] };
  }
  const raw = await invoke<string>("snap_chapters", { videoPath, celltimesText, standard });
  return JSON.parse(raw) as SnapChaptersResult;
}

export async function planLayerBreak(discPath: string): Promise<LayerBreakReport> {
  if (!isTauri()) {
    return { totalSectors: 0, isDvd9: false, plans: [] };
  }
  const raw = await invoke<string>("plan_layer_break", { discPath });
  return JSON.parse(raw) as LayerBreakReport;
}

export async function buildDisc(project: QuarkProject): Promise<BuildDiscReport> {
  if (!isTauri()) {
    return {
      ok: true,
      volumeId: project.settings.volumeId,
      videoTsDir: `${project.settings.outputDir}/VIDEO_TS`,
      isoPath: project.settings.isoPath || null,
      totalSectors: 512,
      verifyErrors: 0,
      verifyWarnings: 0,
      files: ["VIDEO_TS.IFO", "VIDEO_TS.BUP", "VTS_01_0.IFO", "VTS_01_0.VOB", "VTS_01_1.VOB", "VTS_01_0.BUP"],
    };
  }
  const raw = await invoke<string>("build_project", {
    projectJson: JSON.stringify(project),
  });
  return JSON.parse(raw) as BuildDiscReport;
}

export interface QuantMatrixPresetDef {
  id: string;
  label: string;
  description: string;
  intra: number[];
  nonIntra: number[];
}

export interface EncodeRateZone {
  startFrame: number;
  endFrame: number;
  bitrateFactor: number;
}

export interface ExternalToolStatus {
  available: boolean;
  path: string;
  version: string;
}

export interface EncoderToolsStatus {
  os: string;
  ffmpeg: ExternalToolStatus;
  vspipe: ExternalToolStatus;
}

export interface VideoFilterConfig {
  stabEnabled: boolean;
  stabMaxShift: number;
  despotEnabled: boolean;
  despotThreshold: number;
  degrainEnabled: boolean;
  degrainThSad: number;
  sharpenStrength: number;
  sharpenOvershoot: number;
  debandEnabled: boolean;
  debandThreshold: number;
  debandRange: number;
  debandGrain: number;
  brightness: number;
  contrast: number;
  gamma: number;
  saturation: number;
  broadcastLimiter: boolean;
  chromaShiftX: number;
  chromaShiftY: number;
}

export const DEFAULT_VIDEO_FILTERS: VideoFilterConfig = {
  stabEnabled: false,
  stabMaxShift: 4,
  despotEnabled: false,
  despotThreshold: 18,
  degrainEnabled: false,
  degrainThSad: 300,
  sharpenStrength: 0,
  sharpenOvershoot: 1,
  debandEnabled: false,
  debandThreshold: 12,
  debandRange: 12,
  debandGrain: 4,
  brightness: 0,
  contrast: 1.0,
  gamma: 1.0,
  saturation: 1.0,
  broadcastLimiter: false,
  chromaShiftX: 0,
  chromaShiftY: 0,
};

export interface Mpeg2EncodeRequest {
  inputPath: string;
  outputPath: string;
  standard: "ntsc" | "pal" | "film";
  aspect: "16:9" | "4:3";
  targetBitrateKbps: number;
  maxBitrateKbps: number;
  gopSize: number;
  bFrames: number;
  closedGop: boolean;
  tune: "standard" | "anime";
  interlace: "progressive" | "tff" | "bff";
  matrix: string;
  customIntraMatrix?: number[] | null;
  customNonIntraMatrix?: number[] | null;
  aqStrength: number;
  twoPass: boolean;
  trellis: boolean;
  intraVlc: "auto" | "b14" | "b15";
  adaptiveBFrames: boolean;
  adaptiveMatrix: boolean;
  intraDcPrecision: 0 | 1 | 2;
  sceneChangeThreshold: number;
  searchRange: number;
  chapterFrames: number[];
  zones: EncodeRateZone[];
  profile: boolean;
  scaleMode: "stretch" | "letterbox" | "crop";
  bt709ToBt601: boolean;
  ffmpegPath?: string | null;
  vspipePath?: string | null;
  sccPath?: string | null;
  filters: VideoFilterConfig;
}

export interface Mpeg2EncodeProfile {
  pass1WallMs: number;
  pass2WallMs: number;
  ioReadWallMs: number;
  vbvReencodeWallMs: number;
  autovlcWallMs: number;
  meCpuMs: number;
  mcFetchCpuMs: number;
  quantDctCpuMs: number;
  trellisCpuMs: number;
  rdoCpuMs: number;
  vlcWriteCpuMs: number;
}

export interface Mpeg2EncodeReport {
  ok: boolean;
  outputPath: string;
  framesEncoded: number;
  iFrames: number;
  pFrames: number;
  bFrames: number;
  sceneCuts: number;
  totalBytes: number;
  avgBitrateMbps: number;
  peak1sBitrateMbps: number;
  minVbvBits: number;
  maxVbvBits: number;
  vbvUnderflows: number;
  vbvReencodes: number;
  avgQScale: number;
  avgPsnrY: number;
  elapsedMs: number;
  fps: number;
  line21CcPairs?: number;
  profile?: Mpeg2EncodeProfile;
}

const FALLBACK_INTRA_QM = [
  8, 16, 19, 22, 26, 27, 29, 34,
  16, 16, 22, 24, 27, 29, 34, 37,
  19, 22, 26, 27, 29, 34, 34, 38,
  22, 22, 26, 27, 29, 34, 37, 40,
  22, 26, 27, 29, 32, 35, 40, 48,
  26, 27, 29, 32, 35, 40, 48, 58,
  26, 27, 29, 34, 38, 46, 56, 69,
  27, 29, 35, 38, 46, 56, 69, 83,
];

const FALLBACK_NON_INTRA_QM = [
  16, 17, 18, 19, 20, 21, 22, 23,
  17, 18, 19, 20, 21, 22, 23, 24,
  18, 19, 20, 21, 22, 23, 24, 25,
  19, 20, 21, 22, 23, 24, 26, 27,
  20, 21, 22, 23, 25, 26, 27, 28,
  21, 22, 23, 24, 26, 27, 28, 30,
  22, 23, 24, 26, 27, 28, 30, 31,
  23, 24, 25, 27, 28, 30, 31, 33,
];

export async function getQuantMatrixPresets(): Promise<QuantMatrixPresetDef[]> {
  if (!isTauri()) {
    return [
      {
        id: "hcmpeg",
        label: "HC-MPEG (Default)",
        description: "Standard MPEG intra + gentle 16..33 non-intra roll-off; best all-around 2–8 Mbps",
        intra: [...FALLBACK_INTRA_QM],
        nonIntra: [...FALLBACK_NON_INTRA_QM],
      },
      {
        id: "default",
        label: "MPEG-2 Standard",
        description: "ISO/IEC 13818-2 standard intra & flat-16 non-intra matrices",
        intra: [...FALLBACK_INTRA_QM],
        nonIntra: Array(64).fill(16),
      },
    ];
  }
  const raw = await invoke<string>("get_quant_matrix_presets");
  const parsed = JSON.parse(raw) as { presets: QuantMatrixPresetDef[] };
  return parsed.presets;
}

export async function detectEncoderTools(
  customFfmpeg?: string,
  customVspipe?: string
): Promise<EncoderToolsStatus> {
  if (!isTauri()) {
    return {
      os: "linux",
      ffmpeg: { available: true, path: "ffmpeg", version: "ffmpeg version 6.1 (browser preview)" },
      vspipe: { available: false, path: "", version: "" },
    };
  }
  const raw = await invoke<string>("detect_encoder_tools", {
    customFfmpeg: customFfmpeg?.trim() || null,
    customVspipe: customVspipe?.trim() || null,
  });
  return JSON.parse(raw) as EncoderToolsStatus;
}

export async function encodeMpeg2Video(req: Mpeg2EncodeRequest): Promise<Mpeg2EncodeReport> {
  if (!isTauri()) {
    return {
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
    };
  }
  const raw = await invoke<string>("encode_mpeg2_video", {
    inputPath: req.inputPath,
    outputPath: req.outputPath,
    standard: req.standard,
    aspect: req.aspect,
    targetBitrateKbps: req.targetBitrateKbps,
    maxBitrateKbps: req.maxBitrateKbps,
    gopSize: req.gopSize,
    bFrames: req.bFrames,
    closedGop: req.closedGop,
    tune: req.tune,
    interlace: req.interlace,
    matrix: req.matrix,
    customIntraMatrix: req.customIntraMatrix ?? null,
    customNonIntraMatrix: req.customNonIntraMatrix ?? null,
    aqStrength: req.aqStrength,
    twoPass: req.twoPass,
    trellis: req.trellis,
    intraVlc: req.intraVlc,
    adaptiveBFrames: req.adaptiveBFrames,
    adaptiveMatrix: req.adaptiveMatrix,
    intraDcPrecision: req.intraDcPrecision,
    sceneChangeThreshold: req.sceneChangeThreshold,
    searchRange: req.searchRange,
    chapterFrames: req.chapterFrames,
    zones: req.zones.map((z) => [z.startFrame, z.endFrame, z.bitrateFactor]),
    profile: req.profile,
    scaleMode: req.scaleMode,
    bt709ToBt601: req.bt709ToBt601,
    ffmpegPath: req.ffmpegPath?.trim() || null,
    vspipePath: req.vspipePath?.trim() || null,
    sccPath: req.sccPath?.trim() || null,
    stabEnabled: req.filters.stabEnabled,
    stabMaxShift: req.filters.stabMaxShift,
    despotEnabled: req.filters.despotEnabled,
    despotThreshold: req.filters.despotThreshold,
    degrainEnabled: req.filters.degrainEnabled,
    degrainThSad: req.filters.degrainThSad,
    sharpenStrength: req.filters.sharpenStrength,
    sharpenOvershoot: req.filters.sharpenOvershoot,
    debandEnabled: req.filters.debandEnabled,
    debandThreshold: req.filters.debandThreshold,
    debandRange: req.filters.debandRange,
    debandGrain: req.filters.debandGrain,
    brightness: req.filters.brightness,
    contrast: req.filters.contrast,
    gamma: req.filters.gamma,
    saturation: req.filters.saturation,
    broadcastLimiter: req.filters.broadcastLimiter,
    chromaShiftX: req.filters.chromaShiftX,
    chromaShiftY: req.filters.chromaShiftY,
  });
  return JSON.parse(raw) as Mpeg2EncodeReport;
}

export interface InjectCcReport {
  ok: boolean;
  outputPath: string;
  captionPairs: number;
  totalBytes: number;
}

export interface ExtractCcReport {
  ok: boolean;
  outputPath: string;
  field1: boolean;
  field2: boolean;
  totalBytes: number;
}

export async function injectLine21Cc(
  m2vPath: string,
  sccPath: string,
  outputPath: string
): Promise<InjectCcReport> {
  if (!isTauri()) {
    return { ok: true, outputPath, captionPairs: 42, totalBytes: 128_000 };
  }
  const raw = await invoke<string>("inject_line21_cc", { m2vPath, sccPath, outputPath });
  return JSON.parse(raw) as InjectCcReport;
}

export async function extractLine21Cc(
  m2vPath: string,
  outputSccPath: string
): Promise<ExtractCcReport> {
  if (!isTauri()) {
    return { ok: true, outputPath: outputSccPath, field1: true, field2: false, totalBytes: 512 };
  }
  const raw = await invoke<string>("extract_line21_cc", { m2vPath, outputSccPath });
  return JSON.parse(raw) as ExtractCcReport;
}
