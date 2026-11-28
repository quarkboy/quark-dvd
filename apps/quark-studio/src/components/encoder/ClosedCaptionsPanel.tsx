import { useState } from "react";
import { extractLine21Cc, injectLine21Cc, type ProjectAsset } from "../../api/quark";

interface ClosedCaptionsPanelProps {
  existingAssets: ProjectAsset[];
  onBrowse: (
    title: string,
    mode: "any" | "dir" | "file",
    initialPath: string,
    onPick: (path: string) => void
  ) => void;
  onAddVideo: (output: { outputPath: string; totalBytes: number }, notes: string) => Promise<void>;
  onStatus?: (msg: string) => void;
}

export function ClosedCaptionsPanel({
  existingAssets,
  onBrowse,
  onAddVideo,
  onStatus,
}: ClosedCaptionsPanelProps) {
  const [ccM2vPath, setCcM2vPath] = useState("./output.m2v");
  const [ccSccPath, setCcSccPath] = useState("./captions.scc");
  const [ccOutPath, setCcOutPath] = useState("./output_cc.m2v");
  const [ccBusy, setCcBusy] = useState(false);
  const [captioned, setCaptioned] = useState<{ outputPath: string; totalBytes: number } | null>(
    null
  );
  const [ccStatus, setCcStatus] = useState("");

  return (
    <div className="card" style={{ display: "grid", gap: 10 }}>
      <div>
        <h3 style={{ margin: 0 }}>Line-21 Closed Captions Tool (Lossless .m2v ↔ .scc)</h3>
        <div className="mono" style={{ fontSize: 11, color: "var(--muted)", marginTop: 2 }}>
          Inject or extract DVD-Video EIA-608 GOP user_data (0x000001B2) on any existing .m2v
          without re-encoding.
        </div>
      </div>

      <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: 8 }}>
        <label style={{ display: "grid", gap: 4, fontSize: 11 }}>
          <span style={{ color: "var(--muted)" }}>MPEG-2 Video (.m2v)</span>
          <div style={{ display: "flex", gap: 4 }}>
            <input
              className="mono"
              style={{ flex: 1, fontSize: 11 }}
              title="Existing MPEG-2 .m2v video file to inject closed captions into or extract them from"
              value={ccM2vPath}
              onChange={(e) => setCcM2vPath(e.target.value)}
            />
            <button
              className="secondary"
              style={{ padding: "3px 7px", fontSize: 11 }}
              onClick={() => onBrowse("Select .m2v", "file", ccM2vPath, setCcM2vPath)}
            >
              …
            </button>
          </div>
        </label>
        <label style={{ display: "grid", gap: 4, fontSize: 11 }}>
          <span style={{ color: "var(--muted)" }}>Captions (.scc)</span>
          <div style={{ display: "flex", gap: 4 }}>
            <input
              className="mono"
              style={{ flex: 1, fontSize: 11 }}
              title="Scenarist Closed Caption (.scc) file to inject or write when extracting"
              value={ccSccPath}
              onChange={(e) => setCcSccPath(e.target.value)}
            />
            <button
              className="secondary"
              style={{ padding: "3px 7px", fontSize: 11 }}
              onClick={() => onBrowse("Select .scc", "file", ccSccPath, setCcSccPath)}
            >
              …
            </button>
          </div>
        </label>
        <label style={{ display: "grid", gap: 4, fontSize: 11 }}>
          <span style={{ color: "var(--muted)" }}>Output .m2v (for Inject)</span>
          <input
            className="mono"
            style={{ fontSize: 11 }}
            title="Destination .m2v file created when injecting closed captions (original video is not overwritten)"
            value={ccOutPath}
            onChange={(e) => setCcOutPath(e.target.value)}
          />
        </label>
      </div>

      <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
        <button
          className="secondary"
          disabled={ccBusy || !ccM2vPath.trim() || !ccSccPath.trim() || !ccOutPath.trim()}
          onClick={async () => {
            setCaptioned(null);
            setCcBusy(true);
            setCcStatus("");
            try {
              const res = await injectLine21Cc(
                ccM2vPath.trim(),
                ccSccPath.trim(),
                ccOutPath.trim()
              );
              setCaptioned(res);
              setCcStatus(`Injected ${res.captionPairs} caption frame pairs → ${res.outputPath}`);
              onStatus?.(`Injected Line-21 CC into ${res.outputPath}`);
            } catch (e) {
              setCcStatus(`Inject failed: ${String(e)}`);
            } finally {
              setCcBusy(false);
            }
          }}
        >
          Inject .scc → .m2v
        </button>
        <button
          className="secondary"
          disabled={ccBusy || !ccM2vPath.trim() || !ccSccPath.trim()}
          onClick={async () => {
            setCaptioned(null);
            setCcBusy(true);
            setCcStatus("");
            try {
              const res = await extractLine21Cc(ccM2vPath.trim(), ccSccPath.trim());
              setCcStatus(
                `Extracted Line-21 CC (F1=${res.field1}, F2=${res.field2}) → ${res.outputPath}`
              );
              onStatus?.(`Extracted Line-21 CC to ${res.outputPath}`);
            } catch (e) {
              setCcStatus(`Extract failed: ${String(e)}`);
            } finally {
              setCcBusy(false);
            }
          }}
        >
          Extract .m2v → .scc
        </button>
        {captioned && (
          <button
            disabled={existingAssets.some((a) => a.path === captioned.outputPath)}
            onClick={() => void onAddVideo(captioned, "Line-21 captioned MPEG-2 video")}
          >
            Add captioned video to Asset Library
          </button>
        )}
        {ccStatus && (
          <span className="mono" style={{ fontSize: 11, color: "var(--text-dim)" }}>
            {ccStatus}
          </span>
        )}
      </div>
    </div>
  );
}
