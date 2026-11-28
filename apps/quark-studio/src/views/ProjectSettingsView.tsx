import { EditQvm } from "../components/QvmEditor";
import { useEffect, useState } from "react";
import {
  inspectDisc,
  planLayerBreak,
  type DiscInspect,
  type LayerBreakReport,
  type QuarkProject,
} from "../api/quark";
import { useFileBrowser } from "../state/FileBrowserContext";

const REGION_LABELS = [
  "R1 (US/CA)",
  "R2 (EU/JP)",
  "R3 (SE Asia)",
  "R4 (AU/LATAM)",
  "R5 (RU/IN/AF)",
  "R6 (China)",
  "R7 (Reserved)",
  "R8 (Air/Sea)",
];

interface Props {
  project: QuarkProject;
  discPath: string;
  onChangeProject: (project: QuarkProject) => void;
}
export function ProjectSettingsView({ project, discPath, onChangeProject }: Props) {
  const { pick } = useFileBrowser();
  const [activeDisc, setActiveDisc] = useState<DiscInspect | null>(null);
  const [lbReport, setLbReport] = useState<LayerBreakReport | null>(null);
  useEffect(() => {
    let live = true;
    setActiveDisc(null);
    setLbReport(null);
    if (discPath) {
      inspectDisc(discPath)
        .then((d) => {
          if (live) setActiveDisc(d);
        })
        .catch(() => {});
      planLayerBreak(discPath)
        .then((d) => {
          if (live) setLbReport(d);
        })
        .catch(() => {});
    }
    return () => {
      live = false;
    };
  }, [discPath]);
  const patchSettings = (partial: Partial<QuarkProject["settings"]>) =>
    onChangeProject({ ...project, settings: { ...project.settings, ...partial } });

  const patchMeta = (partial: Partial<QuarkProject["meta"]>) =>
    onChangeProject({ ...project, meta: { ...project.meta, ...partial } });

  return (
    <div className="build-workspace">
      <header className="workspace-heading">
        <h1>Project settings</h1>
      </header>
      <div className="card">
        <h3 style={{ marginTop: 0 }}>Disc essentials</h3>
        <div className="mono" style={{ display: "grid", gap: 10, fontSize: 12 }}>
          <div style={{ display: "grid", gridTemplateColumns: "1.5fr 1.5fr 0.8fr", gap: 8 }}>
            <label>
              Project Name (Studio Only)
              <input
                style={{ width: "100%", marginTop: 3 }}
                title="Display name for this project inside Quark Studio (not written to the disc)"
                value={project.meta.name}
                onChange={(e) => patchMeta({ name: e.target.value })}
              />
            </label>
            <label>
              Volume ID (ISO 9660 / UDF 1.02)
              <input
                style={{ width: "100%", marginTop: 3 }}
                title="Disc label shown by computer file browsers and some DVD players (uppercase letters, digits, underscores)"
                value={project.settings.volumeId}
                onChange={(e) => patchSettings({ volumeId: e.target.value })}
              />
            </label>
            <label>
              Default Language
              <input
                style={{ width: "100%", marginTop: 3 }}
                title="Two-letter ISO 639-1 language code used by default for new menus and tracks (e.g. en, ja, fr, es)"
                maxLength={2}
                value={project.settings.defaultLanguage}
                onChange={(e) => patchSettings({ defaultLanguage: e.target.value.toLowerCase() })}
                placeholder="en"
              />
            </label>
          </div>

          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr", gap: 8 }}>
            <label>
              TV Standard
              <select
                style={{ width: "100%", marginTop: 3 }}
                title="Video broadcast system for the disc: NTSC (29.97 fps, North America/Japan) or PAL (25 fps, Europe/Australia)"
                value={project.settings.standard}
                onChange={(e) => patchSettings({ standard: e.target.value as "NTSC" | "PAL" })}
              >
                <option value="NTSC">NTSC (720×480)</option>
                <option value="PAL">PAL (720×576)</option>
              </select>
            </label>
            <label>
              Aspect Ratio
              <select
                style={{ width: "100%", marginTop: 3 }}
                title="Default display shape for titles and menus: 16:9 widescreen or classic 4:3"
                value={project.settings.aspect}
                onChange={(e) => patchSettings({ aspect: e.target.value as "16:9" | "4:3" })}
              >
                <option value="16:9">16:9 Widescreen</option>
                <option value="4:3">4:3 Standard</option>
              </select>
            </label>
            <label>
              Target Media
              <select
                style={{ width: "100%", marginTop: 3 }}
                title="Disc capacity used for bitrate planning and size warnings: single-layer DVD-5 (4.7 GB) or dual-layer DVD-9 (8.5 GB)"
                value={project.settings.targetMedia}
                onChange={(e) =>
                  patchSettings({ targetMedia: e.target.value as "DVD-5" | "DVD-9" })
                }
              >
                <option value="DVD-5">DVD-5 (4.7 GB)</option>
                <option value="DVD-9">DVD-9 (8.5 GB DL)</option>
              </select>
            </label>
          </div>
        </div>
      </div>

      {/* Collapsible Metadata & Notes */}
      <details className="card" style={{ padding: "10px 14px" }}>
        <summary style={{ cursor: "pointer", fontWeight: 600, fontSize: 13 }}>
          Metadata, Provider ID &amp; Project Notes —{" "}
          <span className="mono" style={{ fontWeight: 400, color: "var(--muted)", fontSize: 11.5 }}>
            {project.settings.providerId || "QUARK-DVD STUDIO"}
            {project.meta.author ? ` · ${project.meta.author}` : ""}
          </span>
        </summary>
        <div className="mono" style={{ display: "grid", gap: 10, fontSize: 12, marginTop: 12 }}>
          <div style={{ display: "grid", gridTemplateColumns: "1fr 1.2fr 1.5fr", gap: 8 }}>
            <label>
              Author
              <input
                style={{ width: "100%", marginTop: 3 }}
                title="Creator or studio name stored in the project file"
                value={project.meta.author}
                onChange={(e) => patchMeta({ author: e.target.value })}
              />
            </label>
            <label>
              Provider ID (IFO Header)
              <input
                style={{ width: "100%", marginTop: 3 }}
                title="Up to 32-character publisher or studio tag written into VIDEO_TS.IFO"
                maxLength={32}
                value={project.settings.providerId}
                onChange={(e) => patchSettings({ providerId: e.target.value })}
                placeholder="QUARK-DVD STUDIO"
              />
            </label>
            <label>
              Description (Studio Only)
              <input
                style={{ width: "100%", marginTop: 3 }}
                title="Short summary or release note kept in the project file"
                value={project.meta.description}
                onChange={(e) => patchMeta({ description: e.target.value })}
                placeholder="Release notes, mastering batch, etc."
              />
            </label>
          </div>
          <label>
            Project Notes (Studio Only)
            <textarea
              rows={2}
              style={{ width: "100%", marginTop: 3 }}
              title="Free-form authoring notes saved only in this Studio project"
              value={project.meta.notes}
              onChange={(e) => patchMeta({ notes: e.target.value })}
              placeholder="Internal authoring notes…"
            />
          </label>
        </div>
      </details>

      {/* Collapsible Commercial Mastering, Regions & Boot Script */}
      <details className="card" style={{ padding: "10px 14px" }}>
        <summary style={{ cursor: "pointer", fontWeight: 600, fontSize: 13 }}>
          Commercial Mastering, Regions &amp; First-Play Script —{" "}
          <span className="mono" style={{ fontWeight: 400, color: "var(--muted)", fontSize: 11.5 }}>
            {(project.settings.regionMask ?? 0) === 0
              ? "Region-Free"
              : `Mask 0x${(project.settings.regionMask ?? 0).toString(16).toUpperCase().padStart(2, "0")}`}{" "}
            · Vol {project.settings.volumeNumber ?? 1}/{project.settings.nbrOfVolumes ?? 1}
            {project.settings.parentalCountry ? ` · PTL ${project.settings.parentalCountry}` : ""}
          </span>
        </summary>
        <div className="mono" style={{ display: "grid", gap: 12, fontSize: 12, marginTop: 12 }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
            <span style={{ color: "var(--muted)" }}>
              Customize disc startup navigation (First-Play PGC):
            </span>
            <EditQvm owner={{ kind: "firstPlay" }} label="Edit First Play QVM…" />
          </div>
          <div>
            <div
              style={{
                display: "flex",
                justifyContent: "space-between",
                alignItems: "center",
                marginBottom: 6,
                flexWrap: "wrap",
                gap: 6,
              }}
            >
              <span>
                Allowed Regions{" "}
                <span className="badge ok">
                  VMG 0x23: 0x
                  {(project.settings.regionMask ?? 0).toString(16).toUpperCase().padStart(2, "0")}
                  {(project.settings.regionMask ?? 0) === 0 ? " (Region-Free)" : ""}
                </span>
              </span>
              <div style={{ display: "flex", gap: 6 }}>
                <button
                  type="button"
                  className="secondary"
                  style={{ fontSize: 11, padding: "2px 8px" }}
                  onClick={() => patchSettings({ regionMask: 0 })}
                >
                  All (Region-Free)
                </button>
                <button
                  type="button"
                  className="secondary"
                  style={{ fontSize: 11, padding: "2px 8px" }}
                  onClick={() => patchSettings({ regionMask: 0xfe })}
                >
                  Region 1 Only
                </button>
                <button
                  type="button"
                  className="secondary"
                  style={{ fontSize: 11, padding: "2px 8px" }}
                  onClick={() => patchSettings({ regionMask: 0xfd })}
                >
                  Region 2 Only
                </button>
              </div>
            </div>
            <div
              style={{
                display: "grid",
                gridTemplateColumns: "repeat(4, minmax(120px, 1fr))",
                gap: 6,
              }}
            >
              {REGION_LABELS.map((label, bit) => {
                const mask = project.settings.regionMask ?? 0;
                const allowed = (mask & (1 << bit)) === 0;
                return (
                  <label
                    key={bit}
                    title={`Allow playback on DVD players in ${label}`}
                    style={{ display: "flex", alignItems: "center", gap: 5, cursor: "pointer" }}
                  >
                    <input
                      type="checkbox"
                      title={`Allow playback on DVD players in ${label}`}
                      checked={allowed}
                      onChange={(e) => {
                        const next = e.target.checked ? mask & ~(1 << bit) : mask | (1 << bit);
                        patchSettings({ regionMask: next & 0xff });
                      }}
                    />
                    <span>{label}</span>
                  </label>
                );
              })}
            </div>
          </div>

          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr 1.5fr", gap: 8 }}>
            <label>
              Total Volumes (Box-Set)
              <input
                type="number"
                min={1}
                max={99}
                title="Total number of discs in a multi-disc box set (1 for a standalone disc)"
                style={{ width: "100%", marginTop: 3 }}
                value={project.settings.nbrOfVolumes ?? 1}
                onChange={(e) =>
                  patchSettings({
                    nbrOfVolumes: Math.max(1, Math.min(99, parseInt(e.target.value, 10) || 1)),
                  })
                }
              />
            </label>
            <label>
              Volume Number
              <input
                type="number"
                min={1}
                max={project.settings.nbrOfVolumes ?? 1}
                title="Which disc number this is inside a multi-disc set"
                style={{ width: "100%", marginTop: 3 }}
                value={project.settings.volumeNumber ?? 1}
                onChange={(e) =>
                  patchSettings({
                    volumeNumber: Math.max(1, Math.min(99, parseInt(e.target.value, 10) || 1)),
                  })
                }
              />
            </label>
            <label>
              Disc Side
              <select
                style={{ width: "100%", marginTop: 3 }}
                title="Side identifier for double-sided DVDs (Side A for standard single-sided discs)"
                value={project.settings.discSide ?? 1}
                onChange={(e) => patchSettings({ discSide: Number(e.target.value) })}
              >
                <option value={1}>Side A (1)</option>
                <option value={2}>Side B (2)</option>
              </select>
            </label>
            <label>
              Parental Country (PTL_MAIT)
              <select
                style={{ width: "100%", marginTop: 3 }}
                title="Country rating table written for DVD parental lock controls (only needed if titles have parental ratings)"
                value={project.settings.parentalCountry ?? ""}
                onChange={(e) => patchSettings({ parentalCountry: e.target.value })}
              >
                <option value="">Auto (only if title rated)</option>
                <option value="US">US — United States (MPAA)</option>
                <option value="CA">CA — Canada</option>
                <option value="GB">GB — United Kingdom (BBFC)</option>
                <option value="JP">JP — Japan (EIRIN)</option>
                <option value="DE">DE — Germany (FSK)</option>
                <option value="FR">FR — France (CNC)</option>
                <option value="AU">AU — Australia (ACB)</option>
              </select>
            </label>
          </div>

          {project.settings.aspect === "16:9" && (
            <div style={{ display: "flex", gap: 18, flexWrap: "wrap" }}>
              <label
                title="Allow 4:3 TVs to show widescreen video with black bars top and bottom"
                style={{ display: "flex", alignItems: "center", gap: 6, cursor: "pointer" }}
              >
                <input
                  type="checkbox"
                  title="Allow 4:3 TVs to show widescreen video with black bars top and bottom"
                  checked={project.settings.permitLetterbox ?? true}
                  onChange={(e) => patchSettings({ permitLetterbox: e.target.checked })}
                />
                <span>Permit 4:3 Letterbox (V_ATR)</span>
              </label>
              <label
                title="Allow 4:3 TVs to crop the sides of widescreen video to fill the screen"
                style={{ display: "flex", alignItems: "center", gap: 6, cursor: "pointer" }}
              >
                <input
                  type="checkbox"
                  title="Allow 4:3 TVs to crop the sides of widescreen video to fill the screen"
                  checked={project.settings.permitPanScan ?? false}
                  onChange={(e) => patchSettings({ permitPanScan: e.target.checked })}
                />
                <span>Permit 4:3 Pan-Scan (V_ATR)</span>
              </label>
            </div>
          )}
        </div>
      </details>

      {/* Collapsible Hybrid Disc Content (JACKET_P & DVD-ROM) */}
      <details className="card" style={{ padding: "10px 14px" }}>
        <summary style={{ cursor: "pointer", fontWeight: 600, fontSize: 13 }}>
          Hybrid Disc Content (JACKET_P &amp; DVD-ROM) —{" "}
          <span className="mono" style={{ fontWeight: 400, color: "var(--muted)", fontSize: 11.5 }}>
            {[
              project.settings.jacketPDir ? "JACKET_P" : null,
              project.settings.dvdRomDir ? "DVD-ROM" : null,
            ]
              .filter(Boolean)
              .join(" + ") || "None"}
          </span>
        </summary>
        <div
          className="mono"
          style={{
            display: "grid",
            gridTemplateColumns: "1fr 1fr",
            gap: 8,
            fontSize: 12,
            marginTop: 12,
          }}
        >
          <label>
            JACKET_P Folder (Optional DVD-Video Stills)
            <div className="path-field" style={{ marginTop: 3 }}>
              <input
                title="Optional folder containing DVD Jacket Picture cover stills (J00___5L/M/S.MP2) shown when stopped on supported players"
                value={project.settings.jacketPDir ?? ""}
                onChange={(e) => patchSettings({ jacketPDir: e.target.value })}
                placeholder="Optional folder with J00___5L/M/S.MP2"
              />
              <button
                type="button"
                className="secondary"
                onClick={async () => {
                  const dir = await pick({
                    title: "Select JACKET_P Folder",
                    mode: "dir",
                    initialPath: project.settings.jacketPDir || project.settings.outputDir || ".",
                  });
                  if (dir) patchSettings({ jacketPDir: dir });
                }}
              >
                Browse…
              </button>
            </div>
          </label>
          <label>
            DVD-ROM Hybrid Folder (Optional Bonus Files)
            <div className="path-field" style={{ marginTop: 3 }}>
              <input
                title="Optional folder of computer-accessible bonus files (PDFs, wallpapers, extras) added to the disc root"
                value={project.settings.dvdRomDir ?? ""}
                onChange={(e) => patchSettings({ dvdRomDir: e.target.value })}
                placeholder="Optional PC/Mac bonus files folder"
              />
              <button
                type="button"
                className="secondary"
                onClick={async () => {
                  const dir = await pick({
                    title: "Select DVD-ROM Hybrid Folder",
                    mode: "dir",
                    initialPath: project.settings.dvdRomDir || project.settings.outputDir || ".",
                  });
                  if (dir) patchSettings({ dvdRomDir: dir });
                }}
              >
                Browse…
              </button>
            </div>
          </label>
        </div>
      </details>
      {activeDisc && activeDisc.titles.length > 0 && (
        <div className="card">
          <div
            style={{
              display: "flex",
              justifyContent: "space-between",
              alignItems: "center",
              marginBottom: 10,
            }}
          >
            <h3 style={{ margin: 0 }}>
              Reference disc titles ({activeDisc.vtsCount} VTS · {activeDisc.titles.length} Titles)
            </h3>
            <button
              className="secondary"
              onClick={() => {
                const firstStd =
                  activeDisc.vts[0]?.standard?.toUpperCase() === "PAL" ? "PAL" : "NTSC";
                patchSettings({ standard: firstStd });
              }}
            >
              Sync Standard ({activeDisc.vts[0]?.standard ?? "NTSC"})
            </button>
          </div>
          <div
            className="mono"
            style={{ display: "grid", gap: 6, maxHeight: 170, overflow: "auto", fontSize: 12 }}
          >
            {activeDisc.titles.map((t) => {
              const vts = activeDisc.vts.find((v) => v.vts === t.vts);
              return (
                <div
                  key={t.index}
                  style={{
                    display: "grid",
                    gridTemplateColumns: "150px 1fr",
                    gap: 10,
                    padding: "6px 10px",
                    background: "var(--panel-alt)",
                    borderLeft: "4px solid var(--accent)",
                    borderRadius: 4,
                  }}
                >
                  <strong>
                    Title {String(t.index).padStart(2, "0")} (VTS_{String(t.vts).padStart(2, "0")})
                  </strong>
                  <span>
                    {t.chapters} ch · {vts?.standard ?? "?"} {vts?.aspect ?? ""} ·{" "}
                    {vts?.audioStreams ?? 0} audio · {vts?.subpStreams ?? 0} subp ·{" "}
                    {vts?.vobuCount ?? 0} VOBUs · LBN {t.startSector}
                  </span>
                </div>
              );
            })}
          </div>
        </div>
      )}
      {lbReport && (
        <div className="card">
          <h3 style={{ marginTop: 0 }}>
            Reference disc layer break ({lbReport.totalSectors.toLocaleString()} sectors ·{" "}
            {lbReport.isDvd9 ? "DVD-9 Required" : "Fits on DVD-5"})
          </h3>
          {lbReport.plans.length === 0 ? (
            <div className="mono" style={{ fontSize: 12, color: "var(--muted)" }}>
              {lbReport.isDvd9
                ? "DVD-9 requires a layer break. No suitable cell boundary was found."
                : "This disc fits on one layer."}
            </div>
          ) : (
            <div
              className="mono"
              style={{ display: "grid", gap: 6, maxHeight: 160, overflow: "auto", fontSize: 12 }}
            >
              {lbReport.plans.slice(0, 8).map((p, i) => (
                <div
                  key={i}
                  style={{ padding: 8, background: "var(--panel-alt)", borderRadius: 6 }}
                >
                  <strong>{p.label}</strong> — L0: {p.l0Sectors.toLocaleString()} · L1:{" "}
                  {p.l1Sectors.toLocaleString()} · ECC Pad: +{p.preGapPadSectors}{" "}
                  <span className="badge ok">{p.eccAligned ? "L0 % 16 == 0" : "Unaligned"}</span>
                </div>
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
}
