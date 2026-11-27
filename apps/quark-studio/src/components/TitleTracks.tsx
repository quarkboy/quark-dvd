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
              <input value={active.label} onChange={(e) => patch({ label: e.target.value })} />
            </label>
            <label>
              Language code{" "}
              <input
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
            {active.physicalIndex != null && <small>Physical stream {active.physicalIndex}</small>}
            <label>
              Media file
              <div className="path-field">
                <input value={active.path} onChange={(e) => patch({ path: e.target.value })} />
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
