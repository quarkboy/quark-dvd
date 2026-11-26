import { useEffect, useRef, useState } from "react";
import { isTauri, quark, type PreflightFinding, type QuarkProject, type VmSnapshot } from "../api/quark";
import { actualDestination, buttonAddress, destinationLabel, expectedDestination, sameDestination,
  currentBuild, type RevisionCheck, type AnalysisTarget, type BuiltDisc, type ButtonSelection } from "../domain/buildTest";

import { MediaRepairDialog } from "../components/MediaRepairDialog";

import type { useDiscBuild } from "../state/useDiscBuild";

interface Props {
  visible: boolean;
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
  onBrowse: (title: string, mode: "file" | "dir", initial: string, onPick: (path: string) => void) => void;
}

export function BuildTestView({ visible, project, document: documentPath, reference, built, revisionCheck, onRevision, selection, onSelect, onChange, discBuild, onEdit, onAnalyze, onBrowse }: Props) {
  const [findings, setFindings] = useState<PreflightFinding[]>([]);
  const [repairing, setRepairing] = useState(false);
  const missing = findings.filter(f => f.path);
  const missingFileCount = new Set(missing.map(f => f.path)).size;
  const [streamBytes, setStreamBytes] = useState(0);
  const [outputs, setOutputs] = useState<{folder:string|null;iso:string|null} | null>(null);
  const [check, setCheck] = useState<"pending" | "ready" | "error">("pending");
  const [refresh, setRefresh] = useState(0);
  const [phase, setPhase] = useState("");
  const [error, setError] = useState("");
  const [result, setResult] = useState<{ snapshot: VmSnapshot; key: string; completed: number } | null>(null);
  const mounted = useRef(true);
  const busy = useRef(false);
  const output = useRef<HTMLInputElement>(null);
  useEffect(() => { mounted.current = true; return () => { mounted.current = false; }; }, []);
  useEffect(() => {
    if (!visible) return;
    let live = true;
    setCheck("pending");
    setError("");
    const onFocus = () => setRefresh(n => n + 1);
    window.addEventListener("focus", onFocus);
    const timer = window.setTimeout(() => {
      Promise.all([
        quark.preflightProject(project, reference, documentPath),
        built ? quark.inspectBuildOutputs(built.report.videoTsDir, built.report.isoPath) : null,
      ]).then(([report, stamps]) => {
        if (live) {
          setFindings(report.findings);
          setStreamBytes(report.streamBytes);
          setOutputs(stamps);
          onRevision({project, revision: report.revision});
          setCheck("ready");
        }
      }).catch(e => { if (live) { setCheck("error"); setError(String(e)); } });
    }, 180);
    return () => { live = false; window.clearTimeout(timer); window.removeEventListener("focus", onFocus); };
  }, [visible, project, reference, documentPath, refresh, built, onRevision]);

  const menu = project.menus.find(m => m.id === selection?.menuId);
  const btn = menu?.buttons.find(b => b.id === selection?.buttonId);
  const selectedKey = JSON.stringify([menu?.id, btn?.id]);
  const expected = menu && btn ? expectedDestination(project, menu, btn) : null;
  const current = currentBuild(project, built, revisionCheck);
  const primary = built?.report.isoPath ? "iso" : "folder";
  const expectedStamp = primary === "iso" ? built?.report.isoStamp : built?.report.folderStamp;
  const available = !!outputs?.[primary] && outputs[primary] === expectedStamp;
  const readyToTest = current && available;
  const capacity = (project.settings.targetMedia === "DVD-9" ? 2 * 2_084_960 : 2_295_104) * 2048;
  const buildBytes = built ? built.report.isoBytes ?? built.report.totalSectors * 2048 : 0;
  const gb = (n: number) => (n / 1e9).toFixed(2) + " GB";
  const displayed = readyToTest && result?.key === selectedKey && result.completed === built?.completed ? result.snapshot : null;
  const actual = displayed && actualDestination(displayed);
  const blocked = check !== "ready" || findings.some(f => f.severity === "error");
  const paths = (patch: Partial<QuarkProject["settings"]>) => onChange({ ...project, settings: {...project.settings, ...patch} });

  async function run(test: boolean) {
    if (busy.current || blocked || (test && (!menu || !btn))) return;
    busy.current = true;
    setError("");
    setResult(null);
    try {
      let artifact = built;
      if (test && readyToTest && artifact) {
        const [now, stamps] = await Promise.all([
          quark.preflightProject(project, reference, documentPath),
          quark.inspectBuildOutputs(artifact.report.videoTsDir, artifact.report.isoPath),
        ]);
        if (!mounted.current) return;
        onRevision({project, revision:now.revision});
        setOutputs(stamps);
        if (now.revision !== artifact.report.revision || stamps[primary] !== expectedStamp) {
          setError("The media or output changed on disk. Rebuild before testing this button.");
          return;
        }
      }
      if (!test || !readyToTest || !artifact) {
        setPhase("Checking project…");
        const rows = await quark.preflightProject(project, reference, documentPath);
        if (!mounted.current) return;
        setFindings(rows.findings);
        if (rows.findings.some(f => f.severity === "error")) return;
        setPhase("Authoring and verifying DVD…");
        artifact = await discBuild.start(project, reference, selection);
        if (!mounted.current) return;
        const {report} = artifact;
        setOutputs({folder:report.folderStamp ?? null, iso:report.isoStamp ?? null});
        if (report.revision) onRevision({project,revision:report.revision});
      }
      if (test && menu && btn) {
        setPhase("Testing button on built disc…");
        const { vts, pgcn, button } = buttonAddress(project, menu, btn);
        const snapshot = await quark.testBuiltButton(artifact.report.isoPath || artifact.report.videoTsDir, vts, pgcn, button);
        if (mounted.current) setResult({ snapshot, key: selectedKey, completed: artifact.completed });
      }
    } catch (e) {
      if (mounted.current) setError(String(e));
    } finally {
      busy.current = false;
      if (mounted.current) setPhase("");
    }
  }

  return <div className="build-workspace">
    <header className="workspace-heading"><h1>Build &amp; Test</h1><span>{project.meta.name}</span></header>
    {!isTauri() && <p className="inset-panel">Open the desktop app to build a DVD and test its navigation.</p>}
    <div className="build-columns">
      <section className="card build-panel">
        <h2>Build DVD</h2>
        <label>Disc output folder<div className="path-field">
          <input ref={output} value={project.settings.outputDir} onChange={e => paths({outputDir:e.target.value})} />
          <button onClick={() => onBrowse("Select disc output folder", "dir", project.settings.outputDir, p => paths({outputDir:p}))}>Browse…</button>
        </div></label>
        <label>ISO file <small>(optional)</small><div className="path-field">
          <input value={project.settings.isoPath} placeholder="Folder only" onChange={e => paths({isoPath:e.target.value})} />
          <button onClick={() => onBrowse("Choose output ISO file", "file", project.settings.isoPath, p => paths({isoPath:p}))}>Browse…</button>
        </div></label>
        <label>Target media<select value={project.settings.targetMedia} onChange={e => paths({targetMedia:e.target.value as "DVD-5" | "DVD-9"})}>
          <option value="DVD-5">DVD-5 · single layer</option><option value="DVD-9">DVD-9 · dual layer</option>
        </select></label>
        {check === "ready" && streamBytes > 0 && <small>Assigned streams {gb(streamBytes)} · Disc capacity {gb(capacity)}</small>}
        {check === "ready" && streamBytes > capacity && <strong className="build-stale">Assigned streams exceed {project.settings.targetMedia} capacity.</strong>}
        <div className="build-actions"><button className="primary" disabled={!!phase || !!discBuild.active || blocked || !isTauri()} onClick={() => void run(false)}>Build DVD</button>
          <span role="status">{discBuild.active ? discBuild.active.progress.cancelled ? "Cancelling build…" : discBuild.active.progress.stage : phase}</span>
          {discBuild.active?.progress.canCancel && <button disabled={discBuild.active.progress.cancelled} onClick={() => void discBuild.cancel()}>Cancel build</button>}</div>
        {discBuild.active && <div>{(discBuild.active.progress.total ?? 0) > 0 && <progress aria-label="Title mux progress" max={discBuild.active.progress.total} value={discBuild.active.progress.done} />}
          <small>{discBuild.active.projectName}{discBuild.active.progress.total ? ` · ${discBuild.active.progress.done} / ${discBuild.active.progress.total} VOBUs` : ""}</small></div>}
      </section>
      <section className="card build-panel"><h2>Last build</h2>
        {built ? <>
          <strong className={current && available ? "build-current" : "build-stale"}>{
            check === "pending" ? "Checking build record…" : !available ? (outputs?.[primary] ? "Output changed on disk" : "Output file unavailable")
              : current ? "Matches current project" : "Project changed since build"}</strong>
          <span>{new Date(built.completed).toLocaleString()} · {gb(buildBytes)} {built.report.isoBytes ? "ISO" : "VIDEO_TS"}</span>
          {buildBytes > capacity && <strong className="build-stale">Last build exceeds {project.settings.targetMedia} by {gb(buildBytes - capacity)}.</strong>}
          <span>{built.report.volumeId} · {built.report.verifyErrors} errors · {built.report.verifyWarnings} warnings</span>
          <code>{built.report.isoPath || built.report.videoTsDir}</code>
          <div className="build-actions">
            <button onClick={() => onAnalyze("verify", built.report.isoPath ? "iso" : "folder")}>Verify output</button>
            <button onClick={() => onAnalyze("vm", built.report.isoPath ? "iso" : "folder")}>Open output in VM</button>
          </div>
        </> : <p>No recorded build for this project.</p>}
        <div className="build-reference"><strong>Reference disc</strong><code>{reference || "No reference selected"}</code></div>
        {project.meta.sourceDiscPath && project.meta.sourceDiscPath !== reference && <div className="build-reference"><strong>Imported from</strong><code>{project.meta.sourceDiscPath}</code></div>}
      </section>
    </div>

    <section className="card build-panel">
      <div className="section-heading"><h2>Preflight</h2><button disabled={!!phase} onClick={() => setRefresh(n => n + 1)}>Check again</button></div>
      {check === "pending" ? <p role="status">Checking media and destinations…</p> : check === "ready" && !findings.length
        ? <p>Assigned files and button destinations passed preflight.</p> : null}
      {check === "ready" && missingFileCount > 0 && <div className="preflight-finding">
        <div><strong>{missingFileCount} missing media {missingFileCount === 1 ? "file" : "files"}</strong>
          <p>{missing.length} affected project {missing.length === 1 ? "assignment" : "assignments"}</p></div>
        <button disabled={!!phase} onClick={() => setRepairing(true)}>Relink media…</button>
      </div>}
      {repairing && <MediaRepairDialog project={project} findings={findings} onChange={onChange} onClose={() => setRepairing(false)} />}
      {check === "ready" && findings.filter(f => !f.path).map((f, i) => {
        const owner = (f.object === "title" ? project.titles : project.menus).find(o => o.id === f.id);
        return <div className="preflight-finding" key={i}><div><strong>{owner?.name ?? "Output settings"}{f.button ? ` · Button ${f.button}` : ""}</strong><p>{f.message}</p></div>
          <button onClick={() => f.object === "build" ? output.current?.focus() : onEdit(f)}>{f.button ? "Edit button" : f.object === "build" ? "Edit output" : `Edit ${f.object}`}</button>
        </div>;
      })}
    </section>

    <section className="card build-panel"><h2>Test a menu button</h2>
      <div className="build-columns">
        <label>Menu<select value={menu?.id ?? ""} onChange={e => {
          const m = project.menus.find(p => p.id === e.target.value);
          if (m) onSelect({ menuId: m.id, buttonId: m.buttons[0]?.id ?? 0 });
        }}><option value="" disabled>Choose a menu</option>
          {project.menus.filter(m => m.buttons.length).map(m => <option key={m.id} value={m.id}>{m.name} · {m.domain === "VMGM" ? "VMGM" : `VTS ${m.vts}`}</option>)}
        </select></label>
        <label>Button<select disabled={!menu} value={btn?.id ?? ""} onChange={e => menu && onSelect({menuId:menu.id,buttonId:Number(e.target.value)})}>
          <option value="" disabled>Choose a button</option>
          {menu?.buttons.map(b => <option key={b.id} value={b.id}>{b.id} · {b.label}</option>)}
        </select></label>
      </div>
      {btn && menu && <>
        <div className="destination-pair"><div><strong>Expected destination</strong>
          <p>{expected ? destinationLabel(project, expected) : "Determined by the VM command"}</p></div>
          <div><strong>Built-disc VM result</strong><p>{actual ? destinationLabel(project, actual) : "Awaiting test"}</p></div></div>
        {actual && expected && <strong role="status" className={sameDestination(expected, actual) ? "build-current" : "build-stale"}>
          {sameDestination(expected, actual) ? "Destination matches" : "Different destination"}</strong>}
        <div className="build-actions">
          <button className="primary" disabled={!!phase || blocked || !isTauri()} onClick={() => void run(true)}>{readyToTest ? "Test on last build" : "Build and test button"}</button>
          <button onClick={() => onEdit({object:"menu",id:menu.id,button:btn.id,field:"button",severity:"warning",message:""})}>Edit selected button</button>
        </div>
        <small>Runs the selected button from the first interactive bank, starting at this menu with default player registers.</small>
        {displayed && <details><summary>Playback trace</summary><pre>{displayed.trace.join("\n")}</pre></details>}
      </>}
    </section>
    {error && <p className="build-error" role="alert">{error}</p>}
  </div>;
}
