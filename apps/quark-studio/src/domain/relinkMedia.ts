import type { QuarkProject, TrackRef } from "../api/types";

export const mediaFilename = (path: string) => path.split(/[\\/]/).at(-1) ?? path;

export interface RelinkCandidate {
  path: string;
  candidates: string[];
}

export function suggestedRelinks(files: RelinkCandidate[]): Map<string, string> {
  const sources = new Map<string, Set<string>>();
  for (const { path } of files) {
    const name = mediaFilename(path).toLowerCase();
    const paths = sources.get(name) ?? new Set<string>();
    paths.add(path);
    sources.set(name, paths);
  }
  const suggestions = new Map<string, string>();
  for (const { path, candidates } of files) {
    if (candidates.length === 1 && sources.get(mediaFilename(path).toLowerCase())?.size === 1) {
      suggestions.set(path, candidates[0]);
    }
  }
  return suggestions;
}

export function relinkProjectMedia(
  project: QuarkProject,
  links: ReadonlyMap<string, string>
): QuarkProject {
  const replace = (path: string) => links.get(path) || path;
  const optional = (path?: string) => path && replace(path);
  const track = (t: TrackRef) => ({ ...t, path: replace(t.path) });
  return {
    ...project,
    assets: project.assets.map((asset) => {
      const path = replace(asset.path);
      if (path === asset.path) return asset;
      const { probe: _oldProbe, ...rest } = asset;
      return { ...rest, path, size: 0 };
    }),
    titles: project.titles.map((t) => ({
      ...t,
      videoPath: replace(t.videoPath),
      navigationPath: optional(t.navigationPath),
      audioTracks: t.audioTracks.map(track),
      subtitleTracks: t.subtitleTracks.map(track),
    })),
    menus: project.menus.map((m) => ({
      ...m,
      videoPath: replace(m.videoPath),
      audioPath: optional(m.audioPath),
      navigationPath: optional(m.navigationPath),
      backgroundImagePath: replace(m.backgroundImagePath),
      overlayImagePath: replace(m.overlayImagePath),
      stillArtwork: m.stillArtwork && {
        sourceVideo: replace(m.stillArtwork.sourceVideo),
        preparedVideo: replace(m.stillArtwork.preparedVideo),
      },
      alternateOverlays: m.alternateOverlays?.map((o) => ({ ...o, path: replace(o.path) })),
      buttons: m.buttons.map((b) => ({ ...b, imagePath: optional(b.imagePath) })),
    })),
  };
}
