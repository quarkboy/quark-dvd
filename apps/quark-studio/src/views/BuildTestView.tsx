import { useEffect, useRef, useState } from "react";
import {
  isTauri,
  quark,
  type PreflightFinding,
  type PreflightReport,
  type QuarkProject,
  type VmSnapshot,
} from "../api/quark";
import {
  actualDestination,
  buttonAddress,
  destinationLabel,
  expectedDestination,
  sameDestination,
  currentBuild,
  type RevisionCheck,
  type AnalysisTarget,
  type BuiltDisc,
  type ButtonSelection,
} from "../domain/buildTest";

import { endActions, readEndAction } from "../domain/titleEnd";
import { PlaybackRoutes } from "../components/PlaybackRoutes";
import { MediaRepairDialog } from "../components/MediaRepairDialog";

import type { useDiscBuild } from "../state/useDiscBuild";

interface Props {
  visible: boolean;
  routeRequest: number;
  endTest: { id: string } | null;
  onEndTest: (title: { id: string } | null) => void;
  project: QuarkProject;
  document: string;
  reference: string;
  built: BuiltDisc | null;
  revisionCheck: RevisionCheck | null;
  onRevision: (check: RevisionCheck) => void;
  selection: ButtonSelection | null;
  onSelect: (sel: ButtonSelection) => void;
  onChange: (project: QuarkProject) => void;
  discBuild: ReturnType<typeof useDiscBuild>;
  onEdit: (finding: PreflightFinding) => void;
  onAnalyze: (tool: "verify" | "vm", target: AnalysisTarget) => void;
  onBrowse: (
    title: string,
    mode: "file" | "dir",
    initial: string,
    onPick: (path: string) => void
  ) => void;
}

export function BuildTestView({
  visible,
  routeRequest,
  endTest,
  onEndTest,
  project,
  document: documentPath,
  reference,
  built,
  revisionCheck,
  onRevision,
  selection,
  onSelect,
  onChange,
  discBuild,
  onEdit,
  onAnalyze,
  onBrowse,
}: Props) {
  const [audioConflicts, setAudioConflicts] = useState<PreflightReport["audioConflicts"]>([]);
  const [durations, setDurations] = useState<PreflightReport["durations"]>([]);
  const [findings, setFindings] = useState<PreflightFinding[]>([]);
  const [repairing, setRepairing] = useState(false);
  const missing = findings.filter((f) => f.path);
  const missingFileCount = new Set(missing.map((f) => f.path)).size;
  const [streamBytes, setStreamBytes] = useState(0);
  const [outputs, setOutputs] = useState<{ folder: string | null; iso: string | null } | null>(
    null
  );
  const [check, setCheck] = useState<"pending" | "ready" | "error">("pending");
  const [refresh, setRefresh] = useState(0);
  const [phase, setPhase] = useState("");
  const [error, setError] = useState("");
  const [result, setResult] = useState<{
    snapshot: VmSnapshot;
    key: string;
    completed: number;
  } | null>(null);
  const mounted = useRef(true);
  const busy = useRef(false);
  const output = useRef<HTMLInputElement>(null);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  useEffect(() => {
    if (!visible) return;
    let live = true;
    setCheck("pending");
    setError("");
    const onFocus = () => setRefresh((n) => n + 1);
    window.addEventListener("focus", onFocus);
    const timer = window.setTimeout(() => {
      Promise.all([
        quark.preflightProject(project, reference, documentPath),
        built ? quark.inspectBuildOutputs(built.report.videoTsDir, built.report.isoPath) : null,
      ])
        .then(([report, stamps]) => {
          if (live) {
            setFindings(report.findings);
            setDurations(report.durations);
            setAudioConflicts(report.audioConflicts);
            setStreamBytes(report.streamBytes);
            setOutputs(stamps);
            onRevision({ project, revision: report.revision });
            setCheck("ready");
          }
        })
        .catch((e) => {
          if (live) {
            setCheck("error");
            setError(String(e));
          }
        });
    }, 180);
    return () => {
      live = false;
      window.clearTimeout(timer);
      window.removeEventListener("focus", onFocus);
    };
  }, [visible, project, reference, documentPath, refresh, built, onRevision]);

  const menu = project.menus.find((m) => m.id === selection?.menuId);
  const btn = menu?.buttons.find((b) => b.id === selection?.buttonId);
  const title = project.titles.find((t) => t.id === endTest?.id);
  const ending = title && readEndAction(title.postScript, endActions(project, title));
  const selectedKey = endTest
    ? JSON.stringify(["end", title?.id])
    : JSON.stringify(["button", menu?.id, btn?.id]);
  const expected = endTest
    ? ending?.kind === "direct"
      ? ending.action.destination
      : null
    : menu && btn
      ? expectedDestination(project, menu, btn)
      : null;
  const testPanel = useRef<HTMLElement>(null);
  useEffect(() => {
    if (visible && endTest) testPanel.current?.scrollIntoView({ block: "nearest" });
  }, [endTest, visible]);
  const current = currentBuild(project, built, revisionCheck);
  const primary = built?.report.isoPath ? "iso" : "folder";
  const expectedStamp = primary === "iso" ? built?.report.isoStamp : built?.report.folderStamp;
  const available = !!outputs?.[primary] && outputs[primary] === expectedStamp;
  const readyToTest = current && available;
  const capacity = (project.settings.targetMedia === "DVD-9" ? 2 * 2_084_960 : 2_295_104) * 2048;
  const buildBytes = built ? (built.report.isoBytes ?? built.report.totalSectors * 2048) : 0;
  const gb = (n: number) =>
    n >= 1e9
      ? (n / 1e9).toFixed(2) + " GB"
      : n >= 1048576
        ? (n / 1048576).toFixed(2) + " MiB"
        : n >= 1024
          ? (n / 1024).toFixed(1) + " KiB"
          : n + " B";
  const displayed =
    readyToTest && result?.key === selectedKey && result.completed === built?.completed
      ? result.snapshot
      : null;
  const actual = displayed && actualDestination(displayed);
  const blocked = check !== "ready" || findings.some((f) => f.severity === "error");
  const paths = (patch: Partial<QuarkProject["settings"]>) =>
    onChange({ ...project, settings: { ...project.settings, ...patch } });

  async function run(test: boolean | "route") {
    if (busy.current || blocked || (test === true && (endTest ? !title : !menu || !btn))) return;
    busy.current = true;
    setError("");
    setResult(null);
    try {
      setPhase(test ? "Checking test output…" : "Checking project…");
      let artifact = built;
      if (test && readyToTest && artifact) {
        const [now, stamps] = await Promise.all([
          quark.preflightProject(project, reference, documentPath),
          quark.inspectBuildOutputs(artifact.report.videoTsDir, artifact.report.isoPath),
        ]);
        if (!mounted.current) return;
        onRevision({ project, revision: now.revision });
        setOutputs(stamps);
        if (now.revision !== artifact.report.revision || stamps[primary] !== expectedStamp) {
          setError("The media or output changed on disk. Rebuild before testing navigation.");
          return;
        }
      }
      if (!test || !readyToTest || !artifact) {
        setPhase("Checking project…");
        const rows = await quark.preflightProject(project, reference, documentPath);
        if (!mounted.current) return;
        setFindings(rows.findings);
        if (rows.findings.some((f) => f.severity === "error")) return;
        setPhase("Authoring and verifying DVD…");
        artifact = await discBuild.start(project, reference, selection);
        if (!mounted.current) return;
        const { report } = artifact;
        setOutputs({ folder: report.folderStamp ?? null, iso: report.isoStamp ?? null });
        if (report.revision) onRevision({ project, revision: report.revision });
      }
      if (test === "route") return artifact;
      if (test && endTest && title) {
        setPhase("Testing title ending on built disc…");
        const localTitle = project.titles.filter((t) => t.vts === title.vts).indexOf(title) + 1;
        const snapshot = await quark.testTitleEnd(
          artifact.report.isoPath || artifact.report.videoTsDir,
          title.vts,
          localTitle
        );
        if (mounted.current)
          setResult({ snapshot, key: selectedKey, completed: artifact.completed });
      } else if (test && menu && btn) {
        setPhase("Testing button on built disc…");
        const { vts, pgcn, button } = buttonAddress(project, menu, btn);
        const snapshot = await quark.testBuiltButton(
          artifact.report.isoPath || artifact.report.videoTsDir,
          vts,
          pgcn,
          button
        );
        if (mounted.current)
          setResult({ snapshot, key: selectedKey, completed: artifact.completed });
      }
    } catch (e) {
      if (mounted.current) setError(String(e));
    } finally {
      busy.current = false;
      if (mounted.current) setPhase("");
    }
  }

  return (
    <div className="build-workspace">
      <header className="workspace-heading">
        <h1>Build &amp; Test</h1>
        <span>{project.meta.name}</span>
      </header>
      {!isTauri() && (
        <p className="inset-panel">Open the desktop app to build a DVD and test its navigation.</p>
      )}
      <div className="build-columns">
        <section className="card build-panel">
          <h2>Build DVD</h2>
          <label>
            Disc output folder
            <div className="path-field">
              <input
                ref={output}
                title="Folder where VIDEO_TS and AUDIO_TS will be authored"
                value={project.settings.outputDir}
                onChange={(e) => paths({ outputDir: e.target.value })}
              />
              <button
                onClick={() =>
                  onBrowse("Select disc output folder", "dir", project.settings.outputDir, (p) =>
                    paths({ outputDir: p })
                  )
                }
              >
                Browse…
              </button>
            </div>
          </label>
          <label>
            ISO file <small>(optional)</small>
            <div className="path-field">
              <input
                title="Optional path to also package a burnable .iso disc image (leave blank for VIDEO_TS folder only)"
                value={project.settings.isoPath}
                placeholder="Folder only"
                onChange={(e) => paths({ isoPath: e.target.value })}
              />
              <button
                onClick={() =>
                  onBrowse("Choose output ISO file", "file", project.settings.isoPath, (p) =>
                    paths({ isoPath: p })
                  )
                }
              >
                Browse…
              </button>
            </div>
          </label>
          <label>
            Target media
            <select
              title="Disc capacity used for size checks and dual-layer break planning"
              value={project.settings.targetMedia}
              onChange={(e) => paths({ targetMedia: e.target.value as "DVD-5" | "DVD-9" })}
            >
              <option value="DVD-5">DVD-5 · single layer</option>
              <option value="DVD-9">DVD-9 · dual layer</option>
            </select>
          </label>
          {project.settings.targetMedia === "DVD-9" && (
            <div style={{ display: "grid", gap: 6 }}>
              <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8 }}>
                <label>
                  Track Path
                  <select
                    title="How a dual-layer DVD reads Layer 1 after Layer 0"
                    value={project.settings.layerBreakPath ?? "otp"}
                    onChange={(e) => paths({ layerBreakPath: e.target.value as "otp" | "ptp" })}
                  >
                    <option value="otp">OTP (Opposite Track Path)</option>
                    <option value="ptp">PTP (Parallel Track Path)</option>
                  </select>
                </label>
                <label>
                  Pre-Gap ECC Pad (sectors)
                  <input
                    type="number"
                    min={0}
                    step={16}
                    title="Optional sector padding (multiple of 16) to align the dual-layer break on an ECC block boundary"
                    value={project.settings.layerBreakPadSectors ?? 0}
                    onChange={(e) =>
                      paths({
                        layerBreakPadSectors: Math.max(0, Number(e.target.value) || 0),
                      })
                    }
                  />
                </label>
              </div>
              <small style={{ color: "var(--muted)" }}>
                {(project.settings.layerBreakPath ?? "otp") === "otp"
                  ? "OTP: Standard for movies and DVD+R DL — Layer 1 reads from outer edge back inward for a faster layer break."
                  : "PTP: Both layers read inner-to-outer — mainly used for independent dual-layer sides or factory replication."}
              </small>
            </div>
          )}
          {check === "ready" && streamBytes > 0 && (
            <small>
              Assigned streams {gb(streamBytes)} · Disc capacity {gb(capacity)}
            </small>
          )}
          {check === "ready" && streamBytes > capacity && (
            <strong className="build-stale">
              Assigned streams exceed {project.settings.targetMedia} capacity.
            </strong>
          )}
          <div className="build-actions">
            <button
              className="primary"
              disabled={!!phase || !!discBuild.active || blocked || !isTauri()}
              onClick={() => void run(false)}
            >
              Build DVD
            </button>
            <span role="status">
              {discBuild.active
                ? discBuild.active.progress.cancelled
                  ? "Cancelling build…"
                  : discBuild.active.progress.stage
                : phase}
            </span>
            {discBuild.active?.progress.canCancel && (
              <button
                disabled={discBuild.active.progress.cancelled}
                onClick={() => void discBuild.cancel()}
              >
                Cancel build
              </button>
            )}
          </div>
          {discBuild.active && (
            <div>
              {(discBuild.active.progress.total ?? 0) > 0 && (
                <progress
                  aria-label="Title mux progress"
                  max={discBuild.active.progress.total}
                  value={discBuild.active.progress.done}
                />
              )}
              <small>
                {discBuild.active.projectName}
                {discBuild.active.progress.total
                  ? ` · ${discBuild.active.progress.done} / ${discBuild.active.progress.total} VOBUs`
                  : ""}
              </small>
            </div>
          )}
        </section>
        <section className="card build-panel">
          <h2>Last build</h2>
          {built ? (
            <>
              <strong className={current && available ? "build-current" : "build-stale"}>
                {check === "pending"
                  ? "Checking build record…"
                  : !available
                    ? outputs?.[primary]
                      ? "Output changed on disk"
                      : "Output file unavailable"
                    : current
                      ? "Matches current project"
                      : "Project changed since build"}
              </strong>
              <span>
                {new Date(built.completed).toLocaleString()} · {gb(buildBytes)}{" "}
                {built.report.isoBytes ? "ISO" : "VIDEO_TS"}
              </span>
              {buildBytes > capacity && (
                <strong className="build-stale">
                  Last build exceeds {project.settings.targetMedia} by {gb(buildBytes - capacity)}.
                </strong>
              )}
              <span>
                {built.report.volumeId} · {built.report.verifyErrors} errors ·{" "}
                {built.report.verifyWarnings} warnings
              </span>
              <code>{built.report.isoPath || built.report.videoTsDir}</code>
              <div className="build-actions">
                <button
                  onClick={() => onAnalyze("verify", built.report.isoPath ? "iso" : "folder")}
                >
                  Verify output
                </button>
                <button onClick={() => onAnalyze("vm", built.report.isoPath ? "iso" : "folder")}>
                  Open output in VM
                </button>
              </div>
              {built.report.isoPath && (
                <details
                  style={{
                    marginTop: 6,
                    padding: "6px 10px",
                    background: "var(--panel-alt)",
                    borderRadius: 6,
                    fontSize: 12,
                  }}
                >
                  <summary style={{ cursor: "pointer", fontWeight: 600 }}>
                    Replication Mastering (DDP 2.00 + .mds)
                  </summary>
                  <div style={{ marginTop: 8 }}>
                    <button
                      onClick={() =>
                        onBrowse(
                          "Choose DDP 2.00 Replication Master Folder",
                          "dir",
                          project.settings.outputDir || ".",
                          async (ddpDir) => {
                            setPhase("Exporting DDP 2.00 replication master…");
                            try {
                              const sep = ddpDir.includes("\\") ? "\\" : "/";
                              const cleanDir = ddpDir.replace(/[\\/]+$/, "");
                              const mdsPath = `${cleanDir}${sep}${project.settings.volumeId || "QUARK_DVD"}.mds`;
                              const res = await quark.exportDdp({
                                isoPath: built.report.isoPath!,
                                outputDir: cleanDir,
                                volumeId: project.settings.volumeId || "QUARK_DVD",
                                trackPath: project.settings.layerBreakPath ?? "otp",
                                layer0Sectors: 0,
                                mdsPath,
                              });
                              setPhase(
                                `Exported DDP 2.00 (${res.totalSectors} sectors, ${res.trackPath.toUpperCase()}) -> ${res.outputDir}`
                              );
                            } catch (e) {
                              setPhase(`DDP export failed: ${String(e)}`);
                            }
                          }
                        )
                      }
                    >
                      Export DDP 2.00…
                    </button>
                  </div>
                </details>
              )}
            </>
          ) : (
            <p>No recorded build for this project.</p>
          )}
          <div className="build-reference">
            <strong>Reference disc</strong>
            <code>{reference || "No reference selected"}</code>
          </div>
          {project.meta.sourceDiscPath && project.meta.sourceDiscPath !== reference && (
            <div className="build-reference">
              <strong>Imported from</strong>
              <code>{project.meta.sourceDiscPath}</code>
            </div>
          )}
        </section>
      </div>

      <section className="card build-panel">
        <div className="section-heading">
          <h2>Preflight</h2>
          <button disabled={!!phase} onClick={() => setRefresh((n) => n + 1)}>
            Check again
          </button>
        </div>
        {check === "pending" ? (
          <p role="status">Checking media and destinations…</p>
        ) : check === "ready" && !findings.length ? (
          <p>Assigned files and button destinations passed preflight.</p>
        ) : null}
        {check === "ready" && !!durations?.length && (
          <details>
            <summary>Picture and audio durations</summary>
            <table>
              <thead>
                <tr>
                  <th>Title</th>
                  <th>Audio track</th>
                  <th>Picture</th>
                  <th>Audio</th>
                </tr>
              </thead>
              <tbody>
                {durations.map((d, i) => (
                  <tr key={i}>
                    <td>{d.title}</td>
                    <td>{d.track}</td>
                    <td>{d.picture.toFixed(3)} s</td>
                    <td>{d.sound.toFixed(3)} s</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </details>
        )}
        {check === "ready" && missingFileCount > 0 && (
          <div className="preflight-finding">
            <div>
              <strong>
                {missingFileCount} missing media {missingFileCount === 1 ? "file" : "files"}
              </strong>
              <p>
                {missing.length} affected project{" "}
                {missing.length === 1 ? "assignment" : "assignments"}
              </p>
            </div>
            <button disabled={!!phase} onClick={() => setRepairing(true)}>
              Relink media…
            </button>
          </div>
        )}
        {repairing && (
          <MediaRepairDialog
            project={project}
            findings={findings}
            onChange={onChange}
            onClose={() => setRepairing(false)}
          />
        )}
        {check === "ready" &&
          audioConflicts?.map((c) => (
            <section className="build-panel" key={c.vts + "-" + c.slot}>
              <strong>
                VTS {c.vts} · Audio slot {c.slot} has incompatible track settings
              </strong>
              {c.tracks.map((t) => (
                <div key={t.id + "-" + t.index}>
                  {project.titles.find((x) => x.id === t.id)?.name} · {t.language || "Unspecified"}{" "}
                  · {t.format}{" "}
                  <button
                    onClick={() =>
                      onEdit({
                        severity: "error",
                        object: "title",
                        field: "audio",
                        id: t.id,
                        button: null,
                        trackIndex: t.index,
                        message: "",
                      })
                    }
                  >
                    Edit track {t.index + 1}
                  </button>
                </div>
              ))}
              {new Set(c.tracks.map((t) => t.language)).size > 1 && (
                <div className="build-actions">
                  {[...new Set(c.tracks.map((t) => t.language))].map((language) => (
                    <button
                      key={language}
                      onClick={() =>
                        onChange({
                          ...project,
                          titles: project.titles.map((title) => {
                            const indices = new Set(
                              c.tracks.filter((t) => t.id === title.id).map((t) => t.index)
                            );
                            return !indices.size
                              ? title
                              : {
                                  ...title,
                                  audioTracks: title.audioTracks.map((t, i) =>
                                    indices.has(i) ? { ...t, language } : t
                                  ),
                                };
                          }),
                        })
                      }
                    >
                      Use {language || "unspecified language"} for this slot
                    </button>
                  ))}
                </div>
              )}
            </section>
          ))}
        {check === "ready" &&
          findings
            .filter((f) => !f.path && f.field !== "audioSlot")
            .map((f, i) => {
              const owner = (f.object === "title" ? project.titles : project.menus).find(
                (o) => o.id === f.id
              );
              return (
                <div className="preflight-finding" key={i}>
                  <div>
                    <strong>
                      {owner?.name ?? "Output settings"}
                      {f.button ? ` · Button ${f.button}` : ""}
                    </strong>
                    <p>{f.message}</p>
                  </div>
                  <button
                    onClick={() => (f.object === "build" ? output.current?.focus() : onEdit(f))}
                  >
                    {f.object === "menu" && f.field === "video" && !f.path
                      ? "Menu video and still preparation…"
                      : f.button
                        ? "Edit button"
                        : f.object === "build"
                          ? "Edit output"
                          : `Edit ${f.object}`}
                  </button>
                </div>
              );
            })}
      </section>

      <PlaybackRoutes
        project={project}
        built={built}
        ready={readyToTest}
        disabled={blocked || !!phase || !!discBuild.active}
        request={routeRequest}
        prepare={() => run("route")}
        onChange={onChange}
      />

      <section ref={testPanel} className="card build-panel">
        <h2>Test playback</h2>
        <label>
          Test
          <select
            title="Choose whether to test a menu button's navigation or where a title goes when playback ends"
            value={endTest ? "end" : "button"}
            onChange={(e) =>
              onEndTest(e.target.value === "end" ? { id: project.titles[0]?.id ?? "" } : null)
            }
          >
            <option value="button">Menu button</option>
            <option value="end">Title ending</option>
          </select>
        </label>
        {endTest ? (
          <label>
            Title
            <select
              title="Select which title's post-playback destination to test"
              value={title?.id ?? ""}
              onChange={(e) => onEndTest({ id: e.target.value })}
            >
              {project.titles.map((t) => (
                <option key={t.id} value={t.id}>
                  {t.name} · VTS {t.vts}
                </option>
              ))}
            </select>
          </label>
        ) : (
          <div className="build-columns">
            <label>
              Menu
              <select
                title="Select the menu containing the button you want to test"
                value={menu?.id ?? ""}
                onChange={(e) => {
                  const m = project.menus.find((p) => p.id === e.target.value);
                  if (m) onSelect({ menuId: m.id, buttonId: m.buttons[0]?.id ?? 0 });
                }}
              >
                <option value="" disabled>
                  Choose a menu
                </option>
                {project.menus
                  .filter((m) => m.buttons.length)
                  .map((m) => (
                    <option key={m.id} value={m.id}>
                      {m.name} · {m.domain === "VMGM" ? "VMGM" : `VTS ${m.vts}`}
                    </option>
                  ))}
              </select>
            </label>
            <label>
              Button
              <select
                title="Select which button on this menu to activate in the built-disc VM"
                disabled={!menu}
                value={btn?.id ?? ""}
                onChange={(e) =>
                  menu && onSelect({ menuId: menu.id, buttonId: Number(e.target.value) })
                }
              >
                <option value="" disabled>
                  Choose a button
                </option>
                {menu?.buttons.map((b) => (
                  <option key={b.id} value={b.id}>
                    {b.id} · {b.label}
                  </option>
                ))}
              </select>
            </label>
          </div>
        )}
        {(endTest ? title : btn && menu) && (
          <>
            <div className="destination-pair">
              <div>
                <strong>Expected destination</strong>
                <p>
                  {expected ? destinationLabel(project, expected) : "Determined during playback"}
                </p>
              </div>
              <div>
                <strong>Built-disc VM result</strong>
                <p>{actual ? destinationLabel(project, actual) : "Awaiting test"}</p>
              </div>
            </div>
            {actual && expected && (
              <strong
                role="status"
                className={sameDestination(expected, actual) ? "build-current" : "build-stale"}
              >
                {sameDestination(expected, actual)
                  ? "Destination matches"
                  : "Different destination"}
              </strong>
            )}
            <div className="build-actions">
              <button
                className="primary"
                disabled={!!phase || blocked || !isTauri()}
                onClick={() => void run(true)}
              >
                {readyToTest
                  ? "Test on last build"
                  : endTest
                    ? "Build and test ending"
                    : "Build and test button"}
              </button>
              {!endTest && menu && btn && (
                <button
                  onClick={() =>
                    onEdit({
                      object: "menu",
                      id: menu.id,
                      button: btn.id,
                      field: "button",
                      severity: "warning",
                      message: "",
                    })
                  }
                >
                  Edit selected button
                </button>
              )}
            </div>
            <small>
              {endTest
                ? "The built-disc VM starts the title with default player registers, seeks to its final cell and follows the ending."
                : "Runs the selected button from the first interactive bank, starting at this menu with default player registers."}
            </small>
            {displayed && (
              <details>
                <summary>Playback trace</summary>
                <pre>{displayed.trace.join("\n")}</pre>
              </details>
            )}
          </>
        )}
      </section>
      {error && (
        <p className="build-error" role="alert">
          {error}
        </p>
      )}
    </div>
  );
}
