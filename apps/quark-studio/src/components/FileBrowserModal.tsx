import { useEffect, useState } from "react";
import { DirListing, listDirEntries } from "../api/quark";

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

  const navigate = (target: string) => {
    setError(null);
    listDirEntries(target)
      .then((res) => {
        setListing(res);
        setPathInput(res.path);
      })
      .catch((e) => setError(String(e)));
  };

  useEffect(() => {
    navigate(initialPath || "");
  }, [initialPath]);

  const formatSize = (bytes: number) => {
    if (bytes >= 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} GiB`;
    if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
    if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
    return `${bytes} B`;
  };

  return (
    <div
      style={{
        position: "fixed",
        inset: 0,
        background: "rgba(0, 0, 0, 0.65)",
        display: "flex",
        alignItems: "center",
        justifyContent: "center",
        zIndex: 1000,
      }}
      onClick={onClose}
    >
      <div
        className="card"
        style={{ width: 680, maxWidth: "92vw", maxHeight: "82vh", display: "flex", flexDirection: "column", gap: 10 }}
        onClick={(e) => e.stopPropagation()}
      >
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
          <h3 style={{ margin: 0 }}>{title}</h3>
          <button className="secondary" onClick={onClose}>
            Close
          </button>
        </div>

        <div style={{ display: "flex", gap: 6 }}>
          <button
            className="secondary"
            disabled={!listing?.parent}
            onClick={() => listing?.parent && navigate(listing.parent)}
          >
            Up
          </button>
          <input
            className="mono"
            style={{ flex: 1 }}
            value={pathInput}
            onChange={(e) => setPathInput(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && navigate(pathInput)}
          />
          <button className="secondary" onClick={() => navigate(pathInput)}>
            Go
          </button>
          {mode !== "file" && listing && (
            <button className="primary" onClick={() => onSelect(listing.path)}>
              Select Folder
            </button>
          )}
        </div>

        {error && <div className="badge err">{error}</div>}

        <div
          className="mono"
          style={{
            overflow: "auto",
            border: "1px solid var(--border)",
            borderRadius: 6,
            background: "var(--panel-alt)",
            maxHeight: 380,
          }}
        >
          {listing?.entries.map((entry) => (
            <div
              key={entry.path}
              style={{
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                padding: "7px 10px",
                borderBottom: "1px solid var(--border)",
                cursor: "pointer",
              }}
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
              <span style={{ color: "var(--muted)", fontSize: 12 }}>
                {entry.isDir ? (
                  mode !== "file" ? (
                    <button
                      className="secondary"
                      style={{ padding: "2px 8px", fontSize: 11 }}
                      onClick={(e) => {
                        e.stopPropagation();
                        onSelect(entry.path);
                      }}
                    >
                      Use Folder
                    </button>
                  ) : (
                    "folder"
                  )
                ) : (
                  formatSize(entry.size)
                )}
              </span>
            </div>
          ))}
          {listing && listing.entries.length === 0 && (
            <div style={{ padding: 14, color: "var(--muted)" }}>(empty directory)</div>
          )}
        </div>
      </div>
    </div>
  );
}
