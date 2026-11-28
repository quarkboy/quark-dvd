import { useState } from "react";
import { quark } from "../api/quark";

interface Props {
  defaultDir: string;
  onBrowse: (
    title: string,
    mode: "file" | "dir",
    initial: string,
    onPick: (path: string) => void
  ) => void;
}

export function AdvancedVobPanel({ defaultDir, onBrowse }: Props) {
  // Multi-Angle ILVU state
  const [angles, setAngles] = useState<string[]>(["", ""]);
  const [angleOut, setAngleOut] = useState("");
  const [angleBusy, setAngleBusy] = useState(false);
  const [angleMsg, setAngleMsg] = useState("");

  // Button-Over-Video (BOV) state
  const [bovIn, setBovIn] = useState("");
  const [bovOut, setBovOut] = useState("");
  const [startPtm, setStartPtm] = useState(45000);
  const [endPtm, setEndPtm] = useState(450000);
  const [x1, setX1] = useState(100);
  const [y1, setY1] = useState(100);
  const [x2, setX2] = useState(320);
  const [y2, setY2] = useState(160);
  const [bovCmd, setBovCmd] = useState("call_ss_vtsm(3, 1);");
  const [bovBusy, setBovBusy] = useState(false);
  const [bovMsg, setBovMsg] = useState("");

  const runMuxAngles = async () => {
    const valid = angles.map((a) => a.trim()).filter(Boolean);
    if (valid.length < 2) {
      setAngleMsg("Select at least 2 closed-GOP .m2v angle streams.");
      return;
    }
    if (!angleOut.trim()) {
      setAngleMsg("Specify an output .VOB path.");
      return;
    }
    setAngleBusy(true);
    setAngleMsg("");
    try {
      const res = await quark.muxAngles(valid, angleOut.trim());
      setAngleMsg(
        `Muxed ${res.angles}-angle ILVU VOB (${res.sectors} sectors, ${res.nvPacks} NV_PCKs) -> ${res.outputPath}`
      );
    } catch (e) {
      setAngleMsg(`ILVU mux failed: ${String(e)}`);
    } finally {
      setAngleBusy(false);
    }
  };

  const runInjectBov = async () => {
    if (!bovIn.trim() || !bovOut.trim()) {
      setBovMsg("Select both input and output .VOB paths.");
      return;
    }
    setBovBusy(true);
    setBovMsg("");
    try {
      const res = await quark.injectBov({
        inputPath: bovIn.trim(),
        outputPath: bovOut.trim(),
        startPtm,
        endPtm,
        x1,
        y1,
        x2,
        y2,
        command: bovCmd.trim() || "call_ss_vtsm(3, 1);",
      });
      setBovMsg(
        `Injected BOV [${res.startPtm}..${res.endPtm}] into ${res.patchedNvPacks} NV_PCK(s) -> ${res.outputPath}`
      );
    } catch (e) {
      setBovMsg(`BOV injection failed: ${String(e)}`);
    } finally {
      setBovBusy(false);
    }
  };

  return (
    <details className="card" style={{ padding: "8px 12px" }}>
      <summary style={{ cursor: "pointer", fontSize: 12, fontWeight: 600 }}>
        Advanced VOB Mastering (Multi-Angle ILVU &amp; Button-Over-Video)
      </summary>
      <div style={{ display: "grid", gap: 14, marginTop: 10 }}>
        {/* Multi-Angle ILVU */}
        <div style={{ display: "grid", gap: 6 }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
            <strong style={{ fontSize: 12 }}>Multi-Angle ILVU Muxer (2–9 Angles)</strong>
            <div style={{ display: "flex", gap: 6 }}>
              <button
                type="button"
                disabled={angles.length >= 9}
                onClick={() => setAngles((prev) => [...prev, ""])}
              >
                + Add Angle
              </button>
              {angles.length > 2 && (
                <button type="button" onClick={() => setAngles((prev) => prev.slice(0, -1))}>
                  Remove Last
                </button>
              )}
            </div>
          </div>
          {angles.map((p, idx) => (
            <div key={idx} style={{ display: "flex", gap: 6 }}>
              <input
                className="mono"
                title={`Closed-GOP MPEG-2 video stream (.m2v) for camera angle ${idx + 1} (all angles must match length and GOP structure)`}
                style={{ flex: 1 }}
                value={p}
                placeholder={`Angle ${idx + 1} closed-GOP .m2v path`}
                onChange={(e) =>
                  setAngles((prev) => prev.map((v, i) => (i === idx ? e.target.value : v)))
                }
              />
              <button
                type="button"
                onClick={() =>
                  onBrowse(`Select Angle ${idx + 1} (.m2v)`, "file", p || defaultDir, (picked) =>
                    setAngles((prev) => prev.map((v, i) => (i === idx ? picked : v)))
                  )
                }
              >
                Browse…
              </button>
            </div>
          ))}
          <div style={{ display: "flex", gap: 6 }}>
            <input
              className="mono"
              title="Output path for the interleaved multi-angle .VOB file"
              style={{ flex: 1 }}
              value={angleOut}
              placeholder="Output interleaved .VOB path"
              onChange={(e) => setAngleOut(e.target.value)}
            />
            <button
              type="button"
              onClick={() =>
                onBrowse("Output Multi-Angle VOB", "file", angleOut || defaultDir, setAngleOut)
              }
            >
              Output…
            </button>
            <button
              type="button"
              className="primary"
              disabled={angleBusy}
              onClick={() => void runMuxAngles()}
            >
              {angleBusy ? "Muxing…" : "Mux Angles"}
            </button>
          </div>
          {angleMsg && (
            <div className="mono" style={{ fontSize: 11, color: "var(--muted)" }}>
              {angleMsg}
            </div>
          )}
        </div>

        {/* Button-Over-Video (BOV) */}
        <div
          style={{
            display: "grid",
            gap: 6,
            paddingTop: 10,
            borderTop: "1px solid var(--border)",
          }}
        >
          <strong style={{ fontSize: 12 }}>Button-Over-Video (BOV) Injector</strong>
          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 6 }}>
            <div style={{ display: "flex", gap: 6 }}>
              <input
                className="mono"
                title="Existing title .VOB file to inject a Button-Over-Video highlight into"
                style={{ flex: 1 }}
                value={bovIn}
                placeholder="Input title .VOB"
                onChange={(e) => setBovIn(e.target.value)}
              />
              <button
                type="button"
                onClick={() => onBrowse("Select Input VOB", "file", bovIn || defaultDir, setBovIn)}
              >
                In…
              </button>
            </div>
            <div style={{ display: "flex", gap: 6 }}>
              <input
                className="mono"
                title="Destination .VOB path with the injected Button-Over-Video highlight"
                style={{ flex: 1 }}
                value={bovOut}
                placeholder="Output BOV .VOB"
                onChange={(e) => setBovOut(e.target.value)}
              />
              <button
                type="button"
                onClick={() => onBrowse("Output BOV VOB", "file", bovOut || defaultDir, setBovOut)}
              >
                Out…
              </button>
            </div>
          </div>
          <div
            className="mono"
            style={{ display: "grid", gridTemplateColumns: "repeat(6, 1fr)", gap: 6, fontSize: 11 }}
          >
            <label>
              Start PTM
              <input
                type="number"
                title="Start time of the clickable button in 90 kHz DVD clock ticks (90,000 = 1 second)"
                style={{ width: "100%" }}
                value={startPtm}
                onChange={(e) => setStartPtm(Number(e.target.value) || 0)}
              />
            </label>
            <label>
              End PTM
              <input
                type="number"
                title="End time of the clickable button in 90 kHz DVD clock ticks"
                style={{ width: "100%" }}
                value={endPtm}
                onChange={(e) => setEndPtm(Number(e.target.value) || 0)}
              />
            </label>
            <label>
              X1
              <input
                type="number"
                title="Left edge of the button rectangle in pixels"
                style={{ width: "100%" }}
                value={x1}
                onChange={(e) => setX1(Number(e.target.value) || 0)}
              />
            </label>
            <label>
              Y1
              <input
                type="number"
                title="Top edge of the button rectangle in pixels"
                style={{ width: "100%" }}
                value={y1}
                onChange={(e) => setY1(Number(e.target.value) || 0)}
              />
            </label>
            <label>
              X2
              <input
                type="number"
                title="Right edge of the button rectangle in pixels"
                style={{ width: "100%" }}
                value={x2}
                onChange={(e) => setX2(Number(e.target.value) || 0)}
              />
            </label>
            <label>
              Y2
              <input
                type="number"
                title="Bottom edge of the button rectangle in pixels"
                style={{ width: "100%" }}
                value={y2}
                onChange={(e) => setY2(Number(e.target.value) || 0)}
              />
            </label>
          </div>
          <div style={{ display: "flex", gap: 6 }}>
            <input
              className="mono"
              title="DVD-Script (.qvm) command executed when the viewer presses OK while the button is active"
              style={{ flex: 1 }}
              value={bovCmd}
              placeholder="QVM button command (e.g. call_ss_vtsm(3, 1);)"
              onChange={(e) => setBovCmd(e.target.value)}
            />
            <button
              type="button"
              className="primary"
              disabled={bovBusy}
              onClick={() => void runInjectBov()}
            >
              {bovBusy ? "Injecting…" : "Inject BOV"}
            </button>
          </div>
          {bovMsg && (
            <div className="mono" style={{ fontSize: 11, color: "var(--muted)" }}>
              {bovMsg}
            </div>
          )}
        </div>
      </div>
    </details>
  );
}
