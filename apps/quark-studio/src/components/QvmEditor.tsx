import { useEffect, useRef, useState } from "react";
import {
  quark,
  type CompiledScriptResult,
  type HighlightDebug,
  type DebugListing,
  type QvmTarget,
  type QuarkProject,
} from "../api/quark";
import {
  replaceScript,
  resolveDestination,
  projectScripts,
  scriptKey,
  scriptInfo,
  type ScriptOwner,
} from "../domain/qvm";
import { useProject } from "../state/ProjectContext";
import { QvmReference } from "./QvmReference";
import { QvmDebugPanel } from "./QvmDebugPanel";

const savedPoints = new WeakMap<object, Map<string, { source: string; lines: number[] }>>();

function Destination({
  project,
  owner,
  target,
}: {
  project: QuarkProject;
  owner: ScriptOwner;
  target: QvmTarget;
}) {
  const [label, setLabel] = useState("Resolving destination…");
  const [image, setImage] = useState("");
  const [note, setNote] = useState("");
  useEffect(() => {
    let live = true;
    setLabel("Resolving destination…");
    setImage("");
    setNote("");
    async function read() {
      const dest = await resolveDestination(project, owner, target, quark.navigationStarts);
      if (!live) return;
      setLabel(dest.label);
      const url = dest.video
        ? await quark.decodeChapterStill(dest.video, dest.gop ?? 0)
        : dest.image
          ? await quark.readImageDataUrl(dest.image)
          : "";
      if (live) {
        setImage(url);
        setNote(
          url
            ? dest.video
              ? "GOP " + dest.gop
              : "Menu background artwork"
            : dest.gop === undefined
              ? ""
              : "No preview frame available"
        );
      }
    }
    void read().catch((e) => {
      if (live) {
        setLabel((last) => (last === "Resolving destination…" ? "Destination unavailable" : last));
        setNote(String(e));
      }
    });
    return () => {
      live = false;
    };
  }, [project, owner, target]);
  return (
    <figure className="qvm-destination">
      <figcaption>
        <strong>Destination</strong>
        <br />
        {label}
      </figcaption>
      {image && <img src={image} alt={"Preview of " + label} />}
      <small>{note}</small>
    </figure>
  );
}

function syntax(line: string) {
  return line
    .split(/(\/\/.*$|#.*$|\b(?:if|goto|let|break|exit)\b|\b[gs]\d+\b|\b[a-z_]\w*(?=\()|\b\d+\b)/gi)
    .map((part, i) => {
      const kind = /^(\/\/|#)/.test(part)
        ? "comment"
        : /^[gs]\d+$/i.test(part)
          ? "register"
          : /^\d+$/.test(part)
            ? "number"
            : "keyword";
      return i % 2 ? (
        <span className={"qvm-" + kind} key={i}>
          {part}
        </span>
      ) : (
        part
      );
    });
}

export function QvmEditor({
  owner,
  original,
  handoff,
  onClose,
}: {
  owner: ScriptOwner;
  original: string;
  handoff?: HighlightDebug;
  onClose: () => void;
}) {
  const { project, setProject } = useProject();
  const info = scriptInfo(project, owner);
  const domain = info?.domain ?? "";
  const button = owner.kind === "button";
  const [draft, setDraft] = useState(original);
  const origin = handoff?.snapshot.listing?.key ?? scriptKey(owner);
  const [listing, setListing] = useState<DebugListing | undefined>(handoff?.snapshot.listing);
  const [debug, setDebug] = useState(!!handoff);
  const [nextLine, setNextLine] = useState<number | undefined>(handoff?.snapshot.nextLine);
  const key = listing?.key ?? origin;
  const shownSource = listing?.source ?? draft;
  const shownDomain = listing?.domain ?? domain;
  const shownButton = listing ? /^(button|bank):/.test(key) : button;
  const scripts = projectScripts(project);
  // Imported bank and cell listings share their parent PGC's address space.
  const shownOwner =
    scripts.find((s) => scriptKey(s) === key) ??
    scripts.find((s) => scriptKey(s) === listing?.contextKey) ??
    owner;
  function pointOwner(s: ScriptOwner) {
    return (
      (s.kind === "firstPlay"
        ? project.settings
        : s.kind === "title"
          ? project.titles.find((t) => t.id === s.id)
          : project.menus.find((m) => m.id === s.id)) ?? project
    );
  }
  const [allPoints, setAllPoints] = useState<Record<string, number[]>>(() => {
    const valid: Record<string, number[]> = {};
    for (const s of scripts) {
      const k = scriptKey(s),
        saved = savedPoints.get(pointOwner(s))?.get(k);
      if (saved && saved.source === scriptInfo(project, s)?.source) valid[k] = saved.lines;
    }
    for (const [k, v] of savedPoints.get(project) ?? []) valid[k] = v.lines;
    return valid;
  });
  const points = allPoints[key] ?? [];
  function togglePoint(n: number) {
    const lines = points.includes(n) ? points.filter((p) => p !== n) : [...points, n];
    setAllPoints({ ...allPoints, [key]: lines });
    if (key !== origin || draft === original) {
      const store = /^(bank|cell):/.test(key) ? project : pointOwner(shownOwner);
      const entries = savedPoints.get(store) ?? new Map();
      entries.set(key, { source: shownSource, lines });
      savedPoints.set(store, entries);
    }
  }
  const [line, setLine] = useState(handoff?.snapshot.nextLine ?? 1);
  const [baseline, setBaseline] = useState<CompiledScriptResult>();
  const [result, setResult] = useState<{ source: string; data: CompiledScriptResult }>();
  const dialog = useRef<HTMLDialogElement>(null);
  const input = useRef<HTMLTextAreaElement>(null);
  const overlay = useRef<HTMLPreElement>(null);
  const gutter = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const el = dialog.current;
    el?.showModal();
    return () => el?.close();
  }, []);
  useEffect(() => {
    let live = true;
    void quark
      .inspectQvm(original, domain, button)
      .then((r) => {
        if (live) setBaseline(r);
      })
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [original, domain, button]);
  useEffect(() => {
    let live = true;
    const timer = setTimeout(async () => {
      try {
        const data = await quark.inspectQvm(shownSource, shownDomain, shownButton);
        if (live) setResult({ source: shownSource, data });
      } catch (e) {
        if (live)
          setResult({
            source: shownSource,
            data: { commands: [], diagnostic: { line: 0, message: String(e) } },
          });
      }
    }, 150);
    return () => {
      live = false;
      clearTimeout(timer);
    };
  }, [shownSource, shownDomain, shownButton]);
  const report = result?.source === shownSource ? result.data : undefined;
  const lines = shownSource.split("\n");
  const currentLine = Math.min(line, lines.length);
  const selected = report?.commands.find((c) => c.sourceLine === currentLine);
  const error = report?.diagnostic;
  function select(n: number) {
    const el = input.current;
    if (!el || n < 1 || n > lines.length) return;
    const start = lines.slice(0, n - 1).reduce((count, s) => count + s.length + 1, 0);
    el.focus();
    el.setSelectionRange(start, start + lines[n - 1].length);
    el.scrollTop = Math.max(0, (n - 2) * 21);
    setLine(n);
  }
  const eligible = !debug && !!report && !error && draft !== original && info?.source === original;
  function apply() {
    if (!eligible) return;
    setProject(replaceScript(project, owner, draft), "QVM script");
    onClose();
  }
  return (
    <dialog
      ref={dialog}
      className="media-repair qvm-editor"
      aria-labelledby="qvm-heading"
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      <header>
        <h2 id="qvm-heading">{handoff ? "Debug highlighted button" : "Edit QVM"}</h2>
        <p>
          {project.meta.name} › {listing?.label ?? info?.label}
        </p>
      </header>
      <div className="qvm-columns">
        <section>
          <div className="qvm-debug-toolbar">
            <h3>
              Source <small>{shownDomain.toUpperCase()}</small>
            </h3>
            <QvmReference />
            {!handoff && (
              <button
                disabled={!debug && (!report || !!error || !report.commands.length)}
                aria-pressed={debug}
                onClick={() => {
                  setDebug(!debug);
                  setNextLine(undefined);
                  setListing(undefined);
                  setLine(1);
                }}
              >
                {debug ? "Return to editing" : "Debug script"}
              </button>
            )}
          </div>
          <div className="qvm-input">
            <div ref={gutter} className="qvm-gutter" aria-label="Source line breakpoints">
              {lines.map((_, i) => (
                <button
                  type="button"
                  key={i}
                  className={error?.line === i + 1 ? "qvm-error-line" : ""}
                  data-next={nextLine === i + 1}
                  aria-pressed={points.includes(i + 1)}
                  aria-label={"Breakpoint line " + (i + 1)}
                  title={"Toggle breakpoint on line " + (i + 1)}
                  disabled={
                    !(listing
                      ? listing.lines.includes(i + 1)
                      : report?.commands.some((c) => c.sourceLine === i + 1))
                  }
                  onClick={() => togglePoint(i + 1)}
                >
                  {nextLine === i + 1 ? "▶" : points.includes(i + 1) ? "●" : ""} {i + 1}
                </button>
              ))}
            </div>
            <div className="qvm-code">
              <pre aria-hidden="true" ref={overlay}>
                {lines.map((s, i) => (
                  <span
                    key={i}
                    data-next={nextLine === i + 1}
                    className={error?.line === i + 1 ? "qvm-error-line" : ""}
                  >
                    {syntax(s)}
                    {"\n"}
                  </span>
                ))}
              </pre>
              <textarea
                ref={input}
                aria-label="QVM source"
                title="DVD-Script (.qvm) source code for this navigation slot"
                autoFocus
                readOnly={debug}
                spellCheck={false}
                wrap="off"
                value={shownSource}
                onChange={(e) => {
                  const el = e.currentTarget;
                  setDraft(el.value);
                  setAllPoints({ ...allPoints, [origin]: [] });
                  setLine(el.value.slice(0, el.selectionStart).split("\n").length);
                }}
                onSelect={(e) => {
                  const el = e.currentTarget;
                  setLine(el.value.slice(0, el.selectionStart).split("\n").length);
                }}
                onScroll={(e) => {
                  const el = e.currentTarget;
                  if (overlay.current) {
                    overlay.current.scrollTop = el.scrollTop;
                    overlay.current.scrollLeft = el.scrollLeft;
                  }
                  if (gutter.current) gutter.current.scrollTop = el.scrollTop;
                }}
                onKeyDown={(e) => {
                  if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
                    e.preventDefault();
                    apply();
                  }
                }}
              />
            </div>
          </div>
          {error && (
            <p role="alert">
              {error.line > 0 && (
                <button onClick={() => select(error.line)}>Line {error.line}</button>
              )}{" "}
              {error.message}
            </p>
          )}
          {!handoff && info?.source !== original && (
            <p role="alert">
              This script changed in the project. Reopen it to edit the current version.
            </p>
          )}
        </section>
        <section>
          {debug ? (
            <QvmDebugPanel
              handoff={handoff}
              source={draft}
              domain={domain}
              buttonId={owner.kind === "button" ? owner.button : undefined}
              project={project}
              origin={origin}
              points={allPoints}
              onPosition={(next, last, active) => {
                setListing(active);
                setNextLine(next);
                const n = next ?? last;
                if (n !== undefined) {
                  setLine(n);
                  const el = input.current;
                  if (
                    el &&
                    ((n - 1) * 21 < el.scrollTop || n * 21 > el.scrollTop + el.clientHeight - 16)
                  )
                    el.scrollTop = Math.max(0, (n - 2) * 21);
                }
              }}
            />
          ) : (
            <>
              <h3>DVD instructions</h3>
              <div className="qvm-words">
                {!report && <p role="status">Compiling…</p>}
                {report && !error && !report.commands.length && <p>No script instructions.</p>}
                {report?.commands.map((cmd, i) => {
                  const old = baseline?.commands[i],
                    changed = baseline && !baseline.diagnostic && (!old || old.hex !== cmd.hex);
                  return (
                    <button
                      key={i}
                      aria-pressed={cmd.sourceLine === currentLine}
                      onClick={() => select(cmd.sourceLine)}
                    >
                      <strong>
                        {cmd.line}. {cmd.disasm}
                      </strong>
                      <code>{cmd.hex}</code>
                      {changed && <small>{old ? "Was " + old.hex : "Added instruction"}</small>}
                    </button>
                  );
                })}
                {report &&
                  !error &&
                  baseline?.commands.slice(report.commands.length).map((c) => (
                    <p key={c.line}>
                      Removed {c.line}. <code>{c.hex}</code>
                    </p>
                  ))}
              </div>
            </>
          )}
          {selected?.target ? (
            <Destination
              key={selected.hex}
              project={project}
              owner={shownOwner}
              target={selected.target}
            />
          ) : (
            report?.commands.some((c) => c.target) && (
              <p>Select a navigation instruction to preview its destination.</p>
            )
          )}
        </section>
      </div>
      <footer className="build-actions">
        <button onClick={onClose}>{handoff ? "Back to paused player" : "Cancel"}</button>
        {!handoff && (
          <button className="primary" disabled={!eligible} onClick={apply}>
            Apply script
          </button>
        )}
      </footer>
    </dialog>
  );
}

export function EditQvm({ owner, label = "Edit QVM…" }: { owner: ScriptOwner; label?: string }) {
  const { project } = useProject();
  const [editing, setEditing] = useState<{ owner: ScriptOwner; original: string }>();
  return (
    <>
      <button
        type="button"
        onClick={() => {
          const info = scriptInfo(project, owner);
          if (info) setEditing({ owner, original: info.source });
        }}
      >
        {label}
      </button>
      {editing && <QvmEditor {...editing} onClose={() => setEditing(undefined)} />}
    </>
  );
}
