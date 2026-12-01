import { useEffect, useRef, useState } from "react";

export type StudioToolTab = "encoder" | "audio-encoder" | "subpictures";

interface StudioTopBarProps {
  dirty: boolean;
  projectPath: string;
  undoLabel?: string | null;
  discPathDraft: string;
  activeTool?: StudioToolTab | null;
  onNew: () => void;
  onOpenTemplates: () => void;
  onOpenImport: () => void;
  onLoadProject: () => void;
  onSave: () => void;
  onSaveAs: () => void;
  onUndo: () => void;
  onOpenBuild: () => void;
  onOpenTool: (tool: StudioToolTab) => void;
  onDiscPathDraftChange: (value: string) => void;
  onCommitDiscPath: (value: string) => void;
  onOpenIso: () => void;
  onOpenFolder: () => void;
}

const TOOL_ITEMS: Array<{ id: StudioToolTab; label: string; desc: string }> = [
  { id: "encoder", label: "Video Encoder (MPEG-2)", desc: "Encode sources to DVD-compliant .m2v" },
  {
    id: "audio-encoder",
    label: "Audio Encoder (AC-3 / LPCM / MP2)",
    desc: "Encode WAV/audio to DVD streams",
  },
  {
    id: "subpictures",
    label: "Subpictures (.sup)",
    desc: "Rasterize and edit DVD subtitle streams",
  },
];

export function StudioTopBar({
  dirty,
  projectPath,
  undoLabel,
  discPathDraft,
  activeTool,
  onNew,
  onOpenTemplates,
  onOpenImport,
  onLoadProject,
  onSave,
  onSaveAs,
  onUndo,
  onOpenBuild,
  onOpenTool,
  onDiscPathDraftChange,
  onCommitDiscPath,
  onOpenIso,
  onOpenFolder,
}: StudioTopBarProps) {
  const [toolsOpen, setToolsOpen] = useState(false);
  const toolsRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!toolsOpen) return;
    const onDocClick = (e: MouseEvent) => {
      if (toolsRef.current && !toolsRef.current.contains(e.target as Node)) {
        setToolsOpen(false);
      }
    };
    window.addEventListener("mousedown", onDocClick);
    return () => window.removeEventListener("mousedown", onDocClick);
  }, [toolsOpen]);

  const activeToolLabel = TOOL_ITEMS.find((t) => t.id === activeTool)?.label.split(" (")[0];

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
        <div ref={toolsRef} style={{ position: "relative" }}>
          <button
            className={activeTool ? "primary" : "menu-btn"}
            style={activeTool ? { padding: "4px 9px", fontSize: 12 } : undefined}
            aria-expanded={toolsOpen}
            aria-haspopup="menu"
            title="Open built-in media preparation tools (Video Encoder, Audio Encoder, Subpictures)"
            onClick={() => setToolsOpen((o) => !o)}
          >
            {activeToolLabel ? `Tools: ${activeToolLabel} ▾` : "Tools ▾"}
          </button>
          {toolsOpen && (
            <div
              role="menu"
              style={{
                position: "absolute",
                top: "calc(100% + 4px)",
                left: 0,
                minWidth: 250,
                background: "var(--panel)",
                border: "1px solid var(--border-strong)",
                borderRadius: 8,
                padding: 4,
                boxShadow: "0 10px 28px rgba(0,0,0,0.45)",
                zIndex: 60,
                display: "grid",
                gap: 2,
              }}
            >
              {TOOL_ITEMS.map((t) => (
                <button
                  key={t.id}
                  role="menuitem"
                  className={activeTool === t.id ? "primary" : "menu-btn"}
                  style={{
                    textAlign: "left",
                    padding: "7px 10px",
                    display: "grid",
                    gap: 2,
                    borderRadius: 6,
                  }}
                  onClick={() => {
                    setToolsOpen(false);
                    onOpenTool(t.id);
                  }}
                >
                  <span style={{ fontWeight: 600, fontSize: 12 }}>{t.label}</span>
                  <span
                    style={{
                      fontSize: 10.5,
                      color: activeTool === t.id ? "rgba(255,255,255,0.85)" : "var(--muted)",
                    }}
                  >
                    {t.desc}
                  </span>
                </button>
              ))}
            </div>
          )}
        </div>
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
