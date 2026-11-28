import { useState } from "react";
import type { ProjectTitle, QuarkProject } from "../api/types";
import { endActions, readEndAction } from "../domain/titleEnd";

export function TitleEndEditor({
  project,
  title,
  onChange,
  onTest,
}: {
  project: QuarkProject;
  title: ProjectTitle;
  onChange: (project: QuarkProject, label: string) => void;
  onTest: (id: string) => void;
}) {
  const actions = endActions(project, title);
  const current = readEndAction(title.postScript, actions);
  const [replacing, setReplacing] = useState(false);
  const [draft, setDraft] = useState(current.kind === "direct" ? current.action.command : "");
  const changed = !!draft && (current.kind !== "direct" || current.action.command !== draft);

  function apply() {
    if (!actions.some((a) => a.command === draft) || !changed) return;
    const titles = project.titles.map((t) => (t.id === title.id ? { ...t, postScript: draft } : t));
    onChange({ ...project, titles }, "title end action");
  }

  return (
    <section className="build-panel" aria-label="Title end action">
      {current.kind === "script" && (
        <>
          <strong>When playback ends · Script-controlled</strong>
          <details>
            <summary>Inspect end script</summary>
            <pre>{title.postScript}</pre>
          </details>
          {!replacing && <button onClick={() => setReplacing(true)}>Replace end script…</button>}
        </>
      )}
      {(current.kind !== "script" || replacing) && (
        <>
          <label>
            When playback ends
            <select
              title="Choose which menu or next title the DVD player jumps to when this title finishes playing"
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
            >
              <option value="" disabled>
                {current.kind === "default" ? "Disc default" : "Choose a replacement"}
              </option>
              {actions.map((a) => (
                <option key={a.command} value={a.command}>
                  {a.label}
                </option>
              ))}
            </select>
          </label>
          {(changed || replacing) && (
            <div className="build-actions">
              <button className="primary" disabled={!changed} onClick={apply}>
                {replacing ? "Replace script" : "Apply end action"}
              </button>
              <button
                onClick={() => {
                  setReplacing(false);
                  setDraft(current.kind === "direct" ? current.action.command : "");
                }}
              >
                Cancel
              </button>
            </div>
          )}
        </>
      )}
      <button disabled={changed || replacing} onClick={() => onTest(title.id)}>
        Test title ending…
      </button>
    </section>
  );
}
