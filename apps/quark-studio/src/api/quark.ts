/**
 * Backwards-compatible barrel re-exporting `api/*` and `domain/*` symbols.
 * Prefer importing directly from `../api` and `../domain/*` in new code.
 */

export * from "./types";
export { isTauri, quark, type QuarkClient } from "./index";
export {
  DEFAULT_COLOR_SCHEMES,
  DEFAULT_PGC_CLUT,
  cssHexToYcbcr,
  ycbcrToCssHex,
} from "../domain/clut";
export {
  DEFAULT_PROJECT,
  makeDefaultMenu,
  makeDefaultTitle,
  normalizeProject,
} from "../domain/project";

import { quark } from "./index";

export const verifyDisc = quark.verifyDisc;
export const listVerifyRules = quark.listVerifyRules;
export const inspectDisc = quark.inspectDisc;
export const probeAsset = quark.probeAsset;
export const compileDvdScript = quark.compileDvdScript;
export const vmBoot = quark.vmBoot;
export const vmPressDir = quark.vmPressDir;
export const vmActivate = quark.vmActivate;
export const vmFinishTitle = quark.vmFinishTitle;
export const saveProjectFile = quark.saveProjectFile;
export const loadProjectFile = quark.loadProjectFile;
export const listDirEntries = quark.listDirEntries;
export const getDefaultPaths = quark.getDefaultPaths;
export const listTemplates = quark.listTemplates;
export const loadTemplate = quark.loadTemplate;
export const importDisc = quark.importDisc;
export const extractNavGraph = quark.extractNavGraph;
export const extractMenus = quark.extractMenus;
export const readImageDataUrl = quark.readImageDataUrl;
export const readAudioDataUrl = quark.readAudioDataUrl;
export const scanAssetFolder = quark.scanAssetFolder;
export const decodeChapterStill = quark.decodeChapterStill;
export const decodeVideoFrame = quark.decodeVideoFrame;
export const decodeMpeg2Preview = quark.decodeMpeg2Preview;
export const decodeSubtitlePreview = quark.decodeSubtitlePreview;
export const subtitleTimeline = quark.subtitleTimeline;
export const decodeDiscMenuPreview = quark.decodeDiscMenuPreview;
export const snapChapters = quark.snapChapters;
export const planLayerBreak = quark.planLayerBreak;
export const buildDisc = quark.buildDisc;
export const getQuantMatrixPresets = quark.getQuantMatrixPresets;
export const detectEncoderTools = quark.detectEncoderTools;
export const encodeAudio = quark.encodeAudio;
export const encodeMpeg2Video = quark.encodeMpeg2Video;
export const injectLine21Cc = quark.injectLine21Cc;
export const extractLine21Cc = quark.extractLine21Cc;
export const saveTextFile = quark.saveTextFile;
export const readSubpictureSource = quark.readSubpictureSource;
export const prepareSubpictures = quark.prepareSubpictures;
