/** Unified client interface implemented by both Tauri IPC and browser mock clients. */

import type {
  AssetProbe,
  BuildDiscReport,
  ChapterTimeline,
  BuildProgress,
  CompiledScriptResult,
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
  VerifyReport,
  VerifyRuleMeta,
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
  compileDvdScript(source: string, domain: string): Promise<CompiledScriptResult>;
  vmBoot(path: string): Promise<VmSnapshot>;
  vmPressDir(dir: "up" | "down" | "left" | "right"): Promise<VmSnapshot>;
  vmActivate(): Promise<VmSnapshot>;
  vmFinishTitle(): Promise<VmSnapshot>;
  saveProjectFile(path: string, project: QuarkProject): Promise<void>;
  loadProjectFile(path: string): Promise<QuarkProject>;
  listDirEntries(path: string): Promise<DirListing>;
  getDefaultPaths(): Promise<DefaultPaths>;
  listTemplates(): Promise<ProjectTemplateInfo[]>;
  loadTemplate(path: string): Promise<QuarkProject>;
  importDestination(path: string): Promise<{occupied:boolean;projectPath:string|null}>;
  importDisc(discPath: string, targetDir: string): Promise<ImportDiscResult>;
  extractNavGraph(path: string): Promise<NavGraphData>;
  extractMenus(path: string): Promise<ExtractedMenusResult>;
  readImageDataUrl(path: string): Promise<string>;
  scanAssetFolder(path: string): Promise<ScannedAssetEntry[]>;
  writeScenePages(folder: string, standard: "NTSC" | "PAL", aspect: "16:9" | "4:3", pages: string[]): Promise<string[]>;
  decodeChapterStill(path: string, gopIndex: number): Promise<string>;
  decodeMpeg2Preview(path: string, iframeIndex?: number): Promise<string>;
  decodeSubtitlePreview(subPath: string, eventIndex: number, clut: number[]): Promise<SubtitlePreviewResult | null>;
  decodeDiscMenuPreview(discPath: string, vtsNr: number, vobId: number, cellId: number): Promise<string>;
  chapterTimeline(path: string): Promise<ChapterTimeline>;
  snapChapters(videoPath: string, celltimesText: string, standard: "NTSC" | "PAL"): Promise<SnapChaptersResult>;
  planLayerBreak(discPath: string): Promise<LayerBreakReport>;
  findRelinkCandidates(folder: string, paths: string[]): Promise<{files: Array<{path:string;candidates:string[]}>; unreadable:number}>;
  inspectBuildOutputs(folder: string, iso?: string | null): Promise<{folder: string | null; iso: string | null}>;
  preflightProject(project: QuarkProject, reference: string, document: string): Promise<PreflightReport>;
  testBuiltButton(path: string, vts: number, pgcn: number, button: number): Promise<VmSnapshot>;
  buildStatus(): Promise<BuildProgress>;
  cancelBuild(id: string): Promise<{accepted:boolean}>;
  buildDisc(project: QuarkProject, reference?: string, document?: string, jobId?: string): Promise<BuildDiscReport>;
  getQuantMatrixPresets(): Promise<QuantMatrixPresetDef[]>;
  detectEncoderTools(customFfmpeg?: string, customVspipe?: string): Promise<EncoderToolsStatus>;
  encodeMpeg2Video(req: Mpeg2EncodeRequest): Promise<Mpeg2EncodeReport>;
  injectLine21Cc(m2vPath: string, sccPath: string, outputPath: string): Promise<InjectCcReport>;
  extractLine21Cc(m2vPath: string, outputSccPath: string): Promise<ExtractCcReport>;
}
