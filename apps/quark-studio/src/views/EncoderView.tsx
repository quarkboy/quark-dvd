import { useEffect, useState } from "react";
import {
  DEFAULT_VIDEO_FILTERS,
  EncodeRateZone,
  EncoderToolsStatus,
  Mpeg2EncodeReport,
  Mpeg2EncodeRequest,
  ProjectAsset,
  QuantMatrixPresetDef,
  QuarkProject,
  VideoFilterConfig,
  detectEncoderTools,
  encodeMpeg2Video,
  extractLine21Cc,
  getQuantMatrixPresets,
  injectLine21Cc,
  probeAsset,
} from "../api/quark";

interface Props {
  project: QuarkProject;
  onChangeProject: (next: QuarkProject) => void;
  onBrowse: (
    title: string,
    mode: "any" | "dir" | "file",
    initialPath: string,
    onPick: (path: string) => void
  ) => void;
  onStatus?: (msg: string) => void;
}

import {
  FALLBACK_INTRA_QM as DEFAULT_INTRA,
  FALLBACK_NON_INTRA_QM as DEFAULT_NON_INTRA,
} from "../domain/quantMatrices";

function parseFrameList(text: string): number[] {
  return text
    .split(/[\s,;]+/)
    .map((s) => s.trim())
    .filter(Boolean)
    .map((s) => Number.parseInt(s, 10))
    .filter((n) => Number.isFinite(n) && n >= 0);
}

function parseMatrix64(text: string, lockDc8: boolean): number[] | null {
  const nums = text
    .split(/[\s,;]+/)
    .map((s) => s.trim())
    .filter(Boolean)
    .map((s) => Number.parseInt(s, 10))
    .filter((n) => Number.isFinite(n));
  if (nums.length !== 64) return null;
  const clamped = nums.map((v) => Math.max(1, Math.min(255, v)));
  if (lockDc8) clamped[0] = 8;
  return clamped;
}

function MatrixGrid({
  title,
  subtitle,
  values,
  editable,
  lockFirstTo8,
  onChange,
}: {
  title: string;
  subtitle: string;
  values: number[];
  editable: boolean;
  lockFirstTo8: boolean;
  onChange: (next: number[]) => void;
}) {
  const [pasteOpen, setPasteOpen] = useState(false);
  const [pasteText, setPasteText] = useState("");
  const [pasteErr, setPasteErr] = useState("");

  const maxVal = Math.max(32, ...values);

  const handleCell = (idx: number, raw: string) => {
    const parsed = Number.parseInt(raw, 10);
    const val = Number.isFinite(parsed) ? Math.max(1, Math.min(255, parsed)) : 1;
    const next = [...values];
    next[idx] = lockFirstTo8 && idx === 0 ? 8 : val;
    onChange(next);
  };

  const applyPaste = () => {
    const parsed = parseMatrix64(pasteText, lockFirstTo8);
    if (!parsed) {
      setPasteErr("Expected exactly 64 integers (whitespace or comma separated).");
      return;
    }
    onChange(parsed);
    setPasteOpen(false);
    setPasteErr("");
    setPasteText("");
  };

  return (
    <div
      style={{
        padding: 10,
        background: "var(--bg-0)",
        borderRadius: 6,
        border: "1px solid var(--border)",
        display: "grid",
        gap: 8,
      }}
    >
      <div
        style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6 }}
      >
        <div>
          <div style={{ fontWeight: 600, fontSize: 12 }}>{title}</div>
          <div className="mono" style={{ fontSize: 10.5, color: "var(--muted)" }}>
            {subtitle}
          </div>
        </div>
        {editable && (
          <button
            className="secondary"
            style={{ padding: "3px 7px", fontSize: 11 }}
            onClick={() => {
              setPasteOpen((o) => !o);
              setPasteErr("");
            }}
          >
            {pasteOpen ? "Close" : "Paste 64…"}
          </button>
        )}
      </div>

      {pasteOpen && editable && (
        <div style={{ display: "grid", gap: 6 }}>
          <textarea
            rows={3}
            className="mono"
            style={{ fontSize: 11 }}
            placeholder="Paste 64 integers (raster order, space/newline/comma separated)…"
            value={pasteText}
            onChange={(e) => setPasteText(e.target.value)}
          />
          {pasteErr && <div style={{ fontSize: 11, color: "var(--err)" }}>{pasteErr}</div>}
          <div style={{ display: "flex", gap: 6 }}>
            <button
              className="primary"
              style={{ padding: "4px 9px", fontSize: 11 }}
              onClick={applyPaste}
            >
              Apply Matrix
            </button>
          </div>
        </div>
      )}

      <div
        style={{
          display: "grid",
          gridTemplateColumns: "repeat(8, minmax(0, 1fr))",
          gap: 3,
        }}
      >
        {values.slice(0, 64).map((val, idx) => {
          const locked = lockFirstTo8 && idx === 0;
          const intensity = Math.min(1, val / maxVal);
          const bg = locked
            ? "rgba(79, 134, 255, 0.22)"
            : `rgba(79, 134, 255, ${(0.04 + intensity * 0.22).toFixed(3)})`;
          return editable && !locked ? (
            <input
              key={idx}
              type="number"
              min={1}
              max={255}
              value={val}
              onChange={(e) => handleCell(idx, e.target.value)}
              className="mono"
              style={{
                width: "100%",
                padding: "3px 2px",
                textAlign: "center",
                fontSize: 11,
                background: bg,
                border: "1px solid var(--border)",
                borderRadius: 4,
              }}
            />
          ) : (
            <div
              key={idx}
              className="mono"
              title={
                locked
                  ? "Intra DC [0,0] is fixed to 8 by ISO/IEC 13818-2"
                  : `Entry [${Math.floor(idx / 8)},${idx % 8}] = ${val}`
              }
              style={{
                padding: "4px 2px",
                textAlign: "center",
                fontSize: 11,
                background: bg,
                border: "1px solid var(--border)",
                borderRadius: 4,
                color: locked ? "var(--accent)" : "var(--text)",
                fontWeight: locked ? 700 : 500,
              }}
            >
              {val}
            </div>
          );
        })}
      </div>
    </div>
  );
}

export function EncoderView({ project, onChangeProject, onBrowse, onStatus }: Props) {
  const [presets, setPresets] = useState<QuantMatrixPresetDef[]>([]);
  const [tools, setTools] = useState<EncoderToolsStatus | null>(null);
  const [setupOpen, setSetupOpen] = useState(false);
  const [customFfmpegPath, setCustomFfmpegPath] = useState("");
  const [customVspipePath, setCustomVspipePath] = useState("");
  const [inputPath, setInputPath] = useState("./input.mp4");
  const [outputPath, setOutputPath] = useState("./output.m2v");
  const [sccPath, setSccPath] = useState("");
  const [ccM2vPath, setCcM2vPath] = useState("./output.m2v");
  const [ccSccPath, setCcSccPath] = useState("./captions.scc");
  const [ccOutPath, setCcOutPath] = useState("./output_cc.m2v");
  const [ccBusy, setCcBusy] = useState(false);
  const [captioned, setCaptioned] = useState<{ outputPath: string; totalBytes: number } | null>(
    null
  );
  const [ccStatus, setCcStatus] = useState("");
  const [scaleMode, setScaleMode] = useState<"stretch" | "letterbox" | "crop">("stretch");
  const [bt709ToBt601, setBt709ToBt601] = useState(true);

  // Core encoding options
  const [standard, setStandard] = useState<"ntsc" | "pal" | "film">(
    project.settings.standard === "PAL" ? "pal" : "film"
  );
  const [aspect, setAspect] = useState<"16:9" | "4:3">(project.settings.aspect);
  const [targetBitrateKbps, setTargetBitrateKbps] = useState(4000);
  const [strictBuffer, setStrictBuffer] = useState(false);
  const [muxReserveKbps, setMuxReserveKbps] = useState(1500);
  const [maxBitrateKbps, setMaxBitrateKbps] = useState(8500);
  const [gopSize, setGopSize] = useState(12);
  const [bFrames, setBFrames] = useState(2);
  const [closedGop, setClosedGop] = useState(true);
  const [tune, setTune] = useState<"standard" | "anime">("standard");
  const [interlace, setInterlace] = useState<"progressive" | "tff" | "bff">("progressive");
  const [matrixPreset, setMatrixPreset] = useState("hc-mpeg");
  const [useCustomMatrix, setUseCustomMatrix] = useState(false);
  const [customIntra, setCustomIntra] = useState<number[]>([...DEFAULT_INTRA]);
  const [customNonIntra, setCustomNonIntra] = useState<number[]>([...DEFAULT_NON_INTRA]);
  const [aqStrength, setAqStrength] = useState(0.75);
  const [twoPass, setTwoPass] = useState(true);
  const [trellis, setTrellis] = useState(true);
  const [intraVlc, setIntraVlc] = useState<"auto" | "b14" | "b15">("auto");
  const [adaptiveBFrames, setAdaptiveBFrames] = useState(true);
  const [adaptiveMatrix, setAdaptiveMatrix] = useState(true);
  const [intraDcPrecision, setIntraDcPrecision] = useState<0 | 1 | 2>(2);
  const [sceneChangeThreshold, setSceneChangeThreshold] = useState(0.35);
  const [searchRange, setSearchRange] = useState(16);
  const [chapterText, setChapterText] = useState("");
  const [zones, setZones] = useState<EncodeRateZone[]>([]);
  const [profile, setProfile] = useState(true);
  const [filters, setFilters] = useState<VideoFilterConfig>({ ...DEFAULT_VIDEO_FILTERS });

  const [encoding, setEncoding] = useState(false);
  const [errorMsg, setErrorMsg] = useState("");
  const [report, setReport] = useState<Mpeg2EncodeReport | null>(null);
  const [addedToAssets, setAddedToAssets] = useState(false);

  const refreshTools = (ff = customFfmpegPath, vs = customVspipePath) => {
    void detectEncoderTools(ff, vs)
      .then(setTools)
      .catch((e) => setErrorMsg(`Tool detection failed: ${String(e)}`));
  };

  useEffect(() => {
    void getQuantMatrixPresets()
      .then((list) => {
        setPresets(list);
        const def = list.find((p) => p.id === "hc-mpeg" || p.id === "hcmpeg") ?? list[0];
        if (def) {
          setCustomIntra([...def.intra]);
          setCustomNonIntra([...def.nonIntra]);
        }
      })
      .catch((e) => setErrorMsg(`Failed to load quant presets: ${String(e)}`));
    void detectEncoderTools()
      .then(setTools)
      .catch((e) => setErrorMsg(`Tool detection failed: ${String(e)}`));
  }, []);

  const activePresetDef = presets.find((p) => p.id === matrixPreset);
  const displayedIntra = useCustomMatrix ? customIntra : (activePresetDef?.intra ?? customIntra);
  const displayedNonIntra = useCustomMatrix
    ? customNonIntra
    : (activePresetDef?.nonIntra ?? customNonIntra);

  const syncCustomFromPreset = (presetId: string) => {
    const found = presets.find((p) => p.id === presetId);
    if (found) {
      setCustomIntra([...found.intra]);
      setCustomNonIntra([...found.nonIntra]);
    }
  };

  const applyQuickProfile = (kind: "standard" | "anime" | "film_hq" | "compact") => {
    setUseCustomMatrix(false);
    if (kind === "standard") {
      setTune("standard");
      setMatrixPreset("hc-mpeg");
      setTargetBitrateKbps(4500);
      setMaxBitrateKbps(8500);
      setAqStrength(0.75);
      setSceneChangeThreshold(0.35);
      setTwoPass(true);
      setTrellis(true);
      setAdaptiveBFrames(true);
      setAdaptiveMatrix(true);
      syncCustomFromPreset("hc-mpeg");
    } else if (kind === "anime") {
      setTune("anime");
      setMatrixPreset("anime");
      setTargetBitrateKbps(3500);
      setMaxBitrateKbps(8500);
      setAqStrength(1.15);
      setSceneChangeThreshold(0.24);
      setTwoPass(true);
      setTrellis(true);
      setAdaptiveBFrames(true);
      setAdaptiveMatrix(true);
      syncCustomFromPreset("anime");
    } else if (kind === "film_hq") {
      setStandard("film");
      setTune("standard");
      setMatrixPreset("fox1");
      setTargetBitrateKbps(6800);
      setMaxBitrateKbps(9200);
      setAqStrength(0.65);
      setSceneChangeThreshold(0.35);
      setTwoPass(true);
      setTrellis(true);
      setAdaptiveBFrames(true);
      setAdaptiveMatrix(true);
      syncCustomFromPreset("fox1");
    } else {
      setTune("standard");
      setMatrixPreset("qlb");
      setTargetBitrateKbps(2000);
      setMaxBitrateKbps(7500);
      setAqStrength(0.85);
      setSceneChangeThreshold(0.35);
      setTwoPass(true);
      setTrellis(true);
      setAdaptiveBFrames(true);
      setAdaptiveMatrix(true);
      syncCustomFromPreset("qlb");
    }
  };

  const handleEncode = async () => {
    setReport(null);
    setEncoding(true);
    setErrorMsg("");
    setAddedToAssets(false);
    onStatus?.(`Encoding ${inputPath} → ${outputPath}…`);
    try {
      const req: Mpeg2EncodeRequest = {
        inputPath: inputPath.trim(),
        outputPath: outputPath.trim(),
        standard,
        aspect,
        targetBitrateKbps,
        maxBitrateKbps,
        strictMuxReserveKbps: strictBuffer ? muxReserveKbps : undefined,
        gopSize,
        bFrames,
        closedGop,
        tune,
        interlace,
        matrix: matrixPreset,
        customIntraMatrix: useCustomMatrix ? customIntra : null,
        customNonIntraMatrix: useCustomMatrix ? customNonIntra : null,
        aqStrength,
        twoPass,
        trellis,
        intraVlc,
        adaptiveBFrames,
        adaptiveMatrix,
        intraDcPrecision,
        sceneChangeThreshold,
        searchRange,
        chapterFrames: parseFrameList(chapterText),
        zones,
        profile,
        scaleMode,
        bt709ToBt601,
        ffmpegPath: customFfmpegPath.trim() || null,
        vspipePath: customVspipePath.trim() || null,
        sccPath: sccPath.trim() || null,
        filters,
      };
      const res = await encodeMpeg2Video(req);
      setReport(res);
      onStatus?.(
        `Encoded ${res.framesEncoded} frames (${res.avgBitrateMbps.toFixed(2)} Mbps, ${res.fps.toFixed(1)} fps)`
      );
    } catch (e) {
      const msg = String(e);
      setErrorMsg(msg);
      onStatus?.(`Encode failed: ${msg}`);
    } finally {
      setEncoding(false);
    }
  };

  const addVideo = async (report: { outputPath: string; totalBytes: number }, notes: string) => {
    const filename = report.outputPath.split(/[\\/]/).pop() || "encoded.m2v";
    let probed;
    try {
      probed = await probeAsset(report.outputPath);
    } catch {
      probed = undefined;
    }
    const asset: ProjectAsset = {
      id: `enc-${Date.now()}`,
      name: filename,
      path: report.outputPath,
      category: "video",
      size: report.totalBytes,
      notes,
      probe: probed,
    };
    onChangeProject({
      ...project,
      assets: [asset, ...project.assets.filter((a) => a.path !== report.outputPath)],
    });

    onStatus?.(`Added ${filename} to Asset Library`);
  };

  const maxGopForStandard = standard === "ntsc" ? 18 : standard === "pal" ? 15 : 12;
  const inputExt = inputPath.trim().split(".").pop()?.toLowerCase() ?? "";
  const inputPipeline =
    inputExt === "y4m"
      ? "Native Y4M (Built-in)"
      : inputExt === "vpy"
        ? "VapourSynth Pipe (vspipe)"
        : "FFmpeg Streaming Pipe (Zero Temp Disk)";
  const installHint =
    tools?.os === "windows"
      ? "winget install Gyan.FFmpeg"
      : tools?.os === "macos"
        ? "brew install ffmpeg"
        : "sudo apt install ffmpeg";

  return (
    <div style={{ display: "grid", gap: 14 }}>
      {/* Header & Source/Output Bar */}
      <div className="card" style={{ display: "grid", gap: 12 }}>
        <div
          style={{
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            flexWrap: "wrap",
            gap: 10,
          }}
        >
          <div>
            <h3 style={{ margin: 0 }}>MPEG-2 DVD-Video Encoder (quark-mpeg2)</h3>
            <div className="mono" style={{ fontSize: 11, color: "var(--muted)", marginTop: 2 }}>
              2-Pass VBR · Viterbi Trellis RDO · 224 KiB Strict VBV · Streaming Constant RAM
            </div>
          </div>
          <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
            <button
              className="secondary"
              style={{ fontSize: 11.5 }}
              onClick={() => applyQuickProfile("standard")}
            >
              Standard DVD
            </button>
            <button
              className="secondary"
              style={{ fontSize: 11.5 }}
              onClick={() => applyQuickProfile("anime")}
            >
              Anime Mastering
            </button>
            <button
              className="secondary"
              style={{ fontSize: 11.5 }}
              onClick={() => applyQuickProfile("film_hq")}
            >
              High-Bitrate Film
            </button>
            <button
              className="secondary"
              style={{ fontSize: 11.5 }}
              onClick={() => applyQuickProfile("compact")}
            >
              Compact Low-Bitrate
            </button>
          </div>
        </div>

        {/* Runtime Decoder Setup Strip */}
        <div
          className="mono"
          style={{
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            flexWrap: "wrap",
            gap: 8,
            padding: "7px 10px",
            background: "var(--bg-0)",
            borderRadius: 6,
            border: "1px solid var(--border)",
            fontSize: 11,
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
            <span className="badge ok">Native .y4m</span>
            <span
              className={`badge ${tools?.ffmpeg.available ? "ok" : "warn"}`}
              title={
                tools?.ffmpeg.version ||
                "Install ffmpeg to decode .mp4/.mkv/.mov/.avi/.avs directly"
              }
            >
              FFmpeg: {tools ? (tools.ffmpeg.available ? "Ready" : "Not Found") : "Checking…"}
            </span>
            <span
              className={`badge ${tools?.vspipe.available ? "ok" : ""}`}
              style={
                !tools?.vspipe.available
                  ? { color: "var(--muted)", border: "1px solid var(--border)" }
                  : undefined
              }
              title={tools?.vspipe.version || "Optional: install VapourSynth for .vpy scripts"}
            >
              VapourSynth: {tools ? (tools.vspipe.available ? "Ready" : "Optional") : "…"}
            </span>
            <span style={{ color: "var(--muted)" }}>Pipeline: {inputPipeline}</span>
          </div>
          <button
            className="secondary"
            style={{ padding: "3px 8px", fontSize: 11 }}
            onClick={() => setSetupOpen((o) => !o)}
          >
            {setupOpen ? "Hide Setup" : "Decoder Setup…"}
          </button>
        </div>

        {setupOpen && (
          <div
            style={{
              padding: 10,
              background: "var(--bg-0)",
              borderRadius: 6,
              border: "1px solid var(--border)",
              display: "grid",
              gap: 10,
            }}
          >
            <div style={{ fontSize: 11.5, color: "var(--text-dim)" }}>
              Quark encodes raw <code className="mono">.y4m</code> natively with zero dependencies.
              For <code className="mono">.mp4 / .mkv / .mov / .avi / .avs</code> streaming ingest
              (no temp disk files), install <code className="mono">ffmpeg</code> (e.g.{" "}
              <code className="mono">{installHint}</code>) or point to its binary below. For
              VapourSynth <code className="mono">.vpy</code> scripts, install VapourSynth (
              <code className="mono">vspipe</code>).
            </div>
            <div
              style={{
                display: "grid",
                gridTemplateColumns: "1fr 1fr auto",
                gap: 8,
                alignItems: "end",
              }}
            >
              <div style={{ display: "grid", gap: 4 }}>
                <label style={{ fontSize: 10.5, color: "var(--muted)" }}>
                  CUSTOM FFMPEG PATH (OPTIONAL)
                </label>
                <div style={{ display: "flex", gap: 4 }}>
                  <input
                    className="mono"
                    style={{ flex: 1, fontSize: 11 }}
                    placeholder={tools?.ffmpeg.path || "auto-detect on PATH"}
                    value={customFfmpegPath}
                    onChange={(e) => setCustomFfmpegPath(e.target.value)}
                  />
                  <button
                    className="secondary"
                    style={{ padding: "3px 7px", fontSize: 11 }}
                    onClick={() =>
                      onBrowse(
                        "Select ffmpeg binary",
                        "file",
                        customFfmpegPath || "/usr/bin",
                        (p) => {
                          setCustomFfmpegPath(p);
                          refreshTools(p, customVspipePath);
                        }
                      )
                    }
                  >
                    …
                  </button>
                </div>
              </div>
              <div style={{ display: "grid", gap: 4 }}>
                <label style={{ fontSize: 10.5, color: "var(--muted)" }}>
                  CUSTOM VSPIPE PATH (OPTIONAL)
                </label>
                <div style={{ display: "flex", gap: 4 }}>
                  <input
                    className="mono"
                    style={{ flex: 1, fontSize: 11 }}
                    placeholder={tools?.vspipe.path || "auto-detect on PATH"}
                    value={customVspipePath}
                    onChange={(e) => setCustomVspipePath(e.target.value)}
                  />
                  <button
                    className="secondary"
                    style={{ padding: "3px 7px", fontSize: 11 }}
                    onClick={() =>
                      onBrowse(
                        "Select vspipe binary",
                        "file",
                        customVspipePath || "/usr/bin",
                        (p) => {
                          setCustomVspipePath(p);
                          refreshTools(customFfmpegPath, p);
                        }
                      )
                    }
                  >
                    …
                  </button>
                </div>
              </div>
              <button
                className="secondary"
                style={{ height: 30, fontSize: 11 }}
                onClick={() => refreshTools(customFfmpegPath, customVspipePath)}
              >
                Re-check Tools
              </button>
            </div>
            {tools?.ffmpeg.available && (
              <div className="mono" style={{ fontSize: 10.5, color: "var(--ok)" }}>
                FFmpeg detected: {tools.ffmpeg.version} ({tools.ffmpeg.path})
              </div>
            )}
          </div>
        )}

        <div
          style={{
            display: "grid",
            gridTemplateColumns: "1fr 1fr auto",
            gap: 10,
            alignItems: "end",
          }}
        >
          <div style={{ display: "grid", gap: 4 }}>
            <label style={{ fontSize: 11, color: "var(--muted)", fontWeight: 600 }}>
              INPUT VIDEO (.mp4 / .mkv / .mov / .avi / .vpy / .avs / .y4m)
            </label>
            <div style={{ display: "flex", gap: 6 }}>
              <input
                className="mono"
                style={{ flex: 1 }}
                value={inputPath}
                onChange={(e) => setInputPath(e.target.value)}
                placeholder="/path/to/source.mov or source.y4m"
              />
              <button
                className="secondary"
                onClick={() =>
                  onBrowse(
                    "Select Video Source (.mp4, .mkv, .mov, .y4m, .vpy, .avs)",
                    "file",
                    inputPath,
                    (picked) => {
                      setInputPath(picked);
                      const outAuto = picked.replace(/\.[^./\\]+$/, ".m2v");
                      setOutputPath(outAuto === picked ? `${picked}.m2v` : outAuto);
                    }
                  )
                }
              >
                Browse…
              </button>
            </div>
          </div>

          <div style={{ display: "grid", gap: 4 }}>
            <label style={{ fontSize: 11, color: "var(--muted)", fontWeight: 600 }}>
              OUTPUT ELEMENTARY STREAM (.m2v)
            </label>
            <div style={{ display: "flex", gap: 6 }}>
              <input
                className="mono"
                style={{ flex: 1 }}
                value={outputPath}
                onChange={(e) => setOutputPath(e.target.value)}
                placeholder="/path/to/output.m2v"
              />
              <button
                className="secondary"
                onClick={() =>
                  onBrowse("Select Output Directory", "dir", outputPath, (picked) => {
                    const base = outputPath.split(/[\\/]/).pop() || "output.m2v";
                    setOutputPath(`${picked.replace(/[\\/]+$/, "")}/${base}`);
                  })
                }
              >
                Folder…
              </button>
            </div>
          </div>

          <button
            className="primary"
            disabled={encoding || !inputPath.trim() || !outputPath.trim()}
            onClick={handleEncode}
            style={{ height: 34, padding: "0 18px", fontWeight: 600 }}
          >
            {encoding ? "Encoding…" : "Encode MPEG-2"}
          </button>
        </div>

        {/* Optional Line-21 Closed Captions (.scc) during encode */}
        <div
          style={{ display: "grid", gridTemplateColumns: "1fr auto", gap: 8, alignItems: "end" }}
        >
          <div style={{ display: "grid", gap: 4 }}>
            <label style={{ fontSize: 11, color: "var(--muted)", fontWeight: 600 }}>
              OPTIONAL LINE-21 CLOSED CAPTIONS (.scc — EIA-608 GOP User Data)
            </label>
            <div style={{ display: "flex", gap: 6 }}>
              <input
                className="mono"
                style={{ flex: 1 }}
                value={sccPath}
                onChange={(e) => setSccPath(e.target.value)}
                placeholder="(Optional) /path/to/captions.scc — auto-injected into encoded .m2v"
              />
              <button
                className="secondary"
                onClick={() =>
                  onBrowse(
                    "Select Line-21 Closed Captions (.scc)",
                    "file",
                    sccPath || ".",
                    (picked) => {
                      setSccPath(picked);
                    }
                  )
                }
              >
                Browse…
              </button>
              {sccPath && (
                <button className="secondary" onClick={() => setSccPath("")}>
                  Clear
                </button>
              )}
            </div>
          </div>
        </div>

        {/* FFmpeg Input Preprocessing Row (hidden for raw .y4m / .vpy) */}
        {inputExt !== "y4m" && inputExt !== "vpy" && (
          <div
            style={{
              display: "flex",
              alignItems: "center",
              gap: 16,
              flexWrap: "wrap",
              paddingTop: 2,
              fontSize: 11.5,
            }}
          >
            <label style={{ display: "flex", alignItems: "center", gap: 8 }}>
              <span style={{ color: "var(--muted)" }}>
                DVD Scaling (720×{standard === "pal" ? 576 : 480}):
              </span>
              <select
                value={scaleMode}
                onChange={(e) => setScaleMode(e.target.value as "stretch" | "letterbox" | "crop")}
              >
                <option value="stretch">Stretch to DVD (Anamorphic 16:9 / 4:3)</option>
                <option value="letterbox">Letterbox / Pillarbox (Preserve Aspect)</option>
                <option value="crop">Center Crop (Fill Frame)</option>
              </select>
            </label>
            <label style={{ display: "flex", alignItems: "center", gap: 6, cursor: "pointer" }}>
              <input
                type="checkbox"
                checked={bt709ToBt601}
                onChange={(e) => setBt709ToBt601(e.target.checked)}
              />
              <span>Convert HD BT.709 → DVD BT.601 Color Matrix</span>
            </label>
          </div>
        )}

        {errorMsg && (
          <div
            className="mono"
            style={{
              padding: "8px 10px",
              borderRadius: 6,
              background: "var(--err-soft)",
              border: "1px solid rgba(248,113,113,0.35)",
              color: "var(--err)",
              fontSize: 11.5,
            }}
          >
            {errorMsg}
          </div>
        )}
      </div>

      {/* Main 2-Column Settings Grid */}
      <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 14 }}>
        {/* Left: Rate Control & Format */}
        <div className="card" style={{ display: "grid", gap: 12, alignContent: "start" }}>
          <h3 style={{ margin: 0 }}>Format &amp; Rate Control</h3>

          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 10 }}>
            <label style={{ display: "grid", gap: 4, fontSize: 11.5 }}>
              <span style={{ color: "var(--muted)" }}>DVD Standard &amp; Cadence</span>
              <select
                value={standard}
                onChange={(e) => {
                  const next = e.target.value as "ntsc" | "pal" | "film";
                  setStandard(next);
                  const cap = next === "ntsc" ? 18 : next === "pal" ? 15 : 12;
                  if (gopSize > cap) setGopSize(cap);
                }}
              >
                <option value="film">NTSC Film (23.976p + 3:2 Pulldown)</option>
                <option value="ntsc">NTSC (29.97 fps, 720×480)</option>
                <option value="pal">PAL (25.00 fps, 720×576)</option>
              </select>
            </label>

            <label style={{ display: "grid", gap: 4, fontSize: 11.5 }}>
              <span style={{ color: "var(--muted)" }}>Display Aspect Ratio</span>
              <select value={aspect} onChange={(e) => setAspect(e.target.value as "16:9" | "4:3")}>
                <option value="16:9">16:9 Anamorphic Widescreen</option>
                <option value="4:3">4:3 Standard</option>
              </select>
            </label>

            <label style={{ display: "grid", gap: 4, fontSize: 11.5 }}>
              <span style={{ color: "var(--muted)" }}>Target Bitrate (kbps)</span>
              <input
                type="number"
                min={200}
                max={9800}
                step={100}
                value={targetBitrateKbps}
                onChange={(e) => setTargetBitrateKbps(Number(e.target.value) || 4000)}
              />
            </label>

            <label style={{ display: "grid", gap: 4, fontSize: 11.5 }}>
              <span style={{ color: "var(--muted)" }}>Max Bitrate (kbps, ≤ 9800)</span>
              <input
                type="number"
                min={500}
                max={9800}
                step={100}
                value={maxBitrateKbps}
                onChange={(e) => setMaxBitrateKbps(Math.min(9800, Number(e.target.value) || 8500))}
              />
            </label>

            <div style={{ display: "grid", gap: 4, gridColumn: "1 / -1" }}>
              <label>
                <input
                  type="checkbox"
                  checked={strictBuffer}
                  onChange={(e) => setStrictBuffer(e.target.checked)}
                />{" "}
                Strict buffer underflow prevention
              </label>
              {strictBuffer && (
                <>
                  <label>
                    Reserved disc bandwidth (kb/s){" "}
                    <input
                      type="number"
                      min={0}
                      max={10079}
                      step={1}
                      value={muxReserveKbps}
                      onChange={(e) =>
                        setMuxReserveKbps(
                          Math.min(10079, Math.max(0, Math.trunc(Number(e.target.value) || 0)))
                        )
                      }
                    />
                  </label>
                  <small>
                    Allow for all audio and subtitle tracks, including packet overhead. The encoder
                    limits short video bursts. Verify the finished disc with those tracks.
                  </small>
                </>
              )}
            </div>

            <label style={{ display: "grid", gap: 4, fontSize: 11.5 }}>
              <span style={{ color: "var(--muted)" }}>Interlacing / Scan Mode</span>
              <select
                value={interlace}
                onChange={(e) => setInterlace(e.target.value as "progressive" | "tff" | "bff")}
              >
                <option value="progressive">Progressive (Zig-Zag Scan)</option>
                <option value="tff">Interlaced TFF (Field MC + Alt Scan)</option>
                <option value="bff">Interlaced BFF (DV / Field MC + Alt Scan)</option>
              </select>
            </label>

            <label style={{ display: "grid", gap: 4, fontSize: 11.5 }}>
              <span style={{ color: "var(--muted)" }}>Psychovisual Tuning</span>
              <select
                value={tune}
                onChange={(e) => setTune(e.target.value as "standard" | "anime")}
              >
                <option value="standard">Standard (Live Action / Film)</option>
                <option value="anime">Anime / Cel-Shaded CG</option>
              </select>
            </label>
          </div>

          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8, paddingTop: 4 }}>
            <label style={{ display: "flex", alignItems: "center", gap: 8, cursor: "pointer" }}>
              <input
                type="checkbox"
                checked={twoPass}
                onChange={(e) => setTwoPass(e.target.checked)}
              />
              <span>2-Pass VBR Bit Allocation</span>
            </label>
            <label style={{ display: "flex", alignItems: "center", gap: 8, cursor: "pointer" }}>
              <input
                type="checkbox"
                checked={trellis}
                onChange={(e) => setTrellis(e.target.checked)}
              />
              <span>Viterbi Trellis RDO</span>
            </label>
            <label style={{ display: "flex", alignItems: "center", gap: 8, cursor: "pointer" }}>
              <input
                type="checkbox"
                checked={adaptiveMatrix}
                onChange={(e) => setAdaptiveMatrix(e.target.checked)}
              />
              <span>Adaptive Matrix Scaling</span>
            </label>
            <label style={{ display: "flex", alignItems: "center", gap: 8, cursor: "pointer" }}>
              <input
                type="checkbox"
                checked={profile}
                onChange={(e) => setProfile(e.target.checked)}
              />
              <span>Collect Stage Profiler</span>
            </label>
          </div>
        </div>

        {/* Right: GOP, Motion & Psychovisual */}
        <div className="card" style={{ display: "grid", gap: 12, alignContent: "start" }}>
          <h3 style={{ margin: 0 }}>GOP, Motion &amp; Psychovisual</h3>

          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: 10 }}>
            <label style={{ display: "grid", gap: 4, fontSize: 11.5 }}>
              <span style={{ color: "var(--muted)" }}>GOP Size (≤ {maxGopForStandard})</span>
              <input
                type="number"
                min={1}
                max={maxGopForStandard}
                value={gopSize}
                onChange={(e) =>
                  setGopSize(Math.max(1, Math.min(maxGopForStandard, Number(e.target.value) || 12)))
                }
              />
            </label>

            <label style={{ display: "grid", gap: 4, fontSize: 11.5 }}>
              <span style={{ color: "var(--muted)" }}>Max B-Frames</span>
              <select value={bFrames} onChange={(e) => setBFrames(Number(e.target.value))}>
                <option value={2}>2 (IBBPBBP…)</option>
                <option value={1}>1 (IBPBP…)</option>
                <option value={0}>0 (IPPP…)</option>
              </select>
            </label>

            <label style={{ display: "grid", gap: 4, fontSize: 11.5 }}>
              <span style={{ color: "var(--muted)" }}>Intra DC Precision</span>
              <select
                value={intraDcPrecision}
                onChange={(e) => setIntraDcPrecision(Number(e.target.value) as 0 | 1 | 2)}
              >
                <option value={2}>10-bit (Default)</option>
                <option value={1}>9-bit</option>
                <option value={0}>8-bit</option>
              </select>
            </label>

            <label style={{ display: "grid", gap: 4, fontSize: 11.5 }}>
              <span style={{ color: "var(--muted)" }}>Intra AC VLC Table</span>
              <select
                value={intraVlc}
                onChange={(e) => setIntraVlc(e.target.value as "auto" | "b14" | "b15")}
              >
                <option value="auto">Auto (B.14 / B.15)</option>
                <option value="b14">Table B.14</option>
                <option value="b15">Table B.15</option>
              </select>
            </label>

            <label style={{ display: "grid", gap: 4, fontSize: 11.5 }}>
              <span style={{ color: "var(--muted)" }}>ME Search Radius (px)</span>
              <input
                type="number"
                min={4}
                max={32}
                value={searchRange}
                onChange={(e) =>
                  setSearchRange(Math.max(4, Math.min(32, Number(e.target.value) || 16)))
                }
              />
            </label>

            <label style={{ display: "grid", gap: 4, fontSize: 11.5 }}>
              <span style={{ color: "var(--muted)" }}>Scene-Cut Threshold</span>
              <input
                type="number"
                min={0.05}
                max={0.95}
                step={0.01}
                value={sceneChangeThreshold}
                onChange={(e) => setSceneChangeThreshold(Number(e.target.value) || 0.35)}
              />
            </label>
          </div>

          <div style={{ display: "grid", gap: 4 }}>
            <div style={{ display: "flex", justifyContent: "space-between", fontSize: 11.5 }}>
              <span style={{ color: "var(--muted)" }}>LumGain Adaptive Quantization (AQ)</span>
              <span className="mono" style={{ color: "var(--accent)", fontWeight: 600 }}>
                {aqStrength.toFixed(2)}{" "}
                {aqStrength === 0 ? "(Off)" : aqStrength >= 1.1 ? "(Strong)" : "(Balanced)"}
              </span>
            </div>
            <input
              type="range"
              min={0}
              max={2}
              step={0.05}
              value={aqStrength}
              onChange={(e) => setAqStrength(Number(e.target.value))}
            />
          </div>

          <div style={{ display: "grid", gap: 6 }}>
            <div
              style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8, alignItems: "end" }}
            >
              <label style={{ display: "grid", gap: 4 }}>
                <span>GOP Mode</span>
                <select
                  value={closedGop ? "closed" : "auto"}
                  onChange={(e) => setClosedGop(e.target.value === "closed")}
                >
                  <option value="auto">
                    Auto / Variable (Open, Closed at Chapters &amp; Cuts)
                  </option>
                  <option value="closed">
                    Strict Closed GOPs (Multi-Angle / Any-GOP Chapter Safe)
                  </option>
                </select>
              </label>
              <label
                style={{
                  display: "flex",
                  alignItems: "center",
                  gap: 8,
                  cursor: "pointer",
                  paddingBottom: 6,
                }}
              >
                <input
                  type="checkbox"
                  checked={adaptiveBFrames}
                  onChange={(e) => setAdaptiveBFrames(e.target.checked)}
                />
                <span>Adaptive B-Frames</span>
              </label>
            </div>
            <div style={{ fontSize: 11, color: "var(--muted)" }}>
              {closedGop
                ? "Every GOP is self-contained (I B B P…P). Recommended if chapter timestamps are not known before encoding or for multi-angle discs."
                : "Uses open GOPs (B B I…) during continuous video for ~2–5% better DVD-5 compression, and automatically forces closed GOPs at GOP 0, scene cuts, and Chapter I-Frame Stops below."}
            </div>
          </div>
        </div>
      </div>

      {/* AviSynth-Inspired Cleanup Filters Card */}
      <div className="card" style={{ display: "grid", gap: 12 }}>
        <div
          style={{
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            flexWrap: "wrap",
            gap: 10,
          }}
        >
          <div>
            <h3 style={{ margin: 0 }}>Video Cleanup Pipeline (AviSynth-Inspired, Pure Rust)</h3>
            <div className="mono" style={{ fontSize: 11, color: "var(--muted)", marginTop: 2 }}>
              Order: Stab → DeSpot → MDegrain → LSF Sharpen → Deband → Levels / Limiter /
              ChromaShift
            </div>
          </div>
          <div style={{ display: "flex", gap: 6, flexWrap: "wrap", alignItems: "center" }}>
            <button
              className="secondary"
              style={{ fontSize: 11 }}
              onClick={() => setFilters({ ...DEFAULT_VIDEO_FILTERS })}
            >
              Bypass All
            </button>
            <button
              className="secondary"
              style={{ fontSize: 11 }}
              onClick={() =>
                setFilters({
                  ...DEFAULT_VIDEO_FILTERS,
                  stabEnabled: true,
                  stabMaxShift: 4,
                  despotEnabled: true,
                  despotThreshold: 18,
                  degrainEnabled: true,
                  degrainThSad: 280,
                  sharpenStrength: 0.35,
                  sharpenOvershoot: 1,
                  broadcastLimiter: true,
                })
              }
            >
              Film Restoration
            </button>
            <button
              className="secondary"
              style={{ fontSize: 11 }}
              onClick={() =>
                setFilters({
                  ...DEFAULT_VIDEO_FILTERS,
                  stabEnabled: true,
                  stabMaxShift: 6,
                  despotEnabled: true,
                  despotThreshold: 16,
                  degrainEnabled: true,
                  degrainThSad: 450,
                  sharpenStrength: 0.45,
                  sharpenOvershoot: 1,
                  broadcastLimiter: true,
                  chromaShiftX: -1,
                })
              }
            >
              VHS / Analog Rescue
            </button>
            <button
              className="secondary"
              style={{ fontSize: 11 }}
              onClick={() =>
                setFilters({
                  ...DEFAULT_VIDEO_FILTERS,
                  degrainEnabled: true,
                  degrainThSad: 200,
                  sharpenStrength: 0.25,
                  sharpenOvershoot: 0,
                  debandEnabled: true,
                  debandThreshold: 12,
                  debandRange: 12,
                  debandGrain: 3,
                  broadcastLimiter: true,
                })
              }
            >
              Anime Polish
            </button>
          </div>
        </div>

        <div style={{ display: "grid", gridTemplateColumns: "repeat(3, minmax(0, 1fr))", gap: 10 }}>
          {/* 1. Stab / DePan */}
          <div
            style={{
              padding: 10,
              background: "var(--bg-0)",
              borderRadius: 6,
              border: "1px solid var(--border)",
              display: "grid",
              gap: 8,
              alignContent: "start",
            }}
          >
            <label
              style={{
                display: "flex",
                alignItems: "center",
                gap: 8,
                fontWeight: 600,
                cursor: "pointer",
              }}
            >
              <input
                type="checkbox"
                checked={filters.stabEnabled}
                onChange={(e) => setFilters({ ...filters, stabEnabled: e.target.checked })}
              />
              <span>1. Stabilize (Stab / DePan)</span>
            </label>
            <div style={{ fontSize: 11, color: "var(--muted)" }}>
              Cancels film gate weave &amp; micro-jitter with mirrored edge fill.
            </div>
            <label style={{ display: "grid", gap: 3, fontSize: 11 }}>
              <span style={{ color: "var(--muted)" }}>Max Shift (px): {filters.stabMaxShift}</span>
              <input
                type="range"
                min={1}
                max={16}
                disabled={!filters.stabEnabled}
                value={filters.stabMaxShift}
                onChange={(e) => setFilters({ ...filters, stabMaxShift: Number(e.target.value) })}
              />
            </label>
          </div>

          {/* 2. DeSpot */}
          <div
            style={{
              padding: 10,
              background: "var(--bg-0)",
              borderRadius: 6,
              border: "1px solid var(--border)",
              display: "grid",
              gap: 8,
              alignContent: "start",
            }}
          >
            <label
              style={{
                display: "flex",
                alignItems: "center",
                gap: 8,
                fontWeight: 600,
                cursor: "pointer",
              }}
            >
              <input
                type="checkbox"
                checked={filters.despotEnabled}
                onChange={(e) => setFilters({ ...filters, despotEnabled: e.target.checked })}
              />
              <span>2. Dust &amp; Dropout (DeSpot)</span>
            </label>
            <div style={{ fontSize: 11, color: "var(--muted)" }}>
              Removes single-frame bright/dark dust specks &amp; analog dropouts.
            </div>
            <label style={{ display: "grid", gap: 3, fontSize: 11 }}>
              <span style={{ color: "var(--muted)" }}>
                Impulse Threshold: {filters.despotThreshold}
              </span>
              <input
                type="range"
                min={4}
                max={80}
                disabled={!filters.despotEnabled}
                value={filters.despotThreshold}
                onChange={(e) =>
                  setFilters({ ...filters, despotThreshold: Number(e.target.value) })
                }
              />
            </label>
          </div>

          {/* 3. MDegrain */}
          <div
            style={{
              padding: 10,
              background: "var(--bg-0)",
              borderRadius: 6,
              border: "1px solid var(--border)",
              display: "grid",
              gap: 8,
              alignContent: "start",
            }}
          >
            <label
              style={{
                display: "flex",
                alignItems: "center",
                gap: 8,
                fontWeight: 600,
                cursor: "pointer",
              }}
            >
              <input
                type="checkbox"
                checked={filters.degrainEnabled}
                onChange={(e) => setFilters({ ...filters, degrainEnabled: e.target.checked })}
              />
              <span>3. MC Degrain (MDegrain1)</span>
            </label>
            <div style={{ fontSize: 11, color: "var(--muted)" }}>
              Motion-compensated temporal degrainer (big MPEG-2 bitrate saver).
            </div>
            <label style={{ display: "grid", gap: 3, fontSize: 11 }}>
              <span style={{ color: "var(--muted)" }}>thSAD: {filters.degrainThSad}</span>
              <input
                type="range"
                min={50}
                max={1000}
                step={25}
                disabled={!filters.degrainEnabled}
                value={filters.degrainThSad}
                onChange={(e) => setFilters({ ...filters, degrainThSad: Number(e.target.value) })}
              />
            </label>
          </div>

          {/* 4. LSF Limited Sharpen */}
          <div
            style={{
              padding: 10,
              background: "var(--bg-0)",
              borderRadius: 6,
              border: "1px solid var(--border)",
              display: "grid",
              gap: 8,
              alignContent: "start",
            }}
          >
            <div style={{ fontWeight: 600 }}>4. Halo-Free Sharpen (LSFmod)</div>
            <div style={{ fontSize: 11, color: "var(--muted)" }}>
              Local-extrema-clamped luma sharpener (zero edge halos).
            </div>
            <label style={{ display: "grid", gap: 3, fontSize: 11 }}>
              <span style={{ color: "var(--muted)" }}>
                Strength: {filters.sharpenStrength.toFixed(2)}{" "}
                {filters.sharpenStrength === 0 ? "(Off)" : ""}
              </span>
              <input
                type="range"
                min={0}
                max={2}
                step={0.05}
                value={filters.sharpenStrength}
                onChange={(e) =>
                  setFilters({ ...filters, sharpenStrength: Number(e.target.value) })
                }
              />
            </label>
            <label style={{ display: "grid", gap: 3, fontSize: 11 }}>
              <span style={{ color: "var(--muted)" }}>
                Overshoot Limit: {filters.sharpenOvershoot}
              </span>
              <input
                type="range"
                min={0}
                max={16}
                disabled={filters.sharpenStrength === 0}
                value={filters.sharpenOvershoot}
                onChange={(e) =>
                  setFilters({ ...filters, sharpenOvershoot: Number(e.target.value) })
                }
              />
            </label>
          </div>

          {/* 5. Deband (f3kdb / GradFun3) */}
          <div
            style={{
              padding: 10,
              background: "var(--bg-0)",
              borderRadius: 6,
              border: "1px solid var(--border)",
              display: "grid",
              gap: 8,
              alignContent: "start",
            }}
          >
            <label
              style={{
                display: "flex",
                alignItems: "center",
                gap: 8,
                fontWeight: 600,
                cursor: "pointer",
              }}
            >
              <input
                type="checkbox"
                checked={filters.debandEnabled}
                onChange={(e) => setFilters({ ...filters, debandEnabled: e.target.checked })}
              />
              <span>5. Deband (f3kdb / GradFun3)</span>
            </label>
            <div style={{ fontSize: 11, color: "var(--muted)" }}>
              Smooths 8-bit gradient banding &amp; adds subtle dither grain.
            </div>
            <div
              style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: 6, fontSize: 11 }}
            >
              <label style={{ display: "grid", gap: 2 }}>
                <span style={{ color: "var(--muted)" }}>Thr</span>
                <input
                  type="number"
                  min={2}
                  max={48}
                  disabled={!filters.debandEnabled}
                  value={filters.debandThreshold}
                  onChange={(e) =>
                    setFilters({ ...filters, debandThreshold: Number(e.target.value) || 12 })
                  }
                />
              </label>
              <label style={{ display: "grid", gap: 2 }}>
                <span style={{ color: "var(--muted)" }}>Range</span>
                <input
                  type="number"
                  min={4}
                  max={32}
                  disabled={!filters.debandEnabled}
                  value={filters.debandRange}
                  onChange={(e) =>
                    setFilters({ ...filters, debandRange: Number(e.target.value) || 12 })
                  }
                />
              </label>
              <label style={{ display: "grid", gap: 2 }}>
                <span style={{ color: "var(--muted)" }}>Grain</span>
                <input
                  type="number"
                  min={0}
                  max={16}
                  disabled={!filters.debandEnabled}
                  value={filters.debandGrain}
                  onChange={(e) =>
                    setFilters({ ...filters, debandGrain: Number(e.target.value) || 0 })
                  }
                />
              </label>
            </div>
          </div>

          {/* 6. Levels / Tweak / Limiter / ChromaShift */}
          <div
            style={{
              padding: 10,
              background: "var(--bg-0)",
              borderRadius: 6,
              border: "1px solid var(--border)",
              display: "grid",
              gap: 8,
              alignContent: "start",
            }}
          >
            <div style={{ fontWeight: 600 }}>6. Levels, Limiter &amp; ChromaShift</div>
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 6, fontSize: 11 }}>
              <label style={{ display: "grid", gap: 2 }}>
                <span style={{ color: "var(--muted)" }}>Bright ({filters.brightness})</span>
                <input
                  type="number"
                  min={-64}
                  max={64}
                  value={filters.brightness}
                  onChange={(e) =>
                    setFilters({ ...filters, brightness: Number(e.target.value) || 0 })
                  }
                />
              </label>
              <label style={{ display: "grid", gap: 2 }}>
                <span style={{ color: "var(--muted)" }}>Contrast</span>
                <input
                  type="number"
                  min={0.5}
                  max={2.0}
                  step={0.05}
                  value={filters.contrast}
                  onChange={(e) =>
                    setFilters({ ...filters, contrast: Number(e.target.value) || 1.0 })
                  }
                />
              </label>
              <label style={{ display: "grid", gap: 2 }}>
                <span style={{ color: "var(--muted)" }}>Gamma</span>
                <input
                  type="number"
                  min={0.5}
                  max={2.0}
                  step={0.05}
                  value={filters.gamma}
                  onChange={(e) => setFilters({ ...filters, gamma: Number(e.target.value) || 1.0 })}
                />
              </label>
              <label style={{ display: "grid", gap: 2 }}>
                <span style={{ color: "var(--muted)" }}>Saturation</span>
                <input
                  type="number"
                  min={0.0}
                  max={2.0}
                  step={0.05}
                  value={filters.saturation}
                  onChange={(e) =>
                    setFilters({ ...filters, saturation: Number(e.target.value) || 1.0 })
                  }
                />
              </label>
              <label style={{ display: "grid", gap: 2 }}>
                <span style={{ color: "var(--muted)" }}>Chroma X</span>
                <input
                  type="number"
                  min={-8}
                  max={8}
                  value={filters.chromaShiftX}
                  onChange={(e) =>
                    setFilters({ ...filters, chromaShiftX: Number(e.target.value) || 0 })
                  }
                />
              </label>
              <label style={{ display: "grid", gap: 2 }}>
                <span style={{ color: "var(--muted)" }}>Chroma Y</span>
                <input
                  type="number"
                  min={-8}
                  max={8}
                  value={filters.chromaShiftY}
                  onChange={(e) =>
                    setFilters({ ...filters, chromaShiftY: Number(e.target.value) || 0 })
                  }
                />
              </label>
            </div>
            <label
              style={{
                display: "flex",
                alignItems: "center",
                gap: 6,
                fontSize: 11,
                cursor: "pointer",
              }}
            >
              <input
                type="checkbox"
                checked={filters.broadcastLimiter}
                onChange={(e) => setFilters({ ...filters, broadcastLimiter: e.target.checked })}
              />
              <span>Broadcast Limiter (Y 16–235, C 16–240)</span>
            </label>
          </div>
        </div>
      </div>

      {/* Quantization Matrix Card (Presets + Interactive 8×8 Custom Editor) */}
      <div className="card" style={{ display: "grid", gap: 12 }}>
        <div
          style={{
            display: "flex",
            justifyContent: "space-between",
            alignItems: "center",
            flexWrap: "wrap",
            gap: 10,
          }}
        >
          <div>
            <h3 style={{ margin: 0 }}>Quantization Matrices (8×8 Intra &amp; Non-Intra)</h3>
            <div className="mono" style={{ fontSize: 11, color: "var(--muted)", marginTop: 2 }}>
              {useCustomMatrix
                ? "Custom matrices active — edit any cell (1–255; Intra [0,0] fixed at 8 per ISO/IEC 13818-2)"
                : (activePresetDef?.description ??
                  "Select a built-in DVD quantization matrix or customize")}
            </div>
          </div>

          <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
            <select
              value={matrixPreset}
              onChange={(e) => {
                const next = e.target.value;
                setMatrixPreset(next);
                if (!useCustomMatrix) {
                  syncCustomFromPreset(next);
                }
              }}
            >
              {(presets.length > 0
                ? presets
                : [
                    {
                      id: "hc-mpeg",
                      label: "Quark Balanced (Default)",
                      description: "",
                      intra: DEFAULT_INTRA,
                      nonIntra: DEFAULT_NON_INTRA,
                    },
                    {
                      id: "default",
                      label: "MPEG-2 Standard",
                      description: "",
                      intra: DEFAULT_INTRA,
                      nonIntra: Array(64).fill(16),
                    },
                  ]
              ).map((p) => (
                <option key={p.id} value={p.id}>
                  {p.label}
                </option>
              ))}
            </select>

            <label
              style={{
                display: "flex",
                alignItems: "center",
                gap: 6,
                cursor: "pointer",
                fontSize: 12,
              }}
            >
              <input
                type="checkbox"
                checked={useCustomMatrix}
                onChange={(e) => {
                  const checked = e.target.checked;
                  if (checked) syncCustomFromPreset(matrixPreset);
                  setUseCustomMatrix(checked);
                }}
              />
              <span>Custom Matrix</span>
            </label>

            {useCustomMatrix && (
              <button
                className="secondary"
                style={{ padding: "4px 8px", fontSize: 11 }}
                onClick={() => syncCustomFromPreset(matrixPreset)}
              >
                Copy from Preset
              </button>
            )}
          </div>
        </div>

        <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 12 }}>
          <MatrixGrid
            title="Intra Quantization Matrix (8×8)"
            subtitle="I-frame & Intra MB spatial frequency weights"
            values={displayedIntra}
            editable={useCustomMatrix}
            lockFirstTo8={true}
            onChange={setCustomIntra}
          />
          <MatrixGrid
            title="Non-Intra Quantization Matrix (8×8)"
            subtitle="P/B-frame Inter residual frequency weights"
            values={displayedNonIntra}
            editable={useCustomMatrix}
            lockFirstTo8={false}
            onChange={setCustomNonIntra}
          />
        </div>
      </div>

      {/* Chapters & VBR Rate Zones */}
      <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 14 }}>
        <div className="card" style={{ display: "grid", gap: 8, alignContent: "start" }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
            <h3 style={{ margin: 0 }}>Forced Chapter I-Frames</h3>
            <span className="mono" style={{ fontSize: 11, color: "var(--muted)" }}>
              {parseFrameList(chapterText).length} chapter point(s)
            </span>
          </div>
          <div className="mono" style={{ fontSize: 11, color: "var(--muted)" }}>
            Display-order frame indices (CellTimes format, newline or comma separated). Forces clean
            closed-GOP I-frames.
          </div>
          <textarea
            rows={4}
            className="mono"
            placeholder="0&#10;3600&#10;7200&#10;10800"
            value={chapterText}
            onChange={(e) => setChapterText(e.target.value)}
          />
        </div>

        <div className="card" style={{ display: "grid", gap: 8, alignContent: "start" }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
            <h3 style={{ margin: 0 }}>VBR Bitrate Zones</h3>
            <button
              className="secondary"
              style={{ padding: "3px 9px", fontSize: 11 }}
              onClick={() =>
                setZones([...zones, { startFrame: 0, endFrame: 1000, bitrateFactor: 0.6 }])
              }
            >
              + Add Zone
            </button>
          </div>
          <div className="mono" style={{ fontSize: 11, color: "var(--muted)" }}>
            Weight specific frame ranges (e.g. 0.5× for end credits, 1.3× for high-action climax).
          </div>
          {zones.length === 0 ? (
            <div
              className="mono"
              style={{
                padding: 12,
                background: "var(--bg-0)",
                borderRadius: 6,
                border: "1px dashed var(--border)",
                color: "var(--muted)",
                fontSize: 11,
                textAlign: "center",
              }}
            >
              No bitrate zones configured (uniform global 2-pass allocation).
            </div>
          ) : (
            <div style={{ display: "grid", gap: 6 }}>
              {zones.map((z, idx) => (
                <div
                  key={idx}
                  style={{
                    display: "grid",
                    gridTemplateColumns: "1fr 1fr 1fr auto",
                    gap: 6,
                    alignItems: "center",
                  }}
                >
                  <input
                    type="number"
                    min={0}
                    value={z.startFrame}
                    onChange={(e) => {
                      const next = [...zones];
                      next[idx] = { ...z, startFrame: Math.max(0, Number(e.target.value) || 0) };
                      setZones(next);
                    }}
                    placeholder="Start"
                  />
                  <input
                    type="number"
                    min={0}
                    value={z.endFrame}
                    onChange={(e) => {
                      const next = [...zones];
                      next[idx] = { ...z, endFrame: Math.max(0, Number(e.target.value) || 0) };
                      setZones(next);
                    }}
                    placeholder="End"
                  />
                  <input
                    type="number"
                    min={0.2}
                    max={3.0}
                    step={0.05}
                    value={z.bitrateFactor}
                    onChange={(e) => {
                      const next = [...zones];
                      next[idx] = {
                        ...z,
                        bitrateFactor: Math.max(0.2, Math.min(3.0, Number(e.target.value) || 1.0)),
                      };
                      setZones(next);
                    }}
                    placeholder="Factor"
                  />
                  <button
                    className="secondary"
                    style={{ padding: "4px 8px", fontSize: 11, color: "var(--err)" }}
                    onClick={() => setZones(zones.filter((_, i) => i !== idx))}
                  >
                    ✕
                  </button>
                </div>
              ))}
            </div>
          )}
        </div>
      </div>

      {/* Standalone Lossless Line-21 Closed Captions (.scc) Inject / Extract */}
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
              disabled={project.assets.some((a) => a.path === captioned.outputPath)}
              onClick={() => void addVideo(captioned, "Line-21 captioned MPEG-2 video")}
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

      {/* Encode Report & VBV Telemetry */}
      {report && (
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
                {report.framesEncoded.toLocaleString()} frames (I={report.iFrames}, P=
                {report.pFrames}, B={report.bFrames}, cuts={report.sceneCuts})
              </div>
            </div>
            <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
              <span className={`badge ${report.vbvUnderflows === 0 ? "ok" : "err"}`}>
                VBV: {report.vbvUnderflows} underflow(s) · {report.vbvReencodes} re-encode(s)
              </span>
              <button
                className="primary"
                style={{ fontSize: 11.5 }}
                disabled={addedToAssets}
                onClick={async () => {
                  await addVideo(
                    report,
                    `Encoded by Quark MPEG-2 (${report.framesEncoded} frames)`
                  );
                  setAddedToAssets(true);
                }}
              >
                {addedToAssets ? "Added to Asset Library ✓" : "+ Add to Asset Library"}
              </button>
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
                {report.avgPsnrY.toFixed(2)}{" "}
                <span style={{ fontSize: 11, fontWeight: 400 }}>dB</span>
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
      )}
    </div>
  );
}
