import type { MenuBtn, ProjectMenu, ProjectTitle, QuarkProject } from "../api/types";
import { makeDefaultMenu } from "./project";

export function menuDomain(project: QuarkProject, menu: ProjectMenu) {
  return project.menus.filter(
    (m) => m.domain === menu.domain && (m.domain === "VMGM" || m.vts === menu.vts)
  );
}

// The IFO builder preserves imported PTT order. Authored chapters are distinct
// GOP starts in playback order, including the implicit first program at GOP 0.
export function discChapters(title: ProjectTitle) {
  const first = { name: "Chapter 1", gopIndex: 0 };
  if (title.navigationPath) return title.chapters.length ? title.chapters : [first];
  const byGop = new Map([[0, first]]);
  for (const ch of title.chapters) byGop.set(ch.gopIndex, ch);
  return [...byGop.values()].sort((a, b) => a.gopIndex - b.gopIndex);
}

// Imported button banks can force a highlight independently of the PGC pre-script.
export function authoredFocus(menu: ProjectMenu) {
  if (menu.navigationPath) return null;
  const script = menu.preScript.trim();
  if (!script) return menu.buttons[0]?.id ?? null;
  const match = /^set_hl_btn\(\s*(\d+)\s*\)\s*;?$/i.exec(script);
  return match ? (menu.buttons.find((b) => b.id === Number(match[1]))?.id ?? null) : null;
}

export function chapterJump(command: string) {
  const code = command.replace(/(?:\/\/|#)[^\n]*/g, "").trim();
  const raw = /^dvd_command\(3005(0[0-3][\da-f]{2})00([0-7][\da-f])0000\)\s*;?$/i.exec(code);
  if (raw) return { title: parseInt(raw[2], 16), part: parseInt(raw[1], 16) };
  const match =
    /^jump_vts_ptt\s*\(\s*(0x[\da-f]+|\d+)\s*,\s*(0x[\da-f]+|\d+)\s*\)\s*;?$/i.exec(code) ??
    /^jumpvts_ptt\s+tt=(\d+),\s*ptt=(\d+)$/i.exec(code);
  return match ? { title: Number(match[1]), part: Number(match[2]) } : null;
}

export function menuJump(command: string) {
  const match = /^(?:link_pgcn\(\s*(\d+)\s*\)|linkpgcn\s+(\d+))\s*;?$/i.exec(command.trim());
  return match ? Number(match[1] ?? match[2]) : null;
}

export function chapterCommand(title: number, part: number) {
  return `jump_vts_ptt(${title}, ${part});`;
}

export function scenePages(
  project: QuarkProject,
  title: ProjectTitle,
  parent: ProjectMenu,
  perPage: number
) {
  const titles = project.titles.filter((t) => t.vts === title.vts);
  const ttn = titles.findIndex((t) => t.id === title.id) + 1;
  const domain = menuDomain(project, parent);
  const parentPgc = domain.findIndex((m) => m.id === parent.id) + 1;
  if (!ttn || !parentPgc || parent.domain !== "VTSM" || title.vts !== parent.vts) {
    throw new Error("Choose a parent menu in the same title set.");
  }
  if (![4, 6].includes(perPage)) throw new Error("Choose four or six chapters per page.");
  const chapters = discChapters(title);
  const pageCount = Math.ceil(chapters.length / perPage);
  const height = project.settings.standard === "PAL" ? 576 : 480;
  const pages: ProjectMenu[] = [];
  for (let page = 0; page < pageCount; page++) {
    const pgc = domain.length + page + 1;
    const buttons: MenuBtn[] = [];
    function add(label: string, command: string, x1: number, y1: number, x2: number, y2: number) {
      const id = buttons.length + 1;
      buttons.push({
        id,
        label,
        command,
        x1,
        y1,
        x2,
        y2,
        scheme: 1,
        up: id,
        down: id,
        left: id,
        right: id,
      });
    }
    const rowHeight = 2 * Math.floor((height - 132) / (perPage / 2) / 2);
    const slice = chapters.slice(page * perPage, (page + 1) * perPage);
    slice.forEach((chapter, i) => {
      const x = 50 + (i % 2) * 316,
        y = 60 + Math.floor(i / 2) * rowHeight;
      const part = page * perPage + i + 1;
      add(
        chapter.name || `Chapter ${part}`,
        chapterCommand(ttn, part),
        x,
        y,
        x + 300,
        y + rowHeight - 10
      );
    });
    if (page > 0) add("Previous", `link_pgcn(${pgc - 1});`, 50, height - 62, 210, height - 30);
    add("Back", `link_pgcn(${parentPgc});`, 280, height - 62, 440, height - 30);
    if (page + 1 < pageCount)
      add("Next", `link_pgcn(${pgc + 1});`, 510, height - 62, 670, height - 30);
    // Left/right traverses every button, including an odd final chapter and the footer.
    buttons.forEach((b, i) => {
      b.left = ((i + buttons.length - 1) % buttons.length) + 1;
      b.right = ((i + 1) % buttons.length) + 1;
      b.up = i < slice.length ? (i >= 2 ? i - 1 : buttons.length) : slice.length;
      b.down = i < slice.length ? Math.min(i + 3, slice.length + 1) : 1;
    });
    pages.push(
      makeDefaultMenu({
        id: crypto.randomUUID(),
        name: `${title.name} · Scenes ${page + 1}/${pageCount}`,
        domain: "VTSM",
        vts: title.vts,
        menuId: 0,
        languageUnit: parent.languageUnit,
        postScript: `link_pgcn(${pgc});`,
        buttons,
      })
    );
  }
  return pages;
}
