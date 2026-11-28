import { newTrack, trackKey } from "../domain/titleTracks";
import { PreparedTitleDialog } from "../components/PreparedTitleDialog";
import { Mpeg2Player } from "../components/Mpeg2Player";
import { isImagePath, basename } from "../domain/paths";
import { assetUsage } from "../domain/assetUsage";
import { useMemo, useEffect, useState } from "react";
import {
  AssetCategory,
  AssetProbe,
  DEFAULT_PGC_CLUT,
  ProjectAsset,
  QuarkProject,
  SubtitlePreviewResult,
  decodeSubtitlePreview,
  probeAsset,
  readAudioDataUrl,
  readImageDataUrl,
  scanAssetFolder,
} from "../api/quark";

function isVideoPath(path: string): boolean {
  const lower = path.toLowerCase();
  return lower.endsWith(".m2v") || lower.endsWith(".m1v") || lower.endsWith(".mpv");
}

function isSubPath(path: string): boolean {
  return path.toLowerCase().endsWith(".sup");
}

function isWavPath(path: string): boolean {
  return path.toLowerCase().endsWith(".wav");
}

interface Props {
  visible: boolean;
  titleId?: string;
  menuId?: string;
  onTitle: (id: string) => void;
  onCreated: (id: string) => void;
  onMenu: (id: string) => void;
  project: QuarkProject;
  onChangeProject: (project: QuarkProject) => void;
  onBrowse: (
    title: string,
    mode: "dir" | "file",
    initialPath: string,
    onPick: (p: string) => void
  ) => void;
}

const CATEGORY_LABELS: Record<AssetCategory, string> = {
  video: "Video (.m2v/.m1v)",
  audio: "Audio (.ac3/.mp2/.wav)",
  subp: "Subtitles (.sup)",
  menu_bg: "Menu Background",
  button_img: "Button Graphic",
  spu_overlay: "SPU Overlay",
};

function guessCategoryFromPath(path: string): AssetCategory {
  const lower = path.toLowerCase();
  if (lower.endsWith(".m2v") || lower.endsWith(".m1v") || lower.endsWith(".mpv")) {
    return lower.includes("menu") ? "menu_bg" : "video";
  }
  if (
    lower.endsWith(".ac3") ||
    lower.endsWith(".dts") ||
    lower.endsWith(".lpcm") ||
    lower.endsWith(".mp2") ||
    lower.endsWith(".mpa") ||
    lower.endsWith(".wav")
  ) {
    return "audio";
  }
  if (lower.endsWith(".sup")) return "subp";
  if (lower.includes("overlay") || lower.includes("spu") || lower.includes("highlight")) {
    return "spu_overlay";
  }
  if (lower.includes("btn") || lower.includes("button")) {
    return "button_img";
  }
  return "menu_bg";
}

function codecName(codec: string) {
  return (
    ({ Ac3: "AC-3", Dts: "DTS", Lpcm: "LPCM", Mpeg1: "MPEG audio" } as Record<string, string>)[
      codec
    ] ?? codec
  );
}

function formatProbe(p?: AssetProbe): string {
  if (!p) return "Not probed";
  if (p.kind === "video") {
    return `${codecName(p.codec)} ${p.standard} ${p.width}×${p.height} · ${p.bitrateKbps ?? 0} kbps · ${p.gops ?? 0} GOP(s)`;
  }
  if (p.kind === "audio") {
    return `${codecName(p.codec)} ${p.sampleRateHz ?? 0} Hz · ${p.channels ?? 0} ch · ${p.bitrateKbps ?? 0} kbps`;
  }
  if (p.kind === "subp") {
    return `${codecName(p.codec)} · ${p.events ?? 0} subtitle event(s)`;
  }
  const dims = p.width && p.height ? `${p.width}×${p.height}` : "dimensions N/A";
  return `${codecName(p.codec)} Image · ${dims}${p.dvdResolutionMatch ? " (DVD frame match)" : ""}`;
}

export function AssetLibraryView({
  visible: open,
  project,
  onChangeProject,
  onBrowse,
  titleId,
  menuId,
  onTitle,
  onMenu,
  onCreated,
}: Props) {
  const [creating, setCreating] = useState(false);
  const [filter, setFilter] = useState<"all" | AssetCategory>("all");
  const [folderFilter, setFolderFilter] = useState<string>("__all__");
  const [newFolderName, setNewFolderName] = useState("");
  const [dragAssetId, setDragAssetId] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [selectedId, select] = useState("");
  const [thumb, setThumb] = useState("");
  const [audioUrl, setAudioUrl] = useState("");
  const [audioErr, setAudioErr] = useState("");
  const [subEventIdx, setSubEventIdx] = useState(0);
  const [subPreview, setSubPreview] = useState<SubtitlePreviewResult | null>(null);
  const [subErr, setSubErr] = useState("");
  const [probes, setProbes] = useState<Record<string, AssetProbe | null>>({});
  const usage = useMemo(() => assetUsage(project), [project.titles, project.menus]);
  const [status, setStatus] = useState<string | null>(null);

  const ti = project.titles.findIndex((t) => t.id === titleId);
  const mi = project.menus.findIndex((m) => m.id === menuId);
  const assets = project.assets ?? [];

  const folders = useMemo(() => {
    const set = new Set<string>(project.assetFolders ?? []);
    for (const a of assets) {
      if (a.folder?.trim()) set.add(a.folder.trim());
    }
    return [...set].sort((a, b) => a.localeCompare(b));
  }, [project.assetFolders, assets]);

  const probeFor = (a: ProjectAsset) => a.probe ?? probes[a.path];
  const format = (a: ProjectAsset) => {
    const p = probeFor(a);
    return p
      ? [codecName(p.codec), p.channels ? p.channels + " ch" : "", p.standard?.toUpperCase()]
          .filter(Boolean)
          .join(" · ")
      : (a.path.split(".").pop()?.toUpperCase() ?? "");
  };
  const visible = assets.filter((a) => {
    const folderMatch =
      folderFilter === "__all__"
        ? true
        : folderFilter === "__unfiled__"
          ? !a.folder?.trim()
          : a.folder?.trim() === folderFilter;
    return (
      folderMatch &&
      (filter === "all" || a.category === filter) &&
      [a.name, a.path, a.folder ?? "", format(a), ...(usage.get(a.path) ?? [])].some((v) =>
        v.toLowerCase().includes(query.toLowerCase().trim())
      )
    );
  });
  const selected = visible.find((a) => a.id === selectedId) ?? visible[0];
  const path = selected?.path;
  useEffect(() => {
    let live = true;
    setThumb("");
    setAudioUrl("");
    setAudioErr("");
    setSubEventIdx(0);
    setSubPreview(null);
    setSubErr("");
    if (!open || !path) return;
    if (isImagePath(path)) {
      readImageDataUrl(path)
        .then((url) => {
          if (live) setThumb(url);
        })
        .catch(() => {});
    } else if (isWavPath(path)) {
      readAudioDataUrl(path)
        .then((url) => {
          if (live) setAudioUrl(url);
        })
        .catch((e) => {
          if (live) setAudioErr(String(e));
        });
    }
    return () => {
      live = false;
    };
  }, [open, path]);

  useEffect(() => {
    if (!open || !path || !isSubPath(path)) {
      setSubPreview(null);
      setSubErr("");
      return;
    }
    let live = true;
    setSubErr("");
    decodeSubtitlePreview(path, subEventIdx, DEFAULT_PGC_CLUT)
      .then((res) => {
        if (live) setSubPreview(res);
      })
      .catch((e) => {
        if (live) {
          setSubPreview(null);
          setSubErr(String(e));
        }
      });
    return () => {
      live = false;
    };
  }, [open, path, subEventIdx]);
  useEffect(() => {
    if (!open) return;
    let live = true;
    async function read() {
      for (const a of assets) {
        if (a.probe || a.path in probes) continue;
        const p = await probeAsset(a.path).catch(() => null);
        if (!live) return;
        setProbes((old) => ({ ...old, [a.path]: p }));
      }
    }
    void read();
    return () => {
      live = false;
    };
  }, [open, assets]);

  const addAssets = async (paths: Array<{ path: string; name?: string; size?: number }>) => {
    const existingPaths = new Set(assets.map((a) => a.path));
    const added: ProjectAsset[] = [];
    for (const item of paths) {
      if (existingPaths.has(item.path)) continue;
      let probe: AssetProbe | undefined;
      try {
        probe = await probeAsset(item.path);
      } catch {
        probe = undefined;
      }
      added.push({
        id: `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
        name: item.name || basename(item.path),
        path: item.path,
        category: guessCategoryFromPath(item.path),
        folder:
          folderFilter !== "__all__" && folderFilter !== "__unfiled__" ? folderFilter : undefined,
        size: item.size ?? probe?.bytes ?? 0,
        probe,
      });
    }
    if (added.length > 0) {
      onChangeProject({ ...project, assets: [...assets, ...added] });
      setStatus(`Imported ${added.length} asset(s).`);
    } else {
      setStatus("No new assets found (already imported or unsupported extensions).");
    }
  };

  const handleImportFile = () => {
    onBrowse(
      "Import Prepared Asset (Video, Audio, .sup, or Image)",
      "file",
      project.settings.outputDir,
      (picked) => {
        void addAssets([{ path: picked }]);
      }
    );
  };

  const handleImportFolder = () => {
    onBrowse("Scan Folder for DVD Assets", "dir", project.settings.outputDir, async (dir) => {
      try {
        const scanned = await scanAssetFolder(dir);
        await addAssets(scanned.map((s) => ({ path: s.path, name: s.name, size: s.size })));
      } catch (e) {
        setStatus(`Folder scan failed: ${String(e)}`);
      }
    });
  };

  const updateCategory = (id: string, category: AssetCategory) => {
    onChangeProject({
      ...project,
      assets: assets.map((a) => (a.id === id ? { ...a, category } : a)),
    });
  };

  const moveAssetToFolder = (id: string, folder: string) => {
    const clean = folder.trim() || undefined;
    const nextFolders =
      clean && !folders.includes(clean) ? [...folders, clean] : (project.assetFolders ?? folders);
    onChangeProject({
      ...project,
      assetFolders: nextFolders,
      assets: assets.map((a) => (a.id === id ? { ...a, folder: clean } : a)),
    });
  };

  const createFolder = () => {
    const clean = newFolderName.trim();
    if (!clean) return;
    if (!folders.includes(clean)) {
      onChangeProject({
        ...project,
        assetFolders: [...folders, clean],
      });
    }
    setFolderFilter(clean);
    setNewFolderName("");
  };

  const deleteFolder = (folderName: string) => {
    onChangeProject({
      ...project,
      assetFolders: folders.filter((f) => f !== folderName),
      assets: assets.map((a) => (a.folder === folderName ? { ...a, folder: undefined } : a)),
    });
    if (folderFilter === folderName) setFolderFilter("__all__");
    setStatus(`Removed folder "${folderName}" (assets moved to Unfiled).`);
  };

  const removeAsset = (id: string) => {
    onChangeProject({
      ...project,
      assets: assets.filter((a) => a.id !== id),
    });
  };

  const assignRole = (
    asset: ProjectAsset,
    role: "video" | "audio" | "subp" | "menu_vid" | "menu_bg" | "overlay"
  ) => {
    const menus = [...project.menus];
    const titles = [...project.titles];
    if (role === "video" && titles[ti]) {
      titles[ti] = { ...titles[ti], videoPath: asset.path };
    } else if ((role === "audio" || role === "subp") && titles[ti]) {
      const kind = role === "audio" ? "audio" : "subtitle";
      const key = trackKey(kind);
      const track = newTrack(titles[ti], kind, asset.path, asset.name);
      if (!track) {
        setStatus(`This title has reached its ${kind} stream limit.`);
        return;
      }
      titles[ti] = { ...titles[ti], [key]: [...titles[ti][key], track] };
    } else if (role === "menu_vid" && menus[mi]) {
      menus[mi] = { ...menus[mi], videoPath: asset.path };
    } else if (role === "menu_bg" && menus[mi]) {
      menus[mi] = { ...menus[mi], backgroundImagePath: asset.path };
    } else if (role === "overlay" && menus[mi]) {
      menus[mi] = { ...menus[mi], overlayImagePath: asset.path };
    }
    const destination = ["video", "audio", "subp"].includes(role) ? titles[ti] : menus[mi];
    if (!destination) {
      setStatus("Choose a project destination first.");
      return;
    }
    onChangeProject({ ...project, menus, titles });
    setStatus(`Assigned "${asset.name}" to "${destination.name}".`);
  };

  const kind = selected && (probeFor(selected)?.kind ?? selected.category);
  const titleRole = kind === "video" || kind === "audio" || kind === "subp" ? kind : undefined;
  const title = project.titles[ti],
    menu = project.menus[mi];
  function state(a: ProjectAsset) {
    const p = probeFor(a);
    if (p === null) return "⚠ Check file";
    if (!p) return "Unchecked";
    if (!p.compliant) return "⚠ Check format";
    if (p.kind === "video" && p.standard?.toUpperCase() !== project.settings.standard)
      return "⚠ Standard mismatch";
    return p.kind === "image" ? "Image" : "Checked";
  }
  return (
    <section className="library">
      <header className="flow-header">
        <div className="workspace-heading">
          <h1>Asset Library</h1>
          <span>{assets.length} assets</span>
        </div>
        <div className="build-actions">
          <button className="primary" onClick={() => setCreating(true)}>
            Create title from assets…
          </button>
          <button onClick={handleImportFile}>Import file…</button>
          <button onClick={handleImportFolder}>Import folder…</button>
        </div>
      </header>
      {creating && (
        <PreparedTitleDialog
          project={project}
          onCancel={() => setCreating(false)}
          onCreate={(next, id) => {
            onChangeProject(next);
            setCreating(false);
            onCreated(id);
          }}
        />
      )}
      <div className="library-columns">
        <section className="card library-list">
          {/* Folder Organizer Strip */}
          <div
            style={{
              display: "flex",
              gap: 6,
              flexWrap: "wrap",
              alignItems: "center",
              paddingBottom: 8,
              borderBottom: "1px solid var(--border)",
              marginBottom: 8,
            }}
          >
            <button
              type="button"
              className={folderFilter === "__all__" ? "primary" : "secondary"}
              style={{ fontSize: 11, padding: "3px 8px" }}
              onClick={() => setFolderFilter("__all__")}
            >
              All ({assets.length})
            </button>
            <button
              type="button"
              className={folderFilter === "__unfiled__" ? "primary" : "secondary"}
              style={{ fontSize: 11, padding: "3px 8px" }}
              title="Show unfiled assets (drop an asset here to remove it from a folder)"
              onClick={() => setFolderFilter("__unfiled__")}
              onDragOver={(e) => e.preventDefault()}
              onDrop={(e) => {
                e.preventDefault();
                if (dragAssetId) {
                  moveAssetToFolder(dragAssetId, "");
                  setDragAssetId(null);
                }
              }}
            >
              Unfiled ({assets.filter((a) => !a.folder?.trim()).length})
            </button>
            {folders.map((folderName) => {
              const count = assets.filter((a) => a.folder?.trim() === folderName).length;
              return (
                <div
                  key={folderName}
                  style={{ display: "inline-flex", alignItems: "center", gap: 2 }}
                >
                  <button
                    type="button"
                    className={folderFilter === folderName ? "primary" : "secondary"}
                    style={{ fontSize: 11, padding: "3px 8px" }}
                    title={`Filter by folder "${folderName}" (drop an asset here to move it)`}
                    onClick={() => setFolderFilter(folderName)}
                    onDragOver={(e) => e.preventDefault()}
                    onDrop={(e) => {
                      e.preventDefault();
                      if (dragAssetId) {
                        moveAssetToFolder(dragAssetId, folderName);
                        setDragAssetId(null);
                      }
                    }}
                  >
                    {folderName} ({count})
                  </button>
                  {folderFilter === folderName && (
                    <button
                      type="button"
                      className="secondary"
                      style={{ fontSize: 10, padding: "2px 5px" }}
                      title={`Delete folder "${folderName}" (assets stay in library as Unfiled)`}
                      onClick={() => deleteFolder(folderName)}
                    >
                      ×
                    </button>
                  )}
                </div>
              );
            })}
            <div style={{ display: "inline-flex", gap: 4, marginLeft: "auto" }}>
              <input
                style={{ width: 130, fontSize: 11, padding: "3px 6px" }}
                placeholder="New folder…"
                title="Create a folder to organize assets into groups (e.g. Episodes, Extras, Menus)"
                value={newFolderName}
                onChange={(e) => setNewFolderName(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") createFolder();
                }}
              />
              <button
                type="button"
                className="secondary"
                style={{ fontSize: 11, padding: "3px 8px" }}
                disabled={!newFolderName.trim()}
                onClick={createFolder}
              >
                + Folder
              </button>
            </div>
          </div>

          <div className="library-tools">
            <input
              type="search"
              aria-label="Search assets"
              title="Filter library assets by filename, path, format, or assigned title/menu"
              placeholder="Search assets or destinations"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
            />
            <select
              aria-label="Asset type"
              title="Show only assets in the selected media category"
              value={filter}
              onChange={(e) => setFilter(e.target.value as typeof filter)}
            >
              <option value="all">All types</option>
              {Object.entries(CATEGORY_LABELS).map(([id, label]) => (
                <option key={id} value={id}>
                  {label}
                </option>
              ))}
            </select>
          </div>
          <div className="asset-scroll">
            <table>
              <thead>
                <tr>
                  <th>Name</th>
                  <th>Folder</th>
                  <th>Format</th>
                  <th>Used by</th>
                  <th>Status</th>
                </tr>
              </thead>
              <tbody>
                {visible.map((a) => {
                  const owners = usage.get(a.path) ?? [];
                  return (
                    <tr
                      key={a.id}
                      draggable
                      onDragStart={() => setDragAssetId(a.id)}
                      onDragEnd={() => setDragAssetId(null)}
                      data-current={a.id === selected?.id}
                      onClick={() => select(a.id)}
                    >
                      <td>
                        <button aria-pressed={a.id === selected?.id} onClick={() => select(a.id)}>
                          {a.name}
                        </button>
                      </td>
                      <td style={{ color: "var(--muted)", fontSize: 11 }}>
                        {a.folder?.trim() || "—"}
                      </td>
                      <td>{format(a)}</td>
                      <td title={owners.join(", ")}>
                        {owners[0] ?? "Unused"}
                        {owners.length > 1 && " +" + (owners.length - 1)}
                      </td>
                      <td>{state(a)}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
            {!visible.length && (
              <p>
                {assets.length
                  ? "No matching assets."
                  : "Import prepared media to populate the library."}
              </p>
            )}
          </div>
        </section>
        {selected && (
          <aside className="card asset-detail" aria-label="Asset details">
            <h2>{selected.name}</h2>
            <p>{formatProbe(probeFor(selected) ?? undefined)}</p>
            {(probeFor(selected)?.line21CcField1 || probeFor(selected)?.line21CcField2) && (
              <span>Line-21 closed captions</span>
            )}

            {/* Rich Multi-Format Asset Preview */}
            {isVideoPath(selected.path) && (
              <Mpeg2Player
                key={selected.path}
                path={selected.path}
                aspect={project.settings.aspect}
                visible={open}
                compact
              />
            )}

            {isImagePath(selected.path) && thumb && (
              <div
                style={{
                  background:
                    "repeating-conic-gradient(#1f2735 0% 25%, #141a24 0% 50%) 50% / 16px 16px",
                  borderRadius: 6,
                  border: "1px solid var(--border-strong)",
                  overflow: "hidden",
                }}
              >
                <img
                  alt={selected.name}
                  src={thumb}
                  style={{ width: "100%", maxHeight: 240, objectFit: "contain", display: "block" }}
                />
              </div>
            )}

            {isSubPath(selected.path) && (
              <div style={{ display: "grid", gap: 6 }}>
                <div
                  style={{
                    position: "relative",
                    width: "100%",
                    aspectRatio: project.settings.aspect === "16:9" ? "16 / 9" : "4 / 3",
                    background:
                      "repeating-conic-gradient(#1f2735 0% 25%, #141a24 0% 50%) 50% / 16px 16px",
                    borderRadius: 6,
                    border: "1px solid var(--border-strong)",
                    overflow: "hidden",
                  }}
                >
                  {subPreview ? (
                    <img
                      src={subPreview.pngDataUrl}
                      alt={`Subtitle event ${subPreview.eventIndex + 1}`}
                      style={{
                        position: "absolute",
                        left: `${(subPreview.x / 720) * 100}%`,
                        top: `${(subPreview.y / (project.settings.standard === "PAL" ? 576 : 480)) * 100}%`,
                        width: `${(subPreview.width / 720) * 100}%`,
                        height: `${(subPreview.height / (project.settings.standard === "PAL" ? 576 : 480)) * 100}%`,
                        imageRendering: "pixelated",
                      }}
                    />
                  ) : (
                    <div
                      style={{
                        position: "absolute",
                        inset: 0,
                        display: "grid",
                        placeItems: "center",
                        color: "var(--muted)",
                        fontSize: 11.5,
                      }}
                    >
                      {subErr || "Decoding subtitle preview…"}
                    </div>
                  )}
                </div>
                {subPreview && (
                  <div
                    className="mono"
                    style={{
                      display: "flex",
                      alignItems: "center",
                      justifyContent: "space-between",
                      gap: 6,
                      fontSize: 11,
                    }}
                  >
                    <div style={{ display: "flex", gap: 4, alignItems: "center" }}>
                      <button
                        type="button"
                        className="secondary"
                        style={{ padding: "2px 6px", fontSize: 11 }}
                        disabled={subEventIdx <= 0}
                        onClick={() => setSubEventIdx((i) => Math.max(0, i - 1))}
                      >
                        ◀
                      </button>
                      <span>
                        #{subEventIdx + 1}/{subPreview.eventCount}
                      </span>
                      <button
                        type="button"
                        className="secondary"
                        style={{ padding: "2px 6px", fontSize: 11 }}
                        disabled={subEventIdx + 1 >= subPreview.eventCount}
                        onClick={() => setSubEventIdx((i) => i + 1)}
                      >
                        ▶
                      </button>
                    </div>
                    <span style={{ color: "var(--muted)" }}>
                      PTS {(subPreview.ptsMs / 1000).toFixed(2)}s · {subPreview.width}×
                      {subPreview.height}
                    </span>
                  </div>
                )}
                {subPreview?.maskPreview && (
                  <small style={{ color: "var(--muted)", fontSize: 11 }}>
                    Menu HLI mask preview (base SPU alpha is 0 until a button is highlighted).
                  </small>
                )}
              </div>
            )}

            {isWavPath(selected.path) && (
              <div style={{ display: "grid", gap: 4 }}>
                {audioUrl ? (
                  <audio controls src={audioUrl} style={{ width: "100%", height: 34 }} />
                ) : audioErr ? (
                  <small style={{ color: "var(--muted)" }}>{audioErr}</small>
                ) : (
                  <small style={{ color: "var(--muted)" }}>Loading audio preview…</small>
                )}
              </div>
            )}

            <code>{selected.path}</code>
            <p>
              <strong>Used by</strong>
              <br />
              {usage.get(selected.path)?.join(" · ") ?? "Unused"}
            </p>
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 8 }}>
              <label>
                Category
                <select
                  title="Change how this asset is categorized in the library"
                  value={selected.category}
                  onChange={(e) => updateCategory(selected.id, e.target.value as AssetCategory)}
                >
                  {Object.entries(CATEGORY_LABELS).map(([id, label]) => (
                    <option key={id} value={id}>
                      {label}
                    </option>
                  ))}
                </select>
              </label>
              <label>
                Folder
                <select
                  title="Move this asset into an organizer folder (or Unfiled)"
                  value={selected.folder?.trim() ?? ""}
                  onChange={(e) => moveAssetToFolder(selected.id, e.target.value)}
                >
                  <option value="">Unfiled</option>
                  {folders.map((f) => (
                    <option key={f} value={f}>
                      {f}
                    </option>
                  ))}
                </select>
              </label>
            </div>
            {titleRole && (
              <div className="assignment">
                <label>
                  Title destination
                  <select
                    title="Choose which title will receive this video, audio, or subtitle stream"
                    value={titleId ?? ""}
                    onChange={(e) => onTitle(e.target.value)}
                  >
                    {!title && <option value="">Choose a title</option>}
                    {project.titles.map((t) => (
                      <option key={t.id} value={t.id}>
                        {t.name} (VTS {t.vts})
                      </option>
                    ))}
                  </select>
                </label>
                {title && (
                  <button className="primary" onClick={() => assignRole(selected, titleRole)}>
                    {kind === "video" ? "Set video for " : "Add " + selected.name + " to "}
                    {title.name}
                  </button>
                )}
              </div>
            )}
            {(kind === "video" || isImagePath(selected.path)) && (
              <div className="assignment">
                <label>
                  Menu destination
                  <select
                    title="Choose which menu will use this video, background image, or highlight overlay"
                    value={menuId ?? ""}
                    onChange={(e) => onMenu(e.target.value)}
                  >
                    <option value="" disabled>
                      Choose a menu
                    </option>
                    {project.menus.map((m) => (
                      <option key={m.id} value={m.id}>
                        {m.name} ({m.domain} {m.vts})
                      </option>
                    ))}
                  </select>
                </label>
                {menu &&
                  (kind === "video" ? (
                    <button onClick={() => assignRole(selected, "menu_vid")}>
                      Set video for {menu.name}
                    </button>
                  ) : (
                    <>
                      <button onClick={() => assignRole(selected, "menu_bg")}>
                        Set background for {menu.name}
                      </button>
                      <button onClick={() => assignRole(selected, "overlay")}>
                        Set overlay for {menu.name}
                      </button>
                    </>
                  ))}
              </div>
            )}
            <button onClick={() => removeAsset(selected.id)}>Remove from library</button>
          </aside>
        )}
      </div>
      {status && <p role="status">{status}</p>}
    </section>
  );
}
