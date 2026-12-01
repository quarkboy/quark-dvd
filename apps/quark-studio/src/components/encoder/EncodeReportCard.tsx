import type { Mpeg2EncodeReport } from "../../api/quark";

interface EncodeReportCardProps {
  report: Mpeg2EncodeReport;
  addedToAssets: boolean;
  onAddToAssets?: () => void;
}

export function EncodeReportCard({ report, addedToAssets, onAddToAssets }: EncodeReportCardProps) {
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
          <h3 style={{ margin: 0 }}>Encode Report &amp; VBV Compliance</h3>
          <div className="mono" style={{ fontSize: 11, color: "var(--muted)", marginTop: 2 }}>
            {report.outputPath} · {(report.totalBytes / (1024 * 1024)).toFixed(2)} MiB ·{" "}
            {report.framesEncoded.toLocaleString()} frames (I={report.iFrames}, P={report.pFrames},
            B={report.bFrames}, cuts={report.sceneCuts})
          </div>
        </div>
        <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
          <span className={`badge ${report.vbvUnderflows === 0 ? "ok" : "err"}`}>
            VBV: {report.vbvUnderflows} underflow(s) · {report.vbvReencodes} re-encode(s)
          </span>
          {onAddToAssets && (
            <button
              className="primary"
              style={{ fontSize: 11.5 }}
              disabled={addedToAssets}
              onClick={onAddToAssets}
            >
              {addedToAssets ? "Added to Asset Library ✓" : "+ Add to Asset Library"}
            </button>
          )}
        </div>
      </div>

      <div
        className="mono"
        style={{
          display: "grid",
          gridTemplateColumns: "repeat(5, minmax(110px, 1fr))",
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
          <div style={{ color: "var(--muted)", fontSize: 10 }}>AVG BITRATE</div>
          <div style={{ fontSize: 15, fontWeight: 700, color: "var(--accent)", marginTop: 2 }}>
            {report.avgBitrateMbps.toFixed(2)}{" "}
            <span style={{ fontSize: 11, fontWeight: 400 }}>Mbps</span>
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
          <div style={{ color: "var(--muted)", fontSize: 10 }}>PEAK 1s BITRATE</div>
          <div
            style={{
              fontSize: 15,
              fontWeight: 700,
              color: report.peak1sBitrateMbps > 9.8 ? "var(--err)" : "var(--ok)",
              marginTop: 2,
            }}
          >
            {report.peak1sBitrateMbps.toFixed(2)}{" "}
            <span style={{ fontSize: 11, fontWeight: 400 }}>/ 9.80</span>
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
          <div style={{ color: "var(--muted)", fontSize: 10 }}>AVG Q-SCALE</div>
          <div style={{ fontSize: 15, fontWeight: 700, marginTop: 2 }}>
            {report.avgQScale.toFixed(2)}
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
          <div style={{ color: "var(--muted)", fontSize: 10 }}>AVG Y-PSNR</div>
          <div style={{ fontSize: 15, fontWeight: 700, color: "var(--ok)", marginTop: 2 }}>
            {report.avgPsnrY.toFixed(2)} <span style={{ fontSize: 11, fontWeight: 400 }}>dB</span>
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
          <div style={{ color: "var(--muted)", fontSize: 10 }}>SPEED / WALL</div>
          <div style={{ fontSize: 15, fontWeight: 700, color: "var(--purple)", marginTop: 2 }}>
            {report.fps.toFixed(1)}{" "}
            <span style={{ fontSize: 11, fontWeight: 400 }}>
              fps ({(report.elapsedMs / 1000).toFixed(2)}s)
            </span>
          </div>
        </div>
      </div>

      {report.profile && (
        <div
          className="mono"
          style={{
            padding: 10,
            background: "var(--bg-0)",
            borderRadius: 6,
            border: "1px solid var(--border)",
            fontSize: 11,
            display: "grid",
            gap: 6,
          }}
        >
          <div style={{ color: "var(--text)", fontWeight: 600 }}>Stage Profiler Breakdown</div>
          <div style={{ color: "var(--text-dim)" }}>
            Wall: Pass 1 <strong>{report.profile.pass1WallMs.toFixed(0)} ms</strong> · Pass 2{" "}
            <strong>{report.profile.pass2WallMs.toFixed(0)} ms</strong> · Y4M I/O{" "}
            <strong>{report.profile.ioReadWallMs.toFixed(0)} ms</strong> · AutoVLC{" "}
            <strong>{report.profile.autovlcWallMs.toFixed(0)} ms</strong> · VBV Re-encode{" "}
            <strong>{report.profile.vbvReencodeWallMs.toFixed(0)} ms</strong>
          </div>
          <div style={{ color: "var(--muted)" }}>
            Pass 2 Worker CPU: Quant+DCT{" "}
            <strong>{report.profile.quantDctCpuMs.toFixed(0)} ms</strong> (Trellis{" "}
            {report.profile.trellisCpuMs.toFixed(0)} ms) · ME{" "}
            <strong>{report.profile.meCpuMs.toFixed(0)} ms</strong> · RDO{" "}
            <strong>{report.profile.rdoCpuMs.toFixed(0)} ms</strong> · MC{" "}
            <strong>{report.profile.mcFetchCpuMs.toFixed(0)} ms</strong> · VLC{" "}
            <strong>{report.profile.vlcWriteCpuMs.toFixed(0)} ms</strong>
          </div>
        </div>
      )}
    </div>
  );
}
