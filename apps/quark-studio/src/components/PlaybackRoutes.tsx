import { useEffect, useRef, useState } from "react";
import {
  isTauri,
  quark,
  type Checkpoint,
  type PlaybackRoute,
  type QuarkProject,
  type RouteAction,
  type RouteStep,
  type VmSnapshot,
} from "../api/quark";
import type { BuiltDisc } from "../domain/buildTest";
import {
  actionLabels,
  checkpointLabels,
  observe,
  replayRoute,
  type RouteResult,
} from "../domain/playbackRoutes";

interface Props {
  project: QuarkProject;
  built: BuiltDisc | null;
  ready: boolean;
  disabled: boolean;
  request: number;
  prepare: () => Promise<BuiltDisc | undefined>;
  onChange: (project: QuarkProject) => void;
}
interface Recording {
  session: string;
  completed: number;
  steps: RouteStep[];
  snapshots: VmSnapshot[];
  interrupted?: boolean;
}
type Results = { completed: number; rows: Record<string, RouteResult> };
const directions = ["up", "left", "activate", "right", "down"] as const;
const arrows = { up: "↑", left: "←", activate: "OK", right: "→", down: "↓" };

export function PlaybackRoutes({
  project,
  built,
  ready,
  disabled,
  request,
  prepare,
  onChange,
}: Props) {
  const routes = project.playbackRoutes ?? [];
  const [draft, setDraft] = useState<Recording | null>(null);
  const [name, setName] = useState("");
  const [selected, setSelected] = useState(0);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const [results, setResults] = useState<Results | null>(null);
  const panel = useRef<HTMLElement>(null);
  const owned = useRef(false);
  const recordingSession = useRef("");
  const alive = useRef(false);
  const buildSeen = useRef(built?.completed);
  const pending = useRef<{ build: BuiltDisc; routes: PlaybackRoute[] } | null>(null);
  const latest = useRef(project);
  latest.current = project;
  function closeRecording() {
    const session = recordingSession.current;
    recordingSession.current = "";
    if (session) void quark.closeRoute(session).catch(() => {});
  }
  useEffect(() => {
    alive.current = true;
    return () => {
      alive.current = false;
      closeRecording();
    };
  }, []);
  useEffect(() => {
    if (request) {
      panel.current?.scrollIntoView({ block: "start" });
      panel.current?.focus({ preventScroll: true });
    }
  }, [request]);

  async function work(task: () => Promise<void>) {
    if (owned.current) return;
    owned.current = true;
    setBusy(true);
    setError("");
    try {
      await task();
    } catch (e) {
      if (alive.current) setError(String(e));
    } finally {
      owned.current = false;
      if (alive.current) setBusy(false);
    }
  }
  function start() {
    void work(async () => {
      const artifact = await prepare();
      if (!artifact || !alive.current) return;
      const session = crypto.randomUUID();
      recordingSession.current = session;
      const first = await quark.routeStep(
        session,
        "boot",
        artifact.report.isoPath || artifact.report.videoTsDir
      );
      if (!alive.current) {
        void quark.closeRoute(session).catch(() => {});
        return;
      }
      setDraft({
        session,
        completed: artifact.completed,
        steps: [{ action: "boot", expect: {} }],
        snapshots: [first],
      });
      setSelected(0);
      setName("");
    });
  }
  function step(action: RouteAction) {
    if (!draft || !ready || draft.completed !== built?.completed) return;
    void work(async () => {
      try {
        const snap = await quark.routeStep(draft.session, action);
        if (!alive.current) return;
        setSelected(draft.steps.length);
        setDraft({
          ...draft,
          steps: [...draft.steps, { action, expect: {} }],
          snapshots: [...draft.snapshots, snap],
        });
      } catch (e) {
        if (alive.current) setDraft({ ...draft, interrupted: true });
        throw e;
      }
    });
  }

  function rewind(keep: number) {
    if (!draft || !built || !ready || built.completed !== draft.completed) return;
    void work(async () => {
      const snapshots: VmSnapshot[] = [];
      const steps = draft.steps.slice(0, keep);
      try {
        for (const s of steps) {
          if (!alive.current) return;
          snapshots.push(
            await quark.routeStep(
              draft.session,
              s.action,
              s.action === "boot" ? built.report.isoPath || built.report.videoTsDir : undefined
            )
          );
        }
        if (alive.current) {
          setDraft({ ...draft, steps, snapshots, interrupted: false });
          setSelected(steps.length - 1);
        }
      } catch (e) {
        if (alive.current) setDraft({ ...draft, interrupted: true });
        throw e;
      }
    });
  }

  async function play(list: PlaybackRoute[], artifact: BuiltDisc) {
    const rows: Record<string, RouteResult> = {};
    const document = latest.current;
    const path = artifact.report.isoPath || artifact.report.videoTsDir;
    for (const route of list) {
      if (!alive.current || document !== latest.current) return;
      const session = crypto.randomUUID();
      try {
        rows[route.id] = await replayRoute(document, route, (action) => {
          if (!alive.current || document !== latest.current)
            throw new Error("Project changed during replay.");
          return quark.routeStep(session, action, action === "boot" ? path : undefined);
        });
      } finally {
        await quark.closeRoute(session);
      }
      if (!alive.current || document !== latest.current) return;
      setResults((old) => ({
        completed: artifact.completed,
        rows: { ...(old?.completed === artifact.completed ? old.rows : {}), ...rows },
      }));
    }
  }
  function replay(list: PlaybackRoute[]) {
    void work(async () => {
      const artifact = await prepare();
      if (!artifact || !alive.current) return;
      // A build requested by Replay also satisfies the automatic post-build run.
      const targets = artifact.completed !== built?.completed ? routes : list;
      buildSeen.current = artifact.completed;
      pending.current = null;
      await play(targets, artifact);
    });
  }

  useEffect(() => {
    if (built && built.completed !== buildSeen.current) {
      buildSeen.current = built.completed;
      pending.current = built.project && routes.length ? { build: built, routes } : null;
    }
    const next = pending.current;
    if (!next || !ready || disabled || owned.current || draft) return;
    pending.current = null;
    void work(() =>
      play(
        next.routes.filter((r) => routes.some((saved) => saved.id === r.id)),
        next.build
      )
    );
  }, [built, ready, disabled, busy, draft, project]);

  const locked = disabled || busy || !isTauri();
  const stale = !!draft && (draft.completed !== built?.completed || !ready);
  const last = draft?.snapshots.at(-1);
  const inspected = draft?.snapshots[selected];
  const currentFacts = last && observe(project, last);
  const facts = inspected === last ? currentFacts : inspected && observe(project, inspected);
  const checks = draft?.steps[selected]?.expect;
  const hasCheck = draft?.steps.some((s) => Object.keys(s.expect).length);
  function toggle(field: Checkpoint) {
    if (!draft || !facts?.[field] || !checks) return;
    const expect = { ...checks };
    if (expect[field]) delete expect[field];
    else expect[field] = facts[field];
    setDraft({
      ...draft,
      steps: draft.steps.map((s, i) => (i === selected ? { ...s, expect } : s)),
    });
  }
  function save() {
    if (!draft || !hasCheck || !name.trim() || stale) return;
    onChange({
      ...project,
      playbackRoutes: [
        ...routes,
        { id: crypto.randomUUID(), name: name.trim(), steps: draft.steps },
      ],
    });
    closeRecording();
    setDraft(null);
  }
  return (
    <section
      className="card build-panel playback-routes"
      tabIndex={-1}
      ref={panel}
      aria-label="Playback routes"
    >
      <div className="section-heading">
        <h2>Playback routes</h2>
        {!draft && (
          <button disabled={locked} onClick={start}>
            {ready ? "Record from First play" : "Build and record route"}
          </button>
        )}
      </div>
      {!routes.length && !draft && (
        <p>Record remote actions and choose what to check when the disc is rebuilt.</p>
      )}
      {draft && inspected && facts && checks && (
        <>
          <label>
            Route name
            <input
              title="Descriptive name for this saved remote-control navigation test route"
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="e.g. Play All continues to Episode 2"
            />
          </label>
          <div className="build-columns">
            <div>
              <strong>Remote</strong>
              <p aria-live="polite">
                {[currentFacts?.location?.label, currentFacts?.focus?.label]
                  .filter(Boolean)
                  .join(" · ")}
              </p>
              <div className="route-remote">
                {directions.map((action) => (
                  <button
                    key={action}
                    aria-label={actionLabels[action]}
                    className={`route-${action}`}
                    disabled={
                      locked ||
                      stale ||
                      draft.interrupted ||
                      last?.status.kind !== "menu" ||
                      last.hasButtons === false
                    }
                    onClick={() => step(action)}
                  >
                    {arrows[action]}
                  </button>
                ))}
              </div>
              <button
                disabled={locked || stale || draft.interrupted || last?.status.kind === "stopped"}
                onClick={() => step("finish")}
              >
                Advance playback
              </button>
              {draft.steps.length > 1 && (
                <button disabled={locked || stale} onClick={() => rewind(draft.steps.length - 1)}>
                  Undo last action
                </button>
              )}
            </div>
            <div className="route-checks">
              <label>
                Check at step
                <select
                  title="Select which recorded remote-control step to add or review assertions for"
                  value={selected}
                  onChange={(e) => setSelected(Number(e.target.value))}
                >
                  {draft.steps.map((s, i) => (
                    <option key={i} value={i}>
                      {i + 1}. {actionLabels[s.action]}
                      {Object.keys(s.expect).length ? " ✓" : ""}
                    </option>
                  ))}
                </select>
              </label>
              {Object.entries(facts).map(([key, fact]) => (
                <label
                  key={key}
                  title={`Assert that ${checkpointLabels[key as Checkpoint].toLowerCase()} matches "${fact.label}" when replaying this route`}
                >
                  <input
                    type="checkbox"
                    title={`Assert that ${checkpointLabels[key as Checkpoint].toLowerCase()} matches "${fact.label}" when replaying this route`}
                    disabled={busy || stale}
                    checked={!!checks[key as Checkpoint]}
                    onChange={() => toggle(key as Checkpoint)}
                  />
                  {checkpointLabels[key as Checkpoint]} · {fact.label}
                </label>
              ))}
            </div>
          </div>
          <div className="build-actions">
            <button
              className="primary"
              disabled={locked || stale || !hasCheck || !name.trim()}
              onClick={save}
            >
              Save route to project
            </button>
            <button
              disabled={busy}
              onClick={() => {
                closeRecording();
                setDraft(null);
                setError("");
              }}
            >
              Discard recording
            </button>
          </div>
          {stale && !disabled && (
            <p>The build changed. Start a new recording on the current output.</p>
          )}
          {!hasCheck && <small>Select at least one checkpoint to save the route.</small>}
          {draft.interrupted && (
            <button disabled={locked || stale} onClick={() => rewind(draft.steps.length)}>
              Resume from last completed step
            </button>
          )}
        </>
      )}
      {routes.map((route) => {
        const result =
          ready && built && results?.completed === built.completed ? results.rows[route.id] : null;
        return (
          <div className="preflight-finding" key={route.id}>
            <div>
              <strong>{route.name}</strong>
              <details>
                <summary>{route.steps.length} steps</summary>
                <ol>
                  {route.steps.map((s, i) => (
                    <li key={i}>
                      {actionLabels[s.action]}
                      {Object.entries(s.expect).map(([k, f]) => (
                        <span key={k}>
                          {" "}
                          · {checkpointLabels[k as Checkpoint]}: {f.label}
                        </span>
                      ))}
                    </li>
                  ))}
                </ol>
              </details>
              {result && (
                <p role="status" className={result.passed ? "build-current" : "build-stale"}>
                  {result.passed
                    ? "Passed"
                    : `Failed at step ${result.step} · ${actionLabels[route.steps[result.step - 1].action]}`}{" "}
                  · {result.message}
                </p>
              )}
            </div>
            <div className="build-actions">
              <button disabled={locked || !!draft} onClick={() => replay([route])}>
                {ready ? "Replay" : "Build and replay"}
              </button>
              <button
                disabled={busy || !!draft}
                onClick={() =>
                  onChange({ ...project, playbackRoutes: routes.filter((r) => r.id !== route.id) })
                }
              >
                Remove
              </button>
            </div>
          </div>
        );
      })}
      {busy && <small role="status">Running playback…</small>}
      {error && (
        <p role="alert" className="build-error">
          {error}
        </p>
      )}
    </section>
  );
}
