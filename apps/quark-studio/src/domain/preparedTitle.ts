import type { ProjectAsset, QuarkProject, TrackRef } from "../api/types";
import { makeDefaultTitle } from "./project";
import { trackLimit } from "./titleTracks";

type StreamKind = "video" | "audio" | "subp";
export interface TrackChoice {
  id: string;
  language: string;
}
export interface TitleSelection {
  video: string;
  audio: TrackChoice[];
  subp: TrackChoice[];
}
export type CheckAsset = (
  path: string,
  standard: "NTSC" | "PAL",
  complete: boolean
) => Promise<boolean>;

export function candidateKind(asset: ProjectAsset): StreamKind | undefined {
  if (asset.category === "video" && /\.(m2v|mpv)$/i.test(asset.path)) return "video";
  if (asset.category === "audio" && /\.(ac3|mp2|mpa|dts|wav|lpcm)$/i.test(asset.path))
    return "audio";
  if (asset.category === "subp" && /\.sup$/i.test(asset.path)) return "subp";
}

export function titleDestination(project: QuarkProject) {
  const [first] = project.titles;
  const starter = makeDefaultTitle();
  if (
    project.titles.length === 1 &&
    first.id === starter.id &&
    first.name === starter.name &&
    first.vts === starter.vts &&
    !first.videoPath &&
    !first.navigationPath &&
    !first.audioTracks.length &&
    !first.subtitleTracks.length &&
    !first.notes &&
    first.preScript === starter.preScript &&
    first.postScript === starter.postScript &&
    first.chapters.length === 1 &&
    first.chapters[0].gopIndex === 0 &&
    first.chapters[0].name === starter.chapters[0].name
  ) {
    return { starter: first, vts: first.vts };
  }
  const occupied = [...project.titles, ...project.menus.filter((m) => m.domain === "VTSM")];
  const vts = Math.max(0, ...occupied.map((item) => item.vts)) + 1;
  return { starter: undefined, vts };
}

export async function createPreparedTitle(
  project: QuarkProject,
  selection: TitleSelection,
  name: string,
  check: CheckAsset,
  targetVts?: number
) {
  const { starter, vts: next } = titleDestination(project);
  const vts = starter?.vts ?? targetVts ?? next;
  if (!Number.isInteger(vts) || vts < 1 || vts > 99 || (!starter && project.titles.length >= 99))
    throw new Error("Disc title limit reached.");
  if (!name.trim()) throw new Error("Enter a title name.");
  const used = new Set<string>();
  async function resolve(id: string, kind: StreamKind) {
    const asset = project.assets.find((a) => a.id === id);
    if (!asset || candidateKind(asset) !== kind)
      throw new Error("Select a prepared stream from this project's Asset Library.");
    if (used.has(asset.path)) throw new Error("A stream was selected twice.");
    used.add(asset.path);
    try {
      if (!(await check(asset.path, project.settings.standard, true)))
        throw new Error("Stream check failed.");
    } catch (e) {
      throw new Error(asset.name + " — " + String(e), { cause: e });
    }
    return asset;
  }
  async function tracks(kind: "audio" | "subp"): Promise<TrackRef[]> {
    const chosen = selection[kind];
    if (chosen.length > trackLimit(kind === "audio" ? "audio" : "subtitle"))
      throw new Error("Too many tracks selected.");
    const result: TrackRef[] = [];
    for (const choice of chosen) {
      const language = choice.language.trim().toLowerCase();
      if (language && !/^[a-z]{2}$/.test(language))
        throw new Error("Use a two-letter language code or leave it blank.");
      const asset = await resolve(choice.id, kind);
      result.push({ path: asset.path, label: asset.name, language });
    }
    return result;
  }
  const video = await resolve(selection.video, "video");
  const title = {
    ...(starter ?? makeDefaultTitle({ id: crypto.randomUUID(), vts, postScript: "exit;" })),
    name: name.trim(),
    videoPath: video.path,
    audioTracks: await tracks("audio"),
    subtitleTracks: await tracks("subp"),
  };
  return { title, project: { ...project, titles: starter ? [title] : [...project.titles, title] } };
}
