import { useState } from "react";
import type { ProjectAsset, ProjectTitle, TrackRef } from "../api/types";
import { mediaFilename } from "../domain/relinkMedia";
import {
  newTrack,
  trackKey,
  trackLimit,
  trackLanguage,
  type TrackKind,
} from "../domain/titleTracks";
import { useFileBrowser } from "../state/FileBrowserContext";

interface Props {
  title: ProjectTitle;
  assets: ProjectAsset[];
  onChange: (patch: Partial<ProjectTitle>) => void;
  onSubtitle: (position: number) => void;
  initialKind?: TrackKind;
  initialIndex?: number;
}

export function TitleTracks({
  title,
  assets,
  onChange,
  onSubtitle,
  initialKind,
  initialIndex,
}: Props) {
  const { pick } = useFileBrowser();
  const [kind, setKind] = useState<TrackKind>(
    initialKind ?? (title.audioTracks.length || !title.subtitleTracks.length ? "audio" : "subtitle")
  );
  const [index, setIndex] = useState(initialIndex ?? 0);
  const field = trackKey(kind);
  const tracks = title[field];
  const pos = Math.min(index, tracks.length - 1);
  const active = tracks[pos];
  const candidates = assets.filter((a) => a.category === (kind === "audio" ? "audio" : "subp"));
  function select(k: TrackKind, i: number) {
    setKind(k);
    setIndex(i);
    if (k === "subtitle") onSubtitle(i);
  }
  function patch(change: Partial<TrackRef>) {
    onChange({ [field]: tracks.map((t, i) => (i === pos ? { ...t, ...change } : t)) });
  }
  function add(k: TrackKind) {
    const track = newTrack(title, k);
    if (!track) return;
    const key = trackKey(k);
    onChange({ [key]: [...title[key], track] });
    select(k, title[key].length);
  }
  return (
    <div className="track-workspace">
      <section className="card track-list" aria-label="Title streams">
        {(["audio", "subtitle"] as const).map((k) => (
          <div key={k}>
            <div className="section-heading">
              <h2>
                {k === "audio" ? "Audio" : "Subtitles"} <small>{title[trackKey(k)].length}</small>
              </h2>
              <button
                className="secondary"
                disabled={title[trackKey(k)].length >= trackLimit(k)}
                onClick={() => add(k)}
              >
                Add {k}
              </button>
            </div>
            {title[trackKey(k)].map((t, i) => (
              <button
                key={i}
                className="track-choice"
                aria-pressed={k === kind && i === pos}
                onClick={() => select(k, i)}
              >
                <strong>{t.label || `${k === "audio" ? "Audio" : "Subtitle"} ${i + 1}`}</strong>
                <span>{trackLanguage(t.language)}</span>
                <small>{t.path ? mediaFilename(t.path) : "No media assigned"}</small>
              </button>
            ))}
          </div>
        ))}
      </section>
      <section className="card build-panel track-inspector">
        <h2>{active ? (kind === "audio" ? "Audio track" : "Subtitle track") : "Track details"}</h2>
        {active ? (
          <>
            <label>
              Track name
              <input
                title="Display label for this track inside Quark Studio"
                value={active.label}
                onChange={(e) => patch({ label: e.target.value })}
              />
            </label>
            <label>
              Language code{" "}
              <input
                title="Two-letter ISO 639-1 language code written to the DVD IFO (e.g. en, ja, es, fr)"
                list="track-languages"
                maxLength={2}
                value={active.language}
                placeholder="Unspecified"
                onChange={(e) => patch({ language: e.target.value.toLowerCase() })}
              />
            </label>
            <datalist id="track-languages">
              {[
                "en",
                "es",
                "fr",
                "de",
                "it",
                "ja",
                "ko",
                "zh",
                "pt",
                "nl",
                "sv",
                "pl",
                "ru",
                "ar",
                "hi",
              ].map((c) => (
                <option key={c} value={c}>
                  {trackLanguage(c)}
                </option>
              ))}
            </datalist>
            <details
              style={{
                padding: "8px 10px",
                background: "var(--panel-alt)",
                borderRadius: 6,
                fontSize: 12,
              }}
            >
              <summary style={{ cursor: "pointer", fontWeight: 600 }}>
                Advanced Stream Attributes (IFO) —{" "}
                <span
                  className="mono"
                  style={{ fontWeight: 400, color: "var(--muted)", fontSize: 11 }}
                >
                  Ext {active.codeExtension ?? 1}
                  {kind === "subtitle" && (active.subpModes ?? "all") !== "all"
                    ? ` · ${active.subpModes}`
                    : ""}
                  {active.physicalIndex != null ? ` · Stream ${active.physicalIndex}` : ""}
                </span>
              </summary>
              <div style={{ display: "grid", gap: 8, marginTop: 8 }}>
                {active.physicalIndex != null && (
                  <small>Physical stream index: {active.physicalIndex}</small>
                )}
                {kind === "audio" ? (
                  <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8 }}>
                    <label>
                      Code extension (IFO)
                      <select
                        title="Describes the audio track's role (Normal, Visually Impaired, or Director's Commentary) for DVD player menus"
                        value={active.codeExtension ?? 1}
                        onChange={(e) => patch({ codeExtension: Number(e.target.value) })}
                      >
                        <option value={0}>0 — Unspecified</option>
                        <option value={1}>1 — Normal</option>
                        <option value={2}>2 — Visually Impaired</option>
                        <option value={3}>3 — Director&apos;s Comments</option>
                        <option value={4}>4 — Alternate Director&apos;s Comments</option>
                      </select>
                    </label>
                    <label>
                      Application mode
                      <select
                        title="Optional DVD audio application flag (Unspecified for normal tracks, Karaoke, or Surround)"
                        value={active.applicationMode ?? 0}
                        onChange={(e) => patch({ applicationMode: Number(e.target.value) })}
                      >
                        <option value={0}>0 — Unspecified</option>
                        <option value={1}>1 — Karaoke</option>
                        <option value={2}>2 — Surround</option>
                      </select>
                    </label>
                  </div>
                ) : (
                  <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8 }}>
                    <label>
                      Code extension (IFO)
                      <select
                        title="Describes the subtitle track type (Normal, Captions, Forced, or Commentary) shown by DVD players"
                        value={active.codeExtension ?? 1}
                        onChange={(e) => patch({ codeExtension: Number(e.target.value) })}
                      >
                        <option value={0}>0 — Unspecified</option>
                        <option value={1}>1 — Normal</option>
                        <option value={2}>2 — Large</option>
                        <option value={3}>3 — Children</option>
                        <option value={5}>5 — Normal Captions (CC)</option>
                        <option value={6}>6 — Large Captions</option>
                        <option value={7}>7 — Children Captions</option>
                        <option value={9}>9 — Forced</option>
                        <option value={13}>13 — Director&apos;s Comments</option>
                        <option value={14}>14 — Large Director&apos;s Comments</option>
                        <option value={15}>15 — Director&apos;s Comments (Children)</option>
                      </select>
                    </label>
                    <label>
                      Display mode mapping
                      <select
                        title="Which TV aspect modes use this subtitle stream (leave on All display modes unless authoring separate wide/letterbox streams)"
                        value={active.subpModes ?? "all"}
                        onChange={(e) =>
                          patch({
                            subpModes: e.target.value as
                              "all" | "wide" | "letterbox" | "panscan" | "wide_lb",
                          })
                        }
                      >
                        <option value="all">All display modes</option>
                        <option value="wide">16:9 Wide only</option>
                        <option value="letterbox">4:3 Letterbox only</option>
                        <option value="panscan">4:3 Pan-Scan only</option>
                        <option value="wide_lb">16:9 Wide + 4:3 Letterbox</option>
                      </select>
                    </label>
                  </div>
                )}
              </div>
            </details>
            <label>
              Media file
              <div className="path-field">
                <input
                  title={
                    kind === "audio"
                      ? "Path to the prepared DVD audio stream (.ac3, .mp2, .dts, or .wav)"
                      : "Path to the prepared DVD subtitle stream (.sup)"
                  }
                  value={active.path}
                  onChange={(e) => patch({ path: e.target.value })}
                />
                <button
                  className="secondary"
                  onClick={async () => {
                    const file = await pick({
                      title: kind === "audio" ? "Choose title audio" : "Choose subtitle stream",
                      mode: "file",
                      initialPath: active.path,
                    });
                    if (file) patch({ path: file });
                  }}
                >
                  Browse…
                </button>
              </div>
            </label>
            {candidates.length > 0 && (
              <label>
                Use project asset
                <select
                  title="Pick a media file already imported into the Asset Library"
                  value={candidates.some((a) => a.path === active.path) ? active.path : ""}
                  onChange={(e) => patch({ path: e.target.value })}
                >
                  <option value="" disabled>
                    Choose a file
                  </option>
                  {candidates.map((a) => (
                    <option key={a.id} value={a.path}>
                      {a.name} · {mediaFilename(a.path)}
                    </option>
                  ))}
                </select>
              </label>
            )}
            <button
              className="secondary"
              onClick={() => {
                onChange({ [field]: tracks.filter((_, i) => i !== pos) });
                select(kind, Math.max(0, Math.min(pos, tracks.length - 2)));
              }}
            >
              Remove {kind} track
            </button>
          </>
        ) : (
          <p>Choose a track or add one to this title.</p>
        )}
      </section>
    </div>
  );
}
