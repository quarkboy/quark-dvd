import { useEffect, useRef, useState } from "react";
import { quark } from "../api/quark";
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
  const [compare, setCompare] = useState(false);
  const [path, setPath] = useState(disc);
  const [frame, setFrame] = useState<ProofFrame>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const [editing, setEditing] = useState(false);
  const [stream, setStream] = useState(0);
  const bounds = useRef({ x1: 720, y1: height, x2: 0, y2: 0 });
  const [ink, setInk] = useState(1);
  const [brush, setBrush] = useState(2);
  const [output, setOutput] = useState("");
  const [mapping, setMapping] = useState<{ colors: string; alpha: string; regionTable?: number[] }>(
    { colors: "3210", alpha: "fff0" }
  );
  const surface = useRef<HTMLCanvasElement>(null);
  const pixels = useRef<Uint8Array>(new Uint8Array(0));
  const last = useRef<[number, number]>();
  const request = {
    projectJson: JSON.stringify(project),
    menu: menu.id,
    mode,
    state,
    button: focus,
    ticks: Math.round(ms * 90),
  };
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
  useEffect(() => {
    const ctx = surface.current?.getContext("2d");
    if (!editing || !ctx) return;
    const data = ctx.createImageData(720, height);
    const rgb = inks.map((s) => parseInt(s.slice(1), 16));
    pixels.current.forEach((p, i) => {
      const c = rgb[p];
      data.data.set([c >> 16, (c >> 8) & 255, c & 255, 255], i * 4);
    });
    ctx.putImageData(data, 0, 0);
  }, [editing, height]);
  function draw(e: React.PointerEvent<HTMLCanvasElement>) {
    const c = e.currentTarget,
      ctx = c.getContext("2d");
    if (!ctx) return;
    const rect = c.getBoundingClientRect();
    const x = Math.max(0, Math.min(719, Math.floor(((e.clientX - rect.left) * 720) / rect.width)));
    const y = Math.max(
      0,
      Math.min(height - 1, Math.floor(((e.clientY - rect.top) * height) / rect.height))
    );
    const [a, b] = last.current ?? [x, y];
    const steps = Math.max(1, Math.abs(x - a), Math.abs(y - b));
    ctx.fillStyle = inks[ink];
    for (let i = 1; i <= steps; i++) {
      const left = Math.round(a + ((x - a) * i) / steps),
        top = Math.round(b + ((y - b) * i) / steps);
      const r = bounds.current;
      r.x1 = Math.min(r.x1, left);
      r.y1 = Math.min(r.y1, top);
      r.x2 = Math.max(r.x2, Math.min(720, left + brush));
      r.y2 = Math.max(r.y2, Math.min(height, top + brush));
      ctx.fillRect(left, top, brush, brush);
      for (let row = top; row < Math.min(height, top + brush); row++)
        pixels.current.fill(ink, row * 720 + left, row * 720 + Math.min(720, left + brush));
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
                title="Square brush size in pixels for painting the highlight mask"
                value={brush}
                onChange={(e) => setBrush(+e.target.value)}
              >
                {[1, 2, 4, 8, 16].map((n) => (
                  <option key={n}>{n}</option>
                ))}
              </select>
            </label>
          </div>
          <canvas
            ref={surface}
            aria-label="Editable indexed DVD mask"
            width={720}
            height={height}
            style={{
              width: "100%",
              maxWidth: 720,
              touchAction: "none",
              imageRendering: "pixelated",
            }}
            onPointerDown={(e) => {
              last.current = undefined;
              e.currentTarget.setPointerCapture(e.pointerId);
              draw(e);
            }}
            onPointerMove={(e) => {
              if (e.currentTarget.hasPointerCapture(e.pointerId)) draw(e);
            }}
            onLostPointerCapture={() => {
              last.current = undefined;
            }}
          />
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
