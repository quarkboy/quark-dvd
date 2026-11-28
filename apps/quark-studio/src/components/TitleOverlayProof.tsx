import { useState } from "react";
import { quark } from "../api/quark";
import type { QuarkProject } from "../api/types";
import { OverlayRaster, type ProofFrame } from "./OverlayRaster";

function formatTimecodeMs(ms: number): string {
  const safe = Math.max(0, Math.round(ms));
  const hours = Math.floor(safe / 3_600_000);
  const minutes = Math.floor((safe % 3_600_000) / 60_000);
  const seconds = Math.floor((safe % 60_000) / 1000);
  const millis = safe % 1000;
  return (
    `${String(hours).padStart(2, "0")}:${String(minutes).padStart(2, "0")}:` +
    `${String(seconds).padStart(2, "0")}.${String(millis).padStart(3, "0")}`
  );
}

function parseTimecodeToMs(raw: string, fps: number): number | null {
  const s = raw.trim();
  if (!s) return null;
  const smpte = /^(\d+):([0-5]?\d):([0-5]?\d)[:;](\d{1,2})$/.exec(s);
  if (smpte) {
    const [, h, m, sec, f] = smpte;
    const frames = Number(f);
    if (frames >= Math.ceil(fps)) return null;
    const totalSec = Number(h) * 3600 + Number(m) * 60 + Number(sec) + frames / fps;
    return Math.round(totalSec * 1000);
  }
  const hms = /^(?:(\d+):)?([0-5]?\d):([0-5]?\d)(?:[.,](\d{1,3}))?$/.exec(s);
  if (hms) {
    const [, h, m, sec, frac] = hms;
    const millis = frac ? Number(frac.padEnd(3, "0")) : 0;
    return ((Number(h ?? 0) * 60 + Number(m)) * 60 + Number(sec)) * 1000 + millis;
  }
  return null;
}

export function TitleOverlayProof({
  project,
  title,
  track,
  start,
}: {
  project: QuarkProject;
  title: string;
  track: number;
  start: number;
}) {
  const fps = project.settings.standard === "PAL" ? 25 : 30000 / 1001;
  const [ms, setMs] = useState(start);
  const [timecode, setTimecode] = useState(() => formatTimecodeMs(start));
  const [disc, setDisc] = useState("");
  const [result, setResult] = useState<ProofFrame>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  const timecodeValid = parseTimecodeToMs(timecode, fps) !== null;
  async function proof() {
    setBusy(true);
    setResult(undefined);
    setError("");
    try {
      setResult(
        await quark.titleOverlayProof<ProofFrame>({
          projectJson: JSON.stringify(project),
          title,
          track,
          ticks: Math.round(ms * 90),
          disc,
        })
      );
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }
  return (
    <details className="card">
      <summary>Proof prepared subtitle track</summary>
      <fieldset disabled={busy} className="spu-workspace">
        <div className="spu-controls">
          <label>
            Title time (ms)
            <input
              type="number"
              title="Playback timestamp in milliseconds to simulate and render the subtitle track at"
              min={0}
              value={ms}
              onChange={(e) => {
                const next = Math.max(0, Math.round(Number(e.target.value) || 0));
                setMs(next);
                setTimecode(formatTimecodeMs(next));
                setResult(undefined);
              }}
            />
          </label>
          <label>
            Timecode
            <input
              type="text"
              className="mono"
              value={timecode}
              placeholder="00:00:00.000 or HH:MM:SS:FF"
              title="HH:MM:SS.mmm, MM:SS, or HH:MM:SS:FF"
              aria-invalid={!timecodeValid}
              onChange={(e) => {
                const val = e.target.value;
                setTimecode(val);
                const parsed = parseTimecodeToMs(val, fps);
                if (parsed !== null) {
                  setMs(parsed);
                  setResult(undefined);
                }
              }}
              onBlur={() => setTimecode(formatTimecodeMs(ms))}
            />
          </label>
          <label>
            Compare with disc
            <input
              title="Optional path to a built .iso or VIDEO_TS folder to verify the muxed subtitle matches pixel-for-pixel"
              value={disc}
              placeholder="Optional ISO or VIDEO_TS path"
              onChange={(e) => {
                setDisc(e.target.value);
                setResult(undefined);
              }}
            />
          </label>
          <button onClick={proof}>
            {busy ? "Reading subtitle stream…" : "Render subtitle proof"}
          </button>
        </div>
        {result && (
          <>
            <OverlayRaster
              frame={result}
              height={project.settings.standard === "PAL" ? 576 : 480}
            />
            <output>
              Physical stream {result.stream} · {result.visiblePixels} visible pixels
              {result.differentPixels !== undefined &&
                ` · ${result.differentPixels} differing pixels on disc`}
            </output>
          </>
        )}
        {error && <p role="alert">{error}</p>}
      </fieldset>
    </details>
  );
}
