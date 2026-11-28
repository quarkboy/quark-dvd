import { useEffect, useRef, useState } from "react";
import { quark, type ProjectAsset, type QuarkProject } from "../api/quark";
import {
  candidateKind,
  createPreparedTitle,
  titleDestination,
  type TitleSelection,
  type TrackChoice,
} from "../domain/preparedTitle";
import { trackLimit } from "../domain/titleTracks";

function TrackList({
  kind,
  assets,
  chosen,
  onChange,
}: {
  kind: "audio" | "subtitle";
  assets: ProjectAsset[];
  chosen: TrackChoice[];
  onChange: (tracks: TrackChoice[]) => void;
}) {
  const label = kind === "audio" ? "Audio" : "Subtitle";
  function move(index: number, step: number) {
    const next = chosen.slice();
    [next[index], next[index + step]] = [next[index + step], next[index]];
    onChange(next);
  }
  return (
    <fieldset>
      <legend>{label} tracks</legend>
      {chosen.map((row, i) => (
        <div className="prepared-track" key={row.id}>
          <span>
            {i + 1}. {assets.find((a) => a.id === row.id)?.name}
          </span>
          <label>
            Language{" "}
            <input
              aria-label={label + " " + (i + 1) + " language"}
              title="Two-letter ISO 639-1 language code for this track (e.g. en, ja, fr)"
              value={row.language}
              maxLength={2}
              placeholder="e.g. en"
              onChange={(e) =>
                onChange(chosen.map((r, j) => (j === i ? { ...r, language: e.target.value } : r)))
              }
            />
          </label>
          <button
            type="button"
            aria-label={"Move " + label + " " + (i + 1) + " up"}
            disabled={i === 0}
            onClick={() => move(i, -1)}
          >
            ↑
          </button>
          <button
            type="button"
            aria-label={"Move " + label + " " + (i + 1) + " down"}
            disabled={i + 1 === chosen.length}
            onClick={() => move(i, 1)}
          >
            ↓
          </button>
          <button
            type="button"
            aria-label={"Remove " + label + " " + (i + 1)}
            onClick={() => onChange(chosen.filter((_, j) => j !== i))}
          >
            Remove
          </button>
        </div>
      ))}
      <select
        aria-label={"Add " + kind + " track"}
        title={`Add a prepared ${kind} asset from the library to this new title`}
        value=""
        disabled={chosen.length >= trackLimit(kind)}
        onChange={(e) => {
          if (e.target.value) onChange([...chosen, { id: e.target.value, language: "" }]);
        }}
      >
        <option disabled value="">
          Add {kind} track…
        </option>
        {assets
          .filter((a) => !chosen.some((r) => r.id === a.id))
          .map((a) => (
            <option key={a.id} value={a.id}>
              {a.name}
            </option>
          ))}
      </select>
    </fieldset>
  );
}

export function PreparedTitleDialog({
  project,
  onCancel,
  onCreate,
}: {
  project: QuarkProject;
  onCancel: () => void;
  onCreate: (project: QuarkProject, titleId: string) => void;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const current = useRef(project);
  current.current = project;
  const [eligible, setEligible] = useState<ProjectAsset[]>([]);
  const [excluded, setExcluded] = useState<string[]>([]);
  const [scanning, setScanning] = useState(true);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [name, setName] = useState("");
  const [choice, setChoice] = useState<TitleSelection>({ video: "", audio: [], subp: [] });
  const { starter, vts } = titleDestination(project);
  const sets = [
    ...new Set(
      [...project.titles, ...project.menus.filter((m) => m.domain === "VTSM")].map((t) => t.vts)
    ),
  ].sort((a, b) => a - b);
  const [targetVts, setTargetVts] = useState(starter?.vts ?? sets[0] ?? vts);
  useEffect(() => {
    const dialog = ref.current;
    dialog?.showModal();
    return () => dialog?.close();
  }, []);
  useEffect(() => {
    let active = true;
    setEligible([]);
    setExcluded([]);
    setScanning(true);
    async function scan() {
      for (const asset of project.assets.filter(candidateKind)) {
        try {
          if (!(await quark.checkTitleAsset(asset.path, project.settings.standard, false)))
            throw new Error("Stream check failed.");
          if (!active) return;
          setEligible((list) => [...list, asset]);
        } catch (e) {
          if (!active) return;
          setExcluded((list) => [...list, asset.name + " — " + String(e)]);
        }
      }
      if (active) setScanning(false);
    }
    void scan();
    return () => {
      active = false;
    };
  }, [project.assets, project.settings.standard]);
  async function create() {
    setBusy(true);
    setError("");
    try {
      const result = await createPreparedTitle(
        project,
        choice,
        name,
        quark.checkTitleAsset,
        targetVts
      );
      if (current.current !== project)
        throw new Error("Project changed. Review the selection and try again.");
      if (ref.current?.open) onCreate(result.project, result.title.id);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }
  const videos = eligible.filter((a) => a.category === "video");
  return (
    <dialog
      ref={ref}
      className="media-repair prepared-title"
      aria-labelledby="prepared-title-heading"
      onCancel={(e) => {
        e.preventDefault();
        onCancel();
      }}
    >
      <header>
        <h2 id="prepared-title-heading">Create title from assets</h2>
        <p>
          {project.settings.standard} ·{" "}
          {starter ? "Uses the empty Main Feature title" : "Prepared DVD streams"}
        </p>
      </header>
      <fieldset disabled={busy} className="prepared-inputs">
        <label>
          Video stream
          <select
            title="Select the prepared MPEG-2 video asset for this new title"
            value={choice.video}
            onChange={(e) => {
              const video = videos.find((a) => a.id === e.target.value);
              setChoice({ ...choice, video: video?.id ?? "" });
              if (
                !name.trim() ||
                name === videos.find((a) => a.id === choice.video)?.name.replace(/\.[^.]+$/, "")
              )
                setName(video?.name.replace(/\.[^.]+$/, "") ?? "");
            }}
          >
            <option value="">Choose MPEG-2 video…</option>
            {videos.map((a) => (
              <option key={a.id} value={a.id}>
                {a.name}
              </option>
            ))}
          </select>
        </label>
        {!starter && (
          <label>
            Title set
            <select
              title="Choose which Video Title Set (VTS) to place this title in, or create a new one"
              value={targetVts}
              onChange={(e) => setTargetVts(Number(e.target.value))}
            >
              {sets.map((n) => (
                <option value={n} key={n}>
                  VTS {n}
                </option>
              ))}
              {vts <= 99 && <option value={vts}>New title set {vts}</option>}
            </select>
          </label>
        )}
        <label>
          Title name
          <input
            title="Display name for the new title in Quark Studio"
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
        </label>
        <TrackList
          kind="audio"
          chosen={choice.audio}
          assets={eligible.filter((a) => a.category === "audio")}
          onChange={(audio) => setChoice({ ...choice, audio })}
        />
        <TrackList
          kind="subtitle"
          chosen={choice.subp}
          assets={eligible.filter((a) => a.category === "subp")}
          onChange={(subp) => setChoice({ ...choice, subp })}
        />
      </fieldset>
      {scanning ? (
        <span role="status">Checking library streams…</span>
      ) : (
        !videos.length && (
          <span>
            Import a prepared {project.settings.standard} MPEG-2 video into the Asset Library to
            create a title.
          </span>
        )
      )}
      {!!excluded.length && (
        <details>
          <summary>Unavailable streams ({excluded.length})</summary>
          <ul>
            {excluded.map((reason, i) => (
              <li key={i}>{reason}</li>
            ))}
          </ul>
        </details>
      )}
      {error && <p role="alert">{error}</p>}
      <footer className="build-actions">
        <button onClick={onCancel}>Cancel</button>
        <button
          className="primary"
          disabled={busy || !name.trim() || !videos.some((a) => a.id === choice.video)}
          onClick={() => void create()}
        >
          {busy ? "Checking selected streams…" : "Create title"}
        </button>
      </footer>
    </dialog>
  );
}
