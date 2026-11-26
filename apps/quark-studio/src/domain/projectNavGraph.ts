/** Builds a live `NavGraphData` directly from an in-memory `QuarkProject` (before disc build). */

import type { NavGraphData, NavGraphEdge, NavGraphNode, QuarkProject } from "../api/types";

function splitScriptLines(src: string): string[] {
  return src
    .split(/\r?\n/)
    .map((l) => l.trim())
    .filter((l) => l.length > 0 && !l.startsWith("//") && !l.startsWith("#"));
}

function menuIdLabel(menuId: number): string {
  switch (menuId) {
    case 2:
      return "Title Menu";
    case 3:
      return "Root Menu";
    case 4:
      return "Subp Menu";
    case 5:
      return "Audio Menu";
    case 6:
      return "Angle Menu";
    case 7:
      return "PTT Menu";
    default:
      return "Menu";
  }
}

export function buildProjectNavGraph(project: QuarkProject): NavGraphData {
  const nodes: NavGraphNode[] = [];
  const edgeSet = new Map<string, NavGraphEdge>();

  const vmgmMenus = project.menus.filter((m) => m.domain === "VMGM");
  const vtsmByVts = new Map<number, typeof project.menus>();
  for (const m of project.menus) {
    if (m.domain === "VTSM") {
      const list = vtsmByVts.get(m.vts) ?? [];
      list.push(m);
      vtsmByVts.set(m.vts, list);
    }
  }

  const maxVts = Math.max(
    1,
    ...project.menus.map((m) => m.vts || 1),
    ...project.titles.map((t) => t.vts || 1)
  );

  // Map (vts, pgcn) -> nodeId for menus and titles
  const findVmgmByMenuId = (menuId: number): string | null => {
    const idx = vmgmMenus.findIndex((m) => m.menuId === menuId);
    return idx >= 0 ? `VMGM:${idx + 1}` : vmgmMenus.length > 0 ? "VMGM:1" : null;
  };
  const findVtsmByMenuId = (vts: number, menuId: number): string | null => {
    const list = vtsmByVts.get(vts) ?? [];
    const idx = list.findIndex((m) => m.menuId === menuId);
    return idx >= 0 ? `VTSM:${vts}:${idx + 1}` : list.length > 0 ? `VTSM:${vts}:1` : null;
  };

  const addEdge = (from: string, to: string | null, label: string) => {
    if (!to) return;
    const key = `${from}->${to}::${label}`;
    if (!edgeSet.has(key)) {
      edgeSet.set(key, { from, to, label });
    }
  };

  const parseCommandEdges = (
    fromId: string,
    curDomain: NavGraphNode["domain"],
    curVts: number,
    lines: string[]
  ) => {
    for (const raw of lines) {
      const cmd = raw.replace(/;$/, "").trim();
      const low = cmd.toLowerCase();

      // jump_ss_vtsm(vts, tt, menuId) or JumpSS VTSM ...
      let m = low.match(/jump_ss_vtsm\s*\(\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)\s*\)/);
      if (m) {
        addEdge(fromId, findVtsmByMenuId(Number(m[1]), Number(m[3])), cmd);
        continue;
      }
      // call_ss_vtsm(menuId, rsm)
      m = low.match(/call_ss_vtsm\s*\(\s*(\d+)/);
      if (m) {
        addEdge(fromId, findVtsmByMenuId(curVts || 1, Number(m[1])), cmd);
        continue;
      }
      // jump_ss_vmgm(menuId) / call_ss_vmgm(menuId, rsm)
      m = low.match(/(?:jump|call)_ss_vmgm\s*\(\s*(\d+)/);
      if (m) {
        addEdge(fromId, findVmgmByMenuId(Number(m[1])), cmd);
        continue;
      }
      // jump_vts_tt(ttn) / jump_vts_ptt(ttn, ptt) / JumpVTS_TT N
      m =
        low.match(/jump_vts_(?:tt|ptt)\s*\(\s*(\d+)/) ??
        low.match(/jumpvts_(?:tt|ptt)\s+(\d+)/);
      if (m) {
        const ttn = Number(m[1]);
        addEdge(fromId, `VTST:${curVts || 1}:${ttn}`, cmd);
        continue;
      }
      // jump_tt(ttn) / JumpTT N
      m = low.match(/jump_tt\s*\(\s*(\d+)\s*\)/) ?? low.match(/jumptt\s+(\d+)/);
      if (m) {
        const idx = Number(m[1]) - 1;
        const t = project.titles[idx];
        if (t) {
          const sameVtsIdx =
            project.titles.filter((x) => x.vts === t.vts).findIndex((x) => x.id === t.id) + 1;
          addEdge(fromId, `VTST:${t.vts}:${Math.max(1, sameVtsIdx)}`, cmd);
        }
        continue;
      }
      // link_pgcn(n) / LinkPGCN N
      m = low.match(/link_pgcn\s*\(\s*(\d+)\s*\)/) ?? low.match(/linkpgcn\s+(\d+)/);
      if (m) {
        const pgcn = Number(m[1]);
        if (curDomain === "VMGM") addEdge(fromId, `VMGM:${pgcn}`, cmd);
        else if (curDomain === "VTSM") addEdge(fromId, `VTSM:${curVts || 1}:${pgcn}`, cmd);
        else if (curDomain === "VTST") addEdge(fromId, `VTST:${curVts || 1}:${pgcn}`, cmd);
        continue;
      }
      // jump_ss_fp()
      if (low.includes("jump_ss_fp") || low.includes("call_ss_fp")) {
        addEdge(fromId, "FP", cmd);
      }
    }
  };

  // 1. First-Play PGC
  const fpPre = splitScriptLines(project.settings.firstPlayScript);
  nodes.push({
    id: "FP",
    domain: "FP",
    vts: 0,
    pgcn: 0,
    label: "FP_PGC",
    subtitle: "First-Play (Project)",
    cells: 0,
    duration: "",
    pre: fpPre,
    post: [],
    cell: [],
    preQvm: project.settings.firstPlayScript || "// (no commands)",
    postQvm: "// (no commands)",
  });
  parseCommandEdges("FP", "FP", 0, fpPre);

  // 2. VMGM Menus
  vmgmMenus.forEach((menu, idx) => {
    const pgcn = idx + 1;
    const id = `VMGM:${pgcn}`;
    const pre = splitScriptLines(menu.preScript);
    const post = splitScriptLines(menu.postScript);
    const btnCmds = menu.buttons.map((b) => b.command).filter(Boolean);
    nodes.push({
      id,
      domain: "VMGM",
      vts: 0,
      pgcn,
      label: `${menu.name} (${menuIdLabel(menu.menuId)})`,
      subtitle: `${menu.buttons.length} btn · ${menu.videoPath ? "Motion" : "Still"}`,
      cells: 1,
      duration: "",
      pre,
      post,
      cell: btnCmds,
      preQvm: menu.preScript || "// (no commands)",
      postQvm: menu.postScript || "// (no commands)",
    });
    parseCommandEdges(id, "VMGM", 0, [...pre, ...post, ...btnCmds]);
  });

  // 3. VTSM Menus (per VTS)
  for (const [vts, menus] of [...vtsmByVts.entries()].sort((a, b) => a[0] - b[0])) {
    menus.forEach((menu, idx) => {
      const pgcn = idx + 1;
      const id = `VTSM:${vts}:${pgcn}`;
      const pre = splitScriptLines(menu.preScript);
      const post = splitScriptLines(menu.postScript);
      const btnCmds = menu.buttons.map((b) => b.command).filter(Boolean);
      nodes.push({
        id,
        domain: "VTSM",
        vts,
        pgcn,
        label: menu.name,
        subtitle: `VTS ${vts} · ${menu.buttons.length} btn`,
        cells: 1,
        duration: "",
        pre,
        post,
        cell: btnCmds,
        preQvm: menu.preScript || "// (no commands)",
        postQvm: menu.postScript || "// (no commands)",
      });
      parseCommandEdges(id, "VTSM", vts, [...pre, ...post, ...btnCmds]);
    });
  }

  // 4. Title PGCs (per VTS)
  const titleCountByVts = new Map<number, number>();
  for (const title of project.titles) {
    const vts = title.vts || 1;
    const pgcn = (titleCountByVts.get(vts) ?? 0) + 1;
    titleCountByVts.set(vts, pgcn);
    const id = `VTST:${vts}:${pgcn}`;
    const pre = splitScriptLines(title.preScript);
    const post = splitScriptLines(title.postScript);
    nodes.push({
      id,
      domain: "VTST",
      vts,
      pgcn,
      label: title.name,
      subtitle: `VTS ${vts} · ${title.chapters.length} ch · ${title.audioTracks.length} aud · ${title.subtitleTracks.length} sub`,
      cells: Math.max(1, title.chapters.length),
      duration: "",
      pre,
      post,
      cell: [],
      preQvm: title.preScript || "// (no commands)",
      postQvm: title.postScript || "// (no commands)",
    });
    parseCommandEdges(id, "VTST", vts, [...pre, ...post]);
  }

  return {
    vtsCount: maxVts,
    nodes,
    edges: [...edgeSet.values()],
  };
}
