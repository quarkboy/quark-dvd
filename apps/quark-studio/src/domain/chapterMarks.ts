import type { NamedChapter, ProjectTitle, SnapChaptersResult } from "../api/types";
import { discChapters } from "./sceneMenus";

export function applyChapterMarks(
  title: ProjectTitle,
  preview: SnapChaptersResult,
  merge: boolean
): NamedChapter[] {
  const original = discChapters(title);
  const existing = new Set(original.map((c) => c.gopIndex));
  const named = new Map(original.map((c) => [c.gopIndex, c]));
  const marks = preview.chapters.map(
    (mark) =>
      named.get(mark.gopIndex) ?? {
        name: `Chapter at ${mark.snappedTc}`,
        gopIndex: mark.gopIndex,
      }
  );
  if (merge) {
    const combined = [...original, ...marks.filter((c) => !existing.has(c.gopIndex))];
    return title.navigationPath ? combined : combined.sort((a, b) => a.gopIndex - b.gopIndex);
  }
  return discChapters({ ...title, chapters: marks });
}
