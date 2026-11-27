import { useState } from "react";
import type { QuarkProject } from "../api/types";
import { callBridge } from "../api/tauriClient";
import { OverlayRaster, type ProofFrame } from "./OverlayRaster";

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
  const [ms, setMs] = useState(start);
  const [disc, setDisc] = useState("");
  const [result, setResult] = useState<ProofFrame>();
  const [error, setError] = useState("");
  const [busy, setBusy] = useState(false);
  async function proof() {
    setBusy(true);
    setResult(undefined);
    setError("");
    try {
      setResult(
        await callBridge<ProofFrame>("title_overlay_proof", {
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
              min={0}
              value={ms}
              onChange={(e) => {
                setMs(+e.target.value);
                setResult(undefined);
              }}
            />
          </label>
          <label>
            Compare with disc
            <input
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
