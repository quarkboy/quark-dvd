import type { ProjectMenu, ProjectTitle, QuarkProject, QvmTarget } from "../api/types";
import { discChapters } from "./sceneMenus";

export type ScriptSlot = "preScript" | "postScript";
export type ScriptOwner =
  | { kind: "firstPlay" }
  | { kind: "title"; id: string; slot: ScriptSlot }
  | { kind: "menu"; id: string; slot: ScriptSlot }
  | { kind: "button"; id: string; button: number };

export function scriptKey(owner: ScriptOwner) {
  if (owner.kind === "firstPlay") return "firstPlay";
  if (owner.kind === "button") return `button:${owner.id}:${owner.button}`;
  return `${owner.kind}:${owner.id}:${owner.slot}`;
}

export function projectScripts(project: QuarkProject) {
  const scripts: ScriptOwner[] = [{ kind: "firstPlay" }];
  for (const t of project.titles)
    for (const slot of ["preScript", "postScript"] as const)
      scripts.push({ kind: "title", id: t.id, slot });
  for (const m of project.menus) {
    for (const slot of ["preScript", "postScript"] as const)
      scripts.push({ kind: "menu", id: m.id, slot });
    for (const b of m.buttons) scripts.push({ kind: "button", id: m.id, button: b.id });
  }
  return scripts;
}

export function scriptInfo(project: QuarkProject, owner: ScriptOwner) {
  if (owner.kind === "firstPlay")
    return { source: project.settings.firstPlayScript, label: "First Play", domain: "fp" };
  const obj =
    owner.kind === "title"
      ? project.titles.find((t) => t.id === owner.id)
      : project.menus.find((m) => m.id === owner.id);
  if (!obj) return;
  const domain = "domain" in obj ? obj.domain.toLowerCase() : "vtst";
  const parent = (domain === "vmgm" ? "Video manager" : "VTS " + obj.vts) + " › " + obj.name;
  if (owner.kind === "button") {
    const b = "buttons" in obj && obj.buttons.find((b) => b.id === owner.button);
    if (b)
      return { source: b.command, label: parent + " › Button " + b.id + " · " + b.label, domain };
    return;
  }
  return {
    source: obj[owner.slot],
    label: parent + (owner.slot === "preScript" ? " › Entry" : " › End"),
    domain,
  };
}

export function replaceScript(p: QuarkProject, owner: ScriptOwner, source: string): QuarkProject {
  if (owner.kind === "firstPlay")
    return { ...p, settings: { ...p.settings, firstPlayScript: source } };
  if (owner.kind === "title")
    return {
      ...p,
      titles: p.titles.map((t) => (t.id === owner.id ? { ...t, [owner.slot]: source } : t)),
    };
  return {
    ...p,
    menus: p.menus.map((m) =>
      m.id !== owner.id
        ? m
        : owner.kind === "button"
          ? {
              ...m,
              buttons: m.buttons.map((b) =>
                b.id === owner.button ? { ...b, command: source } : b
              ),
            }
          : { ...m, [owner.slot]: source }
    ),
  };
}

type LayoutReader = (path: string) => Promise<{ cells: number[]; programs: number[] }>;
export interface ScriptDestination {
  label: string;
  video?: string;
  image?: string;
  gop?: number;
}

export async function resolveDestination(
  p: QuarkProject,
  owner: ScriptOwner,
  ref: QvmTarget,
  layout: LayoutReader
): Promise<ScriptDestination> {
  const menu =
    owner.kind === "menu" || owner.kind === "button"
      ? p.menus.find((m) => m.id === owner.id)
      : undefined;
  const title = owner.kind === "title" ? p.titles.find((t) => t.id === owner.id) : undefined;
  const vts = title?.vts ?? (menu?.domain === "VTSM" ? menu.vts : undefined);
  const local = p.titles.filter((t) => t.vts === vts);
  const n = ref.number;
  if (ref.kind === "relativeProgram")
    return { label: "This link is relative to the program playing when the command runs." };
  const unresolved = (what: string) => ({
    label: what + " has no unique destination in this context.",
  });
  function still(obj: ProjectTitle | ProjectMenu, detail: string, gop: number): ScriptDestination {
    const scope = "domain" in obj && obj.domain === "VMGM" ? "VMGM" : "VTS " + obj.vts;
    return {
      label: scope + " › " + obj.name + (detail ? " › " + detail : ""),
      gop,
      video: obj.videoPath,
      image: "backgroundImagePath" in obj ? obj.backgroundImagePath : undefined,
    };
  }
  function chapter(t: ProjectTitle | undefined, part: number) {
    if (!t) return unresolved("Title " + n);
    const c = discChapters(t)[part - 1];
    return c
      ? still(t, "Chapter " + part + " · " + c.name, c.gopIndex)
      : unresolved(t.name + " › Chapter " + part);
  }
  if (ref.kind === "title") return chapter(p.titles[n - 1], ref.part);
  if (ref.kind === "vtsTitle") return chapter(local[n - 1], ref.part);
  if (ref.kind === "chapter") return chapter(title, n);
  if (ref.kind === "program" || ref.kind === "cell") {
    const obj = title ?? menu;
    const label = (ref.kind === "program" ? "Program " : "Cell ") + n;
    if (!obj) return unresolved(label);
    const saved = obj.navigationPath
      ? await layout(obj.navigationPath)
      : { cells: [0], programs: [0] };
    const starts = ref.kind === "program" ? saved.programs : saved.cells;
    // Title mastering merges authored chapter starts with imported physical
    // program/cell starts. Menu layouts retain their original program map.
    const gops = title
      ? [...new Set([0, ...starts, ...title.chapters.map((c) => c.gopIndex)])].sort((a, b) => a - b)
      : starts;
    const gop = gops[n - 1];
    return gop === undefined ? unresolved(obj.name + " › " + label) : still(obj, label, gop);
  }
  if (ref.kind === "pgc" && title) {
    return local[n - 1] ? still(local[n - 1], "PGC " + n, 0) : unresolved("Title PGC " + n);
  }
  const domain = ref.kind.startsWith("vmgm")
    ? "VMGM"
    : ref.kind === "vtsEntry"
      ? "VTSM"
      : menu?.domain;
  const menus = p.menus.filter(
    (m) => m.domain === domain && (domain === "VMGM" || m.vts === (ref.vts || vts))
  );
  const matches = ref.kind.endsWith("Entry")
    ? menus.filter((m) => m.menuId === n)
    : menus.slice(n - 1, n);
  return matches.length === 1 ? still(matches[0], "", 0) : unresolved("Menu " + n);
}
