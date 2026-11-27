import type { ProjectTitle, QuarkProject } from "../api/types";
import type { Destination } from "./buildTest";

export interface EndAction {
  command: string;
  label: string;
  destination: Destination;
}

export function endActions(project: QuarkProject, title: ProjectTitle): EndAction[] {
  const actions: EndAction[] = [];
  const siblings = project.titles.filter((t) => t.vts === title.vts);
  siblings.slice(0, 99).forEach((t, index) => {
    actions.push({
      command: `jump_vts_tt(${index + 1});`,
      label: t.id === title.id ? `Replay ${t.name}` : `Play ${t.name}`,
      destination: { kind: "title", vts: title.vts, title: index + 1, chapter: 1 },
    });
  });
  for (const domain of ["VTSM", "VMGM"] as const) {
    const menus = project.menus.filter(
      (m) => m.domain === domain && (domain === "VMGM" || m.vts === title.vts)
    );
    const counts = new Map<number, number>();
    for (const menu of menus) counts.set(menu.menuId, (counts.get(menu.menuId) ?? 0) + 1);
    menus.forEach((m, index) => {
      const entry = m.menuId;
      if (domain === "VMGM" ? entry !== 2 : entry < 3 || entry > 7) return;
      // Calls address an entry type, so duplicate entries cannot name a unique page.
      if (counts.get(entry) !== 1) return;
      actions.push({
        command: `call_ss_${domain.toLowerCase()}(${entry}, 1);`,
        label: `Return to ${m.name}`,
        destination: { kind: "menu", vts: domain === "VMGM" ? 0 : title.vts, pgcn: index + 1 },
      });
    });
  }
  actions.push({ command: "exit;", label: "Stop playback", destination: { kind: "stopped" } });
  return actions;
}

// Match the complete program. A condition, register write or non-default
// resume cell is part of authored behavior and needs explicit replacement.
export function readEndAction(source: string, actions: EndAction[]) {
  const code = source
    .replace(/(?:\/\/|#)[^\n]*/g, "")
    .trim()
    .toLowerCase();
  if (!code) return { kind: "default" } as const;
  const normalize = (s: string) => s.replace(/\s*([(),;])\s*/g, "$1").replace(/;$/, "");
  const action = actions.find((a) => normalize(a.command) === normalize(code));
  return action ? ({ kind: "direct", action } as const) : ({ kind: "script" } as const);
}
