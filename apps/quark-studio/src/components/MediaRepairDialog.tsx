import { useEffect, useRef, useState } from "react";
import { quark, type PreflightFinding, type QuarkProject } from "../api/quark";
import {
  mediaFilename,
  relinkProjectMedia,
  suggestedRelinks,
  type RelinkCandidate,
} from "../domain/relinkMedia";
import { useFileBrowser } from "../state/FileBrowserContext";

interface Props {
  project: QuarkProject;
  findings: PreflightFinding[];
  onChange: (project: QuarkProject) => void;
  onClose: () => void;
}

export function MediaRepairDialog({ project, findings, onChange, onClose }: Props) {
  const { pick } = useFileBrowser();
  const dialog = useRef<HTMLDialogElement>(null);
  const [folder, setFolder] = useState("");
  const [searching, setSearching] = useState(false);
  const [problem, setProblem] = useState("");
  const [files, setFiles] = useState<RelinkCandidate[]>([]);
  const [choices, setChoices] = useState(new Map<string, string>());
  const [unreadable, setUnreadable] = useState(0);
  const mounted = useRef(false);
  useEffect(() => {
    const element = dialog.current;
    element?.showModal();
    mounted.current = true;
    return () => {
      mounted.current = false;
      element?.close();
    };
  }, []);

  const owners = new Map<string, Set<string>>();
  for (const f of findings) {
    if (!f.path) continue;
    const objects =
      f.object === "title" ? project.titles : f.object === "menu" ? project.menus : project.assets;
    const names = owners.get(f.path) ?? new Set<string>();
    names.add(objects.find((o) => o.id === f.id)?.name ?? f.id);
    owners.set(f.path, names);
  }
  const paths = [...owners.keys()];
  const suggestions = suggestedRelinks(files);
  const selected = new Map<string, string>();
  for (const path of paths) {
    const choice = choices.get(path) ?? suggestions.get(path);
    if (choice && choice !== path) selected.set(path, choice);
  }
  function choose(path: string, replacement: string) {
    setChoices((previous) => new Map(previous).set(path, replacement));
  }
  async function search() {
    setProblem("");
    setSearching(true);
    try {
      const picked = await pick({
        title: "Search folder for missing media",
        mode: "dir",
        initialPath: folder,
      });
      if (!picked || !mounted.current) return;
      const result = await quark.findRelinkCandidates(picked, paths);
      if (!mounted.current) return;
      setFolder(picked);
      setFiles(result.files);
      setUnreadable(result.unreadable);
    } catch (err) {
      if (mounted.current) setProblem(String(err));
    } finally {
      if (mounted.current) setSearching(false);
    }
  }
  async function locate(path: string) {
    const picked = await pick({
      title: "Locate replacement file",
      mode: "file",
      initialPath: folder,
    });
    if (picked && mounted.current) choose(path, picked);
  }

  return (
    <dialog
      className="media-repair"
      ref={dialog}
      aria-labelledby="repair-heading"
      onCancel={(e) => {
        e.preventDefault();
        onClose();
      }}
    >
      <header className="section-heading">
        <h2 id="repair-heading">Relink missing media</h2>
        <button onClick={onClose} aria-label="Close relink dialog">
          Close
        </button>
      </header>
      <div className="repair-tools">
        <button disabled={searching} onClick={() => void search()}>
          Search folder…
        </button>
        <span role="status">
          {searching
            ? "Searching for matching filenames…"
            : folder || "Choose the folder where the media now lives."}
        </span>
      </div>
      {unreadable > 0 && <p>{unreadable} entries could not be read.</p>}
      {problem && <p role="alert">{problem}</p>}
      <div className="repair-list">
        {paths.map((path) => {
          const matches = files.find((f) => f.path === path)?.candidates ?? [];
          const options = new Set(matches);
          const current = selected.get(path) ?? "";
          if (current) options.add(current);
          return (
            <div className="repair-row" key={path}>
              <strong>{mediaFilename(path)}</strong>
              <small>{[...(owners.get(path) ?? [])].join(", ")}</small>
              <code>{path}</code>
              <div className="path-field">
                <select
                  value={current}
                  aria-label={`Replacement for ${path}`}
                  title="Pick a relocated file on disk to replace this missing media reference"
                  onChange={(e) => choose(path, e.target.value)}
                >
                  <option value="">
                    {matches.length ? "Choose a match or leave unresolved" : "Leave unresolved"}
                  </option>
                  {[...options].map((candidate) => (
                    <option key={candidate}>{candidate}</option>
                  ))}
                </select>
                <button onClick={() => void locate(path)}>Locate file…</button>
              </div>
            </div>
          );
        })}
      </div>
      <footer className="section-heading">
        <span role="status">
          {selected.size} of {paths.length} files selected
        </span>
        <button
          className="primary"
          disabled={!selected.size || searching}
          onClick={() => {
            onChange(relinkProjectMedia(project, selected));
            onClose();
          }}
        >
          Apply replacements
        </button>
      </footer>
    </dialog>
  );
}
