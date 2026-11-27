import type { BuildDiscReport, MenuBtn, ProjectMenu, QuarkProject, VmSnapshot } from "../api/types";
import { chapterJump, discChapters, menuDomain, menuJump } from "./sceneMenus";

export interface BuiltDisc {
  project: QuarkProject | null;
  selection?: ButtonSelection | null;
  report: BuildDiscReport;
  completed: number;
}

export interface ButtonSelection {
  menuId: string;
  buttonId: number;
}

export interface RevisionCheck {
  project: QuarkProject;
  revision: string;
}

export function currentBuild(
  project: QuarkProject,
  built: BuiltDisc | null,
  check: RevisionCheck | null
) {
  if (!built) return false;
  if (check?.project === project && built.report.revision)
    return check.revision === built.report.revision;
  return built.project === project;
}

// Session history belongs to the saved project. Keep it outside the authoring
// document so a successful test does not dirty a project or embed a machine's build history.
export function rememberBuild(document: string, built: BuiltDisc) {
  if (!document || !built.report.revision) return;
  try {
    const { report, completed, selection } = built;
    localStorage.setItem(
      "quark.studio.build.v1/" + document,
      JSON.stringify({ report, completed, selection })
    );
  } catch {
    /* Private browsing and full storage still allow session-only builds. */
  }
}

export function recallBuild(document: string): BuiltDisc | null {
  if (!document) return null;
  try {
    const item = JSON.parse(localStorage.getItem("quark.studio.build.v1/" + document) || "null");
    if (
      !item?.report?.revision ||
      typeof item.report.videoTsDir !== "string" ||
      !Number.isFinite(item.completed)
    )
      return null;
    return {
      project: null,
      report: item.report,
      completed: item.completed,
      selection: item.selection ?? null,
    };
  } catch {
    return null;
  }
}

export type AnalysisTarget = "reference" | "iso" | "folder";

export function analysisPath(target: AnalysisTarget, reference: string, built: BuiltDisc | null) {
  if (target === "reference") return reference;
  return target === "iso" ? (built?.report.isoPath ?? "") : (built?.report.videoTsDir ?? "");
}

export type Destination =
  | { kind: "title"; vts: number; title: number; chapter: number }
  | { kind: "menu"; vts: number; pgcn: number }
  | { kind: "stopped" };

export function expectedDestination(
  project: QuarkProject,
  menu: ProjectMenu,
  b: MenuBtn
): Destination | null {
  const pgcn = menuJump(b.command);
  const vts = menu.domain === "VMGM" ? 0 : menu.vts;
  if (pgcn) return { kind: "menu", vts, pgcn };
  const chapter = chapterJump(b.command);
  if (chapter && vts) return { kind: "title", vts, title: chapter.title, chapter: chapter.part };
  const jump = /^(jump(?:_?vts)?_?tt)(?:\(\s*(\d+)\s*\)|\s+(\d+))\s*;?$/i.exec(b.command.trim());
  if (!jump) return null;
  const n = Number(jump[2] ?? jump[3]);
  if (jump[1].toLowerCase().includes("vts")) return { kind: "title", vts, title: n, chapter: 1 };
  const t = project.titles[n - 1];
  if (!t) return null;
  return {
    kind: "title",
    vts: t.vts,
    title: project.titles.filter((x) => x.vts === t.vts).indexOf(t) + 1,
    chapter: 1,
  };
}

export function actualDestination(snap: VmSnapshot): Destination {
  const s = snap.status;
  if (s.kind === "title")
    return { kind: "title", vts: s.vts, title: s.title, chapter: snap.sprm[7] };
  if (s.kind === "menu")
    return { kind: "menu", vts: snap.domain === "Vmgm" ? 0 : s.vts, pgcn: s.pgcn };
  return { kind: "stopped" };
}

export function sameDestination(a: Destination, b: Destination) {
  if (a.kind === "title" && b.kind === "title")
    return a.vts === b.vts && a.title === b.title && a.chapter === b.chapter;
  if (a.kind === "menu" && b.kind === "menu") return a.vts === b.vts && a.pgcn === b.pgcn;
  return a.kind === "stopped" && b.kind === "stopped";
}

export function destinationLabel(project: QuarkProject, dest: Destination) {
  if (dest.kind === "stopped") return "Playback stopped";
  if (dest.kind === "menu") {
    const pages = project.menus.filter((m) =>
      dest.vts ? m.domain === "VTSM" && m.vts === dest.vts : m.domain === "VMGM"
    );
    return `${pages[dest.pgcn - 1]?.name ?? "Menu"} · ${dest.vts ? "VTS " + dest.vts : "VMGM"} · PGC ${dest.pgcn}`;
  }
  const t = project.titles.filter((t) => t.vts === dest.vts)[dest.title - 1];
  const chapter = t && discChapters(t)[dest.chapter - 1];
  const discTitle = t ? project.titles.indexOf(t) + 1 : undefined;
  return `${t?.name ?? "Unknown title"} · ${discTitle ? "Disc title " + discTitle + " · " : ""}Chapter ${dest.chapter}${chapter?.name && chapter.name !== "Chapter " + dest.chapter ? " · " + chapter.name : ""}`;
}

export function buttonAddress(project: QuarkProject, menu: ProjectMenu, b: MenuBtn) {
  return {
    vts: menu.domain === "VTSM" ? menu.vts : 0,
    pgcn: menuDomain(project, menu).indexOf(menu) + 1,
    button: menu.buttons.indexOf(b) + 1,
  };
}
