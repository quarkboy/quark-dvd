import { useEffect, useState } from "react";
import { PstdAnalysis, VerifyReport, type VerifyRuleMeta, quark, verifyDisc } from "../api/quark";

function PlaybackAnalysisGraphs({ analysis }: { analysis: PstdAnalysis }) {
  const [hoverIdx, setHoverIdx] = useState<number | null>(null);
  const [selected, setSelected] = useState("");
  const timelines = analysis.timelines ?? [];
  const timeline =
    timelines.find((t) => t.label === selected) ??
    timelines.reduce<(typeof timelines)[number] | undefined>(
      (best, t) => (!best || t.packs > best.packs ? t : best),
      undefined
    );
  const samples = timeline?.samples ?? analysis.samples;
  const w = 640;
  const h = 155;
  const padL = 42;
  const padR = 14;
  const padT = 14;
  const padB = 22;
  const plotW = w - padL - padR;
  const plotH = h - padT - padB;

  const maxTime = samples.length > 1 ? Math.max(samples[samples.length - 1].timeSec, 0.1) : 1;
  const maxMbps = Math.max(11.5, analysis.peakMuxMbps * 1.12);
  const maxBufPct = Math.max(
    110,
    ...samples.map((s) => Math.max(s.videoBufPct, s.audioBufPct, s.spuBufPct))
  );

  const xOf = (t: number) => padL + (t / maxTime) * plotW;
  const yMbps = (v: number) => padT + plotH - (Math.min(v, maxMbps) / maxMbps) * plotH;
  const yPct = (v: number) => padT + plotH - (Math.min(v, maxBufPct) / maxBufPct) * plotH;

  const polyline = (pts: Array<[number, number]>) =>
    pts.map(([x, y]) => `${x.toFixed(1)},${y.toFixed(1)}`).join(" ");

  const muxPts = samples.map((s): [number, number] => [xOf(s.timeSec), yMbps(s.muxMbps)]);
  const vidMbpsPts = samples.map((s): [number, number] => [xOf(s.timeSec), yMbps(s.videoMbps)]);
  const vidBufPts = samples.map((s): [number, number] => [xOf(s.timeSec), yPct(s.videoBufPct)]);
  const audBufPts = samples.map((s): [number, number] => [xOf(s.timeSec), yPct(s.audioBufPct)]);
  const spuBufPts = samples.map((s): [number, number] => [xOf(s.timeSec), yPct(s.spuBufPct)]);

  const hovered = hoverIdx !== null && samples[hoverIdx] ? samples[hoverIdx] : null;
  const vidPeakPct = ((analysis.peakVideoBufBytes / (232 * 1024)) * 100).toFixed(1);
  const audPeakPct = ((analysis.peakAudioBufBytes / (4 * 1024)) * 100).toFixed(1);
  const spuPeakPct = ((analysis.peakSpuBufBytes / 53_248) * 100).toFixed(1);

  return (
    <div className="card" style={{ display: "grid", gap: 12 }}>
      <div
        style={{
          display: "flex",
          justifyContent: "space-between",
          alignItems: "center",
          flexWrap: "wrap",
          gap: 8,
        }}
      >
        <div>
          <h3 style={{ margin: 0 }}>Hardware Playback P-STD Buffer &amp; Bitrate Analysis</h3>
          <div className="mono" style={{ color: "var(--muted)", fontSize: 11, marginTop: 2 }}>
            Simulated against DVD-Video Book Part 3 P-STD limits (232 KiB Video · 4 KiB Audio · 52
            KiB SPU · 10.08 Mbps Mux)
          </div>
        </div>
        <span
          className={`badge ${analysis.underflowCount === 0 && analysis.overflowCount === 0 && analysis.peakMuxMbps <= 10.08 ? "ok" : "err"}`}
        >
          {analysis.underflowCount} Underflow(s) · {analysis.overflowCount} Overflow(s)
        </span>
      </div>

      {/* KPI Strip */}
      <div
        className="mono"
        style={{
          display: "grid",
          gridTemplateColumns: "repeat(4, minmax(120px, 1fr))",
          gap: 8,
          fontSize: 12,
        }}
      >
        <div
          style={{
            padding: "8px 10px",
            background: "var(--bg-0)",
            borderRadius: 6,
            border: "1px solid var(--border)",
          }}
        >
          <div style={{ color: "var(--muted)", fontSize: 10.5 }}>PEAK 1s MUX BITRATE</div>
          <div
            style={{
              fontSize: 15,
              fontWeight: 700,
              color: analysis.peakMuxMbps > 10.08 ? "var(--err)" : "var(--accent)",
              marginTop: 2,
            }}
          >
            {analysis.peakMuxMbps.toFixed(2)}{" "}
            <span style={{ fontSize: 11, fontWeight: 400 }}>/ 10.08 Mbps</span>
          </div>
        </div>
        <div
          style={{
            padding: "8px 10px",
            background: "var(--bg-0)",
            borderRadius: 6,
            border: "1px solid var(--border)",
          }}
        >
          <div style={{ color: "var(--muted)", fontSize: 10.5 }}>PEAK VIDEO P-STD (232 KiB)</div>
          <div
            style={{
              fontSize: 15,
              fontWeight: 700,
              color: Number(vidPeakPct) > 100 ? "var(--err)" : "var(--ok)",
              marginTop: 2,
            }}
          >
            {vidPeakPct}%{" "}
            <span style={{ fontSize: 11, fontWeight: 400 }}>
              ({(analysis.peakVideoBufBytes / 1024).toFixed(1)} KiB)
            </span>
          </div>
        </div>
        <div
          style={{
            padding: "8px 10px",
            background: "var(--bg-0)",
            borderRadius: 6,
            border: "1px solid var(--border)",
          }}
        >
          <div style={{ color: "var(--muted)", fontSize: 10.5 }}>PEAK AUDIO P-STD (4 KiB)</div>
          <div
            style={{
              fontSize: 15,
              fontWeight: 700,
              color: Number(audPeakPct) > 100 ? "var(--err)" : "#f59e0b",
              marginTop: 2,
            }}
          >
            {audPeakPct}%{" "}
            <span style={{ fontSize: 11, fontWeight: 400 }}>({analysis.peakAudioBufBytes} B)</span>
          </div>
        </div>
        <div
          style={{
            padding: "8px 10px",
            background: "var(--bg-0)",
            borderRadius: 6,
            border: "1px solid var(--border)",
          }}
        >
          <div style={{ color: "var(--muted)", fontSize: 10.5 }}>PEAK SPU P-STD (53.2 KB)</div>
          <div
            style={{
              fontSize: 15,
              fontWeight: 700,
              color: Number(spuPeakPct) > 100 ? "var(--err)" : "#c084fc",
              marginTop: 2,
            }}
          >
            {spuPeakPct}%{" "}
            <span style={{ fontSize: 11, fontWeight: 400 }}>
              ({(analysis.peakSpuBufBytes / 1024).toFixed(1)} KB)
            </span>
          </div>
        </div>
      </div>

      {timeline && (
        <label>
          Graphed VOB set
          <select
            title="Select which VOB file set's bitrate and buffer timeline to plot"
            value={timeline.label}
            onChange={(e) => {
              setSelected(e.target.value);
              setHoverIdx(null);
            }}
          >
            {timelines.map((t) => (
              <option key={t.label}>{t.label}</option>
            ))}
          </select>
        </label>
      )}
      {samples.length >= 2 ? (
        <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 12 }}>
          {/* Chart 1: Sliding-Window Bitrate (Mbps) */}
          <div
            style={{
              padding: 10,
              background: "var(--bg-0)",
              borderRadius: 6,
              border: "1px solid var(--border)",
            }}
          >
            <div
              className="mono"
              style={{
                display: "flex",
                justifyContent: "space-between",
                fontSize: 11,
                marginBottom: 6,
              }}
            >
              <strong>1-Second Sliding Bitrate (Mbps)</strong>
              <span style={{ color: "var(--muted)" }}>
                <span style={{ color: "#60a5fa" }}>■</span> Mux ·{" "}
                <span style={{ color: "#22d3ee" }}>■</span> Video ·{" "}
                <span style={{ color: "#ef4444" }}>---</span> 10.08M
              </span>
            </div>
            <svg
              viewBox={`0 0 ${w} ${h}`}
              style={{ width: "100%", height: "auto", display: "block" }}
              onMouseLeave={() => setHoverIdx(null)}
              onMouseMove={(e) => {
                const rect = e.currentTarget.getBoundingClientRect();
                const relX = ((e.clientX - rect.left) / rect.width) * w;
                const frac = Math.max(0, Math.min(1, (relX - padL) / plotW));
                setHoverIdx(Math.round(frac * (samples.length - 1)));
              }}
            >
              {[0, 5, 10.08].map((tick) => (
                <g key={tick}>
                  <line
                    x1={padL}
                    x2={w - padR}
                    y1={yMbps(tick)}
                    y2={yMbps(tick)}
                    stroke={tick > 10 ? "rgba(239,68,68,0.75)" : "rgba(255,255,255,0.08)"}
                    strokeDasharray={tick > 10 ? "5 4" : undefined}
                    strokeWidth={tick > 10 ? 1.5 : 1}
                  />
                  <text
                    x={padL - 5}
                    y={yMbps(tick) + 3}
                    textAnchor="end"
                    fill="#8b95a7"
                    fontSize="9.5"
                    fontFamily="monospace"
                  >
                    {tick === 10.08 ? "10.1" : tick}
                  </text>
                </g>
              ))}
              <polygon
                points={`${padL},${padT + plotH} ${polyline(muxPts)} ${muxPts[muxPts.length - 1][0].toFixed(1)},${padT + plotH}`}
                fill="rgba(96,165,250,0.14)"
              />
              <polyline points={polyline(muxPts)} fill="none" stroke="#60a5fa" strokeWidth="2" />
              <polyline
                points={polyline(vidMbpsPts)}
                fill="none"
                stroke="#22d3ee"
                strokeWidth="1.5"
              />
              {hovered && (
                <line
                  x1={xOf(hovered.timeSec)}
                  x2={xOf(hovered.timeSec)}
                  y1={padT}
                  y2={padT + plotH}
                  stroke="rgba(255,255,255,0.45)"
                  strokeDasharray="3 3"
                />
              )}
              <text x={padL} y={h - 4} fill="#8b95a7" fontSize="9.5" fontFamily="monospace">
                0.0s
              </text>
              <text
                x={w - padR}
                y={h - 4}
                textAnchor="end"
                fill="#8b95a7"
                fontSize="9.5"
                fontFamily="monospace"
              >
                {maxTime.toFixed(1)}s ({(timeline?.packs ?? analysis.totalPacks).toLocaleString()}{" "}
                packs)
              </text>
            </svg>
          </div>

          {/* Chart 2: Hardware P-STD Buffer Occupancy (%) */}
          <div
            style={{
              padding: 10,
              background: "var(--bg-0)",
              borderRadius: 6,
              border: "1px solid var(--border)",
            }}
          >
            <div
              className="mono"
              style={{
                display: "flex",
                justifyContent: "space-between",
                fontSize: 11,
                marginBottom: 6,
              }}
            >
              <strong>P-STD Buffer Occupancy (%)</strong>
              <span style={{ color: "var(--muted)" }}>
                <span style={{ color: "#34d399" }}>■</span> Vid ·{" "}
                <span style={{ color: "#f59e0b" }}>■</span> Aud ·{" "}
                <span style={{ color: "#c084fc" }}>■</span> SPU ·{" "}
                <span style={{ color: "#ef4444" }}>---</span> 100%
              </span>
            </div>
            <svg
              viewBox={`0 0 ${w} ${h}`}
              style={{ width: "100%", height: "auto", display: "block" }}
              onMouseLeave={() => setHoverIdx(null)}
              onMouseMove={(e) => {
                const rect = e.currentTarget.getBoundingClientRect();
                const relX = ((e.clientX - rect.left) / rect.width) * w;
                const frac = Math.max(0, Math.min(1, (relX - padL) / plotW));
                setHoverIdx(Math.round(frac * (samples.length - 1)));
              }}
            >
              {[0, 50, 100].map((tick) => (
                <g key={tick}>
                  <line
                    x1={padL}
                    x2={w - padR}
                    y1={yPct(tick)}
                    y2={yPct(tick)}
                    stroke={tick === 100 ? "rgba(239,68,68,0.75)" : "rgba(255,255,255,0.08)"}
                    strokeDasharray={tick === 100 ? "5 4" : undefined}
                    strokeWidth={tick === 100 ? 1.5 : 1}
                  />
                  <text
                    x={padL - 5}
                    y={yPct(tick) + 3}
                    textAnchor="end"
                    fill="#8b95a7"
                    fontSize="9.5"
                    fontFamily="monospace"
                  >
                    {tick}%
                  </text>
                </g>
              ))}
              <polyline points={polyline(vidBufPts)} fill="none" stroke="#34d399" strokeWidth="2" />
              <polyline
                points={polyline(audBufPts)}
                fill="none"
                stroke="#f59e0b"
                strokeWidth="1.6"
              />
              <polyline
                points={polyline(spuBufPts)}
                fill="none"
                stroke="#c084fc"
                strokeWidth="1.5"
              />
              {hovered && (
                <line
                  x1={xOf(hovered.timeSec)}
                  x2={xOf(hovered.timeSec)}
                  y1={padT}
                  y2={padT + plotH}
                  stroke="rgba(255,255,255,0.45)"
                  strokeDasharray="3 3"
                />
              )}
              <text x={padL} y={h - 4} fill="#8b95a7" fontSize="9.5" fontFamily="monospace">
                0.0s
              </text>
              <text
                x={w - padR}
                y={h - 4}
                textAnchor="end"
                fill="#8b95a7"
                fontSize="9.5"
                fontFamily="monospace"
              >
                {maxTime.toFixed(1)}s
              </text>
            </svg>
          </div>
        </div>
      ) : (
        <div className="mono" style={{ fontSize: 11.5, color: "var(--muted)" }}>
          No VOB pack telemetry sampled for this disc.
        </div>
      )}

      {hovered && (
        <div
          className="mono"
          style={{
            fontSize: 11.5,
            color: "var(--text-dim)",
            padding: "6px 10px",
            background: "var(--panel-alt)",
            borderRadius: 6,
          }}
        >
          <strong>t = {hovered.timeSec.toFixed(2)}s</strong> · Mux{" "}
          <strong>{hovered.muxMbps.toFixed(2)} Mbps</strong> · Video{" "}
          <strong>{hovered.videoMbps.toFixed(2)} Mbps</strong> · Buffers: Video{" "}
          <strong>{hovered.videoBufPct.toFixed(1)}%</strong> · Audio{" "}
          <strong>{hovered.audioBufPct.toFixed(1)}%</strong> · SPU{" "}
          <strong>{hovered.spuBufPct.toFixed(1)}%</strong>
        </div>
      )}
    </div>
  );
}

export function VerifierView({ discPath }: { discPath: string }) {
  const [report, setReport] = useState<VerifyReport | null>(null);
  const [errorMsg, setErrorMsg] = useState<string>("");
  const iso = /\.(iso|img)$/i.test(discPath);
  const [deep, setDeep] = useState(true);
  const [running, setRunning] = useState(false);
  const [filter, setFilter] = useState<"all" | "error" | "warning" | "info">("all");
  const [rules, setRules] = useState<VerifyRuleMeta[]>([]);

  useEffect(() => {
    void quark
      .listVerifyRules()
      .then((list) => setRules(list))
      .catch(() => {});
  }, []);

  const onRun = async () => {
    if (!discPath.trim()) {
      setErrorMsg("Select an .ISO image or VIDEO_TS folder in the top bar first.");
      return;
    }
    setRunning(true);
    setErrorMsg("");
    try {
      setReport(null);
      setReport(await verifyDisc(discPath, deep));
    } catch (e) {
      setErrorMsg(`Verification failed: ${String(e)}`);
    } finally {
      setRunning(false);
    }
  };

  useEffect(() => {
    let cancelled = false;
    setReport(null);
    setErrorMsg("");
    // Only auto-populate preview telemetry in browser-only preview mode when a disc target is selected
    if (typeof window !== "undefined" && !("__TAURI_INTERNALS__" in window) && discPath.trim()) {
      void verifyDisc(discPath)
        .then((r) => {
          if (!cancelled) setReport(r);
        })
        .catch((e) => {
          if (!cancelled) setErrorMsg(`Verification failed: ${String(e)}`);
        });
    }
    return () => {
      cancelled = true;
    };
  }, [discPath]);

  const visible = report
    ? filter === "all"
      ? report.diagnostics
      : report.diagnostics.filter((d) => d.severity === filter)
    : [];

  return (
    <div style={{ display: "grid", gap: 14 }}>
      {errorMsg && <div className="badge err">{errorMsg}</div>}
      <div
        className="card"
        style={{
          display: "flex",
          justifyContent: "space-between",
          alignItems: "center",
          flexWrap: "wrap",
          gap: 10,
        }}
      >
        <div>
          <h3 style={{ margin: 0 }}>DVD-Video Compliance Verifier (quark-verify)</h3>
          <div className="mono" style={{ color: "var(--muted)", fontSize: 11.5, marginTop: 3 }}>
            Target: {discPath}
          </div>
        </div>
        {discPath.trim() && (
          <label>
            Scan{" "}
            <select
              title="Full disc scans every VOB pack for bitrate and buffer issues; Structure checks IFO tables and menu starts quickly"
              disabled={running}
              value={deep ? "full" : "structure"}
              onChange={(e) => {
                setDeep(e.target.value === "full");
                setReport(null);
              }}
            >
              <option value="full">Full disc</option>
              <option value="structure">Structure and cell starts</option>
            </select>
          </label>
        )}
        <button className="primary" disabled={running || !discPath} onClick={onRun}>
          {running ? "Verifying…" : "Verify disc"}
        </button>
      </div>

      {report?.coverage && (
        <div className="card">
          <strong>{report.coverage}</strong> ·{" "}
          {(report.pstdAnalysis?.totalPacks ?? 0).toLocaleString()} VOB packs scanned
        </div>
      )}
      {!!report?.pstdAnalysis?.totalPacks && report.pstdAnalysis && (
        <PlaybackAnalysisGraphs analysis={report.pstdAnalysis} />
      )}

      {report ? (
        <div className="card" style={{ display: "grid", gap: 12 }}>
          <div
            style={{
              display: "flex",
              justifyContent: "space-between",
              alignItems: "center",
              flexWrap: "wrap",
              gap: 8,
            }}
          >
            <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
              <span className={`badge ${report.ok ? "ok" : "err"}`}>
                {report.ok ? "Checks passed" : "Errors found"}
              </span>
              <span className="badge err">{report.errors} Error(s)</span>
              <span className="badge warn">{report.warnings} Warning(s)</span>
            </div>
            <div style={{ display: "flex", gap: 5 }}>
              {(["all", "error", "warning", "info"] as const).map((f) => (
                <button
                  key={f}
                  className={filter === f ? "primary" : "secondary"}
                  style={{ padding: "3px 9px", fontSize: 11 }}
                  onClick={() => setFilter(f)}
                >
                  {f.toUpperCase()}
                </button>
              ))}
            </div>
          </div>

          {report.diagnostics.length === 0 ? (
            <div
              className="mono"
              style={{
                padding: 16,
                background: "var(--ok-soft)",
                border: "1px solid rgba(52, 211, 153, 0.28)",
                borderRadius: 6,
                color: "var(--ok)",
              }}
            >
              No findings in the selected verification checks.
            </div>
          ) : (
            <div className="mono" style={{ display: "grid", gap: 6 }}>
              {visible.map((d, i) => (
                <div
                  key={i}
                  style={{
                    padding: "10px 12px",
                    background: "var(--bg-0)",
                    border: "1px solid var(--border)",
                    borderRadius: 6,
                    borderLeft: `4px solid ${
                      d.severity === "error"
                        ? "var(--err)"
                        : d.severity === "warning"
                          ? "var(--warn)"
                          : "var(--accent)"
                    }`,
                  }}
                >
                  <div style={{ display: "flex", justifyContent: "space-between", gap: 10 }}>
                    <strong>{d.code}</strong>
                    <span style={{ color: "var(--muted)", fontSize: 11 }}>{d.location}</span>
                  </div>
                  <div style={{ color: "var(--text-dim)", marginTop: 4 }}>{d.message}</div>
                </div>
              ))}
            </div>
          )}
        </div>
      ) : (
        <div className="card">
          <p className="mono" style={{ color: "var(--muted)", margin: 0 }}>
            {iso && !deep
              ? "Checks disc structure, IFO tables and menu cell starts."
              : "Checks disc structure and reads every VOB pack for timing and buffer diagnostics."}
          </p>
        </div>
      )}

      {rules.length > 0 && (
        <details className="card" style={{ padding: "10px 14px" }}>
          <summary style={{ cursor: "pointer", fontWeight: 600, fontSize: 12.5 }}>
            DVD-Video Compliance Rule Reference ({rules.length} rules)
          </summary>
          <div style={{ display: "grid", gap: 6, marginTop: 10, fontSize: 11.5 }}>
            {rules.map((r) => (
              <div
                key={r.code}
                className="mono"
                style={{
                  display: "grid",
                  gridTemplateColumns: "130px 1fr auto",
                  gap: 10,
                  padding: "4px 6px",
                  borderBottom: "1px solid var(--border)",
                }}
              >
                <strong>{r.code}</strong>
                <span style={{ color: "var(--text-dim)" }}>{r.title}</span>
                <span style={{ color: "var(--muted)", fontSize: 10.5 }}>{r.specRef}</span>
              </div>
            ))}
          </div>
        </details>
      )}
    </div>
  );
}
