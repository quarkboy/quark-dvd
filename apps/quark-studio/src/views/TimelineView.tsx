import { useEffect, useState } from "react";
import {
  AssetProbe,
  BuildDiscReport,
  DEFAULT_PGC_CLUT,
  DiscInspect,
  LayerBreakReport,
  ProjectTitle,
  QuarkProject,
  SnapChaptersResult,
  SubtitlePreviewResult,
  buildDisc,
  cssHexToYcbcr,
  decodeMpeg2Preview,
  decodeSubtitlePreview,
  inspectDisc,
  planLayerBreak,
  probeAsset,
  snapChapters,
  ycbcrToCssHex,
} from "../api/quark";

const SUBTITLE_CLUT_PRESETS: Record<string, number[]> = {
  "Standard (White + Outline)": [...DEFAULT_PGC_CLUT],
  "Cinema Yellow": [
    0x00108080, 0x00d21092, 0x00eb8080, 0x00408080,
    ...DEFAULT_PGC_CLUT.slice(4),
  ],
  "Broadcast Cyan": [
    0x00108080, 0x00aaa610, 0x00eb8080, 0x0029f06e,
    ...DEFAULT_PGC_CLUT.slice(4),
  ],
};

interface Props {
  discPath: string;
  project: QuarkProject;
  onChangeProject: (project: QuarkProject) => void;
  onBrowse: (title: string, mode: "dir" | "file", initialPath: string, onPick: (p: string) => void) => void;
  onOpenBuiltDisc: (path: string) => void;
}

export function TimelineView({ discPath, project, onChangeProject, onBrowse, onOpenBuiltDisc }: Props) {
  const [activeDisc, setActiveDisc] = useState<DiscInspect | null>(null);
  const [lbReport, setLbReport] = useState<LayerBreakReport | null>(null);
  const [selectedTitleId, setSelectedTitleId] = useState<string>(project.titles[0]?.id ?? "title_1");
  const [cellTimesInput, setCellTimesInput] = useState<string>("00:00:00:00\n00:00:02:00");
  const [snapResult, setSnapResult] = useState<SnapChaptersResult | null>(null);
  const [probes, setProbes] = useState<Record<string, AssetProbe | string>>({});
  const [building, setBuilding] = useState(false);
  const [buildReport, setBuildReport] = useState<BuildDiscReport | null>(null);
  const [buildError, setBuildError] = useState<string | null>(null);

  // Live MPEG-2 I-frame chapter scrubber & Title Subtitle CLUT preview state
  const [previewGop, setPreviewGop] = useState<number>(0);
  const [frameDataUrl, setFrameDataUrl] = useState<string>("");
  const [frameLoading, setFrameLoading] = useState<boolean>(false);
  const [frameError, setFrameError] = useState<string | null>(null);

  const [selectedSubTrackIdx, setSelectedSubTrackIdx] = useState<number>(0);
  const [subEventIdx, setSubEventIdx] = useState<number>(0);
  const [showSubOverlay, setShowSubOverlay] = useState<boolean>(true);
  const [subPreview, setSubPreview] = useState<SubtitlePreviewResult | null>(null);
  const [subError, setSubError] = useState<string | null>(null);
  const [selectedClutIdx, setSelectedClutIdx] = useState<number>(1);

  useEffect(() => {
    if (!discPath.trim()) {
      setActiveDisc(null);
      setLbReport(null);
      return;
    }
    inspectDisc(discPath).then(setActiveDisc).catch(() => setActiveDisc(null));
    planLayerBreak(discPath).then(setLbReport).catch(() => setLbReport(null));
  }, [discPath]);

  const activeTitle =
    project.titles.find((t) => t.id === selectedTitleId) ?? project.titles[0];
  const titleClut = activeTitle?.clut && activeTitle.clut.length === 16 ? activeTitle.clut : DEFAULT_PGC_CLUT;
  const activeSubTrack = activeTitle?.subtitleTracks[selectedSubTrackIdx] ?? activeTitle?.subtitleTracks[0];
  const frameWidth = 720;
  const frameHeight = project.settings.standard === "PAL" ? 576 : 480;

  // Decode MPEG-2 I-frame when activeTitle.videoPath or previewGop changes
  useEffect(() => {
    const vpath = activeTitle?.videoPath?.trim() ?? "";
    if (!vpath) {
      setFrameDataUrl("");
      setFrameError(null);
      setFrameLoading(false);
      return;
    }
    let cancelled = false;
    setFrameLoading(true);
    setFrameError(null);
    decodeMpeg2Preview(vpath, previewGop)
      .then((url) => {
        if (!cancelled) {
          setFrameDataUrl(url);
          setFrameLoading(false);
        }
      })
      .catch((e) => {
        if (!cancelled) {
          setFrameDataUrl("");
          setFrameError(String(e));
          setFrameLoading(false);
        }
      });
    return () => {
      cancelled = true;
    };
  }, [activeTitle?.videoPath, previewGop]);

  // Decode Subtitle SPU preview with live Title PGC_CLUT
  useEffect(() => {
    const spath = activeSubTrack?.path?.trim() ?? "";
    if (!spath || !showSubOverlay) {
      setSubPreview(null);
      setSubError(null);
      return;
    }
    let cancelled = false;
    setSubError(null);
    decodeSubtitlePreview(spath, subEventIdx, titleClut)
      .then((res) => {
        if (!cancelled) setSubPreview(res);
      })
      .catch((e) => {
        if (!cancelled) {
          setSubPreview(null);
          setSubError(String(e));
        }
      });
    return () => {
      cancelled = true;
    };
  }, [activeSubTrack?.path, subEventIdx, showSubOverlay, titleClut]);

  const patchSettings = (partial: Partial<QuarkProject["settings"]>) =>
    onChangeProject({ ...project, settings: { ...project.settings, ...partial } });

  const patchMeta = (partial: Partial<QuarkProject["meta"]>) =>
    onChangeProject({ ...project, meta: { ...project.meta, ...partial } });

  const patchTitle = (id: string, partial: Partial<ProjectTitle>) =>
    onChangeProject({
      ...project,
      titles: project.titles.map((t) => (t.id === id ? { ...t, ...partial } : t)),
    });

  const addTitle = () => {
    const idx = project.titles.length + 1;
    const t: ProjectTitle = {
      id: `title_${Date.now()}`,
      name: `Title ${idx}`,
      vts: 1,
      videoPath: "",
      audioTracks: [],
      subtitleTracks: [],
      chapters: [{ name: "Chapter 1", gopIndex: 0 }],
      clut: [...DEFAULT_PGC_CLUT],
      preScript: "",
      postScript: "call_ss_vtsm(3, 1);",
      notes: "",
    };
    onChangeProject({ ...project, titles: [...project.titles, t] });
    setSelectedTitleId(t.id);
  };

  const deleteTitle = (id: string) => {
    if (project.titles.length <= 1) return;
    const next = project.titles.filter((t) => t.id !== id);
    onChangeProject({ ...project, titles: next });
    setSelectedTitleId(next[0].id);
  };

  const runProbe = async (key: string, path: string) => {
    if (!path.trim()) return;
    try {
      const res = await probeAsset(path);
      setProbes((prev) => ({ ...prev, [key]: res }));
    } catch (e) {
      setProbes((prev) => ({ ...prev, [key]: String(e) }));
    }
  };

  const handleBuild = async () => {
    setBuilding(true);
    setBuildError(null);
    setBuildReport(null);
    try {
      const res = await buildDisc(project);
      setBuildReport(res);
    } catch (e) {
      setBuildError(String(e));
    } finally {
      setBuilding(false);
    }
  };

  return (
    <div style={{ display: "grid", gap: 16 }}>
      {activeDisc && activeDisc.titles.length > 0 && (
        <div className="card">
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: 10 }}>
            <h3 style={{ margin: 0 }}>
              Active Disc Tracks ({activeDisc.vtsCount} VTS · {activeDisc.titles.length} Titles)
            </h3>
            <button
              className="secondary"
              onClick={() => {
                const firstStd = activeDisc.vts[0]?.standard?.toUpperCase() === "PAL" ? "PAL" : "NTSC";
                patchSettings({ standard: firstStd });
              }}
            >
              Sync Standard ({activeDisc.vts[0]?.standard ?? "NTSC"})
            </button>
          </div>
          <div className="mono" style={{ display: "grid", gap: 6, maxHeight: 170, overflow: "auto", fontSize: 12 }}>
            {activeDisc.titles.map((t) => {
              const vts = activeDisc.vts.find((v) => v.vts === t.vts);
              return (
                <div
                  key={t.index}
                  style={{
                    display: "grid",
                    gridTemplateColumns: "150px 1fr",
                    gap: 10,
                    padding: "6px 10px",
                    background: "var(--panel-alt)",
                    borderLeft: "4px solid var(--accent)",
                    borderRadius: 4,
                  }}
                >
                  <strong>Title {String(t.index).padStart(2, "0")} (VTS_{String(t.vts).padStart(2, "0")})</strong>
                  <span>
                    {t.chapters} ch · {vts?.standard ?? "?"} {vts?.aspect ?? ""} · {vts?.audioStreams ?? 0} audio ·{" "}
                    {vts?.subpStreams ?? 0} subp · {vts?.vobuCount ?? 0} VOBUs · LBN {t.startSector}
                  </span>
                </div>
              );
            })}
          </div>
        </div>
      )}

      <div className="card">
        <h3 style={{ marginTop: 0 }}>Project Metadata, Disc Settings &amp; First-Play Script</h3>
        <div className="mono" style={{ display: "grid", gap: 10, fontSize: 12 }}>
          <div style={{ display: "grid", gridTemplateColumns: "1.5fr 1fr 1.5fr", gap: 8 }}>
            <label>
              Project Name (Studio Only)
              <input
                style={{ width: "100%", marginTop: 3 }}
                value={project.meta.name}
                onChange={(e) => patchMeta({ name: e.target.value })}
              />
            </label>
            <label>
              Author
              <input
                style={{ width: "100%", marginTop: 3 }}
                value={project.meta.author}
                onChange={(e) => patchMeta({ author: e.target.value })}
              />
            </label>
            <label>
              Volume ID (ISO 9660 / UDF 1.02)
              <input
                style={{ width: "100%", marginTop: 3 }}
                value={project.settings.volumeId}
                onChange={(e) => patchSettings({ volumeId: e.target.value })}
              />
            </label>
          </div>

          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr 2fr", gap: 8 }}>
            <label>
              TV Standard
              <select
                style={{ width: "100%", marginTop: 3 }}
                value={project.settings.standard}
                onChange={(e) => patchSettings({ standard: e.target.value as "NTSC" | "PAL" })}
              >
                <option value="NTSC">NTSC (720×480)</option>
                <option value="PAL">PAL (720×576)</option>
              </select>
            </label>
            <label>
              Aspect Ratio
              <select
                style={{ width: "100%", marginTop: 3 }}
                value={project.settings.aspect}
                onChange={(e) => patchSettings({ aspect: e.target.value as "16:9" | "4:3" })}
              >
                <option value="16:9">16:9 Widescreen</option>
                <option value="4:3">4:3 Standard</option>
              </select>
            </label>
            <label>
              Target Media
              <select
                style={{ width: "100%", marginTop: 3 }}
                value={project.settings.targetMedia}
                onChange={(e) => patchSettings({ targetMedia: e.target.value as "DVD-5" | "DVD-9" })}
              >
                <option value="DVD-5">DVD-5 (4.7 GB)</option>
                <option value="DVD-9">DVD-9 (8.5 GB DL)</option>
              </select>
            </label>
            <label>
              First-Play (FP_PGC) Script (.qvm)
              <input
                style={{ width: "100%", marginTop: 3 }}
                value={project.settings.firstPlayScript}
                onChange={(e) => patchSettings({ firstPlayScript: e.target.value })}
              />
            </label>
          </div>
        </div>
      </div>

      {activeTitle && (
        <div className="card">
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: 10, flexWrap: "wrap", gap: 8 }}>
            <div style={{ display: "flex", gap: 6, flexWrap: "wrap", alignItems: "center" }}>
              <h3 style={{ margin: 0 }}>Project Titles ({project.titles.length})</h3>
              {project.titles.map((t, idx) => (
                <button
                  key={t.id}
                  className={t.id === activeTitle.id ? "primary" : "secondary"}
                  onClick={() => setSelectedTitleId(t.id)}
                >
                  T{idx + 1}: {t.name} (VTS {t.vts})
                </button>
              ))}
              <button className="primary" onClick={addTitle}>+ Add Title</button>
              {project.titles.length > 1 && (
                <button className="secondary" onClick={() => deleteTitle(activeTitle.id)}>Delete Title</button>
              )}
            </div>
          </div>

          <div className="mono" style={{ display: "grid", gap: 10, fontSize: 12 }}>
            <div style={{ display: "grid", gridTemplateColumns: "2fr 0.6fr 3fr", gap: 8 }}>
              <label>
                Title Name
                <input
                  style={{ width: "100%", marginTop: 3 }}
                  value={activeTitle.name}
                  onChange={(e) => patchTitle(activeTitle.id, { name: e.target.value })}
                />
              </label>
              <label>
                VTS #
                <input
                  type="number"
                  min={1}
                  max={99}
                  style={{ width: "100%", marginTop: 3 }}
                  value={activeTitle.vts}
                  onChange={(e) => patchTitle(activeTitle.id, { vts: Math.max(1, Number(e.target.value) || 1) })}
                />
              </label>
              <div>
                <div style={{ marginBottom: 3 }}>Video Stream (.m2v / .m1v)</div>
                <div style={{ display: "flex", gap: 6 }}>
                  <input
                    style={{ flex: 1 }}
                    value={activeTitle.videoPath}
                    onChange={(e) => patchTitle(activeTitle.id, { videoPath: e.target.value })}
                    placeholder="(optional — synthetic stream used if blank)"
                  />
                  <button
                    className="secondary"
                    onClick={() =>
                      onBrowse("Select Title Video (.m2v)", "file", activeTitle.videoPath || project.settings.outputDir, (p) =>
                        patchTitle(activeTitle.id, { videoPath: p })
                      )
                    }
                  >
                    Browse…
                  </button>
                  <button
                    className="secondary"
                    disabled={!activeTitle.videoPath.trim()}
                    onClick={() => runProbe(`vid:${activeTitle.id}`, activeTitle.videoPath)}
                  >
                    Probe
                  </button>
                </div>
                {probes[`vid:${activeTitle.id}`] && (
                  <div className="badge ok" style={{ marginTop: 4 }}>
                    {typeof probes[`vid:${activeTitle.id}`] === "string"
                      ? String(probes[`vid:${activeTitle.id}`])
                      : JSON.stringify(probes[`vid:${activeTitle.id}`])}
                  </div>
                )}
              </div>
            </div>

            {/* Multiple Audio Tracks */}
            <div style={{ padding: 10, background: "var(--panel-alt)", borderRadius: 6, display: "grid", gap: 6 }}>
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <strong>Audio Tracks ({activeTitle.audioTracks.length} / 8)</strong>
                <button
                  className="secondary"
                  disabled={activeTitle.audioTracks.length >= 8}
                  onClick={() =>
                    patchTitle(activeTitle.id, {
                      audioTracks: [
                        ...activeTitle.audioTracks,
                        { label: `Audio ${activeTitle.audioTracks.length + 1}`, language: "en", path: "" },
                      ],
                    })
                  }
                >
                  + Add Audio Track
                </button>
              </div>
              {activeTitle.audioTracks.map((tr, idx) => (
                <div key={idx} style={{ display: "grid", gridTemplateColumns: "120px 64px 1fr auto auto", gap: 6 }}>
                  <input
                    value={tr.label}
                    onChange={(e) => {
                      const next = [...activeTitle.audioTracks];
                      next[idx] = { ...tr, label: e.target.value };
                      patchTitle(activeTitle.id, { audioTracks: next });
                    }}
                  />
                  <input
                    maxLength={2}
                    value={tr.language}
                    title="ISO-639-1 2-letter code (en, es, fr, de, ja)"
                    onChange={(e) => {
                      const next = [...activeTitle.audioTracks];
                      next[idx] = { ...tr, language: e.target.value };
                      patchTitle(activeTitle.id, { audioTracks: next });
                    }}
                  />
                  <input
                    value={tr.path}
                    placeholder="/path/to/audio.ac3 / .dts / .mp2 / .wav"
                    onChange={(e) => {
                      const next = [...activeTitle.audioTracks];
                      next[idx] = { ...tr, path: e.target.value };
                      patchTitle(activeTitle.id, { audioTracks: next });
                    }}
                  />
                  <button
                    className="secondary"
                    onClick={() =>
                      onBrowse("Select Audio Track", "file", tr.path || project.settings.outputDir, (p) => {
                        const next = [...activeTitle.audioTracks];
                        next[idx] = { ...tr, path: p };
                        patchTitle(activeTitle.id, { audioTracks: next });
                      })
                    }
                  >
                    Browse…
                  </button>
                  <button
                    className="secondary"
                    onClick={() =>
                      patchTitle(activeTitle.id, {
                        audioTracks: activeTitle.audioTracks.filter((_, i) => i !== idx),
                      })
                    }
                  >
                    ×
                  </button>
                </div>
              ))}
            </div>

            {/* Multiple Subtitle Tracks & Named Chapters */}
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 10, alignItems: "start" }}>
              <div style={{ padding: 10, background: "var(--panel-alt)", borderRadius: 6, display: "grid", gap: 6, alignContent: "start" }}>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                  <strong>Subtitle Tracks ({activeTitle.subtitleTracks.length})</strong>
                  <button
                    className="secondary"
                    onClick={() =>
                      patchTitle(activeTitle.id, {
                        subtitleTracks: [
                          ...activeTitle.subtitleTracks,
                          { label: `Sub ${activeTitle.subtitleTracks.length + 1}`, language: "en", path: "" },
                        ],
                      })
                    }
                  >
                    + Add Subp
                  </button>
                </div>
                {activeTitle.subtitleTracks.map((tr, idx) => (
                  <div key={idx} style={{ display: "grid", gridTemplateColumns: "56px 1fr auto auto", gap: 4 }}>
                    <input
                      maxLength={2}
                      value={tr.language}
                      onChange={(e) => {
                        const next = [...activeTitle.subtitleTracks];
                        next[idx] = { ...tr, language: e.target.value };
                        patchTitle(activeTitle.id, { subtitleTracks: next });
                      }}
                    />
                    <input
                      value={tr.path}
                      placeholder="/path/to/subs.sup"
                      onChange={(e) => {
                        const next = [...activeTitle.subtitleTracks];
                        next[idx] = { ...tr, path: e.target.value };
                        patchTitle(activeTitle.id, { subtitleTracks: next });
                      }}
                    />
                    <button
                      className="secondary"
                      onClick={() =>
                        onBrowse("Select Subtitle (.sup)", "file", tr.path || project.settings.outputDir, (p) => {
                          const next = [...activeTitle.subtitleTracks];
                          next[idx] = { ...tr, path: p };
                          patchTitle(activeTitle.id, { subtitleTracks: next });
                        })
                      }
                    >
                      …
                    </button>
                    <button
                      className="secondary"
                      onClick={() =>
                        patchTitle(activeTitle.id, {
                          subtitleTracks: activeTitle.subtitleTracks.filter((_, i) => i !== idx),
                        })
                      }
                    >
                      ×
                    </button>
                  </div>
                ))}
              </div>

              <div style={{ padding: 10, background: "var(--panel-alt)", borderRadius: 6, display: "grid", gap: 6 }}>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                  <strong>Named Chapters ({activeTitle.chapters.length}) — I-Frame Snapped</strong>
                  <button
                    className="secondary"
                    onClick={() =>
                      patchTitle(activeTitle.id, {
                        chapters: [
                          ...activeTitle.chapters,
                          {
                            name: `Chapter ${activeTitle.chapters.length + 1}`,
                            gopIndex: (activeTitle.chapters.at(-1)?.gopIndex ?? 0) + 3,
                          },
                        ],
                      })
                    }
                  >
                    + Add Chapter
                  </button>
                </div>
                {activeTitle.chapters.map((ch, idx) => (
                  <div key={idx} style={{ display: "grid", gridTemplateColumns: "1fr 76px auto auto", gap: 4 }}>
                    <input
                      value={ch.name}
                      onChange={(e) => {
                        const next = [...activeTitle.chapters];
                        next[idx] = { ...ch, name: e.target.value };
                        patchTitle(activeTitle.id, { chapters: next });
                      }}
                    />
                    <input
                      type="number"
                      min={0}
                      value={ch.gopIndex}
                      title="0-based GOP I-frame index"
                      onChange={(e) => {
                        const next = [...activeTitle.chapters];
                        next[idx] = { ...ch, gopIndex: Math.max(0, Number(e.target.value) || 0) };
                        patchTitle(activeTitle.id, { chapters: next });
                      }}
                    />
                    <button
                      className={previewGop === ch.gopIndex ? "primary" : "secondary"}
                      title="Decode & preview this chapter's exact I-frame"
                      onClick={() => setPreviewGop(ch.gopIndex)}
                    >
                      View
                    </button>
                    <button
                      className="secondary"
                      disabled={activeTitle.chapters.length <= 1}
                      onClick={() =>
                        patchTitle(activeTitle.id, {
                          chapters: activeTitle.chapters.filter((_, i) => i !== idx),
                        })
                      }
                    >
                      ×
                    </button>
                  </div>
                ))}
                <div style={{ display: "grid", gap: 4, marginTop: 4 }}>
                  <div style={{ color: "var(--muted)", fontSize: 11 }}>
                    Snap CellTimes.txt frames or HH:MM:SS:FF timecodes to exact MPEG-2 I-frames:
                  </div>
                  <div style={{ display: "flex", gap: 6 }}>
                    <textarea
                      rows={2}
                      style={{ flex: 1 }}
                      value={cellTimesInput}
                      onChange={(e) => setCellTimesInput(e.target.value)}
                    />
                    <button
                      className="secondary"
                      onClick={async () => {
                        try {
                          const res = await snapChapters(
                            activeTitle.videoPath,
                            cellTimesInput,
                            project.settings.standard
                          );
                          setSnapResult(res);
                          patchTitle(activeTitle.id, {
                            chapters: res.chapters.map((c) => ({
                              name: `Ch ${c.index} (${c.snappedTc})`,
                              gopIndex: c.gopIndex,
                            })),
                          });
                        } catch (e) {
                          setBuildError(String(e));
                        }
                      }}
                    >
                      Snap to I-Frames
                    </button>
                  </div>
                  {snapResult && (
                    <div style={{ fontSize: 11, color: "var(--ok)" }}>
                      {snapResult.chapters.map((c) => (
                        <div key={c.index}>
                          Ch {c.index}: req {c.requestedTc} → GOP {c.gopIndex} (I-frame #{c.iframeNumber}, {c.snappedTc}, Δ{c.deltaFrames}f, {c.closedGop ? "Closed GOP" : "Open GOP"})
                        </div>
                      ))}
                    </div>
                  )}
                </div>
              </div>
            </div>

            {/* Live Chapter I-Frame Monitor & Title Subtitle PGC_CLUT Palette Editor */}
            <div
              style={{
                display: "grid",
                gridTemplateColumns: "minmax(340px, 1.35fr) minmax(280px, 1fr)",
                gap: 12,
                padding: 12,
                background: "var(--panel-alt)",
                border: "1px solid var(--border)",
                borderRadius: 8,
              }}
            >
              {/* Left: Live MPEG-2 I-Frame Monitor + Transparent Subtitle Overlay */}
              <div style={{ display: "grid", gap: 8, alignContent: "start" }}>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 6 }}>
                  <strong>
                    Chapter I-Frame &amp; Subtitle Monitor ({frameWidth}×{frameHeight} {project.settings.standard})
                  </strong>
                  <div style={{ display: "flex", gap: 4, alignItems: "center" }}>
                    <button
                      className="secondary"
                      disabled={previewGop <= 0}
                      onClick={() => setPreviewGop((g) => Math.max(0, g - 1))}
                    >
                      ◀ GOP
                    </button>
                    <input
                      type="number"
                      min={0}
                      style={{ width: 64, textAlign: "center" }}
                      value={previewGop}
                      title="0-based MPEG-2 GOP / I-frame index"
                      onChange={(e) => setPreviewGop(Math.max(0, Number(e.target.value) || 0))}
                    />
                    <button className="secondary" onClick={() => setPreviewGop((g) => g + 1)}>
                      GOP ▶
                    </button>
                  </div>
                </div>

                {/* Monitor viewport */}
                <div
                  style={{
                    position: "relative",
                    width: "100%",
                    aspectRatio: project.settings.aspect === "16:9" ? "16 / 9" : "4 / 3",
                    background: "radial-gradient(circle at 50% 40%, #1d2738 0%, #0d121b 100%)",
                    borderRadius: 6,
                    overflow: "hidden",
                    border: "1px solid var(--border-strong)",
                  }}
                >
                  {frameDataUrl ? (
                    <img
                      src={frameDataUrl}
                      alt={`GOP ${previewGop} I-frame`}
                      style={{ width: "100%", height: "100%", objectFit: "fill", display: "block" }}
                    />
                  ) : (
                    <div
                      style={{
                        position: "absolute",
                        inset: 0,
                        display: "grid",
                        placeItems: "center",
                        textAlign: "center",
                        padding: 16,
                        color: "var(--muted)",
                      }}
                    >
                      <div>
                        <div style={{ fontSize: 13, color: "var(--text)", marginBottom: 4 }}>
                          {frameLoading
                            ? `Decoding MPEG-2 I-frame #${previewGop}…`
                            : activeTitle.videoPath.trim()
                              ? "I-Frame Monitor Ready"
                              : "Select a Title .m2v Video Stream to Scrub Real I-Frames"}
                        </div>
                        <div style={{ fontSize: 11 }}>
                          GOP #{previewGop} ·{" "}
                          {activeTitle.chapters.find((c) => c.gopIndex === previewGop)?.name ?? "Non-chapter GOP"}
                        </div>
                      </div>
                    </div>
                  )}

                  {/* Action-safe (90%) & Title-safe (80%) broadcast guides */}
                  <div
                    style={{
                      position: "absolute",
                      inset: "5%",
                      border: "1px dashed rgba(255,255,255,0.14)",
                      pointerEvents: "none",
                    }}
                  />
                  <div
                    style={{
                      position: "absolute",
                      inset: "10%",
                      border: "1px dashed rgba(94,174,255,0.18)",
                      pointerEvents: "none",
                    }}
                  />

                  {/* Live Decoded SPU Subtitle Overlay OR Live CLUT Sample Bar */}
                  {showSubOverlay && subPreview && (
                    <img
                      src={subPreview.pngDataUrl}
                      alt={`Subtitle event ${subPreview.eventIndex}`}
                      style={{
                        position: "absolute",
                        left: `${(subPreview.x / frameWidth) * 100}%`,
                        top: `${(subPreview.y / frameHeight) * 100}%`,
                        width: `${(subPreview.width / frameWidth) * 100}%`,
                        height: `${(subPreview.height / frameHeight) * 100}%`,
                        pointerEvents: "none",
                        imageRendering: "pixelated",
                      }}
                    />
                  )}
                  {showSubOverlay && !subPreview && (
                    <div
                      style={{
                        position: "absolute",
                        left: "12%",
                        right: "12%",
                        bottom: "11%",
                        textAlign: "center",
                        pointerEvents: "none",
                      }}
                    >
                      <span
                        style={{
                          display: "inline-block",
                          padding: "3px 10px",
                          borderRadius: 4,
                          fontSize: 14,
                          fontWeight: 700,
                          letterSpacing: 0.3,
                          color: ycbcrToCssHex(titleClut[1]),
                          background: "rgba(0,0,0,0.45)",
                          textShadow: `-1px -1px 0 ${ycbcrToCssHex(titleClut[0])}, 1px -1px 0 ${ycbcrToCssHex(titleClut[0])}, -1px 1px 0 ${ycbcrToCssHex(titleClut[0])}, 1px 1px 0 ${ycbcrToCssHex(titleClut[0])}`,
                        }}
                      >
                        Subtitle CLUT Preview (Pattern #1 / Outline #0)
                      </span>
                    </div>
                  )}
                </div>

                {/* Chapter quick-jump pills & subtitle event stepper */}
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 6 }}>
                  <div style={{ display: "flex", gap: 4, flexWrap: "wrap" }}>
                    {activeTitle.chapters.map((ch, idx) => (
                      <button
                        key={idx}
                        className={previewGop === ch.gopIndex ? "primary" : "secondary"}
                        style={{ padding: "2px 7px", fontSize: 11 }}
                        onClick={() => setPreviewGop(ch.gopIndex)}
                      >
                        Ch {idx + 1} (G{ch.gopIndex})
                      </button>
                    ))}
                  </div>
                  <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                    <label style={{ display: "flex", alignItems: "center", gap: 4, fontSize: 11, cursor: "pointer" }}>
                      <input
                        type="checkbox"
                        checked={showSubOverlay}
                        onChange={(e) => setShowSubOverlay(e.target.checked)}
                      />
                      Sub Overlay
                    </label>
                    {activeTitle.subtitleTracks.length > 0 && (
                      <>
                        <select
                          style={{ fontSize: 11 }}
                          value={selectedSubTrackIdx}
                          onChange={(e) => {
                            setSelectedSubTrackIdx(Number(e.target.value));
                            setSubEventIdx(0);
                          }}
                        >
                          {activeTitle.subtitleTracks.map((tr, i) => (
                            <option key={i} value={i}>
                              Sub {i + 1} ({tr.language})
                            </option>
                          ))}
                        </select>
                        <button
                          className="secondary"
                          style={{ padding: "2px 6px", fontSize: 11 }}
                          disabled={subEventIdx <= 0}
                          onClick={() => setSubEventIdx((i) => Math.max(0, i - 1))}
                        >
                          ◀
                        </button>
                        <span style={{ fontSize: 11, color: "var(--muted)" }}>
                          #{subEventIdx + 1}
                          {subPreview ? `/${subPreview.eventCount}` : ""}
                        </span>
                        <button
                          className="secondary"
                          style={{ padding: "2px 6px", fontSize: 11 }}
                          disabled={subPreview ? subEventIdx + 1 >= subPreview.eventCount : false}
                          onClick={() => setSubEventIdx((i) => i + 1)}
                        >
                          ▶
                        </button>
                      </>
                    )}
                  </div>
                </div>
                {frameError && <div className="badge err">{frameError}</div>}
                {subError && <div className="badge warn">{subError}</div>}
                {subPreview && (
                  <div style={{ fontSize: 11, color: "var(--muted)" }}>
                    SPU #{subPreview.eventIndex + 1} · PTS {(subPreview.ptsMs / 1000).toFixed(2)}s ·{" "}
                    {subPreview.width}×{subPreview.height} @ ({subPreview.x},{subPreview.y}) · CLUT [
                    {subPreview.colors.join(",")}] · Alpha [{subPreview.contrast.join(",")}]
                    {subPreview.forced ? " · FORCED" : ""}
                  </div>
                )}
              </div>

              {/* Right: Title PGC_CLUT (16-Color Subtitle Palette) Editor */}
              <div style={{ display: "grid", gap: 8, alignContent: "start" }}>
                <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6 }}>
                  <strong>Title Subtitle Palette (PGC_CLUT)</strong>
                  <select
                    style={{ fontSize: 11 }}
                    value=""
                    onChange={(e) => {
                      const preset = SUBTITLE_CLUT_PRESETS[e.target.value];
                      if (preset) patchTitle(activeTitle.id, { clut: [...preset] });
                    }}
                  >
                    <option value="">Apply Preset…</option>
                    {Object.keys(SUBTITLE_CLUT_PRESETS).map((k) => (
                      <option key={k} value={k}>
                        {k}
                      </option>
                    ))}
                  </select>
                </div>

                <div style={{ display: "grid", gridTemplateColumns: "repeat(8, 1fr)", gap: 5 }}>
                  {titleClut.map((entry, idx) => {
                    const hex = ycbcrToCssHex(entry);
                    const isSel = selectedClutIdx === idx;
                    return (
                      <button
                        key={idx}
                        type="button"
                        title={`CLUT #${idx}: ${hex} (0x${entry.toString(16).padStart(8, "0")})`}
                        onClick={() => setSelectedClutIdx(idx)}
                        style={{
                          height: 28,
                          padding: 0,
                          borderRadius: 4,
                          background: hex,
                          border: isSel ? "2px solid var(--accent)" : "1px solid var(--border-strong)",
                          color: ((entry >> 16) & 0xff) > 140 ? "#000" : "#fff",
                          fontSize: 10,
                          fontWeight: 700,
                          cursor: "pointer",
                        }}
                      >
                        {idx}
                      </button>
                    );
                  })}
                </div>

                <div
                  style={{
                    display: "grid",
                    gridTemplateColumns: "auto 1fr auto",
                    gap: 8,
                    alignItems: "center",
                    padding: 8,
                    background: "var(--panel)",
                    borderRadius: 6,
                    border: "1px solid var(--border)",
                  }}
                >
                  <input
                    type="color"
                    value={ycbcrToCssHex(titleClut[selectedClutIdx])}
                    onChange={(e) => {
                      const next = [...titleClut];
                      next[selectedClutIdx] = cssHexToYcbcr(e.target.value);
                      patchTitle(activeTitle.id, { clut: next });
                    }}
                    style={{ width: 38, height: 30, padding: 0, border: "none", background: "transparent", cursor: "pointer" }}
                  />
                  <div style={{ fontSize: 11 }}>
                    <div>
                      <strong>Entry #{selectedClutIdx}</strong> · {ycbcrToCssHex(titleClut[selectedClutIdx]).toUpperCase()}
                    </div>
                    <div style={{ color: "var(--muted)" }}>
                      YCbCr 0x{titleClut[selectedClutIdx].toString(16).toUpperCase().padStart(8, "0")} (Y=
                      {(titleClut[selectedClutIdx] >> 16) & 0xff}, Cr={(titleClut[selectedClutIdx] >> 8) & 0xff}, Cb=
                      {titleClut[selectedClutIdx] & 0xff})
                    </div>
                  </div>
                  <button
                    className="secondary"
                    style={{ fontSize: 11 }}
                    onClick={() => patchTitle(activeTitle.id, { clut: [...DEFAULT_PGC_CLUT] })}
                  >
                    Reset
                  </button>
                </div>

                <div style={{ fontSize: 11, color: "var(--muted)", lineHeight: 1.45 }}>
                  DVD subtitle streams (<code>.sup</code>, <code>.sst</code>, <code>.son</code>) index into this 16-color
                  Title <code>PGC_CLUT</code> (baked into <code>VTS_xx_0.IFO</code> on build). Typically entry <strong>0</strong>{" "}
                  is outline/shadow and entries <strong>1–3</strong> are text fill &amp; anti-aliasing.
                </div>
              </div>
            </div>

            {/* Title Pre/Post Scripts */}
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8 }}>
              <label>
                Title Pre-Script (.qvm)
                <textarea
                  rows={2}
                  style={{ width: "100%", marginTop: 3 }}
                  value={activeTitle.preScript}
                  onChange={(e) => patchTitle(activeTitle.id, { preScript: e.target.value })}
                />
              </label>
              <label>
                Title Post-Script (.qvm)
                <textarea
                  rows={2}
                  style={{ width: "100%", marginTop: 3 }}
                  value={activeTitle.postScript}
                  onChange={(e) => patchTitle(activeTitle.id, { postScript: e.target.value })}
                />
              </label>
            </div>
          </div>
        </div>
      )}

      {lbReport && (
        <div className="card">
          <h3 style={{ marginTop: 0 }}>
            DVD-9 Dual-Layer Break Planner ({lbReport.totalSectors.toLocaleString()} sectors ·{" "}
            {lbReport.isDvd9 ? "DVD-9 Required" : "Fits on DVD-5"})
          </h3>
          {lbReport.plans.length === 0 ? (
            <div className="mono" style={{ fontSize: 12, color: "var(--muted)" }}>
              No dual-layer break needed (or no cells in valid L0 ≥ L1 range).
            </div>
          ) : (
            <div className="mono" style={{ display: "grid", gap: 6, maxHeight: 160, overflow: "auto", fontSize: 12 }}>
              {lbReport.plans.slice(0, 8).map((p, i) => (
                <div key={i} style={{ padding: 8, background: "var(--panel-alt)", borderRadius: 6 }}>
                  <strong>{p.label}</strong> — L0: {p.l0Sectors.toLocaleString()} · L1: {p.l1Sectors.toLocaleString()} · ECC Pad: +{p.preGapPadSectors}{" "}
                  <span className="badge ok">{p.eccAligned ? "L0 % 16 == 0" : "Unaligned"}</span>
                </div>
              ))}
            </div>
          )}
        </div>
      )}

      <div className="card">
        <h3 style={{ marginTop: 0 }}>One-Click Build (VIDEO_TS + Baked SPU Highlights + UDF 1.02 ISO)</h3>
        <div className="mono" style={{ display: "grid", gap: 10, fontSize: 12 }}>
          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8 }}>
            <div>
              <div style={{ marginBottom: 3 }}>Output Disc Root Directory</div>
              <div style={{ display: "flex", gap: 6 }}>
                <input
                  style={{ flex: 1 }}
                  value={project.settings.outputDir}
                  onChange={(e) => patchSettings({ outputDir: e.target.value })}
                />
                <button
                  className="secondary"
                  onClick={() =>
                    onBrowse("Select Output Directory", "dir", project.settings.outputDir, (p) =>
                      patchSettings({ outputDir: p })
                    )
                  }
                >
                  Browse…
                </button>
              </div>
            </div>
            <div>
              <div style={{ marginBottom: 3 }}>Optional Output `.iso` Path</div>
              <input
                style={{ width: "100%" }}
                value={project.settings.isoPath}
                onChange={(e) => patchSettings({ isoPath: e.target.value })}
                placeholder="/path/to/output.iso"
              />
            </div>
          </div>

          <div style={{ display: "flex", gap: 10, alignItems: "center", flexWrap: "wrap" }}>
            <button className="primary" disabled={building} onClick={handleBuild}>
              {building
                ? "Compiling & Mastering…"
                : `Build Disc (${project.menus.length} Menu(s) · ${project.titles.length} Title(s))`}
            </button>
            {buildReport && (
              <>
                <button className="secondary" onClick={() => onOpenBuiltDisc(buildReport.videoTsDir)}>
                  Open VIDEO_TS in Verifier &amp; VM
                </button>
                {buildReport.isoPath && (
                  <button className="secondary" onClick={() => onOpenBuiltDisc(buildReport.isoPath!)}>
                    Open .ISO in Verifier &amp; VM
                  </button>
                )}
              </>
            )}
          </div>

          {buildError && <div className="badge err">{buildError}</div>}

          {buildReport && (
            <div
              style={{
                padding: 12,
                borderRadius: 6,
                background: "var(--panel-alt)",
                border: "1px solid var(--border)",
                display: "grid",
                gap: 6,
              }}
            >
              <div>
                <span className={`badge ${buildReport.ok ? "ok" : "err"}`}>
                  {buildReport.ok ? "BUILD & VERIFY PASSED" : "VERIFY REPORTED ERRORS"}
                </span>{" "}
                Volume <strong>{buildReport.volumeId}</strong> · {buildReport.totalSectors} sectors ·{" "}
                {buildReport.verifyErrors} error(s), {buildReport.verifyWarnings} warning(s)
              </div>
              <div style={{ color: "var(--muted)" }}>
                VIDEO_TS: {buildReport.videoTsDir}
                {buildReport.isoPath ? ` · ISO: ${buildReport.isoPath}` : ""}
              </div>
              <div style={{ color: "var(--muted)" }}>
                Files ({buildReport.files.length}): {buildReport.files.join(", ")}
              </div>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
