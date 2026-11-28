/** Shared TypeScript IPC and project schema interfaces for Quark DVD Studio. */

export interface Diagnostic {
  severity: "info" | "warning" | "error";
  code: string;
  location: string;
  message: string;
}

export interface VerifyRuleMeta {
  code: string;
  severity: "info" | "warning" | "error";
  category: string;
  title: string;
  specRef: string;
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
  timelines?: { label: string; packs: number; samples: PstdTelemetryPoint[] }[];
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
  coverage?: string;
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

export interface QvmTarget {
  kind:
    | "title"
    | "vtsTitle"
    | "pgc"
    | "program"
    | "relativeProgram"
    | "cell"
    | "chapter"
    | "vmgmPgc"
    | "vmgmEntry"
    | "vtsEntry";
  number: number;
  part: number;
  vts: number;
}
export interface CompiledScriptResult {
  commands: Array<{
    line: number;
    sourceLine: number;
    hex: string;
    disasm: string;
    target?: QvmTarget;
  }>;
  diagnostic?: { line: number; message: string };
}

export interface DebugEvent {
  script?: string;
  line: number;
  instruction: string;
  comparison: string;
  outcome: string;
  changes: Array<{ name: string; before: number; after: number }>;
}
export interface DebugListing {
  key: string;
  contextKey: string;
  label: string;
  source: string;
  domain: string;
  lines: number[];
}
export interface DebugSnapshot {
  revision: number;
  listing?: DebugListing;
  buttons: number[];
  media: boolean;
  steps: number;
  ended: boolean;
  reason: string;
  nextLine?: number;
  gprm: number[];
  sprm: number[];
  events: DebugEvent[];
}
export interface HighlightDebug {
  session: string;
  playerPosition: number;
  snapshot: DebugSnapshot;
}
export type DebugRequest =
  | { session: string; action: "highlight"; projectJson: string; playerPosition: number }
  | {
      session: string;
      action: "start";
      source: string;
      domain: string;
      button: boolean;
      initial: Record<string, number>;
      fromPlayer: boolean;
      projectJson?: string;
      scriptKey?: string;
    }
  | {
      session: string;
      action: "step" | "continue";
      steps: number;
      revision: number;
      breakpoints: number[];
      scriptBreakpoints?: Record<string, number[]>;
    }
  | { session: string; action: "finishCell"; revision: number; steps: number }
  | { session: string; action: "activate"; revision: number; steps: number; button: number };

export type RouteAction = "boot" | "up" | "down" | "left" | "right" | "activate" | "finish";
export type Checkpoint = "location" | "focus" | "audio" | "subtitles";
export interface RouteFact {
  key: string;
  label: string;
}
export interface RouteStep {
  action: RouteAction;
  expect: Partial<Record<Checkpoint, RouteFact>>;
}
export interface PlaybackRoute {
  id: string;
  name: string;
  steps: RouteStep[];
}

export interface VmSnapshot {
  playerPosition?: number;
  hasButtons?: boolean;
  streams?: {
    audioSlot?: number;
    audioLanguage?: string;
    subtitleSlot?: number;
    subtitleLanguage?: string;
    subtitleOn: boolean;
  };
  domain: string;
  status:
    | { kind: "stopped" }
    | { kind: "menu"; vts: number; pgcn: number; button: number; cell?: number }
    | { kind: "title"; vts: number; title: number; pgcn: number; cell: number };
  highlightedButton: number;
  gprm: number[];
  sprm: number[];
  trace: string[];
}

export type AssetCategory = "video" | "audio" | "subp" | "menu_bg" | "button_img" | "spu_overlay";

export interface BuildProgress {
  id?: string;
  stage?: string;
  done?: number;
  total?: number;
  canCancel?: boolean;
  cancelled?: boolean;
}

export interface ProjectAsset {
  id: string;
  name: string;
  path: string;
  category: AssetCategory;
  folder?: string;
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
  autoAction?: boolean;
  command: string;
  imagePath?: string;
  notes?: string;
}

export interface BankChapter {
  group: number;
  button: number;
  title: number;
  part: number;
}

export interface ProjectMenu {
  bankChapterEdits?: Array<BankChapter & { target: number }>;
  languageUnit?: number | null;
  alternateOverlays?: Array<{ index: number; path: string }>;
  id: string;
  name: string;
  domain: "VMGM" | "VTSM";
  vts: number;
  menuId: number;
  stillTime: number;
  forcedSelectedBtn?: number;
  forcedActivatedBtn?: number;
  displayModes?: "single" | "wide_lb" | "wide_ps" | "wide_lb_ps";
  uopMask?: number;
  videoPath: string;
  navigationPath?: string;
  audioPath?: string;
  backgroundImagePath: string;
  stillArtwork?: { sourceVideo: string; preparedVideo: string };
  overlayImagePath: string;
  preScript: string;
  postScript: string;
  notes: string;
  clut: number[];
  colorSchemes: Array<[number, number]>;
  buttons: MenuBtn[];
}

export interface TrackRef {
  physicalIndex?: number | null;
  label: string;
  language: string;
  path: string;
  codeExtension?: number;
  applicationMode?: number;
  subpModes?: "all" | "wide" | "letterbox" | "panscan" | "wide_lb";
}

export interface NamedChapter {
  name: string;
  gopIndex: number;
  stillTime?: number;
  seamless?: boolean;
  cellCmd?: string;
}

export interface ProjectTitle {
  navigationPath?: string;
  id: string;
  name: string;
  vts: number;
  videoPath: string;
  audioTracks: TrackRef[];
  subtitleTracks: TrackRef[];
  chapters: NamedChapter[];
  clut?: number[];
  originalClut?: number[];
  preScript: string;
  postScript: string;
  uopMask?: number;
  stillTime?: number;
  pgPlaybackMode?: number;
  nextPgcNr?: number;
  prevPgcNr?: number;
  goupPgcNr?: number;
  parentalLevel?: number;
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
    sourceDiscPath?: string;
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
    layerBreakPadSectors?: number;
    layerBreakPath?: "otp" | "ptp";
    regionMask?: number;
    nbrOfVolumes?: number;
    volumeNumber?: number;
    discSide?: number;
    parentalCountry?: string;
    permitLetterbox?: boolean;
    permitPanScan?: boolean;
    jacketPDir?: string;
    dvdRomDir?: string;
  };
  assetFolders?: string[];
  assets: ProjectAsset[];
  scripts: NamedScript[];
  menus: ProjectMenu[];
  titles: ProjectTitle[];
  links: ProjectLinkAnnotation[];
  playbackRoutes?: PlaybackRoute[];
}

export interface PreflightFinding {
  trackIndex?: number;
  severity: "error" | "warning";
  path?: string | null;
  object: "build" | "menu" | "title" | "asset";
  id: string;
  field: string;
  button: number | null;
  message: string;
}

export interface PreflightReport {
  audioConflicts?: {
    vts: number;
    slot: number;
    tracks: { id: string; index: number; language: string; format: string }[];
  }[];
  durations?: { title: string; track: string; picture: number; sound: number }[];
  findings: PreflightFinding[];
  revision: string;
  streamBytes: number;
}

export interface BuildDiscReport {
  revision?: string;
  folderStamp?: string | null;
  isoStamp?: string | null;
  isoBytes?: number | null;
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

export interface DefaultPaths {
  documentsDir: string;
  projectPath: string;
  outputDir: string;
  isoPath: string;
}

export interface ProjectTemplateInfo {
  id: string;
  name: string;
  description: string;
  standard: string;
  aspect: string;
  path: string;
}

export interface ImportDiscResult {
  ok: boolean;
  projectPath: string;
  assetsDir: string;
  menusImported: number;
  titlesImported: number;
  assetsExtracted: number;
  project: QuarkProject;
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
  projectId?: string;
  firstSector?: number;
  lastSector?: number;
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
  trigger?: string;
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

export interface ChapterTimeline {
  starts: number[];
  totalFrames: number;
  fps: number;
}

export interface VideoFrameResult {
  frameIndex: number;
  gopIndex: number;
  totalFrames: number;
  fps: number;
  width: number;
  height: number;
  dataUrl: string;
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
  maskPreview?: boolean;
  pngDataUrl: string;
}

export interface SubtitleTimelineEvent {
  index: number;
  startMs: number;
  endMs: number;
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
  resolution?: "full" | "cropped" | "half_d1" | "sif";
  targetBitrateKbps: number;
  maxBitrateKbps: number;
  strictMuxReserveKbps?: number;
  gopSize: number;
  bFrames: number;
  closedGop: boolean;
  tune: "standard" | "anime" | "film";
  interlace: "progressive" | "tff" | "bff";
  matrix: string;
  customIntraMatrix?: number[] | null;
  customNonIntraMatrix?: number[] | null;
  aqStrength: number;
  twoPass: boolean;
  trellis: boolean;
  psyTrellis?: number;
  mbtree?: boolean;
  jointBiMe?: boolean;
  spectralCqm?: boolean;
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
