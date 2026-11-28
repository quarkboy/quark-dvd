import { RemoveObjectDialog } from "../components/RemoveObjectDialog";
import { TitleEndEditor } from "../components/TitleEndEditor";
import { TitleOverlayProof } from "../components/TitleOverlayProof";
import { EditQvm } from "../components/QvmEditor";
import { ChapterEditDialog, ChapterPosition } from "../components/ChapterEditDialog";
import { commitChapterEdit, reviewChapterEdit, type ChapterReview } from "../domain/chapterEdit";
import { TitleTracks } from "../components/TitleTracks";
import { ChapterMarks } from "../components/ChapterMarks";
import { PuoMaskEditor } from "../components/PuoMaskEditor";
import { AdvancedVobPanel } from "../components/AdvancedVobPanel";
import { useEffect, useState } from "react";
import {
  AssetProbe,
  type ChapterTimeline,
  quark,
  PreflightFinding,
  DEFAULT_PGC_CLUT,
  ProjectTitle,
  QuarkProject,
  SubtitlePreviewResult,
  cssHexToYcbcr,
  decodeChapterStill,
  decodeSubtitlePreview,
  probeAsset,
  ycbcrToCssHex,
} from "../api/quark";

function frameTimecode(frame: number | undefined, fps: number) {
  if (frame === undefined) return "—";
  const seconds = Math.floor(frame / fps);
  return [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60, seconds % 60, frame % fps]
    .map((n) => String(n).padStart(2, "0"))
    .join(":");
}

function gopForPtsMs(starts: number[], fps: number, ptsMs: number): number {
  if (starts.length === 0 || fps <= 0 || ptsMs <= 0) return 0;
  const targetFrame = (ptsMs / 1000) * fps;
  let lo = 0;
  let hi = starts.length - 1;
  while (lo < hi) {
    const mid = (lo + hi + 1) >> 1;
    if (starts[mid] <= targetFrame) lo = mid;
    else hi = mid - 1;
  }
  if (lo + 1 < starts.length && starts[lo + 1] - targetFrame < targetFrame - starts[lo]) {
    return lo + 1;
  }
  return lo;
}

const SUBTITLE_CLUT_PRESETS: Record<string, number[]> = {
  "Standard (White + Outline)": [...DEFAULT_PGC_CLUT],
  "Cinema Yellow": [0x00108080, 0x00d29210, 0x00eb8080, 0x00408080, ...DEFAULT_PGC_CLUT.slice(4)],
  "Broadcast Cyan": [0x00108080, 0x00aa10a6, 0x00eb8080, 0x00296ef0, ...DEFAULT_PGC_CLUT.slice(4)],
};

export type TitleSection = "chapters" | "tracks" | "settings";

interface Props {
  selectedTitleId: string;
  setSelectedTitleId: (id: string) => void;
  previewGop: number;
  setPreviewGop: React.Dispatch<React.SetStateAction<number>>;
  onTestEnd: (id: string) => void;
  onSceneMenu: (title: ProjectTitle) => void;
  visible: boolean;
  section: TitleSection;
  setSection: (section: TitleSection) => void;
  project: QuarkProject;
  onChangeProject: (project: QuarkProject, label?: string) => void;
  onBrowse: (
    title: string,
    mode: "dir" | "file",
    initialPath: string,
    onPick: (p: string) => void
  ) => void;
  editFinding: PreflightFinding | null;
}

export function TimelineView({
  visible,
  section,
  setSection,
  project,
  onChangeProject,
  onBrowse,
  editFinding,
  selectedTitleId,
  setSelectedTitleId,
  previewGop,
  setPreviewGop,
  onSceneMenu,
  onTestEnd,
}: Props) {
  const [review, setReview] = useState<ChapterReview | null>(null);
  const [probes, setProbes] = useState<Record<string, AssetProbe | string>>({});
  // Live MPEG-2 I-frame chapter scrubber & Title Subtitle CLUT preview state
  const [frameDataUrl, setFrameDataUrl] = useState<string>("");
  const [frameLoading, setFrameLoading] = useState<boolean>(false);
  const [frameError, setFrameError] = useState<string | null>(null);

  const [selectedSubTrackIdx, setSelectedSubTrackIdx] = useState<number>(0);
  const [subEventIdx, setSubEventIdx] = useState<number>(0);
  const [showSubOverlay, setShowSubOverlay] = useState<boolean>(true);
  const [subPreview, setSubPreview] = useState<SubtitlePreviewResult | null>(null);
  const [subError, setSubError] = useState<string | null>(null);
  const [selectedClutIdx, setSelectedClutIdx] = useState<number>(1);

  const activeTitle = project.titles.find((t) => t.id === selectedTitleId) ?? project.titles[0];
  const titleClut =
    activeTitle?.clut && activeTitle.clut.length === 16 ? activeTitle.clut : DEFAULT_PGC_CLUT;
  const originalClut =
    activeTitle?.originalClut && activeTitle.originalClut.length === 16
      ? activeTitle.originalClut
      : undefined;
  const isClutModified = !!originalClut && originalClut.some((v, i) => v !== titleClut[i]);
  const activeSubTrack =
    activeTitle?.subtitleTracks[selectedSubTrackIdx] ?? activeTitle?.subtitleTracks[0];
  const frameWidth = 720;
  const frameHeight = project.settings.standard === "PAL" ? 576 : 480;

  const [timeline, setTimeline] = useState<{ path: string; index: ChapterTimeline } | null>(null);
  const [indexError, setIndexError] = useState("");
  const source = activeTitle?.videoPath.trim() ?? "";
  const monitor = visible && section !== "settings";
  const index = timeline?.path === source ? timeline.index : null;
  const lastGop = index ? index.starts.length - 1 : undefined;
  const [decoded, setDecoded] = useState<{ path: string; gop: number } | null>(null);
  const exactFrame = decoded?.path === source && decoded.gop === previewGop && !!frameDataUrl;

  useEffect(() => {
    if (!monitor || !source) return;
    let live = true;
    setIndexError("");
    // Give the first still priority over indexing the remainder of the feature.
    const timer = window.setTimeout(() => {
      quark
        .chapterTimeline(source)
        .then((index) => {
          if (live) setTimeline({ path: source, index });
        })
        .catch((err) => {
          if (live) setIndexError(String(err));
        });
    }, 180);
    return () => {
      live = false;
      window.clearTimeout(timer);
    };
  }, [monitor, source]);

  useEffect(() => {
    setSelectedSubTrackIdx(0);
    setSubEventIdx(0);
  }, [activeTitle?.id]);

  useEffect(() => {
    setFrameError(null);
    if (!monitor || !source) {
      setFrameDataUrl("");
      setFrameLoading(false);
      setDecoded(null);
      return;
    }
    let live = true;
    setFrameLoading(true);
    const timer = window.setTimeout(() => {
      decodeChapterStill(source, previewGop)
        .then((url) => {
          if (live) {
            setFrameDataUrl(url);
            setDecoded({ path: source, gop: previewGop });
          }
        })
        .catch((err) => {
          if (live) {
            setFrameDataUrl("");
            setFrameError(String(err));
          }
        })
        .finally(() => {
          if (live) setFrameLoading(false);
        });
    }, 70);
    return () => {
      live = false;
      window.clearTimeout(timer);
    };
  }, [monitor, source, previewGop]);

  // Decode Subtitle SPU preview with live Title PGC_CLUT
  useEffect(() => {
    const spath = activeSubTrack?.path?.trim() ?? "";
    if (!visible || section !== "tracks" || !spath || !showSubOverlay) {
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
  }, [activeSubTrack?.path, subEventIdx, showSubOverlay, titleClut, visible, section]);

  // Seek the video I-frame preview to the GOP where the active subtitle event appears
  useEffect(() => {
    if (!visible || section !== "tracks" || !showSubOverlay || !source || !index) return;
    if (subPreview?.ptsMs === undefined) return;
    setPreviewGop(gopForPtsMs(index.starts, index.fps, subPreview.ptsMs));
  }, [
    visible,
    section,
    showSubOverlay,
    source,
    index,
    subPreview?.ptsMs,
    subPreview?.eventIndex,
    setPreviewGop,
  ]);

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

  const [removeId, setRemoveId] = useState("");

  const runProbe = async (key: string, path: string) => {
    if (!path.trim()) return;
    try {
      const res = await probeAsset(path);
      setProbes((prev) => ({ ...prev, [key]: res }));
    } catch (e) {
      setProbes((prev) => ({ ...prev, [key]: String(e) }));
    }
  };

  useEffect(() => {
    if (editFinding?.object !== "title" || activeTitle?.id !== editFinding.id) return;
    const node = document.querySelector<HTMLElement>(`[data-title-field="${editFinding.field}"]`);
    node?.scrollIntoView({ block: "center" });
    node?.focus();
  }, [editFinding, activeTitle?.id]);

  if (!activeTitle)
    return (
      <section className="card">
        <h1>Titles &amp; Chapters</h1>
        <button onClick={addTitle}>Add title</button>
      </section>
    );
  function proposeChapters(
    chapters: ProjectTitle["chapters"],
    move?: Parameters<typeof reviewChapterEdit>[3]
  ) {
    if (!activeTitle) return;
    const proposal = reviewChapterEdit(project, activeTitle, chapters, move);
    if (proposal.impacts.length || proposal.inspect.length || proposal.bankMenus.length)
      setReview(proposal);
    else onChangeProject(commitChapterEdit(proposal, new Map()), "chapter edit");
  }
  return (
    <div className="title-workspace">
      {removeId && (
        <RemoveObjectDialog
          project={project}
          removal={{ kind: "title", id: removeId }}
          onCancel={() => setRemoveId("")}
          onApply={(p) => {
            setRemoveId("");
            onChangeProject(p, "delete title");
            setSelectedTitleId(p.titles[0].id);
          }}
        />
      )}
      {review?.project === project && review.title === activeTitle && (
        <ChapterEditDialog
          review={review}
          onCancel={() => setReview(null)}
          onApply={(complete, choices) => {
            onChangeProject(commitChapterEdit(complete, choices), "chapter edit");
            setReview(null);
          }}
        />
      )}
      <header className="workspace-heading">
        <h1>Titles &amp; Chapters</h1>
        <span>{project.meta.name}</span>
      </header>
      <div className="title-toolbar">
        <label>
          Title
          <select
            aria-label="Selected title"
            title="Switch between titles in this project"
            value={activeTitle.id}
            onChange={(e) => setSelectedTitleId(e.target.value)}
          >
            {project.titles.map((t, i) => (
              <option key={t.id} value={t.id}>
                {i + 1} · {t.name} (VTS {t.vts})
              </option>
            ))}
          </select>
        </label>
        <button onClick={addTitle}>Add title</button>
      </div>
      <nav className="title-sections" aria-label="Title editor sections">
        {(
          [
            ["chapters", "Chapters"],
            ["tracks", "Audio & subtitles"],
            ["settings", "Title settings"],
          ] as const
        ).map(([id, label]) => (
          <button key={id} aria-pressed={section === id} onClick={() => setSection(id)}>
            {label}
          </button>
        ))}
      </nav>
      {section === "settings" && (
        <section className="card build-panel">
          <h2>Title properties</h2>
          <div style={{ display: "grid", gridTemplateColumns: "2fr 0.6fr 3fr", gap: 8 }}>
            <label>
              Title Name
              <input
                style={{ width: "100%", marginTop: 3 }}
                title="Display name for this title inside Quark Studio"
                value={activeTitle.name}
                onChange={(e) => patchTitle(activeTitle.id, { name: e.target.value })}
              />
            </label>
            <label>
              VTS #
              <input
                type="number"
                title="Video Title Set number (1–99); titles with different resolutions or audio layouts should use separate VTS numbers"
                min={1}
                max={99}
                style={{ width: "100%", marginTop: 3 }}
                value={activeTitle.vts}
                onChange={(e) =>
                  patchTitle(activeTitle.id, { vts: Math.max(1, Number(e.target.value) || 1) })
                }
              />
            </label>
            <div>
              <div style={{ marginBottom: 3 }}>Video Stream (.m2v / .m1v)</div>
              <div style={{ display: "flex", gap: 6 }}>
                <input
                  style={{ flex: 1 }}
                  title="Path to the prepared MPEG-2 (.m2v) or MPEG-1 (.m1v) video stream for this title"
                  data-title-field="video"
                  value={activeTitle.videoPath}
                  onChange={(e) => patchTitle(activeTitle.id, { videoPath: e.target.value })}
                  placeholder="(optional — synthetic stream used if blank)"
                />
                <button
                  className="secondary"
                  onClick={() =>
                    onBrowse(
                      "Select Title Video (.m2v)",
                      "file",
                      activeTitle.videoPath || project.settings.outputDir,
                      (p) => patchTitle(activeTitle.id, { videoPath: p })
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
              {probes[`vid:${activeTitle.id}`] &&
                (() => {
                  const p = probes[`vid:${activeTitle.id}`];
                  if (typeof p === "string") {
                    const isErr = /error|fail|missing|invalid|not found/i.test(p);
                    return (
                      <div className={isErr ? "badge err" : "badge ok"} style={{ marginTop: 4 }}>
                        {p}
                      </div>
                    );
                  }
                  const info = p as unknown as Record<string, unknown>;
                  const parts = [
                    info.width && info.height ? `${info.width}×${info.height}` : null,
                    info.fps ? `${info.fps} fps` : null,
                    info.aspect ? String(info.aspect) : null,
                    info.codec ? String(info.codec) : null,
                    info.duration ? `${info.duration}` : null,
                  ].filter(Boolean);
                  return (
                    <div className="badge ok" style={{ marginTop: 4 }}>
                      {parts.length ? parts.join(" · ") : JSON.stringify(p)}
                    </div>
                  );
                })()}
            </div>
          </div>
          <TitleEndEditor
            key={JSON.stringify([activeTitle.id, activeTitle.postScript])}
            project={project}
            title={activeTitle}
            onChange={onChangeProject}
            onTest={onTestEnd}
          />
          <details
            style={{
              padding: "8px 10px",
              background: "var(--panel-alt)",
              borderRadius: 6,
              fontSize: 12,
            }}
          >
            <summary style={{ cursor: "pointer", fontWeight: 600 }}>
              PGC Playback, Flow &amp; Parental Rating —{" "}
              <span
                className="mono"
                style={{ fontWeight: 400, color: "var(--muted)", fontSize: 11 }}
              >
                {(activeTitle.pgPlaybackMode ?? 0) === 0
                  ? "Sequential"
                  : (activeTitle.pgPlaybackMode ?? 0) >= 128
                    ? "Shuffle"
                    : "Random"}
                {(activeTitle.stillTime ?? 0) > 0 ? ` · Still ${activeTitle.stillTime}s` : ""}
                {(activeTitle.parentalLevel ?? 0) > 0
                  ? ` · Level ${activeTitle.parentalLevel}`
                  : " · Unrated"}
              </span>
            </summary>
            <div style={{ display: "grid", gap: 8, marginTop: 10 }}>
              <div style={{ display: "grid", gridTemplateColumns: "1.4fr 1fr 1.2fr", gap: 8 }}>
                <label>
                  PG Playback Mode
                  <select
                    style={{ width: "100%", marginTop: 3 }}
                    title="Controls chapter playback order: Sequential plays in order, Random picks chapters with repeats, Shuffle plays each once in random order"
                    value={activeTitle.pgPlaybackMode ?? 0}
                    onChange={(e) =>
                      patchTitle(activeTitle.id, { pgPlaybackMode: Number(e.target.value) })
                    }
                  >
                    <option value={0}>Sequential (Normal)</option>
                    <option value={2}>Random (2+ programs)</option>
                    <option value={130}>Shuffle (2+ programs)</option>
                  </select>
                </label>
                <label>
                  PGC Still Time (s, 255=∞)
                  <input
                    type="number"
                    title="Seconds to pause on the final frame after this title finishes (0 = no pause, 255 = pause forever)"
                    min={0}
                    max={255}
                    style={{ width: "100%", marginTop: 3 }}
                    value={activeTitle.stillTime ?? 0}
                    onChange={(e) =>
                      patchTitle(activeTitle.id, {
                        stillTime: Math.max(0, Math.min(255, parseInt(e.target.value, 10) || 0)),
                      })
                    }
                  />
                </label>
                <label>
                  Parental Level (PTL_MAIT)
                  <select
                    style={{ width: "100%", marginTop: 3 }}
                    title="DVD parental control age rating level for this title (0 = unrated / playable on all players)"
                    value={activeTitle.parentalLevel ?? 0}
                    onChange={(e) =>
                      patchTitle(activeTitle.id, { parentalLevel: Number(e.target.value) })
                    }
                  >
                    <option value={0}>0 — Unrated / None</option>
                    <option value={1}>1 — G (All Ages)</option>
                    <option value={2}>2 — PG</option>
                    <option value={3}>3 — PG-13</option>
                    <option value={4}>4 — R</option>
                    <option value={5}>5 — NC-17</option>
                    <option value={6}>6 — Level 6</option>
                    <option value={7}>7 — Level 7</option>
                    <option value={8}>8 — Level 8 (Adult)</option>
                  </select>
                </label>
              </div>
              <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: 8 }}>
                <label>
                  Next PGC # (0=none)
                  <input
                    type="number"
                    title="PGC number to jump to when pressing Next at the end of this title (0 = disabled)"
                    min={0}
                    max={65535}
                    style={{ width: "100%", marginTop: 3 }}
                    value={activeTitle.nextPgcNr ?? 0}
                    onChange={(e) =>
                      patchTitle(activeTitle.id, {
                        nextPgcNr: Math.max(0, parseInt(e.target.value, 10) || 0),
                      })
                    }
                  />
                </label>
                <label>
                  Prev PGC # (0=none)
                  <input
                    type="number"
                    title="PGC number to jump to when pressing Previous at the start of this title (0 = disabled)"
                    min={0}
                    max={65535}
                    style={{ width: "100%", marginTop: 3 }}
                    value={activeTitle.prevPgcNr ?? 0}
                    onChange={(e) =>
                      patchTitle(activeTitle.id, {
                        prevPgcNr: Math.max(0, parseInt(e.target.value, 10) || 0),
                      })
                    }
                  />
                </label>
                <label>
                  GoUp PGC # (0=none)
                  <input
                    type="number"
                    title="PGC number to jump to when pressing the Return / GoUp button on the remote (0 = disabled)"
                    min={0}
                    max={65535}
                    style={{ width: "100%", marginTop: 3 }}
                    value={activeTitle.goupPgcNr ?? 0}
                    onChange={(e) =>
                      patchTitle(activeTitle.id, {
                        goupPgcNr: Math.max(0, parseInt(e.target.value, 10) || 0),
                      })
                    }
                  />
                </label>
              </div>
            </div>
          </details>
          <details
            style={{
              padding: "8px 10px",
              background: "var(--panel-alt)",
              borderRadius: 6,
              fontSize: 12,
            }}
          >
            <summary style={{ cursor: "pointer", fontWeight: 600 }}>
              Advanced Title VM Scripts (.qvm)
            </summary>
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8, marginTop: 8 }}>
              <EditQvm
                owner={{ kind: "title", id: activeTitle.id, slot: "preScript" }}
                label="Edit title entry QVM…"
              />
              <EditQvm
                owner={{ kind: "title", id: activeTitle.id, slot: "postScript" }}
                label="Edit title end QVM…"
              />
            </div>
          </details>
          <PuoMaskEditor
            value={activeTitle.uopMask ?? 0}
            onChange={(uopMask) => patchTitle(activeTitle.id, { uopMask })}
            title="Title UOP / PUO"
          />
          <AdvancedVobPanel defaultDir={project.settings.outputDir || "."} onBrowse={onBrowse} />
          {project.titles.length > 1 && (
            <button className="secondary" onClick={() => setRemoveId(activeTitle.id)}>
              Delete title
            </button>
          )}
        </section>
      )}
      {section === "tracks" && (
        <TitleTracks
          key={activeTitle.id + JSON.stringify(editFinding)}
          title={activeTitle}
          assets={project.assets}
          onChange={(patch) => patchTitle(activeTitle.id, patch)}
          onSubtitle={(i) => {
            setSelectedSubTrackIdx(i);
            setSubEventIdx(0);
          }}
          initialIndex={editFinding?.id === activeTitle.id ? editFinding.trackIndex : undefined}
          initialKind={
            editFinding?.id === activeTitle.id && editFinding.field === "subtitle"
              ? "subtitle"
              : undefined
          }
        />
      )}
      {section === "tracks" && activeSubTrack?.path.toLowerCase().endsWith(".sup") && (
        <TitleOverlayProof
          key={[
            activeTitle.id,
            activeSubTrack.path,
            subPreview?.ptsMs,
            activeTitle.clut?.join(","),
          ].join("|")}
          project={project}
          title={activeTitle.id}
          track={activeTitle.subtitleTracks.indexOf(activeSubTrack)}
          start={subPreview ? subPreview.ptsMs + 50 : 0}
        />
      )}
      {section !== "settings" && (
        <div className="title-columns">
          <section className="card build-panel title-controls">
            {section === "chapters" ? (
              <>
                <div
                  style={{
                    padding: 10,
                    background: "var(--panel-alt)",
                    borderRadius: 6,
                    display: "grid",
                    gap: 6,
                  }}
                >
                  <div
                    style={{
                      display: "flex",
                      justifyContent: "space-between",
                      alignItems: "center",
                    }}
                  >
                    <h2>Chapters ({activeTitle.chapters.length})</h2>
                    <button className="secondary" onClick={() => onSceneMenu(activeTitle)}>
                      Create scene menu…
                    </button>
                  </div>
                  {activeTitle.chapters.map((ch, idx) => (
                    <div
                      key={idx}
                      style={{ display: "grid", gridTemplateColumns: "1fr 76px auto auto", gap: 4 }}
                    >
                      <input
                        title="Chapter label shown in Quark Studio and generated scene menus"
                        value={ch.name}
                        onChange={(e) => {
                          const next = [...activeTitle.chapters];
                          next[idx] = { ...ch, name: e.target.value };
                          patchTitle(activeTitle.id, { chapters: next });
                        }}
                      />
                      <ChapterPosition
                        key={JSON.stringify([activeTitle.id, idx, ch.gopIndex])}
                        value={ch.gopIndex}
                        last={lastGop}
                        taken={(gop) =>
                          !activeTitle.navigationPath &&
                          activeTitle.chapters.some((c, i) => i !== idx && c.gopIndex === gop)
                        }
                        onMove={(gopIndex) => {
                          const to = { ...ch, gopIndex };
                          const next = activeTitle.chapters.map((c, i) => (i === idx ? to : c));
                          if (!activeTitle.navigationPath)
                            next.sort((a, b) => a.gopIndex - b.gopIndex);
                          proposeChapters(next, { from: ch, to });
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
                        aria-label={`Remove chapter ${idx + 1}`}
                        disabled={activeTitle.chapters.length <= 1}
                        onClick={() =>
                          proposeChapters(activeTitle.chapters.filter((_, i) => i !== idx))
                        }
                      >
                        ×
                      </button>
                    </div>
                  ))}
                  <ChapterMarks
                    key={JSON.stringify([
                      activeTitle.id,
                      activeTitle.videoPath,
                      project.settings.standard,
                    ])}
                    title={activeTitle}
                    standard={project.settings.standard}
                    apply={proposeChapters}
                  />
                  {!activeTitle.navigationPath && activeTitle.chapters.length > 0 && (
                    <details style={{ marginTop: 6, fontSize: 12 }}>
                      <summary style={{ cursor: "pointer", fontWeight: 600 }}>
                        Per-Cell Still Time, Seamless &amp; Cell Commands (Slideshows / Galleries)
                      </summary>
                      <div style={{ display: "grid", gap: 6, marginTop: 8 }}>
                        {activeTitle.chapters.map((ch, idx) => (
                          <div
                            key={idx}
                            style={{
                              display: "grid",
                              gridTemplateColumns: "100px 72px auto 1fr",
                              gap: 6,
                              alignItems: "center",
                            }}
                          >
                            <span
                              className="mono"
                              style={{
                                overflow: "hidden",
                                textOverflow: "ellipsis",
                                whiteSpace: "nowrap",
                              }}
                              title={ch.name}
                            >
                              {idx + 1}. {ch.name}
                            </span>
                            <input
                              type="number"
                              min={0}
                              max={255}
                              title="Cell still pause in seconds (0 = none, 255 = infinite)"
                              placeholder="Still s"
                              value={ch.stillTime ?? 0}
                              onChange={(e) => {
                                const next = [...activeTitle.chapters];
                                next[idx] = {
                                  ...ch,
                                  stillTime: Math.max(
                                    0,
                                    Math.min(255, parseInt(e.target.value, 10) || 0)
                                  ),
                                };
                                patchTitle(activeTitle.id, { chapters: next });
                              }}
                            />
                            <label
                              style={{
                                display: "flex",
                                alignItems: "center",
                                gap: 4,
                                cursor: "pointer",
                              }}
                              title="Seamless playback joint with previous cell"
                            >
                              <input
                                type="checkbox"
                                title="Play smoothly across the boundary from the previous chapter without a pause"
                                disabled={idx === 0}
                                checked={Boolean(ch.seamless)}
                                onChange={(e) => {
                                  const next = [...activeTitle.chapters];
                                  next[idx] = { ...ch, seamless: e.target.checked };
                                  patchTitle(activeTitle.id, { chapters: next });
                                }}
                              />
                              <span>Seamless</span>
                            </label>
                            <input
                              className="mono"
                              title="Optional single QVM command executed when this chapter cell finishes"
                              placeholder="Optional cell QVM cmd (e.g. link_cn(1);)"
                              value={ch.cellCmd ?? ""}
                              onChange={(e) => {
                                const next = [...activeTitle.chapters];
                                next[idx] = { ...ch, cellCmd: e.target.value };
                                patchTitle(activeTitle.id, { chapters: next });
                              }}
                            />
                          </div>
                        ))}
                      </div>
                    </details>
                  )}
                </div>
              </>
            ) : (
              <>
                <div style={{ display: "grid", gap: 8, alignContent: "start" }}>
                  <div
                    style={{
                      display: "flex",
                      justifyContent: "space-between",
                      alignItems: "center",
                      gap: 6,
                    }}
                  >
                    <strong>Title Subtitle Palette (PGC_CLUT)</strong>
                    <select
                      style={{ fontSize: 11 }}
                      title="Apply a built-in subtitle color palette preset or restore this title's original palette"
                      value=""
                      onChange={(e) => {
                        if (e.target.value === "__original__" && originalClut) {
                          patchTitle(activeTitle.id, { clut: [...originalClut] });
                          return;
                        }
                        const preset = SUBTITLE_CLUT_PRESETS[e.target.value];
                        if (preset) {
                          patchTitle(activeTitle.id, {
                            clut: [...preset],
                            originalClut: originalClut ?? [...titleClut],
                          });
                        }
                      }}
                    >
                      <option value="">Apply Preset…</option>
                      {originalClut && <option value="__original__">Original Palette</option>}
                      {originalClut && <option value="__original__">Original Palette</option>}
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
                            border: isSel
                              ? "2px solid var(--accent)"
                              : "1px solid var(--border-strong)",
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
                      title={`Pick a new color for subtitle palette entry #${selectedClutIdx}`}
                      value={ycbcrToCssHex(titleClut[selectedClutIdx])}
                      onChange={(e) => {
                        const next = [...titleClut];
                        next[selectedClutIdx] = cssHexToYcbcr(e.target.value);
                        patchTitle(activeTitle.id, {
                          clut: next,
                          originalClut: originalClut ?? [...titleClut],
                        });
                      }}
                      style={{
                        width: 38,
                        height: 30,
                        padding: 0,
                        border: "none",
                        background: "transparent",
                        cursor: "pointer",
                      }}
                    />
                    <div style={{ fontSize: 11 }}>
                      <div>
                        <strong>Entry #{selectedClutIdx}</strong> ·{" "}
                        {ycbcrToCssHex(titleClut[selectedClutIdx]).toUpperCase()}
                      </div>
                      <div style={{ color: "var(--muted)" }}>
                        YCbCr 0x
                        {titleClut[selectedClutIdx].toString(16).toUpperCase().padStart(8, "0")} (Y=
                        {(titleClut[selectedClutIdx] >> 16) & 0xff}, Cr=
                        {(titleClut[selectedClutIdx] >> 8) & 0xff}, Cb=
                        {titleClut[selectedClutIdx] & 0xff})
                      </div>
                    </div>
                    <button
                      className="secondary"
                      style={{ fontSize: 11 }}
                      disabled={originalClut ? !isClutModified : false}
                      title={
                        originalClut
                          ? "Restore the title's original palette before preset or color edits"
                          : "Reset palette to standard DVD default"
                      }
                      onClick={() => {
                        if (originalClut) {
                          patchTitle(activeTitle.id, { clut: [...originalClut] });
                        } else {
                          patchTitle(activeTitle.id, {
                            clut: [...DEFAULT_PGC_CLUT],
                            originalClut: [...titleClut],
                          });
                        }
                      }}
                    >
                      {originalClut ? "Restore Original" : "Reset"}
                    </button>
                  </div>

                  <div style={{ fontSize: 11, color: "var(--muted)", lineHeight: 1.45 }}>
                    Prepared DVD subtitle streams (<code>.sup</code>) index into this 16-color Title{" "}
                    <code>PGC_CLUT</code> (baked into <code>VTS_xx_0.IFO</code> on build). Typically
                    entry <strong>0</strong> is outline/shadow and entries <strong>1–3</strong> are
                    text fill &amp; anti-aliasing.
                  </div>
                </div>
              </>
            )}
          </section>
          <section className="card build-panel title-monitor">
            <div style={{ display: "grid", gap: 8, alignContent: "start" }}>
              <div
                style={{
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  flexWrap: "wrap",
                  gap: 6,
                }}
              >
                <strong>{section === "tracks" ? "Subtitle preview" : "Chapter preview"}</strong>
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
                    aria-label="Preview GOP"
                    max={lastGop}
                    title="0-based MPEG-2 GOP index"
                    onChange={(e) =>
                      setPreviewGop(
                        Math.min(
                          lastGop ?? Number.MAX_SAFE_INTEGER,
                          Math.max(0, Math.trunc(Number(e.target.value) || 0))
                        )
                      )
                    }
                  />
                  <button
                    className="secondary"
                    disabled={lastGop !== undefined && previewGop >= lastGop}
                    onClick={() => setPreviewGop((g) => g + 1)}
                  >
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
                {exactFrame ? (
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
                        {activeTitle.chapters.find((c) => c.gopIndex === previewGop)?.name ??
                          "Non-chapter GOP"}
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
                {section === "tracks" && showSubOverlay && subPreview && (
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
              </div>
              {index && (
                <div className="title-scrubber">
                  <label>
                    Source timecode{" "}
                    <strong>{frameTimecode(index.starts[previewGop], index.fps)}</strong>
                    <input
                      type="range"
                      aria-label="Scrub title"
                      title="Scrub through the title's MPEG-2 keyframes (GOPs)"
                      min={0}
                      max={index.starts.length - 1}
                      value={Math.min(previewGop, index.starts.length - 1)}
                      onChange={(e) => setPreviewGop(Number(e.target.value))}
                    />
                  </label>
                  <small>
                    {index.starts.length.toLocaleString()} GOPs ·{" "}
                    {frameTimecode(index.totalFrames - 1, index.fps)} last frame
                  </small>
                </div>
              )}
              {!index && source && (
                <small role="status">{indexError || "Indexing title frames…"}</small>
              )}
              {section === "chapters" && (
                <button
                  className="primary"
                  disabled={
                    !exactFrame || activeTitle.chapters.some((c) => c.gopIndex === previewGop)
                  }
                  onClick={() => {
                    const chapters = [
                      ...activeTitle.chapters,
                      {
                        name: `Chapter at ${index ? frameTimecode(index.starts[previewGop], index.fps) : "GOP " + previewGop}`,
                        gopIndex: previewGop,
                      },
                    ];
                    if (!activeTitle.navigationPath)
                      chapters.sort((a, b) => a.gopIndex - b.gopIndex);
                    proposeChapters(chapters);
                  }}
                >
                  Add chapter at preview
                </button>
              )}
              {/* Chapter quick-jump pills & subtitle event stepper */}
              <div
                style={{
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  flexWrap: "wrap",
                  gap: 6,
                }}
              >
                {section === "tracks" && (
                  <div style={{ display: "flex", gap: 6, alignItems: "center" }}>
                    <label
                      title="Show or hide the live decoded subtitle graphic over the video preview"
                      style={{
                        display: "flex",
                        alignItems: "center",
                        gap: 4,
                        fontSize: 11,
                        cursor: "pointer",
                      }}
                    >
                      <input
                        type="checkbox"
                        title="Show or hide the live decoded subtitle graphic over the video preview"
                        checked={showSubOverlay}
                        onChange={(e) => setShowSubOverlay(e.target.checked)}
                      />
                      Sub Overlay
                    </label>
                    {activeTitle.subtitleTracks.length > 0 && (
                      <>
                        <select
                          style={{ fontSize: 11 }}
                          title="Choose which subtitle track to preview over the video"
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
                )}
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
          </section>
        </div>
      )}
    </div>
  );
}
