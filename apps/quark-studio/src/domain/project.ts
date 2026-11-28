import { readPlaybackRoutes } from "./playbackRoutes";
/** Default `.quark.json` v2 project factories and safe schema normalizer/migrator. */

import type { MenuBtn, ProjectAsset, ProjectMenu, ProjectTitle, QuarkProject } from "../api/types";
import { DEFAULT_COLOR_SCHEMES, DEFAULT_PGC_CLUT } from "./clut";

export function makeDefaultMenu(overrides?: Partial<ProjectMenu>): ProjectMenu {
  return {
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
    ...overrides,
  };
}

export function makeDefaultTitle(overrides?: Partial<ProjectTitle>): ProjectTitle {
  return {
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
    ...overrides,
  };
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
  menus: [makeDefaultMenu()],
  titles: [makeDefaultTitle()],
  links: [],
};

/** Normalizes any parsed `.quark.json` (v1 or v2) into a complete, fresh `QuarkProject`. */
export function normalizeProject(raw: unknown): QuarkProject {
  const parsed = (raw && typeof raw === "object" ? raw : {}) as Partial<QuarkProject> &
    Record<string, unknown>;

  if (
    parsed.schemaVersion === 2 &&
    parsed.settings &&
    Array.isArray(parsed.menus) &&
    Array.isArray(parsed.titles)
  ) {
    const base = structuredClone(DEFAULT_PROJECT);
    return {
      schemaVersion: 2,
      meta: { ...base.meta, ...(parsed.meta ?? {}) },
      settings: { ...base.settings, ...(parsed.settings ?? {}) },
      assetFolders: Array.isArray(parsed.assetFolders)
        ? parsed.assetFolders.filter(
            (f): f is string => typeof f === "string" && f.trim().length > 0
          )
        : [],
      assets: Array.isArray(parsed.assets)
        ? parsed.assets.map((a) => ({ ...a, folder: a.folder?.trim() || undefined }))
        : [],
      scripts: Array.isArray(parsed.scripts) ? parsed.scripts : base.scripts,
      playbackRoutes: readPlaybackRoutes(parsed.playbackRoutes),
      links: Array.isArray(parsed.links) ? parsed.links : [],
      menus: parsed.menus.map((m, idx) => {
        const def = makeDefaultMenu({ id: `menu_${idx + 1}`, name: `Menu ${idx + 1}` });
        return {
          ...def,
          ...m,
          clut: Array.isArray(m.clut) && m.clut.length === 16 ? [...m.clut] : [...DEFAULT_PGC_CLUT],
          colorSchemes:
            Array.isArray(m.colorSchemes) && m.colorSchemes.length === 3
              ? m.colorSchemes.map(([a, b]) => [a, b])
              : DEFAULT_COLOR_SCHEMES.map(([a, b]) => [a, b]),
          buttons: Array.isArray(m.buttons) ? m.buttons.map((b) => ({ ...b })) : [],
        };
      }),
      titles: parsed.titles.map((t, idx) => {
        const def = makeDefaultTitle({ id: `title_${idx + 1}`, name: `Title ${idx + 1}` });
        return {
          ...def,
          ...t,
          audioTracks: Array.isArray(t.audioTracks) ? t.audioTracks.map((a) => ({ ...a })) : [],
          subtitleTracks: Array.isArray(t.subtitleTracks)
            ? t.subtitleTracks.map((s) => ({ ...s }))
            : [],
          chapters:
            Array.isArray(t.chapters) && t.chapters.length > 0
              ? t.chapters.map((c) => ({ ...c }))
              : [{ name: "Chapter 1", gopIndex: 0 }],
          clut: Array.isArray(t.clut) && t.clut.length === 16 ? [...t.clut] : [...DEFAULT_PGC_CLUT],
          originalClut:
            Array.isArray(t.originalClut) && t.originalClut.length === 16
              ? [...t.originalClut]
              : undefined,
        };
      }),
    };
  }

  // Migrate legacy v1 project JSON transparently
  const migrated = structuredClone(DEFAULT_PROJECT);
  if (typeof parsed.volumeId === "string") migrated.settings.volumeId = parsed.volumeId;
  if (parsed.standard === "PAL" || parsed.standard === "NTSC")
    migrated.settings.standard = parsed.standard;
  if (typeof parsed.outputDir === "string") migrated.settings.outputDir = parsed.outputDir;
  if (typeof parsed.isoPath === "string") migrated.settings.isoPath = parsed.isoPath;
  if (typeof parsed.videoPath === "string") migrated.titles[0].videoPath = parsed.videoPath;
  if (typeof parsed.audioPath === "string" && parsed.audioPath) {
    migrated.titles[0].audioTracks = [{ label: "Audio 1", language: "en", path: parsed.audioPath }];
  }
  if (typeof parsed.subpPath === "string" && parsed.subpPath) {
    migrated.titles[0].subtitleTracks = [
      { label: "Subp 1", language: "en", path: parsed.subpPath },
    ];
  }
  if (typeof parsed.menuVideoPath === "string") migrated.menus[0].videoPath = parsed.menuVideoPath;
  if (typeof parsed.menuBackgroundImage === "string") {
    migrated.menus[0].backgroundImagePath = parsed.menuBackgroundImage;
  }
  if (typeof parsed.menuOverlayImage === "string") {
    migrated.menus[0].overlayImagePath = parsed.menuOverlayImage;
  }
  if (Array.isArray(parsed.buttons)) migrated.menus[0].buttons = parsed.buttons as MenuBtn[];
  if (Array.isArray(parsed.assets)) migrated.assets = parsed.assets as ProjectAsset[];
  return migrated;
}
