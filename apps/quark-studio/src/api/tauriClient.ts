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
  ImportDiscResult,
  InjectCcReport,
  LayerBreakReport,
  Mpeg2EncodeReport,
  Mpeg2EncodeRequest,
  NavGraphData,
  ProjectTemplateInfo,
  QuantMatrixPresetDef,
  QuarkProject,
  ScannedAssetEntry,
  SnapChaptersResult,
  SubtitlePreviewResult,
  VerifyReport,
  VerifyRuleMeta,
  VmSnapshot,
} from "./types";

async function callBridge<T>(cmd: string, payload: Record<string, unknown> = {}): Promise<T> {
  const raw = await invoke<string>("bridge", {
    cmd,
    request: JSON.stringify(payload),
  });
  return JSON.parse(raw) as T;
}

export const tauriClient: QuarkClient = {
  verifyDisc: (path) => callBridge<VerifyReport>("verify_disc", { path }),

  listVerifyRules: async () => {
    const res = await callBridge<{ rules: VerifyRuleMeta[] }>("list_verify_rules");
    return res.rules;
  },

  inspectDisc: (path) => callBridge<DiscInspect>("inspect_disc", { path }),

  probeAsset: (path) => callBridge<AssetProbe>("probe_asset", { path }),

  compileDvdScript: (source, domain) =>
    callBridge<CompiledScriptResult>("compile_dvd_script", { source, domain }),

  vmBoot: (path) => callBridge<VmSnapshot>("vm_boot", { path }),

  vmPressDir: (dir) => callBridge<VmSnapshot>("vm_press_dir", { dir }),

  vmActivate: () => callBridge<VmSnapshot>("vm_activate"),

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

  scanAssetFolder: async (path) => {
    const { assets } = await callBridge<{ assets: ScannedAssetEntry[] }>("scan_asset_folder", { path });
    return assets;
  },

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

  snapChapters: (videoPath, celltimesText, standard) =>
    callBridge<SnapChaptersResult>("snap_chapters", { videoPath, celltimesText, standard }),

  planLayerBreak: (discPath) => callBridge<LayerBreakReport>("plan_layer_break", { discPath }),

  buildDisc: (project) =>
    callBridge<BuildDiscReport>("build_project", {
      projectJson: JSON.stringify(project),
    }),

  getQuantMatrixPresets: async () => {
    const { presets } = await callBridge<{ presets: QuantMatrixPresetDef[] }>("get_quant_matrix_presets");
    return presets;
  },

  detectEncoderTools: (customFfmpeg, customVspipe) =>
    callBridge<EncoderToolsStatus>("detect_encoder_tools", {
      customFfmpeg: customFfmpeg?.trim() || null,
      customVspipe: customVspipe?.trim() || null,
    }),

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
};
