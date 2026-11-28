import { useCallback, useEffect, useRef, useState } from "react";
import { type DirListing, listDirEntries } from "../api/quark";
import { formatBytes } from "../domain/paths";
import { ErrorBanner, Modal } from "../ui/primitives";

interface Props {
  title: string;
  initialPath: string;
  mode: "any" | "dir" | "file";
  onSelect: (path: string) => void;
  onClose: () => void;
}

export function FileBrowserModal({ title, initialPath, mode, onSelect, onClose }: Props) {
  const [listing, setListing] = useState<DirListing | null>(null);
  const [pathInput, setPathInput] = useState(initialPath);
  const [error, setError] = useState<string | null>(null);
  const reqIdRef = useRef(0);

  const navigate = useCallback((target: string) => {
    const reqId = ++reqIdRef.current;
    setError(null);
    listDirEntries(target)
      .then((res) => {
        if (reqId === reqIdRef.current) {
          setListing(res);
          setPathInput(res.path);
        }
      })
      .catch((e) => {
        if (reqId === reqIdRef.current) {
          setError(String(e));
        }
      });
  }, []);

  useEffect(() => {
    navigate(initialPath || "");
  }, [initialPath, navigate]);

  return (
    <Modal title={title} onClose={onClose} width={680}>
      <div style={{ display: "flex", gap: 6 }}>
        <button
          type="button"
          className="secondary"
          disabled={!listing?.parent}
          onClick={() => listing?.parent && navigate(listing.parent)}
        >
          Up
        </button>
        <input
          className="mono"
          style={{ flex: 1 }}
          aria-label="Directory path"
          title="Current folder path — type a path and press Enter to jump directly"
          value={pathInput}
          onChange={(e) => setPathInput(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && navigate(pathInput)}
        />
        <button type="button" className="secondary" onClick={() => navigate(pathInput)}>
          Go
        </button>
        {mode !== "file" && listing && (
          <button type="button" className="primary" onClick={() => onSelect(listing.path)}>
            Select Folder
          </button>
        )}
      </div>

      <ErrorBanner message={error} />

      <div className="mono file-browser-list">
        {listing?.entries.map((entry) => (
          <div key={entry.path} className="file-browser-row">
            <button
              type="button"
              className="file-browser-item"
              onClick={() => {
                if (entry.isDir) {
                  navigate(entry.path);
                } else if (mode !== "dir") {
                  onSelect(entry.path);
                }
              }}
            >
              <span>
                {entry.isDir ? "[DIR] " : "      "}
                <strong>{entry.name}</strong>
              </span>
              <span className="file-browser-meta">
                {entry.isDir ? "folder" : formatBytes(entry.size)}
              </span>
            </button>
            {entry.isDir && mode !== "file" && (
              <button
                type="button"
                className="secondary"
                style={{ padding: "2px 8px", fontSize: 11, flexShrink: 0 }}
                onClick={() => onSelect(entry.path)}
              >
                Use Folder
              </button>
            )}
          </div>
        ))}
        {listing && listing.entries.length === 0 && (
          <div style={{ padding: 14, color: "var(--muted)" }}>(empty directory)</div>
        )}
      </div>
    </Modal>
  );
}
