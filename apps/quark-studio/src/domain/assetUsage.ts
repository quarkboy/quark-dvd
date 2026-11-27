import type { QuarkProject } from "../api/types";

export function assetUsage(project: QuarkProject) {
  const usage = new Map<string, string[]>();
  function register(paths: (string | undefined)[], owner: string) {
    for (const path of new Set(paths)) {
      if (!path) continue;
      const names = usage.get(path) ?? [];
      names.push(owner);
      usage.set(path, names);
    }
  }
  for (const title of project.titles) {
    register(
      [
        title.videoPath,
        title.navigationPath,
        ...title.audioTracks.map((t) => t.path),
        ...title.subtitleTracks.map((t) => t.path),
      ],
      title.name + " · VTS " + title.vts
    );
  }
  for (const menu of project.menus) {
    register(
      [
        menu.videoPath,
        menu.stillArtwork?.sourceVideo,
        menu.stillArtwork?.preparedVideo,
        menu.audioPath,
        menu.backgroundImagePath,
        menu.overlayImagePath,
        menu.navigationPath,
        ...(menu.alternateOverlays ?? []).map((o) => o.path),
        ...menu.buttons.map((b) => b.imagePath),
      ],
      menu.name + " · " + (menu.domain === "VMGM" ? "VMGM" : "VTS " + menu.vts)
    );
  }
  return usage;
}
