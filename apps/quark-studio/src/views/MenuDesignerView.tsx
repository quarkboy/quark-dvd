import {
  getSchemeColorIndex,
  getSchemeContrast,
  setSchemeColorIndex,
  setSchemeContrast,
} from "../domain/clut";
import { RemoveObjectDialog } from "../components/RemoveObjectDialog";
import { freeButtonPosition, stillMenuPixels } from "../domain/stillMenu";
import { MenuOverlayProof } from "../components/MenuOverlayProof";
import { EditQvm } from "../components/QvmEditor";
import { useEffect, useRef, useState } from "react";
import {
  quark,
  DEFAULT_COLOR_SCHEMES,
  DEFAULT_PGC_CLUT,
  ExtractedMenuPage,
  MenuBtn,
  ProjectMenu,
  PreflightFinding,
  QuarkProject,
  cssHexToYcbcr,
  decodeDiscMenuPreview,
  decodeVideoFrame,
  extractMenus,
  readImageDataUrl,
  ycbcrToCssHex,
} from "../api/quark";

import { ChapterLanding } from "../components/ChapterLanding";
import { PuoMaskEditor } from "../components/PuoMaskEditor";
import {
  authoredFocus,
  chapterCommand,
  chapterJump,
  discChapters,
  menuDomain,
  menuJump,
} from "../domain/sceneMenus";

interface Props {
  visible: boolean;
  editFinding: PreflightFinding | null;
  onTestButton: (menuId: string, buttonId: number) => void;
  editRequest: number;
  sourceId: string;
  setSourceId: (id: string) => void;
  selectedTitleId?: string;
  onOpenChapter: (id: string, gop: number) => void;
  discPath: string;
  project: QuarkProject;
  onChangeProject: (project: QuarkProject) => void;
  onBrowse: (
    title: string,
    mode: "dir" | "file",
    initialPath: string,
    onPick: (p: string) => void
  ) => void;
}

interface DragState {
  id: number;
  kind: "move" | "resize";
  startX: number;
  startY: number;
  origX1: number;
  origY1: number;
  origX2: number;
  origY2: number;
}

type InspectorTab = "button" | "menu" | "clut";
type LinkKind =
  "play_title" | "play_chapter" | "goto_menu" | "set_audio" | "set_subp" | "resume" | "custom";

function snapEven(v: number, min: number, max: number): number {
  const clamped = Math.max(min, Math.min(max, Math.round(v)));
  return clamped - (clamped % 2);
}

function overlaps(a: MenuBtn, b: MenuBtn): boolean {
  return a.id !== b.id && a.x1 < b.x2 && a.x2 > b.x1 && a.y1 < b.y2 && a.y2 > b.y1;
}

function detectLinkKind(cmd: string): LinkKind {
  const c = cmd.trim().toLowerCase();
  if (
    c.startsWith("jumpvts_tt") ||
    c.startsWith("jump_vts_tt") ||
    c.startsWith("jumptt") ||
    c.startsWith("jump_tt")
  ) {
    return "play_title";
  }
  if (c.startsWith("jumpvts_ptt") || c.startsWith("jump_vts_ptt")) return "play_chapter";
  if (c.startsWith("linkpgcn") || c.startsWith("link_pgcn")) return "goto_menu";
  if (c.startsWith("set_audio")) return "set_audio";
  if (c.startsWith("set_subp")) return "set_subp";
  if (c === "rsm" || c === "rsm;") return "resume";
  return "custom";
}

export function MenuDesignerView({
  discPath,
  project,
  onChangeProject,
  onBrowse,
  visible,
  editRequest,
  editFinding,
  onTestButton,
  sourceId,
  setSourceId,
  selectedTitleId,
  onOpenChapter,
}: Props) {
  const [discMenus, setDiscMenus] = useState<ExtractedMenuPage[]>([]);
  const [landing, setLanding] = useState<{ source: string; titleId: string; part: number } | null>(
    null
  );
  const [selectedId, setSelectedId] = useState<number>(project.menus[0]?.buttons[0]?.id ?? 1);
  const [mode, setMode] = useState<"16x9" | "4x3lb" | "4x3ps">("16x9");
  const [canvasMode, setCanvasMode] = useState<"design" | "preview" | "proof">(() =>
    new URLSearchParams(window.location.search).get("mode") === "preview" ? "preview" : "design"
  );
  useEffect(() => {
    if (editRequest) {
      setCanvasMode("design");
      setLanding(null);
    }
  }, [editRequest]);
  const [inspectorTab, setInspectorTab] = useState<InspectorTab>("button");
  const [statePreview, setStatePreview] = useState<"normal" | "selected" | "activated">("selected");
  const [showSafeArea, setShowSafeArea] = useState<boolean>(true);
  const [showRouting, setShowRouting] = useState(false);
  const [showName, setShowName] = useState(false);
  const [pickIds, setPickIds] = useState<number[]>([]);
  const overlapClick = useRef<number[]>([]);
  useEffect(() => {
    setPickIds([]);
    overlapClick.current = [];
  }, [sourceId, mode, canvasMode]);
  const [copyTarget, setCopyTarget] = useState("");
  const [compactPanel, setCompactPanel] = useState<"canvas" | "inspector">("canvas");
  const [preparing, setPreparing] = useState(false);
  const [artError, setArtError] = useState("");
  const latest = useRef<QuarkProject | null>(project);
  latest.current = project;
  useEffect(() => {
    latest.current = project;
    return () => {
      latest.current = null;
    };
  }, [project]);
  useEffect(() => {
    if (sourceId.startsWith("proj:")) setCopyTarget(sourceId.slice(5));
  }, [sourceId]);
  const [drag, setDrag] = useState<DragState | null>(null);
  const [importMsg, setImportMsg] = useState<string | null>(null);
  const [dataUrls, setDataUrls] = useState<Record<string, string>>({});
  const [mpeg2BgUrl, setMpeg2BgUrl] = useState<string>("");

  // Live Interactive Remote Preview state
  const [liveAudio, setLiveAudio] = useState<number>(0);
  const [liveSubp, setLiveSubp] = useState<number>(-1);
  const [liveActivatedFlash, setLiveActivatedFlash] = useState<boolean>(false);
  const [liveLog, setLiveLog] = useState<string[]>([
    "Remote Preview ready — use the D-Pad (or arrow keys + Enter) to navigate live.",
  ]);

  const commandDetails = useRef<HTMLDetailsElement>(null);
  const svgRef = useRef<SVGSVGElement | null>(null);

  useEffect(() => {
    setImportMsg(null);
    let current = true;
    setDiscMenus([]);
    if (discPath.trim()) {
      extractMenus(discPath)
        .then((res) => {
          if (current) setDiscMenus(res.menus);
        })
        .catch(() => {});
    }
    return () => {
      current = false;
    };
  }, [discPath]);

  const activeDiscMenu = sourceId.startsWith("disc:")
    ? (discMenus.find((m) => `disc:${m.id}` === sourceId) ?? null)
    : null;
  const activeProjMenu = sourceId.startsWith("proj:")
    ? (project.menus.find((m) => `proj:${m.id}` === sourceId) ?? project.menus[0])
    : (project.menus.find((m) => m.id === copyTarget) ?? project.menus[0]);

  const activeButtons = activeDiscMenu ? activeDiscMenu.buttons : (activeProjMenu?.buttons ?? []);
  const activeStandard = activeDiscMenu ? activeDiscMenu.standard : project.settings.standard;
  const frameH = activeStandard === "PAL" ? 576 : 480;
  const active = activeButtons.find((b) => b.id === selectedId) ?? activeButtons[0];
  const domainMenus = activeProjMenu && !activeDiscMenu ? menuDomain(project, activeProjMenu) : [];
  const localTitles =
    activeProjMenu?.domain === "VTSM" && !activeDiscMenu
      ? project.titles.filter((t) => t.vts === activeProjMenu.vts)
      : [];
  const preferredTitle = Math.max(1, localTitles.findIndex((t) => t.id === selectedTitleId) + 1);
  const target = chapterJump(active?.command ?? "");
  const vmgm = activeProjMenu?.domain === "VMGM";
  const titleChoices = activeDiscMenu ? [] : vmgm ? project.titles : localTitles;
  const titleCommand = (n: number) => (vmgm ? `jump_tt(${n});` : `jump_vts_tt(${n});`);
  const play = /^(jump(?:_?vts)?_?tt)(?:\(\s*(\d+)\s*\)|\s+(\d+))\s*;?$/i.exec(
    active?.command.trim() ?? ""
  );
  const playNumber = play ? Number(play[2] ?? play[3]) : 0;
  const playTitles = play?.[1].toLowerCase().includes("vts") ? localTitles : project.titles;
  const targetTitle = target && localTitles[target.title - 1];
  const landedTitle =
    landing?.source === sourceId && project.titles.find((t) => t.id === landing.titleId);
  const landedChapter = landedTitle && landing && discChapters(landedTitle)[landing.part - 1];
  const entryFocus = activeProjMenu && !activeDiscMenu ? (authoredFocus(activeProjMenu) ?? 1) : 1;
  useEffect(() => {
    setSelectedId(entryFocus);
    setLanding(null);
  }, [sourceId, entryFocus]);
  useEffect(() => {
    if (editFinding?.object === "menu" && sourceId === `proj:${editFinding.id}`) {
      setCompactPanel("inspector");
      setInspectorTab(editFinding.button ? "button" : "menu");
      if (editFinding.button) setSelectedId(editFinding.button);
    }
  }, [editFinding, editRequest, sourceId]);
  const lbBar = Math.round(frameH / 8); // 60 px for 480-line NTSC, 72 px for 576-line PAL
  const projectY = (y: number) => (mode === "4x3lb" ? Math.round(lbBar + (y * 3) / 4) : y);

  const patchProjMenu = (patch: Partial<ProjectMenu>) => {
    if (!activeProjMenu) return;
    onChangeProject({
      ...project,
      menus: project.menus.map((m) => (m.id === activeProjMenu.id ? { ...m, ...patch } : m)),
    });
  };

  useEffect(() => {
    const paths = new Set<string>();
    if (activeProjMenu?.backgroundImagePath) paths.add(activeProjMenu.backgroundImagePath);
    if (activeProjMenu?.overlayImagePath) paths.add(activeProjMenu.overlayImagePath);
    for (const b of activeButtons) {
      if (b.imagePath) paths.add(b.imagePath);
    }
    for (const p of paths) {
      if (!dataUrls[p]) {
        readImageDataUrl(p)
          .then((url) => {
            if (url) setDataUrls((prev) => ({ ...prev, [p]: url }));
          })
          .catch(() => {});
      }
    }
  }, [
    activeProjMenu?.backgroundImagePath,
    activeProjMenu?.overlayImagePath,
    activeButtons,
    dataUrls,
  ]);

  const [menuFrame, setMenuFrame] = useState(0);
  const [menuTotalFrames, setMenuTotalFrames] = useState(0);
  const [menuFps, setMenuFps] = useState(30000 / 1001);
  const [menuPlaying, setMenuPlaying] = useState(false);

  useEffect(() => {
    setMenuPlaying(false);
    setMenuFrame(0);
    setMenuTotalFrames(0);
  }, [activeProjMenu?.videoPath, activeDiscMenu?.id]);

  useEffect(() => {
    if (!visible) setMenuPlaying(false);
  }, [visible]);

  useEffect(() => {
    if (menuPlaying) return;
    let current = true;
    if (activeDiscMenu) {
      setMpeg2BgUrl("");
      decodeDiscMenuPreview(
        discPath,
        activeDiscMenu.vts,
        activeDiscMenu.vobId,
        activeDiscMenu.cellId
      )
        .then((url) => {
          if (current && url) setMpeg2BgUrl(url);
        })
        .catch(() => {});
    } else if (activeProjMenu?.videoPath) {
      decodeVideoFrame(activeProjMenu.videoPath, menuFrame)
        .then((res) => {
          if (!current) return;
          if (res.dataUrl) setMpeg2BgUrl(res.dataUrl);
          setMenuTotalFrames(res.totalFrames);
          setMenuFps(res.fps);
        })
        .catch(() => {});
    } else {
      setMpeg2BgUrl("");
    }
    return () => {
      current = false;
    };
  }, [
    discPath,
    activeDiscMenu,
    activeProjMenu?.videoPath,
    activeProjMenu?.backgroundImagePath,
    menuFrame,
    menuPlaying,
  ]);

  useEffect(() => {
    const vpath = activeProjMenu?.videoPath;
    if (!menuPlaying || !visible || activeDiscMenu || !vpath) return;
    let live = true;
    let timerId: number | undefined;
    let cur = menuFrame;
    const tick = async () => {
      if (!live) return;
      const t0 = performance.now();
      try {
        const res = await decodeVideoFrame(vpath, cur);
        if (!live) return;
        if (res.dataUrl) setMpeg2BgUrl(res.dataUrl);
        setMenuTotalFrames(res.totalFrames);
        setMenuFps(res.fps);
        const next = res.frameIndex + 1 >= res.totalFrames ? 0 : res.frameIndex + 1;
        cur = next;
        setMenuFrame(next);
        const delay = Math.max(
          4,
          Math.round(1000 / Math.max(1, res.fps) - (performance.now() - t0))
        );
        timerId = window.setTimeout(() => void tick(), delay);
      } catch {
        if (live) setMenuPlaying(false);
      }
    };
    void tick();
    return () => {
      live = false;
      if (timerId !== undefined) window.clearTimeout(timerId);
    };
  }, [menuPlaying, visible, activeDiscMenu, activeProjMenu?.videoPath]);

  // Keyboard support in Live Remote Preview mode
  useEffect(() => {
    if (!visible || canvasMode !== "preview" || landing) return;
    const onKey = (e: KeyboardEvent) => {
      if (document.querySelector('[role="dialog"]')) return;
      if (
        e.target instanceof HTMLInputElement ||
        e.target instanceof HTMLTextAreaElement ||
        e.target instanceof HTMLSelectElement
      )
        return;
      if (e.key === "ArrowUp") {
        e.preventDefault();
        pressRemote("up");
      } else if (e.key === "ArrowDown") {
        e.preventDefault();
        pressRemote("down");
      } else if (e.key === "ArrowLeft") {
        e.preventDefault();
        pressRemote("left");
      } else if (e.key === "ArrowRight") {
        e.preventDefault();
        pressRemote("right");
      } else if ((e.key === "Enter" || e.key === " ") && !(e.target instanceof HTMLButtonElement)) {
        e.preventDefault();
        activateRemote();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  const pushLiveLog = (msg: string) => setLiveLog((prev) => [msg, ...prev].slice(0, 14));

  const pressRemote = (dir: "up" | "down" | "left" | "right") => {
    if (!active) return;
    const target = active[dir];
    const nextBtn = activeButtons.find((b) => b.id === target);
    if (nextBtn) {
      setSelectedId(nextBtn.id);
      pushLiveLog(
        `REMOTE ${dir.toUpperCase()} → Highlight Btn #${nextBtn.id} ("${nextBtn.label}")`
      );
    }
  };

  const activateRemote = () => {
    if (!active) return;
    setLiveActivatedFlash(true);
    setTimeout(() => setLiveActivatedFlash(false), 260);
    const cmd = active.command.trim();
    pushLiveLog(`OK on Btn #${active.id} ("${active.label}") → ${cmd}`);

    const pgcn = menuJump(cmd);
    if (pgcn) {
      const dest = domainMenus[pgcn - 1];
      if (dest) {
        setSourceId(`proj:${dest.id}`);
        setSelectedId(authoredFocus(dest) ?? dest.buttons[0]?.id ?? 1);
        pushLiveLog(`Opened ${dest.name} (PGC ${pgcn})`);
      } else pushLiveLog("Menu destination unavailable in this domain.");
      return;
    }
    if (play && !activeDiscMenu && playTitles[playNumber - 1]) {
      setLanding({ source: sourceId, titleId: playTitles[playNumber - 1].id, part: 1 });
      return;
    }
    if (target) {
      if (targetTitle && discChapters(targetTitle)[target.part - 1]) {
        setLanding({ source: sourceId, titleId: targetTitle.id, part: target.part });
      } else pushLiveLog("Chapter destination unavailable in this title set.");
      return;
    }
    const audioMatch = cmd.match(/^set_audio\s*\(\s*(\d+)\s*\)\s*;?$/i);
    if (audioMatch) {
      const a = Number(audioMatch[1]);
      setLiveAudio(a);
      pushLiveLog(`↳ SPRM[1] ASTN = Audio Stream ${a}`);
    }
    const subpMatch = cmd.match(/^set_subp\s*\(\s*(\d+)\s*,\s*(on|off|1|0)\s*\)\s*;?$/i);
    if (subpMatch) {
      const s = Number(subpMatch[1]);
      const on = subpMatch[2].toLowerCase() === "on" || subpMatch[2] === "1";
      setLiveSubp(on ? s : -1);
      pushLiveLog(`↳ SPRM[2] SPSTN = Subp ${s} (${on ? "ON" : "OFF"})`);
    }
    if (!audioMatch && !subpMatch) pushLiveLog("Test this VM command on the built disc.");
  };

  const setActiveButtons = (next: MenuBtn[]) => {
    if (activeDiscMenu) {
      setDiscMenus((prev) =>
        prev.map((m) => (m.id === activeDiscMenu.id ? { ...m, buttons: next } : m))
      );
    } else {
      patchProjMenu({ buttons: next });
    }
  };

  const overlappingIds = new Set<number>();
  for (const a of activeButtons) {
    for (const b of activeButtons) {
      if (overlaps(a, b)) {
        overlappingIds.add(a.id);
        overlappingIds.add(b.id);
      }
    }
  }

  const clientToSvg = (clientX: number, clientY: number) => {
    const svg = svgRef.current;
    const matrix = svg?.getScreenCTM();
    if (!svg || !matrix) return { x: 0, y: 0 };
    const point = svg.createSVGPoint();
    point.x = clientX;
    point.y = clientY;
    return point.matrixTransform(matrix.inverse());
  };

  const updateButton = (id: number, patch: Partial<MenuBtn>) => {
    setActiveButtons(activeButtons.map((b) => (b.id === id ? { ...b, ...patch } : b)));
  };

  const startDrag = (e: React.PointerEvent, b: MenuBtn, kind: "move" | "resize") => {
    e.stopPropagation();
    if (canvasMode === "preview") {
      setSelectedId(b.id);
      return;
    }
    const pt = clientToSvg(e.clientX, e.clientY);
    const hits = activeButtons.filter(
      (item) =>
        pt.x >= item.x1 && pt.x <= item.x2 && pt.y >= projectY(item.y1) && pt.y <= projectY(item.y2)
    );
    overlapClick.current = kind === "move" && hits.length > 1 ? hits.map((item) => item.id) : [];
    setPickIds([]);
    setSelectedId(b.id);
    (e.currentTarget as Element).setPointerCapture(e.pointerId);
    setDrag({
      id: b.id,
      kind,
      startX: pt.x,
      startY: pt.y,
      origX1: b.x1,
      origY1: b.y1,
      origX2: b.x2,
      origY2: b.y2,
    });
  };

  const onPointerMove = (e: React.PointerEvent) => {
    if (!drag || canvasMode === "preview") return;
    const pt = clientToSvg(e.clientX, e.clientY);
    const dx = pt.x - drag.startX;
    const dy = (pt.y - drag.startY) / (mode === "4x3lb" ? 0.75 : 1);
    if (overlapClick.current.length && Math.abs(dx) + Math.abs(dy) < 4) return;
    overlapClick.current = [];
    if (drag.kind === "move") {
      const w = drag.origX2 - drag.origX1;
      const h = drag.origY2 - drag.origY1;
      const x1 = snapEven(drag.origX1 + dx, 0, 720 - w);
      const y1 = snapEven(drag.origY1 + dy, 0, frameH - h);
      updateButton(drag.id, { x1, y1, x2: x1 + w, y2: y1 + h });
    } else {
      const x2 = snapEven(drag.origX2 + dx, drag.origX1 + 24, 720);
      const y2 = snapEven(drag.origY2 + dy, drag.origY1 + 20, frameH);
      updateButton(drag.id, { x2, y2 });
    }
  };

  const addButton = () => {
    const nextId = activeButtons.length + 1;
    const position = freeButtonPosition(activeButtons, frameH);
    const newBtn: MenuBtn = {
      id: nextId,
      name: `btn_${nextId}`,
      label: `Button ${nextId}`,
      ...position,
      scheme: 1,
      up: Math.max(1, nextId - 1),
      down: 1,
      left: nextId,
      right: nextId,
      command: "JumpVTS_TT 1",
    };
    setActiveButtons([...activeButtons, newBtn]);
    setSelectedId(nextId);
  };

  const deleteActive = () => {
    if (!active || activeButtons.length <= 1) return;
    const kept = activeButtons.filter((b) => b.id !== active.id);
    const idMap = new Map<number, number>();
    kept.forEach((b, idx) => idMap.set(b.id, idx + 1));
    const remap = (targetId: number, selfNewId: number) => idMap.get(targetId) ?? selfNewId;
    const remaining = kept.map((b, idx) => {
      const newId = idx + 1;
      return {
        ...b,
        id: newId,
        up: remap(b.up, newId),
        down: remap(b.down, newId),
        left: remap(b.left, newId),
        right: remap(b.right, newId),
      };
    });
    setActiveButtons(remaining);
    setSelectedId(remaining[0].id);
  };

  const alignButtonsCenter = () => {
    setActiveButtons(
      activeButtons.map((b) => {
        const w = b.x2 - b.x1;
        const x1 = snapEven((720 - w) / 2, 0, 720 - w);
        return { ...b, x1, x2: x1 + w };
      })
    );
  };

  const autoRouteDpad = () => {
    const center = (b: MenuBtn) => ({ cx: (b.x1 + b.x2) / 2, cy: (b.y1 + b.y2) / 2 });
    const nearest = (src: MenuBtn, dir: "up" | "down" | "left" | "right"): number => {
      const sc = center(src);
      let bestId = src.id;
      let bestScore = Number.POSITIVE_INFINITY;
      for (const cand of activeButtons) {
        if (cand.id === src.id) continue;
        const cc = center(cand);
        const dx = cc.cx - sc.cx;
        const dy = cc.cy - sc.cy;
        const inDir =
          (dir === "up" && dy < -8) ||
          (dir === "down" && dy > 8) ||
          (dir === "left" && dx < -8) ||
          (dir === "right" && dx > 8);
        if (!inDir) continue;
        const primary = dir === "up" || dir === "down" ? Math.abs(dy) : Math.abs(dx);
        const cross = dir === "up" || dir === "down" ? Math.abs(dx) : Math.abs(dy);
        const score = primary + cross * 2.5;
        if (score < bestScore) {
          bestScore = score;
          bestId = cand.id;
        }
      }
      return bestId;
    };
    setActiveButtons(
      activeButtons.map((b) => ({
        ...b,
        up: nearest(b, "up"),
        down: nearest(b, "down"),
        left: nearest(b, "left"),
        right: nearest(b, "right"),
      }))
    );
  };

  const addProjectMenu = () => {
    const idx = project.menus.length + 1;
    const newMenu: ProjectMenu = {
      id: `menu_${Date.now()}`,
      name: idx === 2 ? "Chapter Selection" : `Menu ${idx}`,
      domain: "VTSM",
      vts: 1,
      menuId: idx === 2 ? 7 : 0,
      stillTime: 255,
      videoPath: "",
      backgroundImagePath: "",
      overlayImagePath: "",
      preScript: "set_hl_btn(1);",
      postScript: `link_pgcn(${idx});`,
      notes: "",
      clut: [...DEFAULT_PGC_CLUT],
      colorSchemes: DEFAULT_COLOR_SCHEMES.map(([a, b]) => [a, b]),
      buttons: [
        {
          id: 1,
          name: "btn_back",
          label: "Back to Root Menu",
          x1: 120,
          y1: 360,
          x2: 360,
          y2: 410,
          scheme: 1,
          up: 1,
          down: 1,
          left: 1,
          right: 1,
          command: "LinkPGCN 1",
        },
      ],
    };
    onChangeProject({ ...project, menus: [...project.menus, newMenu] });
    setSourceId(`proj:${newMenu.id}`);
    setSelectedId(1);
  };

  const [removeId, setRemoveId] = useState("");

  const copyToAuthoringProject = () => {
    if (!activeProjMenu) return;
    patchProjMenu({ buttons: activeButtons.map((b) => ({ ...b })) });
    setSourceId(`proj:${activeProjMenu.id}`);
    setImportMsg(`Imported ${activeButtons.length} button(s) into "${activeProjMenu.name}".`);
  };

  const imageAssets = (project.assets ?? []).filter((a) =>
    /\.(png|jpe?g|webp|bmp|svg|gif)$/i.test(a.path)
  );
  const videoAssets = (project.assets ?? []).filter((a) => /\.(m2v|m1v|mpv)$/i.test(a.path));
  const audioAssets = (project.assets ?? []).filter((a) =>
    /\.(ac3|mp2|mpa|pcm|lpcm|wav|dts)$/i.test(a.path)
  );
  const bgUrl =
    (canvasMode === "design" && !activeDiscMenu && activeProjMenu?.backgroundImagePath
      ? dataUrls[activeProjMenu.backgroundImagePath]
      : "") || mpeg2BgUrl;
  const overlayUrl =
    !activeDiscMenu && activeProjMenu?.overlayImagePath
      ? dataUrls[activeProjMenu.overlayImagePath]
      : "";

  const clut = activeProjMenu?.clut ?? DEFAULT_PGC_CLUT;
  const schemes = activeProjMenu?.colorSchemes ?? DEFAULT_COLOR_SCHEMES;

  const getSchemeColor = (schemeIdx: number, kind: "select" | "action") => {
    const pair = schemes[Math.max(0, Math.min(2, schemeIdx - 1))] ?? schemes[0];
    const word = kind === "select" ? pair[0] : pair[1];
    const patIdx = (word >> 20) & 0x0f;
    return ycbcrToCssHex(clut[patIdx] ?? 0x00d21092);
  };

  const setSchemeField = (
    schemeIdx: number,
    kind: "select" | "action",
    part: "color" | "alpha",
    pixel: 0 | 1 | 2 | 3,
    val: number
  ) => {
    const next = schemes.map(([s, a]) => [s, a] as [number, number]);
    const slot = kind === "select" ? 0 : 1;
    const oldWord = next[schemeIdx][slot];
    next[schemeIdx][slot] = (part === "color" ? setSchemeColorIndex : setSchemeContrast)(
      oldWord,
      pixel,
      val
    );
    patchProjMenu({ colorSchemes: next });
  };

  const effectivePreviewState =
    canvasMode === "preview" ? (liveActivatedFlash ? "activated" : "selected") : statePreview;

  const activeLinkKind: LinkKind = active ? detectLinkKind(active.command) : "custom";

  if (canvasMode === "preview" && landing && landedTitle && landedChapter) {
    return (
      <ChapterLanding
        title={landedTitle}
        aspect={project.settings.aspect}
        part={landing.part}
        onBack={() => setLanding(null)}
        onEdit={(gop) => {
          setLanding(null);
          onOpenChapter(landedTitle.id, gop);
        }}
      />
    );
  }

  return (
    <div className="menu-workspace" style={{ display: "grid", gap: 12 }}>
      {removeId && (
        <RemoveObjectDialog
          project={project}
          removal={{ kind: "menu", id: removeId }}
          onCancel={() => setRemoveId("")}
          onApply={(p) => {
            setRemoveId("");
            onChangeProject(p);
            setSourceId("proj:" + p.menus[0].id);
            setSelectedId(p.menus[0].buttons[0]?.id ?? 1);
          }}
        />
      )}
      {/* Compact Top Menu Bar */}
      <div
        className="card"
        style={{
          display: "flex",
          justifyContent: "space-between",
          alignItems: "center",
          flexWrap: "wrap",
          gap: 10,
          padding: "10px 14px",
        }}
      >
        <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
          <span className="section-label" style={{ margin: 0 }}>
            Menu
          </span>
          <select
            title="Choose which project menu or reference disc menu to view and edit"
            value={sourceId}
            onChange={(e) => {
              const nextId = e.target.value;
              setSourceId(nextId);
              if (nextId.startsWith("disc:")) {
                const found = discMenus.find((m) => `disc:${m.id}` === nextId);
                setSelectedId(found?.buttons[0]?.id ?? 1);
              } else {
                const found = project.menus.find((m) => `proj:${m.id}` === nextId);
                setSelectedId(found?.buttons[0]?.id ?? 1);
              }
            }}
          >
            {discMenus.map((m) => (
              <option key={`disc:${m.id}`} value={`disc:${m.id}`}>
                [Disc] {m.label}
              </option>
            ))}
            {project.menus.map((m) => (
              <option key={`proj:${m.id}`} value={`proj:${m.id}`}>
                [Project] {m.name} ({m.domain} VTS {m.vts} · {m.buttons.length} btn)
              </option>
            ))}
          </select>
          <button className="primary" onClick={addProjectMenu}>
            + New Menu
          </button>
          {!activeDiscMenu && project.menus.length > 1 && (
            <button className="secondary" onClick={() => setRemoveId(activeProjMenu.id)}>
              Delete
            </button>
          )}
          {activeDiscMenu && (
            <label>
              Copy destination
              <select
                title="Choose which editable project menu will be replaced by this imported disc menu"
                value={activeProjMenu?.id}
                onChange={(e) => setCopyTarget(e.target.value)}
              >
                {project.menus.map((m) => (
                  <option key={m.id} value={m.id}>
                    {m.name} · {m.buttons.length} buttons to replace
                  </option>
                ))}
              </select>
            </label>
          )}
          {activeDiscMenu && (
            <button className="primary" onClick={copyToAuthoringProject}>
              Copy into &ldquo;{activeProjMenu?.name}&rdquo;
            </button>
          )}
        </div>

        <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
          <button
            className={canvasMode === "design" ? "primary" : "secondary"}
            onClick={() => setCanvasMode("design")}
          >
            Design Canvas
          </button>
          <button
            className={canvasMode === "preview" ? "primary" : "secondary"}
            onClick={() => setCanvasMode("preview")}
          >
            Live Remote Preview
          </button>
          {!activeDiscMenu && activeProjMenu && (
            <button
              className={canvasMode === "proof" ? "primary" : "secondary"}
              onClick={() => setCanvasMode("proof")}
            >
              Overlay proof
            </button>
          )}
        </div>
      </div>

      {canvasMode === "design" && (
        <div className="menu-panel-switch" aria-label="Menu workspace">
          <button
            aria-pressed={compactPanel === "canvas"}
            onClick={() => setCompactPanel("canvas")}
          >
            Canvas
          </button>
          <button
            aria-pressed={compactPanel === "inspector"}
            onClick={() => setCompactPanel("inspector")}
          >
            Inspector
          </button>
        </div>
      )}
      {artError && <p role="alert">{artError}</p>}
      {importMsg && <div className="badge ok">{importMsg}</div>}

      {canvasMode === "proof" && activeProjMenu && !activeDiscMenu ? (
        <MenuOverlayProof
          key={activeProjMenu.id}
          project={project}
          menu={activeProjMenu}
          button={active?.id ?? 1}
          background={mpeg2BgUrl}
          disc={discPath}
          onPrepared={(path, size, stream) =>
            onChangeProject({
              ...project,
              menus: project.menus.map((m) =>
                m.id !== activeProjMenu.id
                  ? m
                  : stream === 0
                    ? { ...m, overlayImagePath: path }
                    : {
                        ...m,
                        alternateOverlays: [
                          ...(m.alternateOverlays ?? []).filter((a) => a.index !== stream),
                          { index: stream, path },
                        ],
                      }
              ),
              assets: [
                ...project.assets.filter((a) => a.path !== path),
                {
                  id: crypto.randomUUID(),
                  name: path.split(/[\\/]/).pop() || path,
                  path,
                  size,
                  category: "spu_overlay",
                },
              ],
            })
          }
        />
      ) : (
        <div
          className={"grid-2 " + (canvasMode === "design" ? "menu-compact-" + compactPanel : "")}
        >
          {/* Left: WYSIWYG Canvas + Toolbar */}
          <div className="card" style={{ display: "grid", gap: 10 }}>
            <div
              style={{
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                gap: 8,
                flexWrap: "wrap",
              }}
            >
              <h3 style={{ margin: 0 }}>
                {canvasMode === "preview" ? "Live DVD Player Preview" : "WYSIWYG Menu & SPU Canvas"}{" "}
                (720×{frameH} {activeStandard})
              </h3>
              <div style={{ display: "flex", gap: 5 }}>
                {(["16x9", "4x3lb", "4x3ps"] as const).map((m) => (
                  <button
                    key={m}
                    className={mode === m ? "primary" : "secondary"}
                    style={{ padding: "4px 8px", fontSize: 11 }}
                    onClick={() => setMode(m)}
                  >
                    {m === "16x9" ? "16:9" : m === "4x3lb" ? "4:3 LB" : "4:3 P&S"}
                  </button>
                ))}
              </div>
            </div>

            <svg
              ref={svgRef}
              viewBox={`0 0 720 ${frameH}`}
              onPointerMove={onPointerMove}
              onPointerUp={() => {
                setDrag(null);
                setPickIds(overlapClick.current);
                overlapClick.current = [];
              }}
              onPointerCancel={() => {
                setDrag(null);
                overlapClick.current = [];
              }}
              onPointerLeave={() => setDrag(null)}
              style={{
                width: "100%",
                background: "#090b10",
                borderRadius: 6,
                border: "1px solid var(--border-strong)",
                touchAction: "none",
                userSelect: "none",
              }}
            >
              <defs>
                <marker
                  id="route-arrow"
                  viewBox="0 0 10 10"
                  refX="8"
                  refY="5"
                  markerWidth="5"
                  markerHeight="5"
                  orient="auto"
                >
                  <path d="M 0 1 L 10 5 L 0 9 z" fill="rgba(79,134,255,0.65)" />
                </marker>
              </defs>

              {bgUrl && (
                <image
                  href={bgUrl}
                  x="0"
                  y="0"
                  width="720"
                  height={frameH}
                  preserveAspectRatio="xMidYMid slice"
                />
              )}
              {overlayUrl && (
                <image
                  href={overlayUrl}
                  x="0"
                  y="0"
                  width="720"
                  height={frameH}
                  preserveAspectRatio="xMidYMid slice"
                  opacity={
                    effectivePreviewState === "normal"
                      ? 0.35
                      : effectivePreviewState === "selected"
                        ? 0.85
                        : 1.0
                  }
                />
              )}
              {mode === "4x3lb" && (
                <>
                  <rect x="0" y="0" width="720" height={lbBar} fill="#000" />
                  <rect x="0" y={frameH - lbBar} width="720" height={lbBar} fill="#000" />
                </>
              )}
              {mode === "4x3ps" && (
                <>
                  <rect x="0" y="0" width="90" height={frameH} fill="rgba(0,0,0,0.68)" />
                  <rect x="630" y="0" width="90" height={frameH} fill="rgba(0,0,0,0.68)" />
                  <line
                    x1="90"
                    y1="0"
                    x2="90"
                    y2={frameH}
                    stroke="#f59e0b"
                    strokeDasharray="6 4"
                    strokeWidth="1.5"
                  />
                  <line
                    x1="630"
                    y1="0"
                    x2="630"
                    y2={frameH}
                    stroke="#f59e0b"
                    strokeDasharray="6 4"
                    strokeWidth="1.5"
                  />
                </>
              )}

              {/* Safe Action (90%) & Safe Title (80%) Guides */}
              {canvasMode === "design" && showSafeArea && (
                <>
                  <rect
                    x="36"
                    y="24"
                    width="648"
                    height={frameH - 48}
                    fill="none"
                    stroke="rgba(255,255,255,0.12)"
                    strokeDasharray="6 4"
                  />
                  <rect
                    x="72"
                    y="48"
                    width="576"
                    height={frameH - 96}
                    fill="none"
                    stroke="rgba(255,255,255,0.20)"
                    strokeDasharray="3 3"
                  />
                </>
              )}

              {/* Visual D-Pad Routing Arrows for Active Button */}
              {canvasMode === "design" &&
                showRouting &&
                active &&
                (["up", "down", "left", "right"] as const).map((dir) => {
                  const target = activeButtons.find((b) => b.id === active[dir]);
                  if (!target || target.id === active.id) return null;
                  const x1 = (active.x1 + active.x2) / 2;
                  const y1 = projectY((active.y1 + active.y2) / 2);
                  const x2 = (target.x1 + target.x2) / 2;
                  const y2 = projectY((target.y1 + target.y2) / 2);
                  return (
                    <line
                      key={dir}
                      x1={x1}
                      y1={y1}
                      x2={x2}
                      y2={y2}
                      stroke="rgba(79,134,255,0.55)"
                      strokeWidth="1.5"
                      strokeDasharray="4 3"
                      markerEnd="url(#route-arrow)"
                    />
                  );
                })}

              {/* Buttons */}
              {(canvasMode === "design" && active
                ? [...activeButtons.filter((b) => b.id !== active.id), active]
                : activeButtons
              ).map((b) => {
                const y1 = projectY(b.y1);
                const y2 = projectY(b.y2);
                const w = Math.max(4, b.x2 - b.x1);
                const h = Math.max(4, y2 - y1);
                const isSel = b.id === active?.id;
                const btnImgUrl =
                  canvasMode === "design" && b.imagePath ? dataUrls[b.imagePath] : "";
                const schemeStroke =
                  isSel && effectivePreviewState === "activated"
                    ? getSchemeColor(b.scheme, "action")
                    : isSel && effectivePreviewState === "selected"
                      ? getSchemeColor(b.scheme, "select")
                      : canvasMode === "preview"
                        ? "rgba(255,255,255,0.22)"
                        : "#4f86ff";
                const stroke =
                  canvasMode === "preview"
                    ? schemeStroke
                    : isSel
                      ? "#fff"
                      : "rgba(220,233,255,.66)";
                const fill =
                  isSel && effectivePreviewState !== "normal" ? schemeStroke + "38" : "transparent";
                return (
                  <g
                    key={b.id}
                    style={{ cursor: canvasMode === "preview" ? "pointer" : "move" }}
                    onPointerDown={(e) => startDrag(e, b, "move")}
                    onDoubleClick={() => canvasMode === "preview" && activateRemote()}
                  >
                    {btnImgUrl && (
                      <image
                        href={btnImgUrl}
                        x={b.x1}
                        y={y1}
                        width={w}
                        height={h}
                        preserveAspectRatio="xMidYMid meet"
                      />
                    )}
                    {canvasMode === "design" && isSel && (
                      <rect
                        x={b.x1}
                        y={y1}
                        width={w}
                        height={h}
                        fill="none"
                        stroke="#18202d"
                        strokeWidth="6"
                        rx="4"
                      />
                    )}
                    <rect
                      x={b.x1}
                      y={y1}
                      width={w}
                      height={h}
                      fill={fill}
                      stroke={stroke}
                      strokeWidth={isSel ? 3 : 1}
                      rx="4"
                    />
                    <title>
                      {b.id} · {b.label}
                    </title>
                    {canvasMode === "design" && isSel && showName && (
                      <text
                        pointerEvents="none"
                        x={Math.min(b.x1 + 3, 540)}
                        y={Math.max(18, y1 - 5)}
                        fill="white"
                        stroke="#121724"
                        strokeWidth="4"
                        paintOrder="stroke"
                        fontSize="14"
                      >
                        {b.id} · {b.label}
                      </text>
                    )}
                    {!btnImgUrl && !bgUrl && canvasMode === "preview" && (
                      <text
                        x={b.x1 + 10}
                        y={(y1 + y2) / 2 + 5}
                        fill="#eef1f8"
                        fontSize="14"
                        fontWeight="600"
                      >
                        {b.label}
                      </text>
                    )}
                    {canvasMode === "design" && isSel && (
                      <rect
                        x={b.x2 - 10}
                        y={y2 - 10}
                        width={10}
                        height={10}
                        fill="#f5b53d"
                        style={{ cursor: "nwse-resize" }}
                        onPointerDown={(e) => startDrag(e, b, "resize")}
                      />
                    )}
                  </g>
                );
              })}

              {/* Live Player OSD in Preview Mode */}
              {canvasMode === "preview" && (
                <g>
                  <rect
                    x="14"
                    y={frameH - 34}
                    width="320"
                    height="22"
                    rx="4"
                    fill="rgba(10, 12, 17, 0.82)"
                  />
                  <text x="22" y={frameH - 19} fill="#34d399" fontSize="11" fontWeight="600">
                    OSD: BTN #{active?.id ?? 1} · AUDIO {liveAudio + 1} · SUBP{" "}
                    {liveSubp >= 0 ? `#${liveSubp + 1} ON` : "OFF"}
                  </text>
                </g>
              )}
            </svg>

            {!activeDiscMenu &&
              activeProjMenu?.videoPath &&
              !activeProjMenu.backgroundImagePath &&
              menuTotalFrames > 1 && (
                <div
                  className="mono"
                  style={{
                    display: "flex",
                    alignItems: "center",
                    gap: 6,
                    flexWrap: "wrap",
                    padding: "6px 8px",
                    background: "var(--bg-0)",
                    borderRadius: 6,
                    border: "1px solid var(--border)",
                    fontSize: 11,
                  }}
                >
                  <button
                    type="button"
                    className={menuPlaying ? "primary" : "secondary"}
                    style={{ padding: "2px 8px", fontSize: 11 }}
                    title="Play or pause motion menu MPEG-2 background"
                    onClick={() => setMenuPlaying((p) => !p)}
                  >
                    {menuPlaying ? "⏸ Pause" : "▶ Play"}
                  </button>
                  <button
                    type="button"
                    className="secondary"
                    style={{ padding: "2px 6px", fontSize: 11 }}
                    disabled={menuFrame <= 0}
                    title="Step back 1 frame in the motion menu video"
                    onClick={() => {
                      setMenuPlaying(false);
                      setMenuFrame((f) => Math.max(0, f - 1));
                    }}
                  >
                    ◀ 1f
                  </button>
                  <button
                    type="button"
                    className="secondary"
                    style={{ padding: "2px 6px", fontSize: 11 }}
                    disabled={menuFrame >= menuTotalFrames - 1}
                    title="Step forward 1 frame in the motion menu video"
                    onClick={() => {
                      setMenuPlaying(false);
                      setMenuFrame((f) => Math.min(menuTotalFrames - 1, f + 1));
                    }}
                  >
                    1f ▶
                  </button>
                  <input
                    type="range"
                    aria-label="Scrub motion menu video"
                    title="Scrub to any frame in the motion menu video"
                    min={0}
                    max={menuTotalFrames - 1}
                    value={Math.min(menuFrame, menuTotalFrames - 1)}
                    onChange={(e) => {
                      setMenuPlaying(false);
                      setMenuFrame(Number(e.target.value));
                    }}
                    style={{ flex: 1, minWidth: 120 }}
                  />
                  <span style={{ color: "var(--muted)" }}>
                    Frame {menuFrame + 1}/{menuTotalFrames} ({menuFps.toFixed(2)} fps)
                  </span>
                </div>
              )}

            {canvasMode === "design" && (
              <div className="canvas-selection">
                <label>
                  Selected button{" "}
                  <select
                    title="Select a button on this menu to inspect or move"
                    value={active?.id ?? ""}
                    onChange={(e) => {
                      setSelectedId(Number(e.target.value));
                      setPickIds([]);
                      setInspectorTab("button");
                    }}
                  >
                    {activeButtons.map((b) => (
                      <option key={b.id} value={b.id}>
                        {b.id} · {b.label}
                      </option>
                    ))}
                  </select>
                </label>
                {pickIds.length > 1 && (
                  <div role="group" aria-label="Buttons at this point" className="overlap-picker">
                    <strong>Buttons at this point</strong>
                    {pickIds.map((id) => (
                      <button
                        key={id}
                        aria-pressed={id === active?.id}
                        onClick={() => {
                          setSelectedId(id);
                          setInspectorTab("button");
                          setPickIds([]);
                        }}
                      >
                        {id} · {activeButtons.find((b) => b.id === id)?.label}
                      </button>
                    ))}
                  </div>
                )}
                {showRouting && active && (
                  <div className="route-steps">
                    {(["up", "down", "left", "right"] as const).map((dir) => (
                      <button
                        key={dir}
                        disabled={!activeButtons.some((b) => b.id === active[dir])}
                        onClick={() => {
                          setSelectedId(active[dir]);
                          setPickIds([]);
                        }}
                      >
                        {dir} → {active[dir]}
                      </button>
                    ))}
                  </div>
                )}
              </div>
            )}
            {canvasMode === "design" ? (
              <div
                style={{
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  flexWrap: "wrap",
                  gap: 6,
                }}
              >
                <div style={{ display: "flex", gap: 5, flexWrap: "wrap" }}>
                  <button className="primary" onClick={addButton}>
                    + Button
                  </button>
                  <button className="secondary" onClick={autoRouteDpad}>
                    Auto-Route
                  </button>
                  <button className="secondary" onClick={alignButtonsCenter}>
                    Center X
                  </button>
                  <button
                    className="secondary"
                    disabled={activeButtons.length <= 1}
                    onClick={deleteActive}
                  >
                    Delete
                  </button>
                </div>
                <div style={{ display: "flex", gap: 5, alignItems: "center" }}>
                  <button
                    className={showSafeArea ? "primary" : "secondary"}
                    style={{ padding: "4px 8px", fontSize: 11 }}
                    onClick={() => setShowSafeArea(!showSafeArea)}
                  >
                    Safe Area
                  </button>
                  <button aria-pressed={showName} onClick={() => setShowName(!showName)}>
                    Name
                  </button>
                  <button
                    aria-pressed={showRouting}
                    className={showRouting ? "primary" : "secondary"}
                    style={{ padding: "4px 8px", fontSize: 11 }}
                    onClick={() => setShowRouting(!showRouting)}
                  >
                    Routing
                  </button>
                  {(["normal", "selected", "activated"] as const).map((s) => (
                    <button
                      key={s}
                      className={statePreview === s ? "primary" : "secondary"}
                      style={{ padding: "4px 8px", fontSize: 11 }}
                      onClick={() => setStatePreview(s)}
                    >
                      {s}
                    </button>
                  ))}
                </div>
              </div>
            ) : (
              <div style={{ fontSize: 11.5, color: "var(--muted)" }} className="mono">
                Tip: Use your keyboard Arrow keys + Enter, or click the DVD Remote controls on the
                right.
              </div>
            )}

            {canvasMode === "design" && overlappingIds.size > 0 && (
              <div className="badge warn" title="DVD-HLI-005">
                ⚠ Overlapping buttons ({Array.from(overlappingIds).join(", ")}).
              </div>
            )}
          </div>

          {/* Right Panel: Either Live DVD Remote Deck (Preview Mode) OR Tabbed Pro Inspector (Design Mode) */}
          {canvasMode === "preview" ? (
            <div className="card" style={{ display: "grid", gap: 14 }}>
              <h3 style={{ margin: 0 }}>DVD Remote Control</h3>

              <div
                style={{
                  display: "grid",
                  gridTemplateColumns: "180px 1fr",
                  gap: 14,
                  alignItems: "start",
                }}
              >
                {/* D-Pad */}
                <div
                  style={{
                    background: "var(--bg-0)",
                    border: "1px solid var(--border-strong)",
                    borderRadius: 12,
                    padding: 12,
                    display: "grid",
                    gridTemplateColumns: "repeat(3, 1fr)",
                    gap: 6,
                  }}
                >
                  <div />
                  <button className="secondary" onClick={() => pressRemote("up")}>
                    ▲
                  </button>
                  <div />
                  <button className="secondary" onClick={() => pressRemote("left")}>
                    ◀
                  </button>
                  <button className="primary" onClick={activateRemote}>
                    OK
                  </button>
                  <button className="secondary" onClick={() => pressRemote("right")}>
                    ▶
                  </button>
                  <div />
                  <button className="secondary" onClick={() => pressRemote("down")}>
                    ▼
                  </button>
                  <div />
                </div>

                {/* Function & Numeric Keys */}
                <div style={{ display: "grid", gap: 8 }}>
                  <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 6 }}>
                    <button
                      className="secondary"
                      onClick={() => {
                        const root = domainMenus.find(
                          (m) => m.menuId === (m.domain === "VMGM" ? 2 : 3)
                        );
                        if (root) {
                          setSourceId(`proj:${root.id}`);
                          setSelectedId(authoredFocus(root) ?? 1);
                          pushLiveLog(`REMOTE ROOT MENU → "${root.name}"`);
                        }
                      }}
                    >
                      Root Menu
                    </button>
                    <button
                      className="secondary"
                      onClick={() => {
                        const next = (liveAudio + 1) % 4;
                        setLiveAudio(next);
                        pushLiveLog(`REMOTE AUDIO → Stream ${next + 1}`);
                      }}
                    >
                      Audio ({liveAudio + 1})
                    </button>
                    <button
                      className="secondary"
                      onClick={() => {
                        const next = liveSubp >= 2 ? -1 : liveSubp + 1;
                        setLiveSubp(next);
                        pushLiveLog(`REMOTE SUBP → ${next >= 0 ? `Stream ${next + 1} ON` : "OFF"}`);
                      }}
                    >
                      Subp ({liveSubp >= 0 ? liveSubp + 1 : "Off"})
                    </button>
                    <button className="secondary" onClick={() => setSelectedId(1)}>
                      Reset Btn 1
                    </button>
                  </div>

                  <div style={{ display: "grid", gridTemplateColumns: "repeat(6, 1fr)", gap: 4 }}>
                    {activeButtons.slice(0, 12).map((b) => (
                      <button
                        key={b.id}
                        className={b.id === active?.id ? "primary" : "secondary"}
                        style={{ padding: "4px 0", fontSize: 11 }}
                        onClick={() => {
                          setSelectedId(b.id);
                          pushLiveLog(`NUMERIC [${b.id}] → "${b.label}"`);
                        }}
                      >
                        {b.id}
                      </button>
                    ))}
                  </div>
                </div>
              </div>

              <div>
                <div className="section-label">Active Button Target</div>
                <div
                  className="mono"
                  style={{
                    padding: 10,
                    background: "var(--bg-0)",
                    border: "1px solid var(--border)",
                    borderRadius: 6,
                  }}
                >
                  <strong>Btn #{active?.id}</strong>: {active?.label}
                  <div style={{ color: "var(--accent)", marginTop: 4 }}>{active?.command}</div>
                </div>
              </div>

              <div>
                <div className="section-label">Remote Event Log</div>
                <pre
                  style={{
                    margin: 0,
                    padding: 10,
                    background: "var(--bg-0)",
                    borderRadius: 6,
                    maxHeight: 220,
                    overflow: "auto",
                  }}
                >
                  {liveLog.join("\n")}
                </pre>
              </div>
            </div>
          ) : (
            <div className="card" style={{ display: "grid", gap: 12 }}>
              {/* Inspector Tabs */}
              <div
                style={{
                  display: "flex",
                  gap: 6,
                  borderBottom: "1px solid var(--border)",
                  paddingBottom: 10,
                }}
              >
                {(
                  [
                    { id: "button", label: "Button & Link" },
                    { id: "menu", label: "Menu & Scripts" },
                    { id: "clut", label: "CLUT & Schemes" },
                  ] as const
                ).map((t) => (
                  <button
                    key={t.id}
                    className={inspectorTab === t.id ? "primary" : "secondary"}
                    onClick={() => setInspectorTab(t.id)}
                  >
                    {t.label}
                  </button>
                ))}
              </div>

              {inspectorTab === "button" && active && (
                <div style={{ display: "grid", gap: 10, fontSize: 12 }}>
                  <div style={{ display: "grid", gridTemplateColumns: "1.4fr 1fr", gap: 8 }}>
                    <label>
                      Button name
                      <input
                        style={{ width: "100%", marginTop: 3 }}
                        title="Label shown on the menu button and in Quark Studio"
                        value={active.label}
                        onChange={(e) => updateButton(active.id, { label: e.target.value })}
                      />
                    </label>
                    <label>
                      Highlight Scheme
                      <select
                        style={{ width: "100%", marginTop: 3 }}
                        title="Which of the menu's 3 highlight color/opacity schemes is used when this button is selected or pressed"
                        value={active.scheme}
                        onChange={(e) =>
                          updateButton(active.id, { scheme: Number(e.target.value) as 1 | 2 | 3 })
                        }
                      >
                        <option value={1}>Scheme 1</option>
                        <option value={2}>Scheme 2</option>
                        <option value={3}>Scheme 3</option>
                      </select>
                    </label>
                  </div>

                  {/* Visual Action / Stream / Menu Link Builder */}
                  <div
                    style={{
                      padding: 10,
                      background: "var(--bg-2)",
                      borderRadius: 6,
                      border: "1px solid var(--border)",
                      display: "grid",
                      gap: 8,
                    }}
                  >
                    <div className="section-label" style={{ margin: 0 }}>
                      Button destination
                    </div>
                    <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 6 }}>
                      <label>
                        Action Type
                        <select
                          style={{ width: "100%", marginTop: 3 }}
                          title="What happens when the viewer presses OK/Enter on this button"
                          value={activeLinkKind}
                          onChange={(e) => {
                            const k = e.target.value as LinkKind;
                            if (k === "play_title")
                              updateButton(active.id, {
                                command: titleCommand(
                                  Math.max(
                                    1,
                                    titleChoices.findIndex((t) => t.id === selectedTitleId) + 1
                                  )
                                ),
                              });
                            else if (k === "play_chapter")
                              updateButton(active.id, {
                                command: chapterCommand(preferredTitle, 1),
                              });
                            else if (k === "goto_menu")
                              updateButton(active.id, { command: "LinkPGCN 1" });
                            else if (k === "set_audio")
                              updateButton(active.id, { command: "set_audio(0);" });
                            else if (k === "set_subp")
                              updateButton(active.id, { command: "set_subp(0, on);" });
                            else if (k === "resume") updateButton(active.id, { command: "RSM" });
                            else if (k === "custom" && commandDetails.current) {
                              commandDetails.current.open = true;
                              commandDetails.current.querySelector("input")?.focus();
                            }
                          }}
                        >
                          <option value="play_title" disabled={!titleChoices.length}>
                            Play Title
                          </option>
                          <option value="play_chapter" disabled={!localTitles.length}>
                            Play Chapter (PTT)
                          </option>
                          <option value="goto_menu">Go to Menu Page</option>
                          <option value="set_audio">Select Audio Stream</option>
                          <option value="set_subp">Select Subtitle Stream</option>
                          <option value="resume">Resume Title (RSM)</option>
                          <option value="custom">Custom VM / .qvm Command</option>
                        </select>
                      </label>

                      {activeLinkKind === "play_title" && (
                        <label>
                          Target Title
                          <select
                            style={{ width: "100%", marginTop: 3 }}
                            title="Title to start playing when this button is pressed"
                            value={
                              titleChoices.findIndex(
                                (t) => t.id === playTitles[playNumber - 1]?.id
                              ) + 1
                            }
                            onChange={(e) =>
                              updateButton(active.id, {
                                command: titleCommand(Number(e.target.value)),
                              })
                            }
                          >
                            <option value={0} disabled>
                              Choose a title
                            </option>
                            {titleChoices.map((t, i) => (
                              <option key={t.id} value={i + 1}>
                                Title {i + 1}: {t.name}
                              </option>
                            ))}
                          </select>
                        </label>
                      )}

                      {activeLinkKind === "play_chapter" && (
                        <>
                          <label>
                            Target title
                            <select
                              title="Title containing the chapter to jump to"
                              value={targetTitle ? target?.title : ""}
                              onChange={(e) =>
                                updateButton(active.id, {
                                  command: chapterCommand(Number(e.target.value), 1),
                                })
                              }
                            >
                              <option value="" disabled>
                                Choose a title
                              </option>
                              {localTitles.map((t, i) => (
                                <option key={t.id} value={i + 1}>
                                  {t.name}
                                </option>
                              ))}
                            </select>
                          </label>
                          {targetTitle && target && (
                            <label>
                              Target chapter
                              <select
                                title="Chapter (scene) to start playback from"
                                value={target.part}
                                onChange={(e) =>
                                  updateButton(active.id, {
                                    command: chapterCommand(target.title, Number(e.target.value)),
                                  })
                                }
                              >
                                {discChapters(targetTitle).map((ch, i) => (
                                  <option key={i} value={i + 1}>
                                    {i + 1} · {ch.name}
                                  </option>
                                ))}
                              </select>
                            </label>
                          )}
                        </>
                      )}
                      {activeLinkKind === "goto_menu" && (
                        <label>
                          Target menu
                          <select
                            title="Menu page to navigate to when this button is pressed"
                            value={menuJump(active.command) ?? ""}
                            onChange={(e) =>
                              updateButton(active.id, { command: `link_pgcn(${e.target.value});` })
                            }
                          >
                            <option value="" disabled>
                              Choose a menu
                            </option>
                            {domainMenus.map((m, i) => (
                              <option key={m.id} value={i + 1}>
                                {m.name}
                              </option>
                            ))}
                          </select>
                        </label>
                      )}

                      {activeLinkKind === "set_audio" && (
                        <label>
                          Audio Track Index
                          <select
                            style={{ width: "100%", marginTop: 3 }}
                            title="Audio stream number (0–7) to switch to when this button is pressed"
                            value={(() => {
                              const m = active.command.match(/set_audio\(\s*(\d+)/i);
                              return m ? Number(m[1]) : 0;
                            })()}
                            onChange={(e) =>
                              updateButton(active.id, { command: `set_audio(${e.target.value});` })
                            }
                          >
                            {[0, 1, 2, 3, 4, 5, 6, 7].map((i) => (
                              <option key={i} value={i}>
                                Audio Stream {i + 1} (idx {i})
                              </option>
                            ))}
                          </select>
                        </label>
                      )}

                      {activeLinkKind === "set_subp" && (
                        <label>
                          Subtitle Track
                          <select
                            style={{ width: "100%", marginTop: 3 }}
                            title="Turn subtitles off or switch to a specific subtitle stream (0–31)"
                            value={(() => {
                              const m = active.command.match(/set_subp\(\s*(\d+)\s*,\s*(on|off)/i);
                              if (!m) return "set_subp(0, on);";
                              return m[2].toLowerCase() === "off"
                                ? "set_subp(0, off);"
                                : `set_subp(${Number(m[1])}, on);`;
                            })()}
                            onChange={(e) => updateButton(active.id, { command: e.target.value })}
                          >
                            <option value="set_subp(0, off);">Subtitles OFF</option>
                            {Array.from({ length: 32 }, (_, i) => (
                              <option key={i} value={`set_subp(${i}, on);`}>
                                Subtitle Stream {i + 1} ON (idx {i})
                              </option>
                            ))}
                          </select>
                        </label>
                      )}
                    </div>

                    {!activeDiscMenu && (
                      <label
                        title="Run this button's action automatically as soon as the viewer highlights it with the remote (no OK press needed)"
                        style={{ display: "flex", alignItems: "center", gap: 8, cursor: "pointer" }}
                      >
                        <input
                          type="checkbox"
                          title="Run this button's action automatically as soon as the viewer highlights it with the remote (no OK press needed)"
                          checked={!!active.autoAction}
                          onChange={(e) =>
                            updateButton(active.id, { autoAction: e.target.checked })
                          }
                        />
                        <span>Auto-action (activate immediately when highlighted)</span>
                      </label>
                    )}

                    {!activeDiscMenu && activeProjMenu && (
                      <button
                        className="secondary"
                        onClick={() => onTestButton(activeProjMenu.id, active.id)}
                      >
                        Test on built disc…
                      </button>
                    )}
                    {!activeDiscMenu && activeProjMenu && (
                      <EditQvm
                        owner={{ kind: "button", id: activeProjMenu.id, button: active.id }}
                      />
                    )}
                    <details ref={commandDetails} open={activeLinkKind === "custom" || undefined}>
                      <summary>DVD VM command</summary>
                      {!activeDiscMenu && (
                        <div style={{ fontSize: 11, color: "var(--muted)", marginTop: 4 }}>
                          Read-only preview — click <strong>Edit QVM…</strong> above to write custom
                          VM commands.
                        </div>
                      )}
                      <input
                        style={{ width: "100%", marginTop: 3 }}
                        title="Underlying DVD VM / QVM command executed when this button is activated"
                        readOnly={!activeDiscMenu}
                        aria-label="DVD VM command"
                        value={active.command}
                        onChange={(e) => updateButton(active.id, { command: e.target.value })}
                      />
                    </details>
                  </div>

                  <details className="button-properties">
                    <summary>Graphics, geometry and remote directions</summary>
                    <div>
                      <div className="section-label">Button graphic · design artwork</div>
                      <div style={{ display: "flex", gap: 6 }}>
                        <select
                          style={{ flex: 1 }}
                          title="Optional image baked onto the menu background inside this button's rectangle"
                          value={active.imagePath ?? ""}
                          onChange={(e) =>
                            updateButton(active.id, { imagePath: e.target.value || undefined })
                          }
                        >
                          <option value="">(text label only)</option>
                          {active.imagePath &&
                            !imageAssets.some((a) => a.path === active.imagePath) && (
                              <option value={active.imagePath}>{active.imagePath}</option>
                            )}
                          {imageAssets.map((a) => (
                            <option key={a.id} value={a.path}>
                              {a.name}
                            </option>
                          ))}
                        </select>
                        <button
                          className="secondary"
                          onClick={() =>
                            onBrowse(
                              "Select Button Graphic",
                              "file",
                              active.imagePath || project.settings.outputDir,
                              (p) => updateButton(active.id, { imagePath: p })
                            )
                          }
                        >
                          Browse…
                        </button>
                      </div>
                    </div>

                    <div style={{ display: "grid", gridTemplateColumns: "repeat(4, 1fr)", gap: 6 }}>
                      {(["x1", "y1", "x2", "y2"] as const).map((field) => (
                        <label key={field}>
                          {field.toUpperCase()}
                          <input
                            type="number"
                            title={
                              field === "x1"
                                ? "Left edge of the button highlight rectangle (pixels)"
                                : field === "y1"
                                  ? "Top edge of the button highlight rectangle (pixels)"
                                  : field === "x2"
                                    ? "Right edge of the button highlight rectangle (pixels)"
                                    : "Bottom edge of the button highlight rectangle (pixels)"
                            }
                            step={2}
                            style={{ width: "100%", marginTop: 3 }}
                            value={active[field]}
                            onChange={(e) =>
                              updateButton(active.id, { [field]: Number(e.target.value) || 0 })
                            }
                          />
                        </label>
                      ))}
                    </div>

                    <div style={{ display: "grid", gridTemplateColumns: "repeat(4, 1fr)", gap: 6 }}>
                      {(["up", "down", "left", "right"] as const).map((dir) => (
                        <label key={dir}>
                          {dir.toUpperCase()}
                          <input
                            type="number"
                            title={`Button number to highlight when pressing ${dir.toUpperCase()} on the DVD remote`}
                            min={1}
                            max={activeButtons.length}
                            style={{ width: "100%", marginTop: 3 }}
                            value={active[dir]}
                            onChange={(e) =>
                              updateButton(active.id, {
                                [dir]: Math.max(
                                  1,
                                  Math.min(activeButtons.length, Number(e.target.value) || 1)
                                ),
                              })
                            }
                          />
                        </label>
                      ))}
                    </div>
                  </details>
                </div>
              )}

              {inspectorTab === "menu" && activeProjMenu && (
                <div style={{ display: "grid", gap: 10, fontSize: 12 }}>
                  <div style={{ display: "grid", gridTemplateColumns: "1.6fr 1fr", gap: 8 }}>
                    <label>
                      Menu Name
                      <input
                        style={{ width: "100%", marginTop: 3 }}
                        title="Display name for this menu inside Quark Studio"
                        value={activeProjMenu.name}
                        onChange={(e) => patchProjMenu({ name: e.target.value })}
                      />
                    </label>
                    <label>
                      Entry Type
                      <select
                        style={{ width: "100%", marginTop: 3 }}
                        title="DVD remote shortcut assigned to this menu (e.g. Root Menu, Title Menu, Chapters, Audio, or Subtitles)"
                        value={activeProjMenu.menuId}
                        onChange={(e) => patchProjMenu({ menuId: Number(e.target.value) })}
                      >
                        <option value={3}>3: Root Menu</option>
                        <option value={7}>7: Chapters (PTT)</option>
                        <option value={5}>5: Audio Setup</option>
                        <option value={4}>4: Subtitles</option>
                        <option value={6}>6: Angle</option>
                        <option value={2}>2: Title (VMGM)</option>
                        <option value={0}>0: Non-Entry PGC</option>
                      </select>
                    </label>
                  </div>

                  <div>
                    <div className="section-label">Menu video (.m2v)</div>
                    <p>
                      {activeProjMenu.videoPath
                        ? "DVD playback uses the assigned video."
                        : "This menu has no prepared video."}{" "}
                      Prepare a still to include the background and button graphics on disc. Motion
                      video supplies its first frame.
                    </p>
                    <button
                      disabled={preparing}
                      onClick={() =>
                        onBrowse(
                          "Choose a folder for the still menu",
                          "dir",
                          project.settings.outputDir || ".",
                          async (folder) => {
                            const menu = activeProjMenu;
                            const sourceVideo =
                              menu.stillArtwork?.preparedVideo === menu.videoPath
                                ? menu.stillArtwork.sourceVideo
                                : menu.videoPath;
                            setPreparing(true);
                            setArtError("");
                            try {
                              const rgb = await stillMenuPixels(menu, frameH, sourceVideo);
                              const {
                                paths: [path],
                                sizes: [size],
                              } = await quark.writeScenePages(
                                folder,
                                project.settings.standard,
                                project.settings.aspect,
                                [rgb]
                              );
                              if (latest.current !== project)
                                throw Error(
                                  "The project changed during preparation. The still was saved to " +
                                    path
                                );
                              onChangeProject({
                                ...project,
                                menus: project.menus.map((m) =>
                                  m.id === menu.id
                                    ? {
                                        ...m,
                                        videoPath: path,
                                        stillArtwork: { sourceVideo, preparedVideo: path },
                                      }
                                    : m
                                ),
                                assets: [
                                  ...project.assets,
                                  {
                                    id: crypto.randomUUID(),
                                    name: menu.name + " still",
                                    path,
                                    size,
                                    category: "video",
                                  },
                                ],
                              });
                              setCanvasMode("proof");
                              setImportMsg(
                                "Prepared still assigned. Overlay proof shows the encoded frame."
                              );
                            } catch (e) {
                              setArtError(String(e));
                            } finally {
                              setPreparing(false);
                            }
                          }
                        )
                      }
                    >
                      {preparing ? "Preparing still…" : "Prepare still menu…"}
                    </button>
                    <div style={{ display: "flex", gap: 6 }}>
                      <select
                        style={{ flex: 1 }}
                        title="MPEG-2 video stream (.m2v) played as this menu's motion or still background"
                        value={activeProjMenu.videoPath}
                        onChange={(e) => patchProjMenu({ videoPath: e.target.value })}
                      >
                        <option value="">(synthetic still stream)</option>
                        {videoAssets.map((a) => (
                          <option key={a.id} value={a.path}>
                            {a.name}
                          </option>
                        ))}
                        {activeProjMenu.videoPath &&
                          !videoAssets.some((a) => a.path === activeProjMenu.videoPath) && (
                            <option value={activeProjMenu.videoPath}>
                              {activeProjMenu.videoPath}
                            </option>
                          )}
                      </select>
                      <button
                        className="secondary"
                        onClick={() =>
                          onBrowse(
                            "Select Menu Video (.m2v)",
                            "file",
                            activeProjMenu.videoPath || project.settings.outputDir,
                            (p) => patchProjMenu({ videoPath: p })
                          )
                        }
                      >
                        Browse…
                      </button>
                    </div>
                  </div>

                  <div>
                    <div className="section-label">Menu background audio (.ac3 / .mp2 / .lpcm)</div>
                    <div style={{ display: "flex", gap: 6 }}>
                      <select
                        style={{ flex: 1 }}
                        title="Optional background music or audio stream played while this menu is active"
                        value={activeProjMenu.audioPath ?? ""}
                        onChange={(e) => patchProjMenu({ audioPath: e.target.value })}
                      >
                        <option value="">(silent menu)</option>
                        {activeProjMenu.audioPath &&
                          !audioAssets.some((a) => a.path === activeProjMenu.audioPath) && (
                            <option value={activeProjMenu.audioPath}>
                              {activeProjMenu.audioPath}
                            </option>
                          )}
                        {audioAssets.map((a) => (
                          <option key={a.id} value={a.path}>
                            {a.name}
                          </option>
                        ))}
                      </select>
                      <button
                        className="secondary"
                        onClick={() =>
                          onBrowse(
                            "Select Menu Audio (.ac3 / .mp2)",
                            "file",
                            activeProjMenu.audioPath || project.settings.outputDir,
                            (p) => patchProjMenu({ audioPath: p })
                          )
                        }
                      >
                        Browse…
                      </button>
                    </div>
                  </div>

                  <div>
                    <div className="section-label">Still background artwork</div>
                    <div style={{ display: "flex", gap: 6 }}>
                      <select
                        style={{ flex: 1 }}
                        title="Still image artwork used when preparing this menu's background"
                        value={activeProjMenu.backgroundImagePath}
                        onChange={(e) => patchProjMenu({ backgroundImagePath: e.target.value })}
                      >
                        <option value="">(none / MPEG-2 frame preview)</option>
                        {activeProjMenu.backgroundImagePath &&
                          !imageAssets.some(
                            (a) => a.path === activeProjMenu.backgroundImagePath
                          ) && (
                            <option value={activeProjMenu.backgroundImagePath}>
                              {activeProjMenu.backgroundImagePath}
                            </option>
                          )}
                        {imageAssets.map((a) => (
                          <option key={a.id} value={a.path}>
                            {a.name}
                          </option>
                        ))}
                      </select>
                      <button
                        className="secondary"
                        onClick={() =>
                          onBrowse(
                            "Select Menu BG Image",
                            "file",
                            activeProjMenu.backgroundImagePath || project.settings.outputDir,
                            (p) => patchProjMenu({ backgroundImagePath: p })
                          )
                        }
                      >
                        Browse…
                      </button>
                    </div>
                  </div>

                  <details
                    style={{
                      padding: "8px 10px",
                      background: "var(--panel-alt)",
                      borderRadius: 6,
                    }}
                  >
                    <summary style={{ cursor: "pointer", fontWeight: 600 }}>
                      Advanced Menu Timing, Display Modes &amp; Hardware Flags —{" "}
                      <span
                        className="mono"
                        style={{ fontWeight: 400, color: "var(--muted)", fontSize: 11 }}
                      >
                        {activeProjMenu.domain}
                        {activeProjMenu.domain === "VTSM" ? ` ${activeProjMenu.vts}` : ""} · Still{" "}
                        {activeProjMenu.stillTime === 255 ? "∞" : `${activeProjMenu.stillTime}s`} ·{" "}
                        {(activeProjMenu.displayModes ?? "single") === "single"
                          ? "Single-Mode"
                          : activeProjMenu.displayModes}
                      </span>
                    </summary>
                    <div style={{ display: "grid", gap: 10, marginTop: 10 }}>
                      <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: 8 }}>
                        <label>
                          Domain
                          <select
                            style={{ width: "100%", marginTop: 3 }}
                            title="VMGM menus can jump to any title set on the disc; VTSM menus belong to one specific VTS"
                            value={activeProjMenu.domain}
                            onChange={(e) =>
                              patchProjMenu({ domain: e.target.value as "VMGM" | "VTSM" })
                            }
                          >
                            <option value="VTSM">VTSM</option>
                            <option value="VMGM">VMGM</option>
                          </select>
                        </label>
                        <label>
                          VTS #
                          <input
                            type="number"
                            min={1}
                            max={99}
                            disabled={activeProjMenu.domain === "VMGM"}
                            title={
                              activeProjMenu.domain === "VMGM"
                                ? "VMGM menus belong to the Video Manager, not a VTS"
                                : "Video Title Set number (1–99) that owns this VTSM menu"
                            }
                            style={{ width: "100%", marginTop: 3 }}
                            value={activeProjMenu.vts}
                            onChange={(e) =>
                              patchProjMenu({ vts: Math.max(1, Number(e.target.value) || 1) })
                            }
                          />
                        </label>
                        <label>
                          Still Time (255=∞)
                          <input
                            type="number"
                            title="How many seconds to pause on the menu's last frame (0 = loop/end immediately, 255 = hold forever)"
                            min={0}
                            max={255}
                            style={{ width: "100%", marginTop: 3 }}
                            value={activeProjMenu.stillTime}
                            onChange={(e) =>
                              patchProjMenu({
                                stillTime: Math.max(0, Math.min(255, Number(e.target.value) || 0)),
                              })
                            }
                          />
                        </label>
                      </div>

                      <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8 }}>
                        <label>
                          Forced Selected Button (0=auto)
                          <input
                            type="number"
                            title="Always highlight this button number when the menu opens (0 lets the player keep the previous selection)"
                            min={0}
                            max={36}
                            style={{ width: "100%", marginTop: 3 }}
                            value={activeProjMenu.forcedSelectedBtn ?? 0}
                            onChange={(e) =>
                              patchProjMenu({
                                forcedSelectedBtn: Math.max(
                                  0,
                                  Math.min(36, Number(e.target.value) || 0)
                                ),
                              })
                            }
                          />
                        </label>
                        <label>
                          Forced Activated Button (0=none)
                          <input
                            type="number"
                            title="Automatically activate this button if the menu timer expires without user input (0 = none)"
                            min={0}
                            max={36}
                            style={{ width: "100%", marginTop: 3 }}
                            value={activeProjMenu.forcedActivatedBtn ?? 0}
                            onChange={(e) =>
                              patchProjMenu({
                                forcedActivatedBtn: Math.max(
                                  0,
                                  Math.min(36, Number(e.target.value) || 0)
                                ),
                              })
                            }
                          />
                        </label>
                      </div>

                      <div style={{ display: "grid", gap: 3 }}>
                        <label>
                          Display Mode Button Groups (16:9 / 4:3 Projection)
                          <select
                            style={{ width: "100%", marginTop: 3 }}
                            title="Controls whether extra highlight groups are generated so 16:9 menu buttons line up on 4:3 TVs"
                            value={activeProjMenu.displayModes ?? "single"}
                            onChange={(e) =>
                              patchProjMenu({
                                displayModes: e.target.value as
                                  "single" | "wide_lb" | "wide_ps" | "wide_lb_ps",
                              })
                            }
                          >
                            <option value="single">Single Mode (up to 36 buttons)</option>
                            <option value="wide_lb">
                              2-Mode: 16:9 Wide + 4:3 Letterbox (up to 18 buttons)
                            </option>
                            <option value="wide_ps">
                              2-Mode: 16:9 Wide + 4:3 Pan &amp; Scan (up to 18 buttons)
                            </option>
                            <option value="wide_lb_ps">
                              3-Mode: 16:9 Wide + 4:3 LB + 4:3 P&amp;S (up to 12 buttons)
                            </option>
                          </select>
                        </label>
                        <small style={{ color: "var(--muted)" }}>
                          {(activeProjMenu.displayModes ?? "single") === "single"
                            ? "One button group shared across all displays (standard for 4:3 menus or simple 16:9 discs)."
                            : activeProjMenu.displayModes === "wide_lb"
                              ? "Adds a letterboxed 4:3 highlight overlay so widescreen buttons still align on 4:3 TVs."
                              : activeProjMenu.displayModes === "wide_ps"
                                ? "Adds a pan-and-scan 4:3 highlight overlay for cropped widescreen playback."
                                : "Generates separate highlight groups for 16:9, 4:3 letterbox, and 4:3 pan-and-scan TVs."}
                        </small>
                      </div>

                      <div>
                        <div className="section-label">SPU Highlight Overlay (PNG/BMP/.sup)</div>
                        <div style={{ display: "flex", gap: 6 }}>
                          <select
                            style={{ flex: 1 }}
                            title="Optional 4-color highlight mask image or .sup stream (leave blank to auto-draw button boxes)"
                            value={activeProjMenu.overlayImagePath}
                            onChange={(e) => patchProjMenu({ overlayImagePath: e.target.value })}
                          >
                            <option value="">(auto-generated button boxes on build)</option>
                            {activeProjMenu.overlayImagePath &&
                              !imageAssets.some(
                                (a) => a.path === activeProjMenu.overlayImagePath
                              ) && (
                                <option value={activeProjMenu.overlayImagePath}>
                                  {activeProjMenu.overlayImagePath}
                                </option>
                              )}
                            {imageAssets.map((a) => (
                              <option key={a.id} value={a.path}>
                                {a.name}
                              </option>
                            ))}
                          </select>
                          <button
                            className="secondary"
                            onClick={() =>
                              onBrowse(
                                "Select SPU Overlay",
                                "file",
                                activeProjMenu.overlayImagePath || project.settings.outputDir,
                                (p) => patchProjMenu({ overlayImagePath: p })
                              )
                            }
                          >
                            Browse…
                          </button>
                        </div>
                      </div>

                      <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8 }}>
                        {!activeDiscMenu && (
                          <>
                            <EditQvm
                              owner={{ kind: "menu", id: activeProjMenu.id, slot: "preScript" }}
                              label="Edit menu entry QVM…"
                            />
                            <EditQvm
                              owner={{ kind: "menu", id: activeProjMenu.id, slot: "postScript" }}
                              label="Edit menu end QVM…"
                            />
                          </>
                        )}
                      </div>

                      {!activeDiscMenu && (
                        <PuoMaskEditor
                          value={activeProjMenu.uopMask ?? 0}
                          onChange={(uopMask) => patchProjMenu({ uopMask })}
                          title="Menu UOP / PUO"
                        />
                      )}
                    </div>
                  </details>
                </div>
              )}

              {inspectorTab === "clut" && activeProjMenu && (
                <div style={{ display: "grid", gap: 12, fontSize: 12 }}>
                  <div>
                    <div className="section-label">
                      PGC 16-Color YCbCr Palette (Click any swatch to edit)
                    </div>
                    <div style={{ display: "grid", gridTemplateColumns: "repeat(8, 1fr)", gap: 5 }}>
                      {clut.map((entry, idx) => (
                        <label
                          key={idx}
                          title={`CLUT[${idx}] = 0x${entry.toString(16).padStart(8, "0").toUpperCase()}`}
                          style={{
                            display: "flex",
                            flexDirection: "column",
                            alignItems: "center",
                            cursor: "pointer",
                          }}
                        >
                          <input
                            type="color"
                            title={`Edit palette color #${idx}`}
                            value={ycbcrToCssHex(entry)}
                            onChange={(e) => {
                              const next = [...clut];
                              next[idx] = cssHexToYcbcr(e.target.value);
                              patchProjMenu({ clut: next });
                            }}
                            style={{
                              width: "100%",
                              height: 26,
                              padding: 0,
                              border: "1px solid var(--border-strong)",
                              borderRadius: 4,
                              cursor: "pointer",
                            }}
                          />
                          <span style={{ fontSize: 10, color: "var(--muted)", marginTop: 2 }}>
                            {idx}
                          </span>
                        </label>
                      ))}
                    </div>
                  </div>

                  <div style={{ display: "grid", gap: 8 }}>
                    <div className="section-label">
                      3 Highlight Schemes (Color Index + 4-Bit Alpha Contrast 0..15)
                    </div>
                    {[0, 1, 2].map((si) => (
                      <details key={si} open={si === 0}>
                        <summary>Scheme {si + 1}</summary>
                        <table>
                          <thead>
                            <tr>
                              <th>Mask code</th>
                              <th>Selected</th>
                              <th>Activated</th>
                            </tr>
                          </thead>
                          <tbody>
                            {([0, 1, 2, 3] as const).map((pixel) => (
                              <tr key={pixel}>
                                <th>
                                  {["Background", "Pattern", "Emphasis 1", "Emphasis 2"][pixel]}
                                </th>
                                {(["select", "action"] as const).map((kind, k) => (
                                  <td key={kind}>
                                    <select
                                      aria-label={kind + " palette for code " + pixel}
                                      title={`Palette color index used for ${["Background", "Pattern", "Emphasis 1", "Emphasis 2"][pixel]} when button is ${kind === "select" ? "highlighted" : "pressed"}`}
                                      value={getSchemeColorIndex(schemes[si][k], pixel)}
                                      onChange={(e) =>
                                        setSchemeField(si, kind, "color", pixel, +e.target.value)
                                      }
                                    >
                                      {clut.map((_, i) => (
                                        <option key={i} value={i}>
                                          CLUT {i}
                                        </option>
                                      ))}
                                    </select>
                                    <input
                                      aria-label={kind + " opacity for code " + pixel}
                                      title={`Opacity (0 = transparent, 15 = solid) for ${["Background", "Pattern", "Emphasis 1", "Emphasis 2"][pixel]} when button is ${kind === "select" ? "highlighted" : "pressed"}`}
                                      type="number"
                                      min={0}
                                      max={15}
                                      style={{ width: 50 }}
                                      value={getSchemeContrast(schemes[si][k], pixel)}
                                      onChange={(e) =>
                                        setSchemeField(
                                          si,
                                          kind,
                                          "alpha",
                                          pixel,
                                          Math.max(0, Math.min(15, +e.target.value))
                                        )
                                      }
                                    />
                                  </td>
                                ))}
                              </tr>
                            ))}
                          </tbody>
                        </table>
                      </details>
                    ))}
                  </div>
                </div>
              )}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
