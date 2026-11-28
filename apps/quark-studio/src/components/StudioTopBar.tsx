interface StudioTopBarProps {
  dirty: boolean;
  projectPath: string;
  undoLabel?: string | null;
  discPathDraft: string;
  onNew: () => void;
  onOpenTemplates: () => void;
  onOpenImport: () => void;
  onLoadProject: () => void;
  onSave: () => void;
  onSaveAs: () => void;
  onUndo: () => void;
  onOpenBuild: () => void;
  onDiscPathDraftChange: (value: string) => void;
  onCommitDiscPath: (value: string) => void;
  onOpenIso: () => void;
  onOpenFolder: () => void;
}

export function StudioTopBar({
  dirty,
  projectPath,
  undoLabel,
  discPathDraft,
  onNew,
  onOpenTemplates,
  onOpenImport,
  onLoadProject,
  onSave,
  onSaveAs,
  onUndo,
  onOpenBuild,
  onDiscPathDraftChange,
  onCommitDiscPath,
  onOpenIso,
  onOpenFolder,
}: StudioTopBarProps) {
  return (
    <header className="topbar">
      <div className="brand">
        <span className="brand-mark">
          <svg
            width="13"
            height="13"
            viewBox="0 0 24 24"
            fill="none"
            stroke="#fff"
            strokeWidth="2.5"
          >
            <circle cx="12" cy="12" r="9" />
            <circle cx="12" cy="12" r="2.5" fill="#fff" />
          </svg>
        </span>
        <span>QUARK DVD STUDIO</span>
      </div>

      <div className="topbar-divider" />

      <div className="menu-actions">
        <button className="menu-btn" onClick={onNew}>
          New
        </button>
        <button className="menu-btn" onClick={onOpenTemplates}>
          Templates…
        </button>
        <button className="menu-btn" onClick={onOpenImport}>
          Import Disc…
        </button>
        <button className="menu-btn" onClick={onLoadProject}>
          Open…
        </button>
        <button className="menu-btn" onClick={onSave} title={projectPath || "Choose save location"}>
          Save{dirty ? " •" : ""}
        </button>
        <button className="menu-btn" disabled={!undoLabel} onClick={onUndo}>
          {undoLabel ? `Undo ${undoLabel}` : "Undo"}
        </button>
        <button className="menu-btn" onClick={onSaveAs}>
          Save As…
        </button>
        <button className="menu-btn" onClick={onOpenBuild}>
          Build…
        </button>
      </div>

      <div className="path-bar">
        <div className="path-pill">
          <span className="path-pill-label">Reference disc</span>
          <input
            title="Path to a reference DVD .iso or VIDEO_TS folder for inspection, verification, or VM testing"
            value={discPathDraft}
            onChange={(e) => onDiscPathDraftChange(e.target.value)}
            onBlur={() => onCommitDiscPath(discPathDraft)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                onCommitDiscPath(discPathDraft);
              }
            }}
            placeholder="/path/to/VIDEO_TS or disc.iso"
          />
          <button
            className="secondary"
            style={{ padding: "3px 8px", fontSize: 11 }}
            title="Open a DVD-Video .ISO or .IMG disc image"
            onClick={onOpenIso}
          >
            ISO…
          </button>
          <button
            className="secondary"
            style={{ padding: "3px 8px", fontSize: 11 }}
            title="Open a VIDEO_TS disc folder"
            onClick={onOpenFolder}
          >
            Folder…
          </button>
        </div>
      </div>
    </header>
  );
}
