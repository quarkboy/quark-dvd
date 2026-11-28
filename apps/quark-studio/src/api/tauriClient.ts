/** Tauri v2 IPC implementation of `QuarkClient` backed by the single `bridge(cmd, request)` dispatcher. */

import { invoke } from "@tauri-apps/api/core";
import { normalizeProject } from "../domain/project";
import type { QuarkClient } from "./client";
import type {
  AssetProbe,
  BuildDiscReport,
  CompiledScriptResult,
  DefaultPaths,
  DirListing,
  DiscInspect,
  EncoderToolsStatus,
  ExtractCcReport,
  ExtractedMenusResult,
  InjectCcReport,
  LayerBreakReport,
  Mpeg2EncodeReport,
  Mpeg2EncodeRequest,
  NavGraphData,
  ProjectTemplateInfo,
  PreflightReport,
  QuantMatrixPresetDef,
  ScannedAssetEntry,
  SnapChaptersResult,
  SubtitlePreviewResult,
  SubtitleTimelineEvent,
  VerifyReport,
  VerifyRuleMeta,
  VmSnapshot,
} from "./types";

export async function callBridge<T>(
  cmd: string,
  payload: Record<string, unknown> = {}
): Promise<T> {
  const raw = await invoke<string>("bridge", {
    cmd,
    request: JSON.stringify(payload),
  });
  return JSON.parse(raw) as T;
}

export const tauriClient: QuarkClient = {
  verifyDisc: (path, deep = false) => callBridge<VerifyReport>("verify_disc", { path, deep }),

  listVerifyRules: async () => {
    const res = await callBridge<{ rules: VerifyRuleMeta[] }>("list_verify_rules");
    return res.rules;
  },

  inspectDisc: (path) => callBridge<DiscInspect>("inspect_disc", { path }),

  probeAsset: (path) => callBridge<AssetProbe>("probe_asset", { path }),
  checkTitleAsset: (path, standard, complete) =>
    callBridge<boolean>("check_title_asset", { path, standard, complete }),

  compileDvdScript: (source, domain) =>
    callBridge<CompiledScriptResult>("compile_dvd_script", { source, domain }),
  inspectQvm: (source, domain, button) => callBridge("inspect_qvm", { source, domain, button }),
  debugQvm: (request) => callBridge("debug_qvm", request),
  closeQvmDebug: (session) => callBridge("debug_qvm", { session, action: "close" }),
  navigationStarts: (path) => callBridge("navigation_starts", { path }),

  closeRoute: (session) => callBridge<void>("route_close", { session }),
  routeStep: (session, action, path) =>
    callBridge<VmSnapshot>("route_step", { session, action, path }),
  vmBoot: (path) => callBridge<VmSnapshot>("vm_boot", { path }),

  vmPressDir: (dir) => callBridge<VmSnapshot>("vm_press_dir", { dir }),

  vmActivate: () => callBridge<VmSnapshot>("vm_activate"),

  vmAdvanceMenu: () => callBridge<VmSnapshot>("vm_advance_menu"),
  vmFinishTitle: () => callBridge<VmSnapshot>("vm_finish_title"),

  saveProjectFile: async (path, project) => {
    await callBridge("save_project_file", {
      path,
      content: JSON.stringify(project, null, 2),
    });
  },

  loadProjectFile: async (path) => {
    const { content } = await callBridge<{ content: string }>("load_project_file", { path });
    return normalizeProject(JSON.parse(content));
  },

  listDirEntries: (path) => callBridge<DirListing>("list_dir_entries", { path }),

  getDefaultPaths: () => callBridge<DefaultPaths>("get_default_paths"),

  listTemplates: async () => {
    const res = await callBridge<{ templates: ProjectTemplateInfo[] }>("list_templates");
    return res.templates;
  },

  loadTemplate: async (path) => {
    const { content } = await callBridge<{ content: string }>("load_template", { path });
    return normalizeProject(JSON.parse(content));
  },

  importDestination: (path) => callBridge("import_destination", { path }),
  importDisc: async (discPath, targetDir) => {
    const raw = await callBridge<{
      ok: boolean;
      projectPath: string;
      assetsDir: string;
      menusImported: number;
      titlesImported: number;
      assetsExtracted: number;
      projectJson: string;
    }>("import_disc", { discPath, targetDir });
    return {
      ok: raw.ok,
      projectPath: raw.projectPath,
      assetsDir: raw.assetsDir,
      menusImported: raw.menusImported,
      titlesImported: raw.titlesImported,
      assetsExtracted: raw.assetsExtracted,
      project: normalizeProject(JSON.parse(raw.projectJson)),
    };
  },

  extractNavGraph: (path) => callBridge<NavGraphData>("extract_nav_graph", { path }),

  extractMenus: (path) => callBridge<ExtractedMenusResult>("extract_menus", { path }),

  readImageDataUrl: async (path) => {
    if (!path.trim()) return "";
    const { dataUrl } = await callBridge<{ dataUrl: string }>("read_image_data_url", { path });
    return dataUrl;
  },

  readAudioDataUrl: async (path) => {
    if (!path.trim()) return "";
    const { dataUrl } = await callBridge<{ dataUrl: string }>("read_audio_data_url", { path });
    return dataUrl;
  },

  scanAssetFolder: async (path) => {
    const { assets } = await callBridge<{ assets: ScannedAssetEntry[] }>("scan_asset_folder", {
      path,
    });
    return assets;
  },

  writeScenePages: async (folder, standard, aspect, pages) =>
    callBridge<{ paths: string[]; sizes: number[] }>("write_scene_pages", {
      folder,
      standard,
      aspect,
      pages,
    }),
  decodeChapterStill: async (path, gopIndex) =>
    (await callBridge<{ dataUrl: string }>("decode_chapter_still", { path, gopIndex })).dataUrl,
  decodeVideoFrame: async (path, frameIndex) =>
    callBridge("decode_video_frame", { path, frameIndex }),
  decodeFlowStill: async (discPath, domain, vts, firstSector, lastSector) =>
    (
      await callBridge<{ dataUrl: string }>("decode_flow_still", {
        discPath,
        domain,
        vts,
        firstSector,
        lastSector,
      })
    ).dataUrl,
  decodeMpeg2Preview: async (path, iframeIndex = 0) => {
    if (!path.trim()) return "";
    const { dataUrl } = await callBridge<{ dataUrl: string }>("decode_mpeg2_preview", {
      path,
      iframeIndex,
    });
    return dataUrl;
  },

  decodeSubtitlePreview: async (subPath, eventIndex, clut) => {
    if (!subPath.trim()) return null;
    return callBridge<SubtitlePreviewResult>("decode_subtitle_preview", {
      subPath,
      eventIndex,
      clut,
    });
  },

  subtitleTimeline: async (subPath) => {
    if (!subPath.trim()) return [];
    const { events } = await callBridge<{ events: SubtitleTimelineEvent[] }>("subtitle_timeline", {
      subPath,
    });
    return events;
  },

  decodeDiscMenuPreview: async (discPath, vtsNr, vobId, cellId) => {
    if (!discPath.trim()) return "";
    const { dataUrl } = await callBridge<{ dataUrl: string }>("decode_disc_menu_preview", {
      discPath,
      vtsNr,
      vobId,
      cellId,
    });
    return dataUrl;
  },

  chapterTimeline: (path) => callBridge("chapter_timeline", { path }),
  snapChapters: (videoPath, celltimesText, standard) =>
    callBridge<SnapChaptersResult>("snap_chapters", { videoPath, celltimesText, standard }),

  planLayerBreak: (discPath) => callBridge<LayerBreakReport>("plan_layer_break", { discPath }),

  findRelinkCandidates: (folder, paths) => callBridge("find_relink_candidates", { folder, paths }),
  inspectBuildOutputs: (folder, iso) => callBridge("inspect_build_outputs", { folder, iso }),
  preflightProject: (project, reference, document) =>
    callBridge<PreflightReport>("preflight_project", {
      projectJson: JSON.stringify(project),
      reference,
      document,
    }),
  testTitleEnd: (path, vts, title) =>
    callBridge<VmSnapshot>("test_title_end", { path, vts, title }),
  testBuiltButton: (path, vts, pgcn, button) =>
    callBridge<VmSnapshot>("test_built_button", { path, vts, pgcn, button }),
  menuBankChapters: (path) => callBridge("menu_bank_chapters", { path }),
  buildStatus: () => callBridge("build_status", {}),
  cancelBuild: (id) => callBridge("cancel_build", { id }),
  buildDisc: (project, reference = "", document = "", jobId = "") =>
    callBridge<BuildDiscReport>("build_project", {
      reference,
      document,
      jobId,
      projectJson: JSON.stringify(project),
    }),

  getQuantMatrixPresets: async () => {
    const { presets } = await callBridge<{ presets: QuantMatrixPresetDef[] }>(
      "get_quant_matrix_presets"
    );
    return presets;
  },

  detectEncoderTools: (customFfmpeg, customVspipe) =>
    callBridge<EncoderToolsStatus>("detect_encoder_tools", {
      customFfmpeg: customFfmpeg?.trim() || null,
      customVspipe: customVspipe?.trim() || null,
    }),

  encodeAudio: (inputPath, outputPath, bitrateKbps) =>
    callBridge("encode_audio", { inputPath, outputPath, bitrateKbps }),
  encodeMpeg2Video: (req: Mpeg2EncodeRequest) =>
    callBridge<Mpeg2EncodeReport>("encode_mpeg2_video", {
      ...req,
      customIntraMatrix: req.customIntraMatrix ?? null,
      customNonIntraMatrix: req.customNonIntraMatrix ?? null,
      zones: req.zones.map((z) => [z.startFrame, z.endFrame, z.bitrateFactor]),
      ffmpegPath: req.ffmpegPath?.trim() || null,
      vspipePath: req.vspipePath?.trim() || null,
      sccPath: req.sccPath?.trim() || null,
      ...req.filters,
    }),

  injectLine21Cc: (m2vPath, sccPath, outputPath) =>
    callBridge<InjectCcReport>("inject_line21_cc", { m2vPath, sccPath, outputPath }),

  extractLine21Cc: (m2vPath, outputSccPath) =>
    callBridge<ExtractCcReport>("extract_line21_cc", { m2vPath, outputSccPath }),

  saveTextFile: async (path, content) => {
    await callBridge("save_project_file", { path, content });
  },

  readSubpictureSource: (path, standard) =>
    callBridge<{ cues?: unknown[]; content?: string }>("read_subpicture_source", {
      path,
      standard,
    }),

  prepareSubpictures: <T = { bytes: number }>(payload: Record<string, unknown>) =>
    callBridge<T>("prepare_subpictures", payload),

  menuOverlayProof: <T = unknown>(payload: Record<string, unknown>) =>
    callBridge<T>("menu_overlay_proof", payload),

  titleOverlayProof: <T = unknown>(payload: Record<string, unknown>) =>
    callBridge<T>("title_overlay_proof", payload),

  exportDdp: (req) => callBridge("export_ddp", req),

  muxAngles: (anglePaths, outputPath) => callBridge("mux_angles", { anglePaths, outputPath }),

  injectBov: (req) => callBridge("inject_bov", req),

  prepareLpcm: (inputPath, outputPath) => callBridge("prepare_lpcm", { inputPath, outputPath }),
};
