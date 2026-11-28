/** Unified client interface implemented by both Tauri IPC and browser mock clients. */

import type {
  AssetProbe,
  BuildDiscReport,
  ChapterTimeline,
  BuildProgress,
  BankChapter,
  CompiledScriptResult,
  DebugRequest,
  DebugSnapshot,
  DefaultPaths,
  DirListing,
  DiscInspect,
  EncoderToolsStatus,
  ExtractCcReport,
  ExtractedMenusResult,
  ImportDiscResult,
  InjectCcReport,
  LayerBreakReport,
  Mpeg2EncodeReport,
  Mpeg2EncodeRequest,
  NavGraphData,
  ProjectTemplateInfo,
  PreflightReport,
  QuantMatrixPresetDef,
  QuarkProject,
  ScannedAssetEntry,
  SnapChaptersResult,
  SubtitlePreviewResult,
  SubtitleTimelineEvent,
  VerifyReport,
  VerifyRuleMeta,
  VideoFrameResult,
  VmSnapshot,
} from "./types";

export function isTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export interface QuarkClient {
  verifyDisc(path: string, deep?: boolean): Promise<VerifyReport>;
  listVerifyRules(): Promise<VerifyRuleMeta[]>;
  inspectDisc(path: string): Promise<DiscInspect>;
  probeAsset(path: string): Promise<AssetProbe>;
  checkTitleAsset(path: string, standard: "NTSC" | "PAL", complete: boolean): Promise<boolean>;
  compileDvdScript(source: string, domain: string): Promise<CompiledScriptResult>;
  inspectQvm(source: string, domain: string, button: boolean): Promise<CompiledScriptResult>;
  debugQvm(request: DebugRequest): Promise<DebugSnapshot>;
  closeQvmDebug(session: string): Promise<void>;
  navigationStarts(path: string): Promise<{ programs: number[]; cells: number[] }>;
  closeRoute(session: string): Promise<void>;
  routeStep(
    session: string,
    action: import("./types").RouteAction,
    path?: string
  ): Promise<VmSnapshot>;
  vmBoot(path: string): Promise<VmSnapshot>;
  vmPressDir(dir: "up" | "down" | "left" | "right"): Promise<VmSnapshot>;
  vmActivate(): Promise<VmSnapshot>;
  vmAdvanceMenu(): Promise<VmSnapshot>;
  vmFinishTitle(): Promise<VmSnapshot>;
  saveProjectFile(path: string, project: QuarkProject): Promise<void>;
  loadProjectFile(path: string): Promise<QuarkProject>;
  listDirEntries(path: string): Promise<DirListing>;
  getDefaultPaths(): Promise<DefaultPaths>;
  listTemplates(): Promise<ProjectTemplateInfo[]>;
  loadTemplate(path: string): Promise<QuarkProject>;
  importDestination(path: string): Promise<{ occupied: boolean; projectPath: string | null }>;
  importDisc(discPath: string, targetDir: string): Promise<ImportDiscResult>;
  extractNavGraph(path: string): Promise<NavGraphData>;
  extractMenus(path: string): Promise<ExtractedMenusResult>;
  readImageDataUrl(path: string): Promise<string>;
  readAudioDataUrl(path: string): Promise<string>;
  scanAssetFolder(path: string): Promise<ScannedAssetEntry[]>;
  writeScenePages(
    folder: string,
    standard: "NTSC" | "PAL",
    aspect: "16:9" | "4:3",
    pages: string[]
  ): Promise<{ paths: string[]; sizes: number[] }>;
  decodeChapterStill(path: string, gopIndex: number): Promise<string>;
  decodeVideoFrame(path: string, frameIndex: number): Promise<VideoFrameResult>;
  decodeFlowStill(
    discPath: string,
    domain: string,
    vts: number,
    firstSector: number,
    lastSector: number
  ): Promise<string>;
  decodeMpeg2Preview(path: string, iframeIndex?: number): Promise<string>;
  decodeSubtitlePreview(
    subPath: string,
    eventIndex: number,
    clut: number[]
  ): Promise<SubtitlePreviewResult | null>;
  subtitleTimeline(subPath: string): Promise<SubtitleTimelineEvent[]>;
  decodeDiscMenuPreview(
    discPath: string,
    vtsNr: number,
    vobId: number,
    cellId: number
  ): Promise<string>;
  chapterTimeline(path: string): Promise<ChapterTimeline>;
  snapChapters(
    videoPath: string,
    celltimesText: string,
    standard: "NTSC" | "PAL"
  ): Promise<SnapChaptersResult>;
  planLayerBreak(discPath: string): Promise<LayerBreakReport>;
  findRelinkCandidates(
    folder: string,
    paths: string[]
  ): Promise<{ files: Array<{ path: string; candidates: string[] }>; unreadable: number }>;
  inspectBuildOutputs(
    folder: string,
    iso?: string | null
  ): Promise<{ folder: string | null; iso: string | null }>;
  preflightProject(
    project: QuarkProject,
    reference: string,
    document: string
  ): Promise<PreflightReport>;
  testTitleEnd(path: string, vts: number, title: number): Promise<VmSnapshot>;
  testBuiltButton(path: string, vts: number, pgcn: number, button: number): Promise<VmSnapshot>;
  menuBankChapters(path: string): Promise<{ jumps: BankChapter[] }>;
  buildStatus(): Promise<BuildProgress>;
  cancelBuild(id: string): Promise<{ accepted: boolean }>;
  buildDisc(
    project: QuarkProject,
    reference?: string,
    document?: string,
    jobId?: string
  ): Promise<BuildDiscReport>;
  getQuantMatrixPresets(): Promise<QuantMatrixPresetDef[]>;
  detectEncoderTools(customFfmpeg?: string, customVspipe?: string): Promise<EncoderToolsStatus>;
  encodeAudio(
    inputPath: string,
    outputPath: string,
    bitrateKbps?: number
  ): Promise<{
    outputPath: string;
    channels: number;
    bitrateKbps: number;
    samples: number;
    bytes: number;
  }>;
  encodeMpeg2Video(req: Mpeg2EncodeRequest): Promise<Mpeg2EncodeReport>;
  injectLine21Cc(m2vPath: string, sccPath: string, outputPath: string): Promise<InjectCcReport>;
  extractLine21Cc(m2vPath: string, outputSccPath: string): Promise<ExtractCcReport>;
  saveTextFile(path: string, content: string): Promise<void>;
  readSubpictureSource(
    path: string,
    standard: "NTSC" | "PAL"
  ): Promise<{ cues?: unknown[]; content?: string }>;
  prepareSubpictures<T = { bytes: number }>(payload: Record<string, unknown>): Promise<T>;
  menuOverlayProof<T = unknown>(payload: Record<string, unknown>): Promise<T>;
  titleOverlayProof<T = unknown>(payload: Record<string, unknown>): Promise<T>;
  exportDdp(req: {
    isoPath: string;
    outputDir: string;
    volumeId: string;
    trackPath: "otp" | "ptp";
    layer0Sectors: number;
    mdsPath?: string;
  }): Promise<{
    outputDir: string;
    totalSectors: number;
    layer0Sectors: number;
    layer1Sectors: number;
    trackPath: "otp" | "ptp";
    mdsPath: string;
  }>;
  muxAngles(
    anglePaths: string[],
    outputPath: string
  ): Promise<{
    outputPath: string;
    angles: number;
    sectors: number;
    nvPacks: number;
    bytes: number;
  }>;
  injectBov(req: {
    inputPath: string;
    outputPath: string;
    startPtm: number;
    selectEndPtm?: number;
    endPtm: number;
    x1: number;
    y1: number;
    x2: number;
    y2: number;
    command: string;
  }): Promise<{
    outputPath: string;
    patchedNvPacks: number;
    startPtm: number;
    endPtm: number;
  }>;
  prepareLpcm(
    inputPath: string,
    outputPath: string
  ): Promise<{
    outputPath: string;
    channels: number;
    sampleRateHz: number;
    bitrateKbps: number;
    bytes: number;
  }>;
}
