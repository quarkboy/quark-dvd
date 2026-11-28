import { useEffect, useState } from "react";
import {
  importDisc,
  loadProjectFile,
  quark,
  type ImportDiscResult,
  type QuarkProject,
} from "../api/quark";
import { useFileBrowser } from "../state/FileBrowserContext";
import { ErrorBanner, Modal } from "../ui/primitives";

interface ImportDiscDialogProps {
  documentsDir: string;
  onClose: () => void;
  onImported: (source: string, result: ImportDiscResult) => void;
  onOpenExisting: (path: string, project: QuarkProject) => void;
  onStatus: (msg: string) => void;
}

interface DestinationState {
  path: string;
  occupied: boolean;
  projectPath: string | null;
}

export function ImportDiscDialog({
  documentsDir,
  onClose,
  onImported,
  onOpenExisting,
  onStatus,
}: ImportDiscDialogProps) {
  const { pick } = useFileBrowser();
  const [importSource, setImportSource] = useState("");
  const [importTargetDir, setImportTargetDir] = useState("");
  const [importTargetCustom, setImportTargetCustom] = useState(false);
  const [destination, setDestination] = useState<DestinationState | null>(null);
  const [importing, setImporting] = useState(false);
  const [importError, setImportError] = useState<string | null>(null);

  useEffect(() => {
    if (!importTargetDir.trim()) return;
    let live = true;
    const path = importTargetDir.trim();
    const timer = window.setTimeout(() => {
      quark
        .importDestination(path)
        .then((info) => {
          if (live) setDestination({ path, ...info });
        })
        .catch(() => {
          if (live) setDestination(null);
        });
    }, 160);
    return () => {
      live = false;
      window.clearTimeout(timer);
    };
  }, [importTargetDir]);

  const destinationHere = destination?.path === importTargetDir.trim() ? destination : null;

  const changeImportSource = (path: string) => {
    setImportSource(path);
    setImportError(null);
    if (importTargetCustom || !documentsDir) return;
    const pieces = path.trim().split(/[\\/]/).filter(Boolean);
    if (pieces.at(-1)?.toUpperCase() === "VIDEO_TS") pieces.pop();
    const slug =
      (pieces.at(-1) || "Imported disc").replace(/\.(iso|img)$/i, "").replace(/[<>:"|?*]/g, "_") ||
      "Imported disc";
    const sep = documentsDir.includes("\\") ? "\\" : "/";
    setImportTargetDir([documentsDir, "QuarkDVD", slug].join(sep));
  };

  const handleOpenExisting = async (path: string) => {
    try {
      const existing = await loadProjectFile(path);
      onOpenExisting(path, existing);
    } catch (err) {
      setImportError(String(err));
    }
  };

  const handleRunImport = async () => {
    if (!importSource.trim() || !importTargetDir.trim()) {
      setImportError(
        "Select both a source .ISO / VIDEO_TS folder and a destination project folder."
      );
      return;
    }
    setImporting(true);
    setImportError(null);
    onStatus(`Importing ${importSource}…`);
    try {
      const res = await importDisc(importSource.trim(), importTargetDir.trim());
      onImported(importSource.trim(), res);
    } catch (e) {
      setImportError(String(e));
      onStatus(`Import failed: ${String(e)}`);
    } finally {
      setImporting(false);
    }
  };

  return (
    <Modal
      title="Import DVD-Video Disc into Project"
      onClose={() => !importing && onClose()}
      width={640}
    >
      <div style={{ display: "grid", gap: 12 }}>
        <div style={{ fontSize: 12, color: "var(--muted)", lineHeight: 1.45 }}>
          Demuxes all MPEG-2 video (<code>.m2v</code>), audio (<code>.ac3</code>/<code>.dts</code>/
          <code>.mp2</code>), and subtitles (<code>.sup</code>) into a clean <code>assets/</code>{" "}
          folder, decompiles IFO VM scripts &amp; menu buttons, and saves an editable{" "}
          <code>project.quark.json</code>.
        </div>

        <div style={{ display: "grid", gap: 6 }}>
          <label style={{ fontSize: 11.5, color: "var(--text-dim)" }}>
            Source .ISO Image or VIDEO_TS Folder
          </label>
          <div style={{ display: "flex", gap: 6 }}>
            <input
              className="mono"
              style={{ flex: 1 }}
              title="Path to an existing DVD .iso image or VIDEO_TS folder to import into an editable project"
              value={importSource}
              onChange={(e) => changeImportSource(e.target.value)}
              placeholder="Select a .iso file or VIDEO_TS folder…"
              disabled={importing}
            />
            <button
              type="button"
              className="secondary"
              disabled={importing}
              onClick={() =>
                void pick({
                  title: "Select Source DVD-Video .ISO Image",
                  mode: "file",
                  initialPath: importSource,
                  filters: [{ name: "DVD-Video Disc Image", extensions: ["iso", "img"] }],
                }).then((p) => p && changeImportSource(p))
              }
            >
              ISO…
            </button>
            <button
              type="button"
              className="secondary"
              disabled={importing}
              onClick={() =>
                void pick({
                  title: "Select Source VIDEO_TS Folder",
                  mode: "dir",
                  initialPath: importSource,
                }).then((p) => p && changeImportSource(p))
              }
            >
              Folder…
            </button>
          </div>
        </div>

        <div style={{ display: "grid", gap: 6 }}>
          <label style={{ fontSize: 11.5, color: "var(--text-dim)" }}>
            Destination Project Folder
          </label>
          <div style={{ display: "flex", gap: 6 }}>
            <input
              className="mono"
              style={{ flex: 1 }}
              title="Folder where the imported Quark project file and demuxed media assets will be saved"
              value={importTargetDir}
              onChange={(e) => {
                setImportTargetCustom(true);
                setImportTargetDir(e.target.value);
                setImportError(null);
              }}
              placeholder="Destination folder for project.quark.json and assets/"
              disabled={importing}
            />
            <button
              type="button"
              className="secondary"
              disabled={importing}
              onClick={() =>
                void pick({
                  title: "Select Destination Project Folder",
                  mode: "dir",
                  initialPath: importTargetDir || documentsDir,
                }).then((p) => {
                  if (p) {
                    setImportTargetCustom(true);
                    setImportTargetDir(p);
                    setImportError(null);
                  }
                })
              }
            >
              Browse…
            </button>
          </div>
        </div>

        {destinationHere?.occupied && (
          <div className="inset-panel" role="status">
            <p>
              This folder already contains a project or import assets. Choose a new folder for a
              fresh import.
            </p>
            {destinationHere.projectPath && (
              <button onClick={() => void handleOpenExisting(destinationHere.projectPath!)}>
                Open existing project
              </button>
            )}
          </div>
        )}
        <ErrorBanner message={importError} />

        <div style={{ display: "flex", justifyContent: "flex-end", gap: 8 }}>
          <button type="button" className="secondary" disabled={importing} onClick={onClose}>
            Cancel
          </button>
          <button
            type="button"
            className="primary"
            disabled={
              importing ||
              destinationHere?.occupied ||
              !importSource.trim() ||
              !importTargetDir.trim()
            }
            onClick={() => void handleRunImport()}
          >
            {importing ? "Importing & Demuxing…" : "Import Disc"}
          </button>
        </div>
      </div>
    </Modal>
  );
}
