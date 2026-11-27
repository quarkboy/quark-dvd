import type { BankChapter, NamedChapter, ProjectTitle, QuarkProject } from "../api/types";
import { chapterCommand, chapterJump, discChapters } from "./sceneMenus";

export interface ButtonImpact {
  bank?: BankChapter;
  menuId: string;
  buttonId: number;
  label: string;
  oldPart: number;
  newPart: number | null;
}

interface ChapterMove {
  from: NamedChapter;
  to: NamedChapter;
}

export function reviewChapterEdit(
  project: QuarkProject,
  title: ProjectTitle,
  chapters: NamedChapter[],
  move?: ChapterMove
) {
  const before = discChapters(title);
  const after = discChapters({ ...title, chapters });
  const parts = before.map((ch) => {
    // Identity distinguishes repeated imported PTTs that happen to land on one GOP.
    const retained = after.indexOf(ch === move?.from ? move.to : ch);
    if (retained !== -1) return retained + 1;
    // Authored lists include an implicit chapter at zero. Bulk replacement can
    // supply a new object at an existing frame, also preserving that destination.
    if (before.filter((c) => c.gopIndex === ch.gopIndex).length === 1) {
      const same = after.findIndex((c) => c.gopIndex === ch.gopIndex);
      if (same !== -1) return same + 1;
    }
    return null;
  });
  const titleNumber = project.titles.filter((t) => t.vts === title.vts).indexOf(title) + 1;
  const impacts: ButtonImpact[] = [];
  const inspect: string[] = [];
  const bankMenus = project.menus.filter(
    (m) => m.domain === "VTSM" && m.vts === title.vts && m.navigationPath
  );
  const renumbered = parts.some((n, i) => n !== i + 1);
  function script(label: string, source: string) {
    if (renumbered && needsScriptReview(source)) inspect.push(label);
  }
  for (const menu of project.menus) {
    if (menu.domain !== "VTSM" || menu.vts !== title.vts) continue;
    for (const button of menu.buttons) {
      const jump = chapterJump(button.command);
      const label = `${menu.name} → ${button.label || "Button " + button.id}`;
      if (!jump) {
        script(label, button.command);
        continue;
      }
      if (jump.title !== titleNumber || !before[jump.part - 1]) continue;
      const newPart = parts[jump.part - 1];
      if (
        newPart !== jump.part ||
        (newPart && before[jump.part - 1].gopIndex !== after[newPart - 1].gopIndex)
      ) {
        impacts.push({ menuId: menu.id, buttonId: button.id, label, oldPart: jump.part, newPart });
      }
    }
    script(`${menu.name} · pre-script`, menu.preScript);
    script(`${menu.name} · post-script`, menu.postScript);
    if (renumbered && menu.navigationPath)
      inspect.push(`${menu.name} · imported VM and cell commands`);
  }
  for (const t of project.titles.filter((t) => t.vts === title.vts)) {
    script(`${t.name} · pre-script`, t.preScript);
    script(`${t.name} · post-script`, t.postScript);
    if (renumbered && t.navigationPath) inspect.push(`${t.name} · imported cell commands`);
  }
  for (const s of project.scripts) script(`${s.name} · saved script`, s.source);
  return {
    project,
    title,
    chapters,
    before,
    after,
    titleNumber,
    impacts,
    inspect,
    parts,
    bankMenus: renumbered ? bankMenus : [],
  };
}

// Simple jumps to menus/titles and fixed stream settings contain no chapter
// operand. Leave conditional, raw and register-based scripts for the author.
function needsScriptReview(source: string) {
  const code = source.replace(/(?:\/\/|#)[^\n]*/g, "").trim();
  if (!code) return false;
  return !code
    .split(";")
    .filter((s) => s.trim())
    .every((s) =>
      /^\s*(?:(?:exit|nop|rsm)|(?:link_?pgcn|jump_?(?:vts_?)?tt|jump_ss_vtsm|call_ss_vtsm|set_audio|set_subp|set_hl_btn)\s*(?:\(\s*[\d,\s]*(?:true|false)?\s*\)|\s+\d+))\s*$/i.test(
        s
      )
    );
}

export type ChapterReview = ReturnType<typeof reviewChapterEdit>;
const bankKey = (b: BankChapter) => JSON.stringify([b.group, b.button, b.title, b.part]);
const buttonKey = (menuId: string, buttonId: number) => JSON.stringify([menuId, buttonId]);
export const impactKey = (row: ButtonImpact) =>
  row.bank
    ? JSON.stringify([row.menuId, row.buttonId, bankKey(row.bank)])
    : buttonKey(row.menuId, row.buttonId);

export function withBankJumps(
  review: ChapterReview,
  banks: ReadonlyMap<string, BankChapter[]>
): ChapterReview {
  const impacts = [...review.impacts];
  for (const menu of review.bankMenus) {
    const edits = new Map((menu.bankChapterEdits ?? []).map((e) => [bankKey(e), e.target]));
    for (const bank of banks.get(menu.navigationPath!) ?? []) {
      if (bank.title !== review.titleNumber) continue;
      const oldPart = edits.get(bankKey(bank)) ?? bank.part;
      if (!review.before[oldPart - 1]) continue;
      const newPart = review.parts[oldPart - 1];
      if (newPart !== oldPart)
        impacts.push({
          menuId: menu.id,
          buttonId: bank.button,
          bank,
          oldPart,
          newPart,
          label: `${menu.name} → Button ${bank.button} · imported group ${bank.group} (source chapter ${bank.part})`,
        });
    }
  }
  return { ...review, impacts };
}

export function commitChapterEdit(
  review: ChapterReview,
  replacements: ReadonlyMap<string, number>
) {
  const commands = new Map<string, string>();
  const bankUpdates = new Map<string, Map<string, BankChapter & { target: number }>>();
  for (const row of review.impacts) {
    const part = row.newPart ?? replacements.get(impactKey(row));
    if (!part || !Number.isInteger(part) || part > 1023 || !review.after[part - 1])
      throw new Error(`Choose a destination for ${row.label}.`);
    if (row.bank) {
      let updates = bankUpdates.get(row.menuId);
      if (!updates) {
        updates = new Map();
        bankUpdates.set(row.menuId, updates);
      }
      updates.set(bankKey(row.bank), { ...row.bank, target: part });
    } else if (part !== row.oldPart) {
      commands.set(impactKey(row), chapterCommand(review.titleNumber, part));
    }
  }
  const { project, title, chapters } = review;
  return {
    ...project,
    titles: project.titles.map((t) => (t.id === title.id ? { ...t, chapters } : t)),
    menus: project.menus.map((menu) => {
      let changed = false;
      const buttons = menu.buttons.map((button) => {
        const command = commands.get(buttonKey(menu.id, button.id));
        if (!command) return button;
        changed = true;
        return { ...button, command };
      });
      const updates = bankUpdates.get(menu.id);
      if (updates) {
        const kept = (menu.bankChapterEdits ?? []).filter((e) => !updates.has(bankKey(e)));
        const bankChapterEdits = [
          ...kept,
          ...[...updates.values()].filter((e) => e.target !== e.part),
        ];
        return { ...menu, buttons, bankChapterEdits };
      }
      return changed ? { ...menu, buttons } : menu;
    }),
  };
}
