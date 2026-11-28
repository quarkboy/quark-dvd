import { useEffect, useRef, useState } from "react";
import { QvmReference } from "../components/QvmReference";
import { EditQvm, QvmEditor } from "../components/QvmEditor";
import { projectScripts, scriptKey, scriptInfo, type ScriptOwner } from "../domain/qvm";
import { useProject } from "../state/ProjectContext";
import {
  quark,
  type HighlightDebug,
  CompiledScriptResult,
  VmSnapshot,
  compileDvdScript,
  vmActivate,
  vmBoot,
  vmFinishTitle,
  vmPressDir,
} from "../api/quark";

const SAMPLE_SCRIPT = `// First-Play DVD-Script (.qvm)
let played = g0;
if (played == 1) goto main_menu;
played = 1;
jump_tt(1);
main_menu:
jump_ss_vtsm(1, 1, 3);`;

const SPRM_LABELS: Array<[number, string]> = [
  [1, "ASTN (Audio)"],
  [2, "SPSTN (Subp)"],
  [3, "AGLN (Angle)"],
  [4, "TTN (Title)"],
  [5, "VTS_TTN"],
  [6, "TT_PGCN"],
  [7, "PTTN (Chap)"],
  [8, "HL_BTNN"],
];

export function VmDebuggerView({ discPath }: { discPath: string }) {
  const { project } = useProject();
  const [key, setKey] = useState("");
  const scripts = projectScripts(project);
  const selected = scripts.find((s) => JSON.stringify(s) === key) ?? scripts[0];
  const [snap, setSnap] = useState<VmSnapshot | null>(null);
  const [script, setScript] = useState(SAMPLE_SCRIPT);
  const [domain, setDomain] = useState("fp");
  const [compiled, setCompiled] = useState<CompiledScriptResult | null>(null);
  const [error, setError] = useState<string | null>(null);

  const [busy, setBusy] = useState(false);
  const [handoff, setHandoff] = useState<HighlightDebug & { owner: ScriptOwner }>();
  const opened = useRef<string>();
  useEffect(
    () => () => {
      const id = opened.current;
      opened.current = undefined;
      if (id) void quark.closeQvmDebug(id).catch(() => {});
    },
    []
  );
  function closeHandoff() {
    const id = opened.current;
    opened.current = undefined;
    setHandoff(undefined);
    if (id) void quark.closeQvmDebug(id).catch(() => {});
  }
  async function openHighlight() {
    if (busy || opened.current || snap?.playerPosition === undefined) return;
    const playerPosition = snap.playerPosition;
    const session = crypto.randomUUID();
    opened.current = session;
    setBusy(true);
    setError(null);
    try {
      const snapshot = await quark.debugQvm({
        session,
        action: "highlight",
        projectJson: JSON.stringify(project),
        playerPosition,
      });
      if (opened.current !== session) {
        void quark.closeQvmDebug(session).catch(() => {});
        return;
      }
      const listing = snapshot.listing;
      const owner =
        scripts.find((s) => scriptKey(s) === listing?.key) ??
        scripts.find((s) => scriptKey(s) === listing?.contextKey);
      if (!listing || !owner)
        throw new Error("The highlighted button has no matching project script.");
      setHandoff({ owner, session, playerPosition, snapshot });
    } catch (e) {
      if (opened.current === session) {
        closeHandoff();
        setError(String(e));
      }
    } finally {
      setBusy(false);
    }
  }
  const run = async (fn: () => Promise<VmSnapshot>) => {
    if (busy || opened.current) return;
    try {
      setBusy(true);
      setError(null);
      setSnap(await fn());
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const onCompile = async () => {
    try {
      setError(null);
      setCompiled(await compileDvdScript(script, domain));
    } catch (e) {
      setError(String(e));
    }
  };

  return (
    <div className="grid-2">
      <div className="card" style={{ display: "grid", gap: 14 }}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
          <h3 style={{ margin: 0 }}>Interactive DVD-VM Emulator</h3>
          <div style={{ display: "flex", gap: 6 }}>
            <button className="primary" disabled={busy} onClick={() => run(() => vmBoot(discPath))}>
              Boot / Reset Disc
            </button>
            <button
              className="secondary"
              disabled={
                busy ||
                !(
                  snap?.status.kind === "title" ||
                  (snap?.status.kind === "menu" && snap.hasButtons === false)
                )
              }
              onClick={() =>
                run(snap?.status.kind === "menu" ? quark.vmAdvanceMenu : vmFinishTitle)
              }
            >
              {snap?.status.kind === "menu" ? "Advance menu playback" : "Finish Title (Post)"}
            </button>
          </div>
        </div>

        {/* Pro DVD Remote D-Pad Control + Status */}
        <div
          style={{
            display: "grid",
            gridTemplateColumns: "176px 1fr",
            gap: 14,
            alignItems: "center",
          }}
        >
          <div
            style={{
              background: "var(--bg-0)",
              border: "1px solid var(--border-strong)",
              borderRadius: 10,
              padding: 10,
              display: "grid",
              gridTemplateColumns: "repeat(3, 1fr)",
              gap: 5,
            }}
          >
            <div />
            <button
              className="secondary"
              disabled={busy || snap?.status.kind !== "menu" || snap.hasButtons === false}
              onClick={() => run(() => vmPressDir("up"))}
              title="Up"
            >
              ▲
            </button>
            <div />
            <button
              className="secondary"
              disabled={busy || snap?.status.kind !== "menu" || snap.hasButtons === false}
              onClick={() => run(() => vmPressDir("left"))}
              title="Left"
            >
              ◀
            </button>
            <button
              className="primary"
              disabled={busy || snap?.status.kind !== "menu" || snap.hasButtons === false}
              onClick={() => run(vmActivate)}
              title="Enter / Activate"
            >
              OK
            </button>
            <button
              className="secondary"
              disabled={busy || snap?.status.kind !== "menu" || snap.hasButtons === false}
              onClick={() => run(() => vmPressDir("right"))}
              title="Right"
            >
              ▶
            </button>
            <div />
            <button
              className="secondary"
              disabled={busy || snap?.status.kind !== "menu" || snap.hasButtons === false}
              onClick={() => run(() => vmPressDir("down"))}
              title="Down"
            >
              ▼
            </button>
            <div />
          </div>

          <div className="mono" style={{ display: "grid", gap: 8 }}>
            <div
              style={{
                padding: "10px 12px",
                background: "var(--bg-0)",
                border: "1px solid var(--border)",
                borderRadius: 6,
              }}
            >
              <div className="section-label">Player State</div>
              {snap ? (
                <div style={{ display: "grid", gap: 3 }}>
                  <div>
                    Domain: <strong style={{ color: "var(--accent)" }}>{snap.domain}</strong> ·
                    Highlighted Btn:{" "}
                    <strong style={{ color: "var(--warn)" }}>{snap.highlightedButton}</strong>
                  </div>
                  <div style={{ color: "var(--text-dim)", fontSize: 11 }}>
                    {snap.status.kind === "menu"
                      ? `Menu Waiting — VTS ${snap.status.vts}, PGC ${snap.status.pgcn}${snap.status.cell ? ", Cell " + snap.status.cell : ""}, Btn ${snap.status.button}`
                      : snap.status.kind === "title"
                        ? `Playing Title — VTS ${snap.status.vts}, Title ${snap.status.title}, PGC ${snap.status.pgcn}, Cell ${snap.status.cell}`
                        : "Stopped"}
                  </div>
                </div>
              ) : (
                <div style={{ color: "var(--muted)" }}>
                  Click &ldquo;Boot / Reset Disc&rdquo; to enter FP_PGC.
                </div>
              )}
            </div>

            {snap && (
              <div style={{ display: "grid", gridTemplateColumns: "repeat(4, 1fr)", gap: 5 }}>
                {SPRM_LABELS.map(([idx, lbl]) => (
                  <div
                    key={idx}
                    style={{
                      padding: "4px 6px",
                      background: "var(--bg-2)",
                      borderRadius: 4,
                      fontSize: 10.5,
                    }}
                  >
                    <div style={{ color: "var(--muted)", fontSize: 9.5 }}>{lbl}</div>
                    <strong>
                      {idx === 8 ? `${snap.sprm[idx] >> 10} (${snap.sprm[idx]})` : snap.sprm[idx]}
                    </strong>
                  </div>
                ))}
              </div>
            )}
          </div>
        </div>

        {snap?.status.kind === "menu" && snap.hasButtons && snap.playerPosition !== undefined && (
          <button disabled={busy} onClick={() => void openHighlight()}>
            Step into button {snap.highlightedButton}
          </button>
        )}
        {handoff && (
          <QvmEditor
            owner={handoff.owner}
            original={handoff.snapshot.listing!.source}
            handoff={handoff}
            onClose={closeHandoff}
          />
        )}
        {error && <div className="badge err">{error}</div>}

        {snap && (
          <div className="mono" style={{ display: "grid", gap: 12 }}>
            <div>
              <div className="section-label">General Parameter Registers (GPRM 0..15)</div>
              <div style={{ display: "grid", gridTemplateColumns: "repeat(8, 1fr)", gap: 5 }}>
                {snap.gprm.map((val, i) => (
                  <div
                    key={i}
                    style={{
                      padding: "5px 6px",
                      background: val !== 0 ? "var(--accent-soft)" : "var(--bg-0)",
                      border: `1px solid ${val !== 0 ? "rgba(79,134,255,0.4)" : "var(--border)"}`,
                      borderRadius: 4,
                      fontSize: 11,
                    }}
                  >
                    <span style={{ color: "var(--muted)" }}>g{i}:</span> <strong>{val}</strong>
                  </div>
                ))}
              </div>
            </div>

            <div>
              <div className="section-label">Execution Trace ({snap.trace.length} events)</div>
              <pre
                style={{
                  margin: 0,
                  padding: 10,
                  background: "var(--bg-0)",
                  borderRadius: 6,
                  maxHeight: 240,
                  overflow: "auto",
                }}
              >
                {snap.trace.join("\n")}
              </pre>
            </div>
          </div>
        )}
      </div>

      <div className="card" style={{ display: "grid", gap: 10 }}>
        <section className="qvm-picker">
          <h3>Project scripts</h3>
          <label>
            Script
            <select
              title="Choose a project navigation script (First-Play, menu, or title) to inspect or edit"
              value={JSON.stringify(selected)}
              onChange={(e) => setKey(e.target.value)}
            >
              {scripts.map((s) => (
                <option key={JSON.stringify(s)} value={JSON.stringify(s)}>
                  {scriptInfo(project, s)?.label}
                </option>
              ))}
            </select>
          </label>
          <EditQvm owner={selected} />
          <QvmReference />
        </section>
        <details>
          <summary>Compiler scratchpad</summary>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
            <h3 style={{ margin: 0 }}>DVD-Script (.qvm) Compiler</h3>
            <div style={{ display: "flex", gap: 6 }}>
              <select
                title="DVD domain context that determines which jump and call instructions are legal"
                value={domain}
                onChange={(e) => setDomain(e.target.value)}
              >
                <option value="fp">First-Play (FP_PGC)</option>
                <option value="vmgm">VMGM Menu</option>
                <option value="vtsm">VTSM Menu</option>
                <option value="vtst">VTS Title</option>
              </select>
              <button className="primary" onClick={onCompile}>
                Compile
              </button>
            </div>
          </div>
          <textarea
            rows={11}
            title="Test-compile DVD-Script (.qvm) commands into 64-bit DVD VM bytecode without modifying the project"
            style={{ width: "100%", resize: "vertical", lineHeight: 1.5 }}
            value={script}
            onChange={(e) => setScript(e.target.value)}
          />
          {compiled && (
            <div className="mono" style={{ display: "grid", gap: 5 }}>
              <div className="section-label">
                Compiled 64-Bit Bytecode ({compiled.commands.length} command(s))
              </div>
              {compiled.commands.map((c) => (
                <div
                  key={c.line}
                  style={{
                    padding: "6px 9px",
                    background: "var(--bg-0)",
                    border: "1px solid var(--border)",
                    borderRadius: 5,
                    display: "flex",
                    justifyContent: "space-between",
                    gap: 10,
                  }}
                >
                  <span>
                    <span style={{ color: "var(--muted)" }}>
                      [{String(c.line).padStart(2, "0")}]
                    </span>{" "}
                    <span style={{ color: "var(--accent)" }}>{c.hex}</span>
                  </span>
                  <span style={{ color: "var(--text)" }}>{c.disasm}</span>
                </div>
              ))}
            </div>
          )}
        </details>
      </div>
    </div>
  );
}
