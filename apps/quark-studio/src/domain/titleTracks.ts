import type { ProjectTitle, TrackRef } from "../api/types";

export type TrackKind = "audio" | "subtitle";
export const trackKey = (kind: TrackKind) => (kind === "audio" ? "audioTracks" : "subtitleTracks");
export const trackLimit = (kind: TrackKind) => (kind === "audio" ? 8 : 32);

export function newTrack(
  title: ProjectTitle,
  kind: TrackKind,
  path = "",
  label = ""
): TrackRef | null {
  const tracks = title[trackKey(kind)];
  if (tracks.length >= trackLimit(kind)) return null;
  const track: TrackRef = {
    label: label || `${kind === "audio" ? "Audio" : "Subtitle"} ${tracks.length + 1}`,
    language: "",
    path,
  };
  if (tracks.some((t) => t.physicalIndex != null)) {
    const occupied = new Set(tracks.map((t, i) => t.physicalIndex ?? i));
    let physicalIndex = 0;
    while (occupied.has(physicalIndex)) physicalIndex++;
    if (physicalIndex >= trackLimit(kind)) return null;
    track.physicalIndex = physicalIndex;
  }
  return track;
}

const names = new Intl.DisplayNames(["en"], { type: "language", fallback: "none" });
export function trackLanguage(code: string) {
  if (!code) return "Unspecified";
  if (!/^[a-z]{2}$/i.test(code)) return code;
  return names.of(code) ?? code;
}
