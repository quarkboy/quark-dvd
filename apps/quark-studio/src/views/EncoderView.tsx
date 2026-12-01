import { useEffect, useRef, useState } from "react";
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
  getQuantMatrixPresets,
  probeAsset,
} from "../api/quark";
import {
  loadSavedEncoderPresets,
  normalizeEncoderPresetSettings,
  parseImportedEncoderPresets,
  persistEncoderPresets,
  type EncoderPresetSettings,
  type SavedEncoderPreset,
} from "../domain/encoderPresets";
import { ClosedCaptionsPanel } from "../components/encoder/ClosedCaptionsPanel";
import { EncodeReportCard } from "../components/encoder/EncodeReportCard";
import { QuantMatrixEditor } from "../components/encoder/QuantMatrixEditor";
import { VideoCleanupPanel } from "../components/encoder/VideoCleanupPanel";
import {
  FALLBACK_INTRA_QM as DEFAULT_INTRA,
  FALLBACK_NON_INTRA_QM as DEFAULT_NON_INTRA,
} from "../domain/quantMatrices";

interface Props {
  project: QuarkProject;
  standalone?: boolean;
  onChangeProject: (next: QuarkProject) => void;
  onBrowse: (
    title: string,
    mode: "any" | "dir" | "file",
    initialPath: string,
    onPick: (path: string) => void
  ) => void;
  onStatus?: (msg: string) => void;
}

function parseFrameList(text: string): number[] {
  return text
    .split(/[\s,;]+/)
    .map((s) => s.trim())
    .filter(Boolean)
    .map((s) => Number.parseInt(s, 10))
    .filter((n) => Number.isFinite(n) && n >= 0);
}

export function EncoderView({ project, standalone, onChangeProject, onBrowse, onStatus }: Props) {
  const [showAdvanced, setShowAdvanced] = useState(false);
  const [presets, setPresets] = useState<QuantMatrixPresetDef[]>([]);
  const [tools, setTools] = useState<EncoderToolsStatus | null>(null);
  const [setupOpen, setSetupOpen] = useState(false);
  const [customFfmpegPath, setCustomFfmpegPath] = useState("");
  const [customVspipePath, setCustomVspipePath] = useState("");
  const [inputPath, setInputPath] = useState("./input.mp4");
  const [outputPath, setOutputPath] = useState("./output.m2v");
  const [sccPath, setSccPath] = useState("");
  const [scaleMode, setScaleMode] = useState<"stretch" | "letterbox" | "crop">("stretch");
  const [bt709ToBt601, setBt709ToBt601] = useState(true);

  // Core encoding options
  const [standard, setStandard] = useState<"ntsc" | "pal" | "film">(
    project.settings.standard === "PAL" ? "pal" : "film"
  );
  const [aspect, setAspect] = useState<"16:9" | "4:3">(project.settings.aspect);
  const [resolution, setResolution] = useState<"full" | "cropped" | "half_d1" | "sif">("full");
  useEffect(() => {
    setStandard(project.settings.standard === "PAL" ? "pal" : "film");
  }, [project.settings.standard]);
  useEffect(() => {
    setAspect(project.settings.aspect);
  }, [project.settings.aspect]);
  const [targetBitrateKbps, setTargetBitrateKbps] = useState(4000);
  const [strictBuffer, setStrictBuffer] = useState(false);
  const [muxReserveKbps, setMuxReserveKbps] = useState(1500);
  const [maxBitrateKbps, setMaxBitrateKbps] = useState(8500);
  const [gopSize, setGopSize] = useState(12);
  const [bFrames, setBFrames] = useState(2);
  const [closedGop, setClosedGop] = useState(true);
  const [tune, setTune] = useState<"standard" | "anime" | "film">("standard");
  const [interlace, setInterlace] = useState<"progressive" | "tff" | "bff">("progressive");
  const [matrixPreset, setMatrixPreset] = useState("hc-mpeg");
  const [useCustomMatrix, setUseCustomMatrix] = useState(false);
  const [customIntra, setCustomIntra] = useState<number[]>([...DEFAULT_INTRA]);
  const [customNonIntra, setCustomNonIntra] = useState<number[]>([...DEFAULT_NON_INTRA]);
  const [aqStrength, setAqStrength] = useState(0.75);
  const [twoPass, setTwoPass] = useState(true);
  const [trellis, setTrellis] = useState(true);
  const [psyTrellis, setPsyTrellis] = useState(0.4);
  const [mbtree, setMbtree] = useState(true);
  const [jointBiMe, setJointBiMe] = useState(true);
  const [spectralCqm, setSpectralCqm] = useState(false);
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

  // User-saved encoder presets (localStorage + JSON export/import)
  const [savedPresets, setSavedPresets] = useState<SavedEncoderPreset[]>(() =>
    loadSavedEncoderPresets()
  );
  const [selectedSavedId, setSelectedSavedId] = useState("");
  const [presetNameInput, setPresetNameInput] = useState("");
  const [presetMsg, setPresetMsg] = useState("");
  const importPresetRef = useRef<HTMLInputElement>(null);

  const captureCurrentPresetSettings = (): EncoderPresetSettings => ({
    standard,
    aspect,
    resolution,
    scaleMode,
    bt709ToBt601,
    targetBitrateKbps,
    maxBitrateKbps,
    strictBuffer,
    muxReserveKbps,
    gopSize,
    bFrames,
    closedGop,
    tune,
    interlace,
    matrixPreset,
    useCustomMatrix,
    customIntra: [...customIntra],
    customNonIntra: [...customNonIntra],
    aqStrength,
    twoPass,
    trellis,
    psyTrellis,
    mbtree,
    jointBiMe,
    spectralCqm,
    intraVlc,
    adaptiveBFrames,
    adaptiveMatrix,
    intraDcPrecision,
    sceneChangeThreshold,
    searchRange,
    profile,
    filters: { ...filters },
  });

  const applySavedPreset = (preset: SavedEncoderPreset) => {
    const s = normalizeEncoderPresetSettings(preset.settings, captureCurrentPresetSettings());
    setStandard(s.standard);
    setAspect(s.aspect);
    setResolution(s.resolution);
    setScaleMode(s.scaleMode);
    setBt709ToBt601(s.bt709ToBt601);
    setTargetBitrateKbps(s.targetBitrateKbps);
    setMaxBitrateKbps(s.maxBitrateKbps);
    setStrictBuffer(s.strictBuffer);
    setMuxReserveKbps(s.muxReserveKbps);
    setGopSize(s.gopSize);
    setBFrames(s.bFrames);
    setClosedGop(s.closedGop);
    setTune(s.tune);
    setInterlace(s.interlace);
    setMatrixPreset(s.matrixPreset);
    setUseCustomMatrix(s.useCustomMatrix);
    setCustomIntra([...s.customIntra]);
    setCustomNonIntra([...s.customNonIntra]);
    setAqStrength(s.aqStrength);
    setTwoPass(s.twoPass);
    setTrellis(s.trellis);
    setPsyTrellis(s.psyTrellis);
    setMbtree(s.mbtree);
    setJointBiMe(s.jointBiMe);
    setSpectralCqm(s.spectralCqm);
    setIntraVlc(s.intraVlc);
    setAdaptiveBFrames(s.adaptiveBFrames);
    setAdaptiveMatrix(s.adaptiveMatrix);
    setIntraDcPrecision(s.intraDcPrecision);
    setSceneChangeThreshold(s.sceneChangeThreshold);
    setSearchRange(s.searchRange);
    setProfile(s.profile);
    setFilters({ ...s.filters });
    setSelectedSavedId(preset.id);
    setPresetNameInput(preset.name);
    setPresetMsg(`Loaded preset “${preset.name}”`);
  };

  const handleSavePreset = () => {
    const name = presetNameInput.trim();
    if (!name) return;
    const settings = captureCurrentPresetSettings();
    const existing = savedPresets.find((p) => p.name.toLowerCase() === name.toLowerCase());
    const id = existing?.id ?? `preset-${Date.now()}`;
    const entry: SavedEncoderPreset = {
      id,
      name,
      savedAt: new Date().toISOString(),
      settings,
    };
    const next = existing
      ? savedPresets.map((p) => (p.id === id ? entry : p))
      : [entry, ...savedPresets];
    setSavedPresets(next);
    persistEncoderPresets(next);
    setSelectedSavedId(id);
    setPresetMsg(existing ? `Updated preset “${name}”` : `Saved preset “${name}”`);
  };

  const handleDeletePreset = () => {
    if (!selectedSavedId) return;
    const victim = savedPresets.find((p) => p.id === selectedSavedId);
    const next = savedPresets.filter((p) => p.id !== selectedSavedId);
    setSavedPresets(next);
    persistEncoderPresets(next);
    setSelectedSavedId("");
    setPresetMsg(victim ? `Deleted preset “${victim.name}”` : "");
  };

  const handleExportPreset = () => {
    const active = savedPresets.find((p) => p.id === selectedSavedId);
    const payload: SavedEncoderPreset = active ?? {
      id: `preset-${Date.now()}`,
      name: presetNameInput.trim() || "Custom DVD Preset",
      savedAt: new Date().toISOString(),
      settings: captureCurrentPresetSettings(),
    };
    const blob = new Blob([JSON.stringify(payload, null, 2)], { type: "application/json" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = `${payload.name.replace(/[^a-z0-9-_]+/gi, "_").toLowerCase()}.quark-preset.json`;
    a.click();
    URL.revokeObjectURL(url);
    setPresetMsg(`Exported “${payload.name}”`);
  };

  const handleImportPresetFile = async (file: File) => {
    try {
      const text = await file.text();
      const imported = parseImportedEncoderPresets(text, captureCurrentPresetSettings());
      if (imported.length === 0) {
        setPresetMsg("No valid encoder preset found in file.");
        return;
      }
      const next = [
        ...imported,
        ...savedPresets.filter((p) => !imported.some((i) => i.id === p.id)),
      ];
      setSavedPresets(next);
      persistEncoderPresets(next);
      applySavedPreset(imported[0]);
      setPresetMsg(`Imported ${imported.length} preset(s) — loaded “${imported[0].name}”`);
    } catch (e) {
      setPresetMsg(`Import failed: ${String(e)}`);
    }
  };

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
      setTune("film");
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
        resolution,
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
        psyTrellis,
        mbtree,
        jointBiMe,
        spectralCqm,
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
          <div style={{ display: "flex", gap: 6, flexWrap: "wrap", alignItems: "center" }}>
            <div
              role="group"
              aria-label="Encoder complexity mode"
              style={{
                display: "inline-flex",
                borderRadius: 6,
                border: "1px solid var(--border-strong)",
                overflow: "hidden",
                marginRight: 4,
              }}
            >
              <button
                type="button"
                className={!showAdvanced ? "primary" : "secondary"}
                style={{ fontSize: 11.5, borderRadius: 0, border: "none" }}
                title="Show essential DVD encoding controls only"
                onClick={() => setShowAdvanced(false)}
              >
                Basic
              </button>
              <button
                type="button"
                className={showAdvanced ? "primary" : "secondary"}
                style={{ fontSize: 11.5, borderRadius: 0, border: "none" }}
                title="Show presets, rate control, GOP/AQ, filters, quantization matrices, and closed captions"
                onClick={() => setShowAdvanced(true)}
              >
                Advanced
              </button>
            </div>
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

        {/* Saved User Presets Bar (for batch episode encoding) */}
        {showAdvanced && (
          <div
            className="mono"
            style={{
              display: "flex",
              alignItems: "center",
              gap: 6,
              flexWrap: "wrap",
              padding: "7px 10px",
              background: "var(--bg-0)",
              borderRadius: 6,
              border: "1px solid var(--border)",
              fontSize: 11.5,
            }}
          >
            <span style={{ color: "var(--muted)", fontWeight: 600 }}>Saved Presets:</span>
            <select
              style={{ minWidth: 170 }}
              title="Load a previously saved encoder preset"
              value={selectedSavedId}
              onChange={(e) => {
                const id = e.target.value;
                setSelectedSavedId(id);
                const found = savedPresets.find((p) => p.id === id);
                if (found) applySavedPreset(found);
              }}
            >
              <option value="">
                {savedPresets.length === 0 ? "(no saved presets yet)" : "Select a saved preset…"}
              </option>
              {savedPresets.map((p) => (
                <option key={p.id} value={p.id}>
                  {p.name}
                </option>
              ))}
            </select>
            <input
              style={{ width: 170 }}
              title="Name for saving the current encoder settings as a reusable preset"
              placeholder="Preset name (e.g. Series Ep)"
              value={presetNameInput}
              onChange={(e) => setPresetNameInput(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") handleSavePreset();
              }}
            />
            <button
              type="button"
              className="secondary"
              style={{ fontSize: 11 }}
              disabled={!presetNameInput.trim()}
              onClick={handleSavePreset}
            >
              Save
            </button>
            {selectedSavedId && (
              <button
                type="button"
                className="secondary"
                style={{ fontSize: 11 }}
                onClick={handleDeletePreset}
              >
                Delete
              </button>
            )}
            <button
              type="button"
              className="secondary"
              style={{ fontSize: 11 }}
              onClick={handleExportPreset}
            >
              Export .json
            </button>
            <button
              type="button"
              className="secondary"
              style={{ fontSize: 11 }}
              onClick={() => importPresetRef.current?.click()}
            >
              Import .json
            </button>
            <input
              ref={importPresetRef}
              type="file"
              title="Import encoder presets from a JSON file"
              accept=".json,application/json"
              style={{ display: "none" }}
              onChange={(e) => {
                const f = e.target.files?.[0];
                if (f) void handleImportPresetFile(f);
                e.target.value = "";
              }}
            />
            {presetMsg && (
              <span style={{ color: "var(--accent)", marginLeft: "auto" }}>{presetMsg}</span>
            )}
          </div>
        )}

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
                    title="Optional full path to an ffmpeg executable if it is not on your system PATH"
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
                    title="Optional full path to VapourSynth's vspipe executable for .vpy scripts"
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
                title="Source video file to encode into DVD-compliant MPEG-2 (.mp4, .mkv, .mov, .avi, .vpy, .avs, or raw .y4m)"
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
                title="Destination path for the encoded MPEG-2 elementary video stream (.m2v)"
                value={outputPath}
                onChange={(e) => setOutputPath(e.target.value)}
                placeholder="/path/to/output.m2v"
              />
              <button
                className="secondary"
                onClick={() =>
                  onBrowse("Select Output Directory", "dir", outputPath, (picked) => {
                    const base = outputPath.split(/[\\/]/).pop() || "output.m2v";
                    const sep = picked.includes("\\") ? "\\" : "/";
                    setOutputPath(`${picked.replace(/[\\/]+$/, "")}${sep}${base}`);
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

        {/* Essential Format & Bitrate Row */}
        <div
          style={{
            display: "grid",
            gridTemplateColumns: "1.4fr 1fr 1fr 1fr",
            gap: 10,
            alignItems: "start",
          }}
        >
          <div style={{ display: "grid", gap: 3 }}>
            <label style={{ display: "grid", gap: 4, fontSize: 11.5 }}>
              <span style={{ color: "var(--muted)" }}>DVD Standard &amp; Cadence</span>
              <select
                title="Target TV standard and frame rate cadence for the encoded MPEG-2 stream"
                value={standard}
                onChange={(e) => {
                  const next = e.target.value as "ntsc" | "pal" | "film";
                  setStandard(next);
                  const cap = next === "ntsc" ? 18 : next === "pal" ? 15 : 12;
                  if (gopSize > cap) setGopSize(cap);
                }}
              >
                <option value="film">NTSC Film (23.976p + 3:2 Pulldown)</option>
                <option value="ntsc">NTSC (29.97 fps)</option>
                <option value="pal">PAL (25.00 fps)</option>
              </select>
            </label>
            <div style={{ fontSize: 10.5, color: "var(--muted)" }}>
              {standard === "film"
                ? "Encodes 23.976p natively with soft pulldown flags — ~20% sharper for movies and anime."
                : standard === "ntsc"
                  ? "Native 29.97 fps for NTSC video, camcorders, and interlaced television."
                  : "Native 25 fps for PAL regions (Europe, Australia, etc.)."}
            </div>
          </div>

          <label style={{ display: "grid", gap: 4, fontSize: 11.5 }}>
            <span style={{ color: "var(--muted)" }}>Display Aspect Ratio</span>
            <select
              title="Playback aspect ratio flag written into the MPEG-2 header (16:9 widescreen or 4:3 standard)"
              value={aspect}
              onChange={(e) => setAspect(e.target.value as "16:9" | "4:3")}
            >
              <option value="16:9">16:9 Anamorphic Widescreen</option>
              <option value="4:3">4:3 Standard</option>
            </select>
          </label>

          <label style={{ display: "grid", gap: 4, fontSize: 11.5 }}>
            <span style={{ color: "var(--muted)" }}>Target Bitrate (kbps)</span>
            <input
              type="number"
              title="Average video bitrate in kilobits per second — higher values improve quality but take more disc space"
              min={200}
              max={maxBitrateKbps}
              step={100}
              value={targetBitrateKbps}
              onChange={(e) => {
                const next = Math.max(200, Math.min(9800, Number(e.target.value) || 4000));
                setTargetBitrateKbps(next);
                if (next > maxBitrateKbps) setMaxBitrateKbps(next);
              }}
            />
          </label>

          <div style={{ display: "grid", gap: 3 }}>
            <label style={{ display: "grid", gap: 4, fontSize: 11.5 }}>
              <span style={{ color: "var(--muted)" }}>Psychovisual Tuning</span>
              <select
                title="Adjusts quantization and detail retention to match your source material"
                value={tune}
                onChange={(e) => setTune(e.target.value as "standard" | "anime" | "film")}
              >
                <option value="standard">Standard (Live Action)</option>
                <option value="film">Film (35mm Grain)</option>
                <option value="anime">Anime / Cel-Shaded CG</option>
              </select>
            </label>
            <div style={{ fontSize: 10.5, color: "var(--muted)" }}>
              {tune === "film"
                ? "Preserves fine film grain and subtle shadow texture without smoothing."
                : tune === "anime"
                  ? "Keeps sharp ink lines and clean flat color gradients free of ringing."
                  : "Balanced detail and smoothness for general live-action video."}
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
                DVD Scaling (
                {resolution === "cropped"
                  ? `704×${standard === "pal" ? 576 : 480}`
                  : resolution === "half_d1"
                    ? `352×${standard === "pal" ? 576 : 480}`
                    : resolution === "sif"
                      ? `352×${standard === "pal" ? 288 : 240}`
                      : `720×${standard === "pal" ? 576 : 480}`}
                ):
              </span>
              <select
                title="How non-DVD source dimensions are fitted to the DVD frame: Stretch (anamorphic), Letterbox/Pillarbox (add black bars), or Center Crop"
                value={scaleMode}
                onChange={(e) => setScaleMode(e.target.value as "stretch" | "letterbox" | "crop")}
              >
                <option value="stretch">Stretch to DVD (Anamorphic 16:9 / 4:3)</option>
                <option value="letterbox">Letterbox / Pillarbox (Preserve Aspect)</option>
                <option value="crop">Center Crop (Fill Frame)</option>
              </select>
            </label>
            <label
              title="Convert HD (Rec. 709) colors to standard-definition DVD (Rec. 601) so colors don't shift slightly red/green on TVs"
              style={{ display: "flex", alignItems: "center", gap: 6, cursor: "pointer" }}
            >
              <input
                type="checkbox"
                title="Convert HD (Rec. 709) colors to standard-definition DVD (Rec. 601) so colors don't shift slightly red/green on TVs"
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

      {/* Collapsible Advanced Drawers */}
      {showAdvanced && (
        <>
          <details className="card" style={{ padding: "10px 14px" }}>
            <summary style={{ cursor: "pointer", fontWeight: 600, fontSize: 13 }}>
              Advanced Rate Control, Resolution &amp; Quality —{" "}
              <span
                className="mono"
                style={{ fontWeight: 400, color: "var(--muted)", fontSize: 11.5 }}
              >
                {resolution === "full"
                  ? "Full D1"
                  : resolution === "cropped"
                    ? "704 Cropped D1"
                    : resolution === "half_d1"
                      ? "Half-D1"
                      : "SIF"}{" "}
                · Max {maxBitrateKbps} kb/s · {twoPass ? "2-Pass" : "1-Pass"}
                {trellis ? " · Trellis" : ""}
                {interlace !== "progressive" ? ` · ${interlace.toUpperCase()}` : ""}
              </span>
            </summary>
            <div style={{ display: "grid", gap: 12, marginTop: 12 }}>
              <div
                style={{
                  display: "grid",
                  gridTemplateColumns: "1fr 1fr 1fr",
                  gap: 10,
                  alignItems: "start",
                }}
              >
                <div style={{ display: "grid", gap: 3 }}>
                  <label style={{ display: "grid", gap: 4, fontSize: 11.5 }}>
                    <span style={{ color: "var(--muted)" }}>DVD Resolution</span>
                    <select
                      title="Encoded pixel dimensions (all four choices are legal DVD-Video resolutions)"
                      value={resolution}
                      onChange={(e) =>
                        setResolution(e.target.value as "full" | "cropped" | "half_d1" | "sif")
                      }
                    >
                      <option value="full">Full D1 (720×{standard === "pal" ? 576 : 480})</option>
                      <option value="cropped">
                        Cropped D1 (704×{standard === "pal" ? 576 : 480})
                      </option>
                      <option value="half_d1">
                        Half-D1 Long-Play (352×{standard === "pal" ? 576 : 480})
                      </option>
                      <option value="sif">
                        SIF Archival (352×{standard === "pal" ? 288 : 240})
                      </option>
                    </select>
                  </label>
                  <div style={{ fontSize: 10.5, color: "var(--muted)" }}>
                    {resolution === "full"
                      ? "Standard full-resolution DVD (best sharpness for normal bitrates)."
                      : resolution === "cropped"
                        ? "Exact 4:3/16:9 active broadcast width without 8 px overscan padding."
                        : resolution === "half_d1"
                          ? "Ideal for 3–5+ hour discs or VHS transfers at lower bitrates."
                          : "Quarter-resolution archival mode for ultra-long runtime discs."}
                  </div>
                </div>

                <label style={{ display: "grid", gap: 4, fontSize: 11.5 }}>
                  <span style={{ color: "var(--muted)" }}>Max Bitrate (kbps, ≤ 9800)</span>
                  <input
                    type="number"
                    title="Peak video bitrate ceiling (DVD-Video max is 9800 kbps; leave room for audio and subtitles so total stays under 10.08 Mbps)"
                    min={Math.max(500, targetBitrateKbps)}
                    max={9800}
                    step={100}
                    value={maxBitrateKbps}
                    onChange={(e) => {
                      const next = Math.max(500, Math.min(9800, Number(e.target.value) || 8500));
                      setMaxBitrateKbps(next);
                      if (targetBitrateKbps > next) setTargetBitrateKbps(next);
                    }}
                  />
                </label>

                <div style={{ display: "grid", gap: 3 }}>
                  <label style={{ display: "grid", gap: 4, fontSize: 11.5 }}>
                    <span style={{ color: "var(--muted)" }}>Interlacing / Scan Mode</span>
                    <select
                      title="Match how your source frames are structured (progressive vs interlaced field order)"
                      value={interlace}
                      onChange={(e) =>
                        setInterlace(e.target.value as "progressive" | "tff" | "bff")
                      }
                    >
                      <option value="progressive">Progressive (Zig-Zag Scan)</option>
                      <option value="tff">Interlaced TFF (Field MC + Alt Scan)</option>
                      <option value="bff">Interlaced BFF (DV / Field MC + Alt Scan)</option>
                    </select>
                  </label>
                  <div style={{ fontSize: 10.5, color: "var(--muted)" }}>
                    {interlace === "progressive"
                      ? "Best for movies, web video, and deinterlaced sources."
                      : interlace === "tff"
                        ? "Top Field First — standard for broadcast TV, VHS captures, and most DVDs."
                        : "Bottom Field First — standard for MiniDV / Digital8 camcorder footage."}
                  </div>
                </div>

                <div style={{ display: "grid", gap: 4, gridColumn: "1 / -1" }}>
                  <label title="Enforces a strict hardware DVD player buffer model to prevent stuttering on high-motion peaks">
                    <input
                      type="checkbox"
                      title="Enforces a strict hardware DVD player buffer model to prevent stuttering on high-motion peaks"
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
                          title="Bandwidth held back from the 10,080 kb/s DVD mux limit for all audio tracks, subtitles, and mux overhead"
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
                        Allow for all audio and subtitle tracks, including packet overhead. The
                        encoder limits short video bursts. Verify the finished disc with those
                        tracks.
                      </small>
                    </>
                  )}
                </div>
              </div>

              <div style={{ display: "grid", gridTemplateColumns: "repeat(3, 1fr)", gap: 8 }}>
                <label
                  title="Analyzes the whole video first, then allocates more bitrate to complex scenes and less to quiet ones"
                  style={{ display: "flex", alignItems: "center", gap: 8, cursor: "pointer" }}
                >
                  <input
                    type="checkbox"
                    title="Analyzes the whole video first, then allocates more bitrate to complex scenes and less to quiet ones"
                    checked={twoPass}
                    onChange={(e) => setTwoPass(e.target.checked)}
                  />
                  <span>2-Pass VBR Bit Allocation</span>
                </label>
                <label
                  title="Optimizes quantized DCT coefficients for sharper detail at the same bitrate (slightly slower)"
                  style={{ display: "flex", alignItems: "center", gap: 8, cursor: "pointer" }}
                >
                  <input
                    type="checkbox"
                    title="Optimizes quantized DCT coefficients for sharper detail at the same bitrate (slightly slower)"
                    checked={trellis}
                    onChange={(e) => setTrellis(e.target.checked)}
                  />
                  <span>Viterbi Trellis RDO</span>
                </label>
                <label
                  title="Automatically softens or sharpens the quantization matrix based on scene complexity"
                  style={{ display: "flex", alignItems: "center", gap: 8, cursor: "pointer" }}
                >
                  <input
                    type="checkbox"
                    title="Automatically softens or sharpens the quantization matrix based on scene complexity"
                    checked={adaptiveMatrix}
                    onChange={(e) => setAdaptiveMatrix(e.target.checked)}
                  />
                  <span>Adaptive Matrix Scaling</span>
                </label>
                <label
                  title="Gives extra quality to background blocks that are referenced by many future frames"
                  style={{ display: "flex", alignItems: "center", gap: 8, cursor: "pointer" }}
                >
                  <input
                    type="checkbox"
                    title="Gives extra quality to background blocks that are referenced by many future frames"
                    checked={mbtree}
                    onChange={(e) => setMbtree(e.target.checked)}
                  />
                  <span>MB-Tree / TPL Temporal AQ</span>
                </label>
                <label
                  title="Refines forward and backward motion vectors together on B-frames for smoother motion"
                  style={{ display: "flex", alignItems: "center", gap: 8, cursor: "pointer" }}
                >
                  <input
                    type="checkbox"
                    title="Refines forward and backward motion vectors together on B-frames for smoother motion"
                    checked={jointBiMe}
                    onChange={(e) => setJointBiMe(e.target.checked)}
                  />
                  <span>Joint Iterative B-Frame ME</span>
                </label>
                <label
                  title="Adapts the custom quantization matrix per GOP to match each scene's detail spectrum"
                  style={{ display: "flex", alignItems: "center", gap: 8, cursor: "pointer" }}
                >
                  <input
                    type="checkbox"
                    title="Adapts the custom quantization matrix per GOP to match each scene's detail spectrum"
                    checked={spectralCqm}
                    onChange={(e) => setSpectralCqm(e.target.checked)}
                  />
                  <span>Per-GOP Spectral CQM</span>
                </label>
                <label
                  title="Records per-stage encoding timing stats in the final encode report for diagnostics"
                  style={{ display: "flex", alignItems: "center", gap: 8, cursor: "pointer" }}
                >
                  <input
                    type="checkbox"
                    title="Records per-stage encoding timing stats in the final encode report for diagnostics"
                    checked={profile}
                    onChange={(e) => setProfile(e.target.checked)}
                  />
                  <span>Collect Stage Profiler</span>
                </label>
              </div>

              <div style={{ display: "grid", gap: 4 }}>
                <div style={{ display: "flex", justifyContent: "space-between", fontSize: 11.5 }}>
                  <span style={{ color: "var(--muted)" }}>
                    Psy-Trellis &amp; Boundary Pre-Deblocking
                  </span>
                  <span className="mono" style={{ color: "var(--accent)", fontWeight: 600 }}>
                    {psyTrellis.toFixed(2)}{" "}
                    {psyTrellis === 0
                      ? "(Pure SSE)"
                      : psyTrellis >= 0.8
                        ? "(Strong)"
                        : "(Balanced)"}
                  </span>
                </div>
                <input
                  type="range"
                  title="Biases Trellis toward preserving perceived texture and reducing block edges (requires Viterbi Trellis RDO)"
                  min={0}
                  max={1.5}
                  step={0.05}
                  disabled={!trellis}
                  value={psyTrellis}
                  onChange={(e) => setPsyTrellis(Number(e.target.value))}
                />
              </div>
            </div>
          </details>

          <details className="card" style={{ padding: "10px 14px" }}>
            <summary style={{ cursor: "pointer", fontWeight: 600, fontSize: 13 }}>
              GOP, Motion &amp; Adaptive Quantization —{" "}
              <span
                className="mono"
                style={{ fontWeight: 400, color: "var(--muted)", fontSize: 11.5 }}
              >
                GOP {gopSize} · {bFrames} B · AQ {aqStrength.toFixed(2)} ·{" "}
                {closedGop ? "Closed GOP" : "Open GOP"}
              </span>
            </summary>
            <div style={{ display: "grid", gap: 12, marginTop: 12 }}>
              <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: 10 }}>
                <label style={{ display: "grid", gap: 4, fontSize: 11.5 }}>
                  <span style={{ color: "var(--muted)" }}>GOP Size (≤ {maxGopForStandard})</span>
                  <input
                    type="number"
                    title="Maximum frames between keyframes (I-frames); capped to the DVD spec limit for the selected TV standard"
                    min={1}
                    max={maxGopForStandard}
                    value={gopSize}
                    onChange={(e) =>
                      setGopSize(
                        Math.max(1, Math.min(maxGopForStandard, Number(e.target.value) || 12))
                      )
                    }
                  />
                </label>

                <label style={{ display: "grid", gap: 4, fontSize: 11.5 }}>
                  <span style={{ color: "var(--muted)" }}>Max B-Frames</span>
                  <select
                    title="Maximum consecutive bidirectional predicted frames; 2 is the DVD standard for best compression"
                    value={bFrames}
                    onChange={(e) => setBFrames(Number(e.target.value))}
                  >
                    <option value={2}>2 (IBBPBBP…)</option>
                    <option value={1}>1 (IBPBP…)</option>
                    <option value={0}>0 (IPPP…)</option>
                  </select>
                </label>

                <label style={{ display: "grid", gap: 4, fontSize: 11.5 }}>
                  <span style={{ color: "var(--muted)" }}>Intra DC Precision</span>
                  <select
                    title="Bit depth of average block brightness on keyframes; 10-bit reduces banding in smooth gradients"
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
                    title="Huffman coding table for keyframe detail; Auto picks whichever table uses fewer bits per picture"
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
                    title="How far (in pixels) motion estimation searches for matching blocks; larger helps fast motion"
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
                    title="Sensitivity for starting a new keyframe at scene changes (lower detects more cuts, higher is stricter)"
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
                  title="Shifts bits into dark and flat areas to prevent ugly blockiness and banding in shadows and skies"
                  min={0}
                  max={2}
                  step={0.05}
                  value={aqStrength}
                  onChange={(e) => setAqStrength(Number(e.target.value))}
                />
              </div>

              <div style={{ display: "grid", gap: 6 }}>
                <div
                  style={{
                    display: "grid",
                    gridTemplateColumns: "1fr 1fr",
                    gap: 8,
                    alignItems: "end",
                  }}
                >
                  <label style={{ display: "grid", gap: 4 }}>
                    <span>GOP Mode</span>
                    <select
                      title="Controls whether GOPs can reference the previous GOP for extra compression or stay strictly self-contained"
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
                    title="Dynamically chooses fewer B-frames during fast motion or fades where P-frames look cleaner"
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
                      title="Dynamically chooses fewer B-frames during fast motion or fades where P-frames look cleaner"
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
          </details>

          <details className="card" style={{ padding: "10px 14px" }}>
            <summary style={{ cursor: "pointer", fontWeight: 600, fontSize: 13 }}>
              Chapters, VBR Zones &amp; Closed Captions (.scc) —{" "}
              <span
                className="mono"
                style={{ fontWeight: 400, color: "var(--muted)", fontSize: 11.5 }}
              >
                {parseFrameList(chapterText).length} chapter(s) · {zones.length} zone(s)
                {sccPath.trim() ? " · .scc attached" : ""}
              </span>
            </summary>
            <div style={{ display: "grid", gap: 12, marginTop: 10 }}>
              <div style={{ display: "grid", gap: 4 }}>
                <label style={{ fontSize: 11, color: "var(--muted)", fontWeight: 600 }}>
                  OPTIONAL LINE-21 CLOSED CAPTIONS (.scc — EIA-608 GOP User Data)
                </label>
                <div style={{ display: "flex", gap: 6 }}>
                  <input
                    className="mono"
                    style={{ flex: 1 }}
                    title="Optional Scenarist Closed Caption (.scc) file to embed as Line-21 closed captions during encoding"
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
              <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 14 }}>
                <div style={{ display: "grid", gap: 8, alignContent: "start" }}>
                  <div
                    style={{
                      display: "flex",
                      justifyContent: "space-between",
                      alignItems: "center",
                    }}
                  >
                    <h4 style={{ margin: 0 }}>Forced Chapter I-Frames</h4>
                    <span className="mono" style={{ fontSize: 11, color: "var(--muted)" }}>
                      {parseFrameList(chapterText).length} point(s)
                    </span>
                  </div>
                  <textarea
                    rows={4}
                    className="mono"
                    title="Frame numbers (one per line) where the encoder will force a closed keyframe so chapters land cleanly"
                    placeholder="0&#10;3600&#10;7200&#10;10800"
                    value={chapterText}
                    onChange={(e) => setChapterText(e.target.value)}
                  />
                </div>

                <div style={{ display: "grid", gap: 8, alignContent: "start" }}>
                  <div
                    style={{
                      display: "flex",
                      justifyContent: "space-between",
                      alignItems: "center",
                    }}
                  >
                    <h4 style={{ margin: 0 }}>VBR Bitrate Zones</h4>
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
                            title="First frame of this bitrate zone"
                            min={0}
                            value={z.startFrame}
                            onChange={(e) => {
                              const next = [...zones];
                              next[idx] = {
                                ...z,
                                startFrame: Math.max(0, Number(e.target.value) || 0),
                              };
                              setZones(next);
                            }}
                            placeholder="Start"
                          />
                          <input
                            type="number"
                            title="Last frame of this bitrate zone"
                            min={0}
                            value={z.endFrame}
                            onChange={(e) => {
                              const next = [...zones];
                              next[idx] = {
                                ...z,
                                endFrame: Math.max(0, Number(e.target.value) || 0),
                              };
                              setZones(next);
                            }}
                            placeholder="End"
                          />
                          <input
                            type="number"
                            title="Bitrate multiplier for this range (e.g. 0.5 for end credits, 1.5 for heavy action)"
                            min={0.1}
                            max={4.0}
                            step={0.1}
                            value={z.bitrateFactor}
                            onChange={(e) => {
                              const next = [...zones];
                              next[idx] = {
                                ...z,
                                bitrateFactor: Math.max(
                                  0.1,
                                  Math.min(4.0, Number(e.target.value) || 1)
                                ),
                              };
                              setZones(next);
                            }}
                            placeholder="Factor"
                          />
                          <button
                            className="secondary"
                            onClick={() => setZones(zones.filter((_, i) => i !== idx))}
                          >
                            ×
                          </button>
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              </div>
            </div>
          </details>

          <details className="card" style={{ padding: "10px 14px" }}>
            <summary style={{ cursor: "pointer", fontWeight: 600, fontSize: 13 }}>
              Video Cleanup Pipeline (Stabilize / DeSpot / MDegrain1 / LSFmod / Deband / Levels)
            </summary>
            <div style={{ marginTop: 10 }}>
              <VideoCleanupPanel filters={filters} onChange={setFilters} />
            </div>
          </details>

          <details
            className="card"
            style={{ padding: "10px 14px" }}
            open={useCustomMatrix || undefined}
          >
            <summary style={{ cursor: "pointer", fontWeight: 600, fontSize: 13 }}>
              Quantization Matrices (8×8 Intra &amp; Non-Intra —{" "}
              {useCustomMatrix ? "Custom" : activePresetDef?.label || matrixPreset})
            </summary>
            <div style={{ marginTop: 10 }}>
              <QuantMatrixEditor
                presets={presets}
                matrixPreset={matrixPreset}
                useCustomMatrix={useCustomMatrix}
                displayedIntra={displayedIntra}
                displayedNonIntra={displayedNonIntra}
                activePresetDef={activePresetDef}
                onSelectPreset={(next) => {
                  setMatrixPreset(next);
                  if (!useCustomMatrix) {
                    syncCustomFromPreset(next);
                  }
                }}
                onToggleCustom={(checked) => {
                  if (checked) syncCustomFromPreset(matrixPreset);
                  setUseCustomMatrix(checked);
                }}
                onCopyFromPreset={() => syncCustomFromPreset(matrixPreset)}
                onChangeCustomIntra={setCustomIntra}
                onChangeCustomNonIntra={setCustomNonIntra}
              />
            </div>
          </details>

          <details className="card" style={{ padding: "10px 14px" }}>
            <summary style={{ cursor: "pointer", fontWeight: 600, fontSize: 13 }}>
              Standalone Line-21 Closed Captions Tool (.m2v + .scc)
            </summary>
            <div style={{ marginTop: 10 }}>
              <ClosedCaptionsPanel
                existingAssets={project.assets}
                onBrowse={onBrowse}
                onAddVideo={addVideo}
                onStatus={onStatus}
              />
            </div>
          </details>
        </>
      )}

      {report && (
        <EncodeReportCard
          report={report}
          addedToAssets={addedToAssets}
          onAddToAssets={
            standalone
              ? undefined
              : () => {
                  void addVideo(
                    report,
                    `Encoded by Quark MPEG-2 (${report.framesEncoded} frames)`
                  ).then(() => setAddedToAssets(true));
                }
          }
        />
      )}
    </div>
  );
}
