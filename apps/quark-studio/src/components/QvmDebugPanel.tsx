import { useEffect, useRef, useState } from "react";
import {
  quark,
  type DebugEvent,
  type HighlightDebug,
  type DebugListing,
  type QuarkProject,
  type DebugSnapshot,
} from "../api/quark";

const names: Record<string, string> = {
  s0: "Menu language",
  s1: "Audio stream",
  s2: "Subpicture stream",
  s3: "Angle",
  s4: "Title",
  s5: "VTS title",
  s6: "Title PGC",
  s7: "Chapter",
  s8: "Highlighted button",
  s9: "Navigation timer",
  s10: "Timer PGC",
  s13: "Parental level",
};
const registers = [
  ...Array.from({ length: 16 }, (_, i) => "g" + i),
  ...Array.from({ length: 24 }, (_, i) => "s" + i),
];
let preferredWatches = ["g0", "s1", "s2", "s8"];

function valueLabel(name: string, value: number) {
  if (name === "s8") return value + " · button " + (value >> 10);
  if (name === "s2") return value + ((value & 64) !== 0 ? " · on" : " · off");
  return String(value);
}

export function QvmDebugPanel({
  source,
  domain,
  buttonId,
  points,
  project,
  origin,
  handoff,
  onPosition,
}: {
  source: string;
  domain: string;
  buttonId?: number;
  handoff?: HighlightDebug;
  project: QuarkProject;
  origin: string;
  points: Record<string, number[]>;
  onPosition: (next?: number, last?: number, listing?: DebugListing) => void;
}) {
  const [session] = useState(() => handoff?.session ?? crypto.randomUUID());
  const [snapshot, setSnapshot] = useState<DebugSnapshot | undefined>(handoff?.snapshot);
  const [history, setHistory] = useState<DebugEvent[]>([]);
  const [watches, setWatches] = useState(preferredWatches);
  const [initial, setInitial] = useState<Record<string, string>>({});
  const [follow, setFollow] = useState(true);
  const [fromPlayer, setFromPlayer] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const live = useRef(false);
  const pending = useRef(false);
  const latest = useRef<HTMLDivElement>(null);
  useEffect(() => {
    live.current = true;
    return () => {
      live.current = false;
      if (!handoff) void quark.closeQvmDebug(session).catch(() => {});
    };
  }, [session, handoff]);
  useEffect(() => {
    if (latest.current) latest.current.scrollTop = latest.current.scrollHeight;
  }, [history]);

  async function run(
    action: "start" | "step" | "continue" | "activate" | "finishCell",
    button?: number
  ) {
    if (pending.current) return;
    pending.current = true;
    setBusy(true);
    setError("");
    try {
      let result: DebugSnapshot;
      if (action === "start" && handoff) {
        result = await quark.debugQvm({
          session,
          action: "highlight",
          projectJson: JSON.stringify(project),
          playerPosition: handoff.playerPosition,
        });
      } else if (action === "start") {
        const overrides: Record<string, number> = {};
        if (buttonId && !fromPlayer) overrides.s8 = buttonId << 10;
        for (const [name, raw] of Object.entries(initial)) {
          if (!raw.trim()) continue;
          if (!/^\d+$/.test(raw.trim()) || Number(raw) > 65535)
            throw new Error(name + " needs an initial value from 0 to 65535.");
          overrides[name] = Number(raw);
        }
        result = await quark.debugQvm({
          session,
          action,
          source,
          domain,
          button: buttonId !== undefined,
          initial: overrides,
          fromPlayer,
          ...(follow ? { projectJson: JSON.stringify(project), scriptKey: origin } : {}),
        });
      } else {
        if (!snapshot || snapshot.ended) return;
        result =
          action === "finishCell"
            ? await quark.debugQvm({
                session,
                action,
                revision: snapshot.revision,
                steps: snapshot.steps,
              })
            : action === "activate" && button !== undefined
              ? await quark.debugQvm({
                  session,
                  action,
                  revision: snapshot.revision,
                  steps: snapshot.steps,
                  button,
                })
              : await quark.debugQvm({
                  session,
                  action: action === "step" ? "step" : "continue",
                  revision: snapshot.revision,
                  steps: snapshot.steps,
                  breakpoints: points[origin] ?? [],
                  scriptBreakpoints: points,
                });
      }
      if (!live.current) {
        void quark.closeQvmDebug(session).catch(() => {});
        return;
      }
      setSnapshot(result);
      setHistory((old) => (action === "start" ? [] : [...old, ...result.events].slice(-512)));
      onPosition(result.nextLine, result.events.at(-1)?.line, result.listing);
    } catch (e) {
      if (live.current) setError(String(e));
    } finally {
      pending.current = false;
      if (live.current) setBusy(false);
    }
  }
  function changeWatches(next: string[]) {
    preferredWatches = next;
    setWatches(next);
  }
  const last = snapshot?.events.at(-1);
  return (
    <section className="qvm-debug" aria-label="Script debugger">
      <div className="build-actions">
        <button disabled={busy} onClick={() => void run("start")}>
          {snapshot ? "Restart" : "Start"}
        </button>
        <button
          className="primary"
          disabled={
            busy || !snapshot || snapshot.ended || !!snapshot.buttons.length || snapshot.media
          }
          onClick={() => void run("step")}
        >
          Step
        </button>
        <button
          disabled={
            busy || !snapshot || snapshot.ended || !!snapshot.buttons.length || snapshot.media
          }
          onClick={() => void run("continue")}
        >
          Continue
        </button>
      </div>
      <p role="status">
        {snapshot?.reason ??
          "Start before the first instruction. Click a source line number to set a breakpoint."}
      </p>
      {snapshot?.media && (
        <button disabled={busy} onClick={() => void run("finishCell")}>
          Finish current cell
        </button>
      )}
      {!!snapshot?.buttons.length && (
        <div className="qvm-menu-actions" aria-label="Activate menu button">
          {snapshot.buttons.map((n) => (
            <button key={n} disabled={busy} onClick={() => void run("activate", n)}>
              Button {n}
              {n === snapshot.sprm[8] >> 10 ? " · focused" : ""}
            </button>
          ))}
        </div>
      )}
      {error && <p role="alert">{error}</p>}
      <h3>Register watches</h3>
      <div className="qvm-watches">
        {watches.map((name) => {
          const value = (name[0] === "g" ? snapshot?.gprm : snapshot?.sprm)?.[
            Number(name.slice(1))
          ];
          const change = last?.changes.find((c) => c.name === name);
          return (
            <div key={name}>
              <span>
                <code>{name}</code> {names[name]}
              </span>
              <strong>
                {change && <small>{change.before} → </small>}
                {value === undefined ? "—" : valueLabel(name, value)}
              </strong>
              <button
                aria-label={"Remove watch " + name}
                onClick={() => changeWatches(watches.filter((r) => r !== name))}
              >
                ×
              </button>
            </div>
          );
        })}
      </div>
      <select
        aria-label="Add register watch"
        title="Add a DVD VM register (GPRM or SPRM) to monitor while stepping through this script"
        value=""
        onChange={(e) => changeWatches([...watches, e.target.value])}
      >
        <option value="" disabled>
          Add register watch…
        </option>
        {registers
          .filter((r) => !watches.includes(r))
          .map((r) => (
            <option key={r} value={r}>
              {r} {names[r]}
            </option>
          ))}
      </select>
      {!handoff && (
        <details>
          <summary>Starting registers</summary>
          <label title="Continue stepping into target menus or titles when the script executes a jump or call">
            <input
              type="checkbox"
              title="Continue stepping into target menus or titles when the script executes a jump or call"
              checked={follow}
              onChange={(e) => setFollow(e.target.checked)}
            />{" "}
            Follow jumps and links
          </label>
          <label>
            Start from
            <select
              title="Initialize VM registers from default player values or copy them from the live VM Debugger"
              value={fromPlayer ? "player" : "defaults"}
              onChange={(e) => setFromPlayer(e.target.value === "player")}
            >
              <option value="defaults">Player defaults</option>
              <option value="player">Copy VM Debugger registers</option>
            </select>
          </label>
          <p>Overrides apply on Start or Restart.</p>
          <div className="qvm-initial">
            {[...new Set([...watches, ...Object.keys(initial).filter((n) => initial[n])])].map(
              (name) => (
                <label key={name}>
                  {name}
                  <input
                    type="text"
                    inputMode="numeric"
                    aria-label={"Initial " + name}
                    title={`Override starting value for ${name} before stepping (leave blank to inherit)`}
                    placeholder="Inherit"
                    value={initial[name] ?? ""}
                    onChange={(e) => setInitial({ ...initial, [name]: e.target.value })}
                  />
                </label>
              )
            )}
          </div>
        </details>
      )}
      {!!history.length && (
        <>
          <h3>Execution trace{history.length === 512 ? " · latest 512 instructions" : ""}</h3>
          <div className="qvm-debug-log" ref={latest}>
            {history.map((e, i) => (
              <div key={i}>
                <strong>
                  {e.script && <>{e.script} · </>}Line {e.line} · {e.outcome}
                </strong>
                <code>{e.instruction}</code>
                {e.comparison && <span>{e.comparison}</span>}
                {e.changes.length > 0 && (
                  <small>
                    {e.changes.map((c) => c.name + " " + c.before + " → " + c.after).join(", ")}
                  </small>
                )}
              </div>
            ))}
          </div>
        </>
      )}
    </section>
  );
}
