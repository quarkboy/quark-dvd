import { useEffect, useRef, useState } from "react";
import { quark, subtitleTimeline, type SubtitleTimelineEvent } from "../api/quark";
import type { ProjectMenu, QuarkProject } from "../api/types";
import { OverlayRaster, type ProofFrame } from "./OverlayRaster";
import "../views/Subpictures.css";

interface Props {
  project: QuarkProject;
  menu: ProjectMenu;
  button: number;
  background?: string;
  disc: string;
  onPrepared: (path: string, size: number, stream: number) => void;
}

const inks = ["#29323f", "#fafafa", "#ffb000", "#15b7d1"];

export function MenuOverlayProof({ project, menu, button, background, disc, onPrepared }: Props) {
  const height = project.settings.standard === "PAL" ? 576 : 480;
  const [mode, setMode] = useState(project.settings.aspect === "16:9" ? "wide" : "standard");
  const [state, setState] = useState("selected");
  const [focus, setFocus] = useState(button || 1);
  const [ms, setMs] = useState(0);
  const [overlayEvents, setOverlayEvents] = useState<SubtitleTimelineEvent[]>([]);
  const [compare, setCompare] = useState(false);
  const [path, setPath] = useState(disc);
  const [frame, setFrame] = useState<ProofFrame>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [editing, setEditing] = useState(false);
  const [stream, setStream] = useState(0);
  const bounds = useRef({ x1: 720, y1: height, x2: 0, y2: 0 });
  const [ink, setInk] = useState(1);
  const [brush, setBrush] = useState(4);
  const [brushShape, setBrushShape] = useState<"square" | "circle">("square");
  const [zoom, setZoom] = useState(1);
  const [showGrid, setShowGrid] = useState(true);
  const [hoverPos, setHoverPos] = useState<{ x: number; y: number } | null>(null);
  const [output, setOutput] = useState("");
  const [mapping, setMapping] = useState<{ colors: string; alpha: string; regionTable?: number[] }>(
    { colors: "3210", alpha: "fff0" }
  );
  const surface = useRef<HTMLCanvasElement>(null);
  const pixels = useRef<Uint8Array>(new Uint8Array(0));
  const last = useRef<[number, number]>();
  type MaskSnapshot = {
    pixels: Uint8Array;
    bounds: { x1: number; y1: number; x2: number; y2: number };
  };
  const undoStack = useRef<MaskSnapshot[]>([]);
  const redoStack = useRef<MaskSnapshot[]>([]);
  const [undoCount, setUndoCount] = useState(0);
  const [redoCount, setRedoCount] = useState(0);
  const request = {
    projectJson: JSON.stringify(project),
    menu: menu.id,
    mode,
    state,
    button: focus,
    ticks: Math.round(ms * 90),
  };

  // Discover SPU overlay cue timestamps so intro-animated menus auto-seek to when the overlay appears
  useEffect(() => {
    const ovPath = menu.overlayImagePath?.trim() ?? "";
    if (!ovPath.toLowerCase().endsWith(".sup")) {
      setOverlayEvents([]);
      setMs(0);
      return;
    }
    let live = true;
    subtitleTimeline(ovPath)
      .then((events) => {
        if (!live) return;
        setOverlayEvents(events);
        if (events.length > 0 && events[0].startMs > 0) {
          setMs(events[0].startMs + 50);
        } else {
          setMs(0);
        }
      })
      .catch(() => {
        if (live) {
          setOverlayEvents([]);
          setMs(0);
        }
      });
    return () => {
      live = false;
    };
  }, [menu.id, menu.overlayImagePath]);
  useEffect(() => {
    let current = true;
    setFrame(undefined);
    setError("");
    const timer = setTimeout(() => {
      quark
        .menuOverlayProof<ProofFrame>({ ...request, disc: compare ? path : "" })
        .then((f) => {
          if (current) setFrame(f);
        })
        .catch((e) => {
          if (current) setError(String(e));
        });
    }, 120);
    return () => {
      current = false;
      clearTimeout(timer);
    };
  }, [request.projectJson, menu.id, mode, state, focus, ms, compare, path]);
  async function edit() {
    setBusy(true);
    setError("");
    try {
      const f = await quark.menuOverlayProof<ProofFrame>({ ...request, mask: true });
      const p = new Uint8Array(720 * height);
      if (f.pixels && f.width && f.height) {
        for (let y = 0; y < f.height; y++)
          for (let x = 0; x < f.width; x++)
            p[((f.y ?? 0) + y) * 720 + (f.x ?? 0) + x] = Number(f.pixels[y * f.width + x]);
      }
      bounds.current =
        f.width && f.height
          ? { x1: f.x ?? 0, y1: f.y ?? 0, x2: (f.x ?? 0) + f.width, y2: (f.y ?? 0) + f.height }
          : { x1: 720, y1: height, x2: 0, y2: 0 };
      setStream(f.stream ?? 0);
      pixels.current = p;
      undoStack.current = [];
      redoStack.current = [];
      setUndoCount(0);
      setRedoCount(0);
      setMapping({
        colors: f.colors ?? "3210",
        alpha: f.alpha ?? "fff0",
        regionTable: f.regionTable,
      });
      setEditing(true);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  function redrawCanvas() {
    const ctx = surface.current?.getContext("2d");
    if (!ctx) return;
    const data = ctx.createImageData(720, height);
    const rgb = inks.map((s) => parseInt(s.slice(1), 16));
    pixels.current.forEach((p, i) => {
      const c = rgb[p];
      data.data.set([c >> 16, (c >> 8) & 255, c & 255, 255], i * 4);
    });
    ctx.putImageData(data, 0, 0);
  }

  function pushUndoSnapshot() {
    undoStack.current.push({
      pixels: pixels.current.slice(),
      bounds: { ...bounds.current },
    });
    if (undoStack.current.length > 30) undoStack.current.shift();
    redoStack.current = [];
    setUndoCount(undoStack.current.length);
    setRedoCount(0);
  }

  function undoMask() {
    const prev = undoStack.current.pop();
    if (!prev) return;
    redoStack.current.push({
      pixels: pixels.current.slice(),
      bounds: { ...bounds.current },
    });
    pixels.current = prev.pixels;
    bounds.current = prev.bounds;
    setUndoCount(undoStack.current.length);
    setRedoCount(redoStack.current.length);
    redrawCanvas();
  }

  function redoMask() {
    const next = redoStack.current.pop();
    if (!next) return;
    undoStack.current.push({
      pixels: pixels.current.slice(),
      bounds: { ...bounds.current },
    });
    pixels.current = next.pixels;
    bounds.current = next.bounds;
    setUndoCount(undoStack.current.length);
    setRedoCount(redoStack.current.length);
    redrawCanvas();
  }

  useEffect(() => {
    if (!editing) return;
    redrawCanvas();
  }, [editing, height]);

  useEffect(() => {
    if (!editing) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (
        e.target instanceof HTMLInputElement ||
        e.target instanceof HTMLSelectElement ||
        e.target instanceof HTMLTextAreaElement
      ) {
        return;
      }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "z") {
        e.preventDefault();
        if (e.shiftKey) redoMask();
        else undoMask();
      } else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "y") {
        e.preventDefault();
        redoMask();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [editing, height]);
  function pointerToPixel(e: React.PointerEvent<HTMLCanvasElement>): { x: number; y: number } {
    const rect = e.currentTarget.getBoundingClientRect();
    const x = Math.max(0, Math.min(719, Math.floor(((e.clientX - rect.left) * 720) / rect.width)));
    const y = Math.max(
      0,
      Math.min(height - 1, Math.floor(((e.clientY - rect.top) * height) / rect.height))
    );
    return { x, y };
  }

  function stampAt(ctx: CanvasRenderingContext2D, cx: number, cy: number) {
    const half = Math.floor(brush / 2);
    const left = cx - half;
    const top = cy - half;
    const r = bounds.current;
    if (brushShape === "square") {
      const x0 = Math.max(0, left);
      const y0 = Math.max(0, top);
      const x1 = Math.min(720, left + brush);
      const y1 = Math.min(height, top + brush);
      if (x1 <= x0 || y1 <= y0) return;
      r.x1 = Math.min(r.x1, x0);
      r.y1 = Math.min(r.y1, y0);
      r.x2 = Math.max(r.x2, x1);
      r.y2 = Math.max(r.y2, y1);
      ctx.fillRect(x0, y0, x1 - x0, y1 - y0);
      for (let row = y0; row < y1; row++) {
        pixels.current.fill(ink, row * 720 + x0, row * 720 + x1);
      }
      return;
    }
    const radius = brush / 2;
    const radiusSq = radius * radius;
    const centerX = left + radius;
    const centerY = top + radius;
    const x0 = Math.max(0, left);
    const y0 = Math.max(0, top);
    const x1 = Math.min(720, left + brush);
    const y1 = Math.min(height, top + brush);
    for (let py = y0; py < y1; py++) {
      const dy = py + 0.5 - centerY;
      for (let px = x0; px < x1; px++) {
        const dx = px + 0.5 - centerX;
        if (dx * dx + dy * dy <= radiusSq) {
          pixels.current[py * 720 + px] = ink;
          ctx.fillRect(px, py, 1, 1);
          r.x1 = Math.min(r.x1, px);
          r.y1 = Math.min(r.y1, py);
          r.x2 = Math.max(r.x2, px + 1);
          r.y2 = Math.max(r.y2, py + 1);
        }
      }
    }
  }

  function draw(e: React.PointerEvent<HTMLCanvasElement>) {
    const c = e.currentTarget,
      ctx = c.getContext("2d");
    if (!ctx) return;
    const { x, y } = pointerToPixel(e);
    setHoverPos({ x, y });
    const [a, b] = last.current ?? [x, y];
    const steps = Math.max(1, Math.abs(x - a), Math.abs(y - b));
    ctx.fillStyle = inks[ink];
    for (let i = 1; i <= steps; i++) {
      const px = Math.round(a + ((x - a) * i) / steps);
      const py = Math.round(b + ((y - b) * i) / steps);
      stampAt(ctx, px, py);
    }
    last.current = [x, y];
  }
  async function save() {
    setBusy(true);
    setError("");
    try {
      const { x1, y1, x2, y2 } = bounds.current;
      if (x2 <= x1 || y2 <= y1) throw Error("Paint at least one pixel");
      const rows: string[] = [];
      for (let y = y1; y < y2; y++)
        rows.push(pixels.current.subarray(y * 720 + x1, y * 720 + x2).join(""));
      const { bytes } = await quark.prepareSubpictures<{ bytes: number }>({
        standard: project.settings.standard,
        menu: true,
        output,
        cues: [
          {
            x: x1,
            y: y1,
            width: x2 - x1,
            height: y2 - y1,
            pixels: rows.join(""),
            ...mapping,
            startTicks: 0,
          },
        ],
      });
      onPrepared(output, bytes, stream);
      setEditing(false);
      setCompare(false);
      setMs(0);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  return (
    <section className="card spu-workspace">
      <h2>{editing ? "Edit static menu mask" : "Menu overlay proof"}</h2>
      {editing ? (
        <>
          <p>
            Paint the four DVD pixel codes. Saving assigns this snapshot to menu subpicture stream{" "}
            {stream}.
          </p>
          <div className="spu-controls">
            <label>
              Pixel code
              <select
                title="DVD 2-bit highlight mask ink (0–3) to paint with"
                value={ink}
                onChange={(e) => setInk(+e.target.value)}
              >
                {["0 · Background", "1 · Pattern", "2 · Emphasis 1", "3 · Emphasis 2"].map(
                  (v, i) => (
                    <option key={v} value={i}>
                      {v}
                    </option>
                  )
                )}
              </select>
            </label>
            <label>
              Brush size
              <select
                title="Brush diameter/width in pixels for painting the highlight mask"
                value={brush}
                onChange={(e) => setBrush(+e.target.value)}
              >
                {[1, 2, 3, 4, 6, 8, 12, 16, 24].map((n) => (
                  <option key={n} value={n}>
                    {n} px
                  </option>
                ))}
              </select>
            </label>
            <label>
              Brush shape
              <select
                title="Paint with a square pixel block or a circular pixel brush"
                value={brushShape}
                onChange={(e) => setBrushShape(e.target.value as "square" | "circle")}
              >
                <option value="square">Square</option>
                <option value="circle">Circle</option>
              </select>
            </label>
            <label>
              Zoom
              <div style={{ display: "inline-flex", gap: 4, alignItems: "center" }}>
                <button
                  type="button"
                  className="secondary"
                  style={{ padding: "2px 6px", fontSize: 11 }}
                  disabled={zoom <= 1}
                  title="Zoom out"
                  onClick={() => {
                    const levels = [1, 2, 4, 8, 12, 16];
                    const idx = levels.indexOf(zoom);
                    setZoom(levels[Math.max(0, idx - 1)]);
                  }}
                >
                  −
                </button>
                <select
                  title="Canvas zoom level (pixel grid appears automatically at 4× and above)"
                  value={zoom}
                  onChange={(e) => setZoom(+e.target.value)}
                >
                  {[1, 2, 4, 8, 12, 16].map((z) => (
                    <option key={z} value={z}>
                      {z}×
                    </option>
                  ))}
                </select>
                <button
                  type="button"
                  className="secondary"
                  style={{ padding: "2px 6px", fontSize: 11 }}
                  disabled={zoom >= 16}
                  title="Zoom in"
                  onClick={() => {
                    const levels = [1, 2, 4, 8, 12, 16];
                    const idx = levels.indexOf(zoom);
                    setZoom(levels[Math.min(levels.length - 1, idx + 1)]);
                  }}
                >
                  +
                </button>
              </div>
            </label>
            <label
              title="Overlay a 1-pixel grid when zoomed to 4× or higher"
              style={{ display: "flex", alignItems: "center", gap: 6, cursor: "pointer" }}
            >
              <input
                type="checkbox"
                title="Overlay a 1-pixel grid when zoomed to 4× or higher"
                checked={showGrid}
                onChange={(e) => setShowGrid(e.target.checked)}
              />
              Pixel grid (≥4×)
            </label>
            <div style={{ display: "inline-flex", gap: 4, alignItems: "center" }}>
              <button
                type="button"
                className="secondary"
                style={{ padding: "3px 8px", fontSize: 11.5 }}
                disabled={undoCount === 0}
                title="Undo last brush stroke (Ctrl+Z)"
                onClick={undoMask}
              >
                ↶ Undo{undoCount > 0 ? ` (${undoCount})` : ""}
              </button>
              <button
                type="button"
                className="secondary"
                style={{ padding: "3px 8px", fontSize: 11.5 }}
                disabled={redoCount === 0}
                title="Redo brush stroke (Ctrl+Shift+Z or Ctrl+Y)"
                onClick={redoMask}
              >
                ↷ Redo
              </button>
            </div>
            {hoverPos && (
              <span className="mono" style={{ fontSize: 11, color: "var(--muted)" }}>
                ({hoverPos.x}, {hoverPos.y})
              </span>
            )}
          </div>
          <div
            style={{
              maxWidth: "100%",
              maxHeight: 520,
              overflow: "auto",
              border: "1px solid var(--border-strong)",
              borderRadius: 6,
              background: "#0d121b",
            }}
            onWheel={(e) => {
              if (!e.ctrlKey && !e.metaKey) return;
              e.preventDefault();
              const levels = [1, 2, 4, 8, 12, 16];
              const idx = levels.indexOf(zoom);
              const next = e.deltaY < 0 ? idx + 1 : idx - 1;
              setZoom(levels[Math.max(0, Math.min(levels.length - 1, next))]);
            }}
          >
            <div
              style={{
                position: "relative",
                width: 720 * zoom,
                height: height * zoom,
                overflow: "hidden",
              }}
            >
              <canvas
                ref={surface}
                aria-label="Editable indexed DVD mask"
                width={720}
                height={height}
                style={{
                  width: 720 * zoom,
                  height: height * zoom,
                  display: "block",
                  touchAction: "none",
                  imageRendering: "pixelated",
                  cursor: hoverPos ? "none" : "crosshair",
                }}
                onPointerDown={(e) => {
                  pushUndoSnapshot();
                  last.current = undefined;
                  e.currentTarget.setPointerCapture(e.pointerId);
                  draw(e);
                }}
                onPointerMove={(e) => {
                  setHoverPos(pointerToPixel(e));
                  if (e.currentTarget.hasPointerCapture(e.pointerId)) draw(e);
                }}
                onPointerLeave={() => setHoverPos(null)}
                onLostPointerCapture={() => {
                  last.current = undefined;
                }}
              />
              {showGrid && zoom >= 4 && (
                <div
                  style={{
                    position: "absolute",
                    inset: 0,
                    pointerEvents: "none",
                    backgroundImage: `linear-gradient(to right, rgba(255,255,255,0.16) 1px, transparent 1px), linear-gradient(to bottom, rgba(255,255,255,0.16) 1px, transparent 1px)`,
                    backgroundSize: `${zoom}px ${zoom}px`,
                  }}
                />
              )}
              {hoverPos && (
                <div
                  style={{
                    position: "absolute",
                    left: (hoverPos.x - Math.floor(brush / 2)) * zoom,
                    top: (hoverPos.y - Math.floor(brush / 2)) * zoom,
                    width: brush * zoom,
                    height: brush * zoom,
                    borderRadius: brushShape === "circle" ? "50%" : 0,
                    border: "1px solid #ffffff",
                    boxShadow: "0 0 0 1px rgba(0, 0, 0, 0.85), inset 0 0 0 1px rgba(0, 0, 0, 0.65)",
                    boxSizing: "border-box",
                    pointerEvents: "none",
                  }}
                />
              )}
            </div>
          </div>
          <label>
            New mask .sup file
            <input
              title="Output .sup file path for the painted menu highlight overlay"
              value={output}
              onChange={(e) => setOutput(e.target.value)}
              placeholder="/project/assets/menu-mask.sup"
            />
          </label>
          <div>
            <button disabled={busy || !output} onClick={save}>
              Prepare and assign mask
            </button>{" "}
            <button disabled={busy} onClick={() => setEditing(false)}>
              Cancel
            </button>
          </div>
        </>
      ) : (
        <>
          <div className="spu-controls">
            <label>
              Display mode
              <select
                title="TV display aspect mode to preview (4:3, 16:9 Wide, Letterbox, or Pan & Scan)"
                value={mode}
                onChange={(e) => setMode(e.target.value)}
              >
                {Object.entries({
                  standard: "4:3",
                  wide: "Wide",
                  letterbox: "Letterbox",
                  panScan: "Pan & scan",
                }).map(([k, v]) => (
                  <option key={k} value={k}>
                    {v}
                  </option>
                ))}
              </select>
            </label>
            <label>
              Button
              <input
                type="number"
                title="Button number (1–36) to preview in the selected or activated state"
                min={1}
                max={36}
                value={focus}
                onChange={(e) => setFocus(Math.min(36, Math.max(1, +e.target.value)))}
              />
            </label>
            <label>
              State
              <select
                title="Preview the menu overlay unselected (normal), highlighted (selected), or pressed (activated)"
                value={state}
                onChange={(e) => setState(e.target.value)}
              >
                {["normal", "selected", "activated"].map((s) => (
                  <option key={s}>{s}</option>
                ))}
              </select>
            </label>
            <label>
              Menu time (ms)
              <input
                type="number"
                title="Playback timestamp in milliseconds for motion menus with timed button highlights"
                min={0}
                value={ms}
                onChange={(e) => setMs(Math.max(0, +e.target.value))}
              />
            </label>
          </div>
          {overlayEvents.length > 0 && (
            <div
              className="mono"
              style={{
                display: "flex",
                gap: 6,
                flexWrap: "wrap",
                alignItems: "center",
                fontSize: 11,
              }}
            >
              <span style={{ color: "var(--muted)" }}>Overlay cues ({overlayEvents.length}):</span>
              {overlayEvents.slice(0, 8).map((ev) => (
                <button
                  key={ev.index}
                  type="button"
                  className={ms >= ev.startMs && ms < ev.endMs ? "primary" : "secondary"}
                  style={{ padding: "2px 6px", fontSize: 11 }}
                  title={`Jump proof time to overlay cue #${ev.index + 1} (${(ev.startMs / 1000).toFixed(2)}s – ${(ev.endMs / 1000).toFixed(2)}s)`}
                  onClick={() => setMs(ev.startMs + 50)}
                >
                  #{ev.index + 1} @ {(ev.startMs / 1000).toFixed(2)}s
                </button>
              ))}
            </div>
          )}
          <OverlayRaster frame={frame} height={height} background={background} />
          <label title="Compare the rendered menu overlay pixel-for-pixel against a built ISO or VIDEO_TS folder">
            <input
              type="checkbox"
              title="Compare the rendered menu overlay pixel-for-pixel against a built ISO or VIDEO_TS folder"
              checked={compare}
              onChange={(e) => setCompare(e.target.checked)}
            />{" "}
            Compare against an ISO or VIDEO_TS
          </label>
          {compare && (
            <label>
              Disc path
              <input
                title="Path to a built .iso image or VIDEO_TS folder to compare against"
                value={path}
                onChange={(e) => setPath(e.target.value)}
              />
            </label>
          )}
          {frame && (
            <output>
              Stream {frame.stream} ·{" "}
              {frame.group ? `Button group ${frame.group}` : "No active highlight"} ·{" "}
              {frame.visiblePixels} visible pixels
              {frame.differentPixels !== undefined &&
                ` · ${frame.differentPixels} differing pixels on disc`}
            </output>
          )}
          <button disabled={busy || !frame} onClick={edit}>
            Edit a static copy of this mask
          </button>
        </>
      )}
      {error && <p role="alert">{error}</p>}
    </section>
  );
}
