import { EditQvm } from "../components/QvmEditor";
import { useEffect, useState } from "react";
import {
  inspectDisc,
  planLayerBreak,
  type DiscInspect,
  type LayerBreakReport,
  type QuarkProject,
} from "../api/quark";

interface Props {
  project: QuarkProject;
  discPath: string;
  onChangeProject: (project: QuarkProject) => void;
}
export function ProjectSettingsView({ project, discPath, onChangeProject }: Props) {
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
        <h3 style={{ marginTop: 0 }}>Disc properties</h3>
        <div className="mono" style={{ display: "grid", gap: 10, fontSize: 12 }}>
          <div style={{ display: "grid", gridTemplateColumns: "1.5fr 1fr 1.5fr", gap: 8 }}>
            <label>
              Project Name (Studio Only)
              <input
                style={{ width: "100%", marginTop: 3 }}
                value={project.meta.name}
                onChange={(e) => patchMeta({ name: e.target.value })}
              />
            </label>
            <label>
              Author
              <input
                style={{ width: "100%", marginTop: 3 }}
                value={project.meta.author}
                onChange={(e) => patchMeta({ author: e.target.value })}
              />
            </label>
            <label>
              Volume ID (ISO 9660 / UDF 1.02)
              <input
                style={{ width: "100%", marginTop: 3 }}
                value={project.settings.volumeId}
                onChange={(e) => patchSettings({ volumeId: e.target.value })}
              />
            </label>
          </div>

          <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr 1fr 2fr", gap: 8 }}>
            <label>
              TV Standard
              <select
                style={{ width: "100%", marginTop: 3 }}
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
                value={project.settings.targetMedia}
                onChange={(e) =>
                  patchSettings({ targetMedia: e.target.value as "DVD-5" | "DVD-9" })
                }
              >
                <option value="DVD-5">DVD-5 (4.7 GB)</option>
                <option value="DVD-9">DVD-9 (8.5 GB DL)</option>
              </select>
            </label>
            <EditQvm owner={{ kind: "firstPlay" }} label="Edit First Play QVM…" />
          </div>

          <div style={{ display: "grid", gridTemplateColumns: "1.5fr 1fr 1.5fr", gap: 8 }}>
            <label>
              Provider ID (IFO Header)
              <input
                style={{ width: "100%", marginTop: 3 }}
                maxLength={32}
                value={project.settings.providerId}
                onChange={(e) => patchSettings({ providerId: e.target.value })}
                placeholder="QUARK-DVD STUDIO"
              />
            </label>
            <label>
              Default Menu Language (ISO 639-1)
              <input
                style={{ width: "100%", marginTop: 3 }}
                maxLength={2}
                value={project.settings.defaultLanguage}
                onChange={(e) => patchSettings({ defaultLanguage: e.target.value.toLowerCase() })}
                placeholder="en"
              />
            </label>
            <label>
              Description (Studio Only)
              <input
                style={{ width: "100%", marginTop: 3 }}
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
              value={project.meta.notes}
              onChange={(e) => patchMeta({ notes: e.target.value })}
              placeholder="Internal authoring notes…"
            />
          </label>
        </div>
      </div>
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
