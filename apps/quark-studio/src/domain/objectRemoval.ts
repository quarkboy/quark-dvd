import type { ProjectTitle, ProjectMenu, QuarkProject } from "../api/types";
import { discChapters } from "./sceneMenus";

type Item = ProjectTitle | ProjectMenu;
type Scope = { domain: "FP" | "VTST" | "VTSM" | "VMGM"; vts: number };
export type Removal = { kind: "title" | "menu"; id: string };
export interface Impact {
  key: string;
  owner: string;
  before: string;
  after?: string;
  options: Item[];
}

// Scan operands, keeping the author's labels, conditions, comments and formatting.
const instruction =
  /\/\/[^\n]*|#[^\n]*|\bdvd_command\s*\(\s*[\da-f]{16}\s*\)|\b(?:jump_?ss_?vtsm|call_?ss_?vtsm|jump_?ss_?vmgm|call_?ss_?vmgm|jump_?vts_?ptt|jump_?vts_?tt|jump_?tt|link_?pgcn)\s*(?:\(\s*(?:0x[\da-f]+|\d+)(?:\s*,\s*(?:0x[\da-f]+|\d+))*\s*\)|\s+(?:tt=)?\d+(?:,\s*ptt=\d+)?)/gi;

export function reviewRemoval(
  project: QuarkProject,
  removal: Removal,
  choices: ReadonlyMap<string, string> = new Map(),
) {
  const deleted =
    removal.kind === "title"
      ? project.titles.find((t) => t.id === removal.id)
      : project.menus.find((m) => m.id === removal.id);
  if (!deleted) throw Error("The selected object no longer exists.");
  const impacts: Impact[] = [];
  const inspect = new Set<string>();
  const menus = (domain: string, vts: number) =>
    project.menus.filter(
      (m) => m.domain === domain && (domain === "VMGM" || m.vts === vts),
    );
  const local = (vts: number) => project.titles.filter((t) => t.vts === vts);
  function rewrite(
    source: string,
    scope: Scope,
    owner: string,
    address: string,
  ) {
    return source.replace(instruction, (command: string, offset: number) => {
      if (command.startsWith("/") || command.startsWith("#")) return command;
      const key = address + ":" + offset;
      const numbers = [...command.matchAll(/0x[\da-f]+|\d+/gi)];
      const args = numbers.map((m) => Number(m[0]));
      const pgcs =
        scope.domain === "VTST"
          ? local(scope.vts)
          : menus(scope.domain, scope.vts);
      function remap(
        items: Item[],
        number: number,
        write: (n: number) => string,
        part = 1,
        entry = false,
      ): string {
        const ordinal = (item: Item) =>
          entry && "menuId" in item ? item.menuId : items.indexOf(item) + 1;
        const original = items.find((item) => ordinal(item) === number);
        if (!original || !items.includes(deleted!)) return command;
        const kept = items.filter((t) => t !== deleted);
        const options = kept.filter(
          (t) =>
            (!entry ||
              ("menuId" in t &&
                t.menuId >= 2 &&
                kept.filter((i) => "menuId" in i && i.menuId === t.menuId)
                  .length === 1)) &&
            (part <= 1 || ("chapters" in t && discChapters(t).length >= part)),
        );
        if (original === deleted) {
          impacts.push({ key, owner, before: original.name, options });
          const replacement = options.find((t) => t.id === choices.get(key));
          if (!replacement) return command;
          return write(
            entry && "menuId" in replacement
              ? replacement.menuId
              : kept.indexOf(replacement) + 1,
          );
        }
        const next = kept.indexOf(original) + 1;
        if (entry || next === number) return command;
        impacts.push({
          key,
          owner,
          before: original.name + " (#" + number + ")",
          after: original.name + " (#" + next + ")",
          options: [],
        });
        return write(next);
      }
      function operand(items: Item[], index: number, part = 1, entry = false) {
        const m = numbers[index];
        if (!m) return command;
        return remap(
          items,
          args[index],
          (n) =>
            command.slice(0, m.index) +
            n +
            command.slice(m.index! + m[0].length),
          part,
          entry,
        );
      }
      const op = command.split(/[\s(]/)[0].toLowerCase().replaceAll("_", "");
      if (op === "jumptt") return operand(project.titles, 0);
      if (op === "jumpvtstt" || op === "jumpvtsptt")
        return operand(local(scope.vts), 0, args[1] ?? 1);
      if (op === "linkpgcn") return operand(pgcs, 0);
      if (op === "jumpssvtsm" && args.length === 3)
        return removal.kind === "title"
          ? operand(local(args[0]), 1)
          : operand(menus("VTSM", args[0]), 2, 1, true);
      if (op === "callssvtsm")
        return operand(menus("VTSM", scope.vts), 0, 1, true);
      if (op === "jumpssvmgm" || op === "callssvmgm")
        return operand(menus("VMGM", 0), 0, 1, true);
      if (op !== "dvdcommand") return command;
      const hex = command.match(/[\da-f]{16}/i)![0];
      const b = Array.from(hex.match(/../g)!, (s) => parseInt(s, 16));
      function raw(
        items: Item[],
        at: number,
        bytes: number,
        part = 1,
        mask = bytes === 1 ? 255 : 65535,
        entry = false,
      ) {
        const value = bytes === 1 ? b[at] : b[at] * 256 + b[at + 1];
        return remap(
          items,
          value & mask,
          (n) => {
            const v = (value & ~mask) | n;
            const start = at * 2;
            return command.replace(
              hex,
              hex.slice(0, start) +
                v.toString(16).padStart(bytes * 2, "0") +
                hex.slice(start + bytes * 2),
            );
          },
          part,
          entry,
        );
      }
      const type = b[0] >> 5,
        sub = b[1] & 15;
      if (type === 1 && b[0] & 16) {
        if (sub === 2) return raw(project.titles, 5, 1, 1, 127);
        if (sub === 3 || sub === 5)
          return raw(
            local(scope.vts),
            5,
            1,
            sub === 5 ? (b[2] & 3) * 256 + b[3] : 1,
            127,
          );
        if (sub === 6 || sub === 8) {
          const target = b[5] >> 6;
          if (target === 3) return raw(menus("VMGM", 0), 2, 2, 1, 32767);
          if (target === 1) return raw(menus("VMGM", 0), 5, 1, 1, 15, true);
          if (target === 2) {
            if (sub === 6 && removal.kind === "title")
              return raw(local(b[4]), 3, 1, 1, 127);
            return raw(
              menus("VTSM", sub === 6 ? b[4] : scope.vts),
              5,
              1,
              1,
              15,
              true,
            );
          }
        }
      }
      if (type >= 1 && type <= 3 && !(type === 1 && b[0] & 16) && sub === 4)
        return raw(pgcs, 6, 2, 1, 32767);
      return command;
    });
  }
  const titles = project.titles
    .filter((t) => t !== deleted)
    .map((t) => {
      const scope: Scope = { domain: "VTST", vts: t.vts };
      if (t.navigationPath) inspect.add(t.name + " · imported cell commands");
      return {
        ...t,
        preScript: rewrite(
          t.preScript,
          scope,
          t.name + " · entry",
          "t:" + t.id + ":pre",
        ),
        postScript: rewrite(
          t.postScript,
          scope,
          t.name + " · end",
          "t:" + t.id + ":post",
        ),
      };
    });
  const nextMenus = project.menus
    .filter((m) => m !== deleted)
    .map((m) => {
      const scope = { domain: m.domain, vts: m.vts };
      if (m.navigationPath)
        inspect.add(
          m.name + " · imported alternate button banks and cell commands",
        );
      return {
        ...m,
        preScript: rewrite(
          m.preScript,
          scope,
          m.name + " · entry",
          "m:" + m.id + ":pre",
        ),
        postScript: rewrite(
          m.postScript,
          scope,
          m.name + " · end",
          "m:" + m.id + ":post",
        ),
        buttons: m.buttons.map((b) => ({
          ...b,
          command: rewrite(
            b.command,
            scope,
            m.name + " → " + b.label,
            "b:" + m.id + ":" + b.id,
          ),
        })),
      };
    });
  const firstPlayScript = rewrite(
    project.settings.firstPlayScript,
    { domain: "FP", vts: 0 },
    "First play",
    "fp",
  );
  return {
    deleted,
    impacts,
    inspect: [...inspect],
    project: {
      ...project,
      titles,
      menus: nextMenus,
      settings: { ...project.settings, firstPlayScript },
    },
  };
}
