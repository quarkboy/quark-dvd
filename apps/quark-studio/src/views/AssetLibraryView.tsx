import { useEffect, useState } from "react";
import {
  AssetCategory,
  AssetProbe,
  ProjectAsset,
  QuarkProject,
  probeAsset,
  readImageDataUrl,
  scanAssetFolder,
} from "../api/quark";

interface Props {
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
  if (lower.endsWith(".ac3") || lower.endsWith(".mp2") || lower.endsWith(".mpa") || lower.endsWith(".wav")) {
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

function isImagePath(path: string): boolean {
  return /\.(png|jpe?g|webp|bmp|svg|gif)$/i.test(path);
}

function basename(path: string): string {
  const parts = path.split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

function formatProbe(p?: AssetProbe): string {
  if (!p) return "Not probed";
  if (p.kind === "video") {
    return `${p.codec} ${p.standard} ${p.width}×${p.height} · ${p.bitrateKbps ?? 0} kbps · ${p.gops ?? 0} GOP(s)`;
  }
  if (p.kind === "audio") {
    return `${p.codec} ${p.sampleRateHz ?? 0} Hz · ${p.channels ?? 0} ch · ${p.bitrateKbps ?? 0} kbps`;
  }
  if (p.kind === "subp") {
    return `${p.codec} · ${p.events ?? 0} subtitle event(s)`;
  }
  const dims = p.width && p.height ? `${p.width}×${p.height}` : "dimensions N/A";
  return `${p.codec} Image · ${dims}${p.dvdResolutionMatch ? " (DVD frame match)" : ""}`;
}

export function AssetLibraryView({ project, onChangeProject, onBrowse }: Props) {
  const [filter, setFilter] = useState<"all" | AssetCategory>("all");
  const [thumbs, setThumbs] = useState<Record<string, string>>({});
  const [status, setStatus] = useState<string | null>(null);

  const assets = project.assets ?? [];

  useEffect(() => {
    for (const a of assets) {
      if (isImagePath(a.path) && !thumbs[a.path]) {
        readImageDataUrl(a.path)
          .then((url) => {
            if (url) setThumbs((prev) => ({ ...prev, [a.path]: url }));
          })
          .catch(() => {});
      }
    }
  }, [assets, thumbs]);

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
    onBrowse("Import Prepared Asset (Video, Audio, .sup, or Image)", "file", project.settings.outputDir, (picked) => {
      void addAssets([{ path: picked }]);
    });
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

  const removeAsset = (id: string) => {
    onChangeProject({
      ...project,
      assets: assets.filter((a) => a.id !== id),
    });
  };

  const assignRole = (asset: ProjectAsset, role: "video" | "audio" | "subp" | "menu_vid" | "menu_bg" | "overlay") => {
    const menus = [...project.menus];
    const titles = [...project.titles];
    if (role === "video" && titles[0]) {
      titles[0] = { ...titles[0], videoPath: asset.path };
    } else if (role === "audio" && titles[0]) {
      titles[0] = {
        ...titles[0],
        audioTracks: [...titles[0].audioTracks, { label: asset.name, language: "en", path: asset.path }],
      };
    } else if (role === "subp" && titles[0]) {
      titles[0] = {
        ...titles[0],
        subtitleTracks: [...titles[0].subtitleTracks, { label: asset.name, language: "en", path: asset.path }],
      };
    } else if (role === "menu_vid" && menus[0]) {
      menus[0] = { ...menus[0], videoPath: asset.path };
    } else if (role === "menu_bg" && menus[0]) {
      menus[0] = { ...menus[0], backgroundImagePath: asset.path };
    } else if (role === "overlay" && menus[0]) {
      menus[0] = { ...menus[0], overlayImagePath: asset.path };
    }
    onChangeProject({ ...project, menus, titles });
    setStatus(`Assigned "${asset.name}" as ${role.replace("_", " ")}.`);
  };

  const visible = filter === "all" ? assets : assets.filter((a) => a.category === filter);

  return (
    <div style={{ display: "grid", gap: 14 }}>
      <div className="card" style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 10 }}>
        <div>
          <h3 style={{ margin: 0 }}>Project Asset Library ({assets.length} asset(s))</h3>
          <div className="mono" style={{ fontSize: 12, color: "var(--muted)", marginTop: 4 }}>
            Import pre-encoded MPEG-2/AC-3/MP2/WAV/.sup streams and PNG/JPG/WebP/BMP menu &amp; button graphics.
          </div>
        </div>
        <div style={{ display: "flex", gap: 8 }}>
          <button className="primary" onClick={handleImportFile}>
            + Import File…
          </button>
          <button className="secondary" onClick={handleImportFolder}>
            + Import Folder…
          </button>
        </div>
      </div>

      {status && <div className="badge ok">{status}</div>}

      <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
        <button className={filter === "all" ? "primary" : "secondary"} onClick={() => setFilter("all")}>
          All ({assets.length})
        </button>
        {(Object.keys(CATEGORY_LABELS) as AssetCategory[]).map((cat) => {
          const count = assets.filter((a) => a.category === cat).length;
          return (
            <button
              key={cat}
              className={filter === cat ? "primary" : "secondary"}
              onClick={() => setFilter(cat)}
            >
              {CATEGORY_LABELS[cat]} ({count})
            </button>
          );
        })}
      </div>

      <div className="card">
        <div className="mono" style={{ display: "grid", gap: 6, marginBottom: 12, fontSize: 12 }}>
          <div style={{ color: "var(--muted)" }}>Current Project Assignments:</div>
          <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(240px, 1fr))", gap: 6 }}>
            <div>Title 1 Video: <strong>{project.titles[0]?.videoPath ? basename(project.titles[0].videoPath) : "(synthetic)"}</strong></div>
            <div>Title 1 Audio: <strong>{project.titles[0]?.audioTracks.length ? `${project.titles[0].audioTracks.length} track(s)` : "(synthetic)"}</strong></div>
            <div>Title 1 Subp: <strong>{project.titles[0]?.subtitleTracks.length ? `${project.titles[0].subtitleTracks.length} track(s)` : "(none)"}</strong></div>
            <div>Menu 1 Video: <strong>{project.menus[0]?.videoPath ? basename(project.menus[0].videoPath) : "(synthetic)"}</strong></div>
            <div>Menu 1 BG Image: <strong>{project.menus[0]?.backgroundImagePath ? basename(project.menus[0].backgroundImagePath) : "(none)"}</strong></div>
            <div>Menu 1 Overlay: <strong>{project.menus[0]?.overlayImagePath ? basename(project.menus[0].overlayImagePath) : "(auto-boxes)"}</strong></div>
          </div>
        </div>

        {visible.length === 0 ? (
          <p className="mono" style={{ color: "var(--muted)" }}>
            No assets in this category yet. Click &ldquo;+ Import File…&rdquo; or &ldquo;+ Import Folder…&rdquo; to add prepared media.
          </p>
        ) : (
          <div style={{ display: "grid", gap: 10 }}>
            {visible.map((a) => {
              const img = isImagePath(a.path);
              return (
                <div
                  key={a.id}
                  className="mono"
                  style={{
                    display: "grid",
                    gridTemplateColumns: img ? "96px 1fr auto" : "1fr auto",
                    gap: 12,
                    alignItems: "center",
                    padding: 10,
                    background: "var(--panel-alt)",
                    borderRadius: 6,
                    border: "1px solid var(--border)",
                  }}
                >
                  {img && (
                    <div
                      style={{
                        width: 96,
                        height: 64,
                        background: "#0b0d12",
                        borderRadius: 4,
                        border: "1px solid var(--border)",
                        display: "flex",
                        alignItems: "center",
                        justifyContent: "center",
                        overflow: "hidden",
                      }}
                    >
                      {thumbs[a.path] ? (
                        <img
                          src={thumbs[a.path]}
                          alt={a.name}
                          style={{ maxWidth: "100%", maxHeight: "100%", objectFit: "contain" }}
                        />
                      ) : (
                        <span style={{ fontSize: 10, color: "var(--muted)" }}>IMG</span>
                      )}
                    </div>
                  )}

                  <div style={{ display: "grid", gap: 4 }}>
                    <div style={{ display: "flex", gap: 8, alignItems: "center", flexWrap: "wrap" }}>
                      <strong>{a.name}</strong>
                      {a.probe && (
                        <span className={`badge ${a.probe.compliant ? "ok" : "warn"}`}>
                          {a.probe.compliant ? "Compliant" : "Check Spec"}
                        </span>
                      )}
                      {(a.probe?.line21CcField1 || a.probe?.line21CcField2) && (
                        <span className="badge ok" title="DVD-Video Line-21 EIA-608 Closed Captions detected">
                          Line-21 CC
                        </span>
                      )}
                    </div>
                    <div style={{ fontSize: 11, color: "var(--muted)" }}>{a.path}</div>
                    <div style={{ fontSize: 12 }}>{formatProbe(a.probe)}</div>
                  </div>

                  <div style={{ display: "flex", gap: 6, flexWrap: "wrap", justifyContent: "flex-end", alignItems: "center" }}>
                    <select
                      value={a.category}
                      onChange={(e) => updateCategory(a.id, e.target.value as AssetCategory)}
                    >
                      {(Object.keys(CATEGORY_LABELS) as AssetCategory[]).map((cat) => (
                        <option key={cat} value={cat}>
                          {CATEGORY_LABELS[cat]}
                        </option>
                      ))}
                    </select>

                    {a.probe?.kind === "video" && (
                      <>
                        <button className="secondary" onClick={() => assignRole(a, "video")}>
                          Title Video
                        </button>
                        <button className="secondary" onClick={() => assignRole(a, "menu_vid")}>
                          Menu Video
                        </button>
                      </>
                    )}
                    {a.probe?.kind === "audio" && (
                      <button className="secondary" onClick={() => assignRole(a, "audio")}>
                        Title Audio
                      </button>
                    )}
                    {a.probe?.kind === "subp" && (
                      <button className="secondary" onClick={() => assignRole(a, "subp")}>
                        Title Subp
                      </button>
                    )}
                    {img && (
                      <>
                        <button className="secondary" onClick={() => assignRole(a, "menu_bg")}>
                          Menu BG
                        </button>
                        <button className="secondary" onClick={() => assignRole(a, "overlay")}>
                          SPU Overlay
                        </button>
                      </>
                    )}
                    <button className="secondary" onClick={() => removeAsset(a.id)}>
                      Remove
                    </button>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>
    </div>
  );
}
