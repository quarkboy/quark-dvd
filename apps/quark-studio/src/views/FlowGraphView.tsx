import { EditQvm } from "../components/QvmEditor";
import { useCallback, useEffect, useMemo, useState } from "react";
import {
  quark,
  extractNavGraph,
  inspectDisc,
  type DiscInspect,
  type NavGraphData,
  type NavGraphNode,
  type QuarkProject,
} from "../api/quark";
import { FlowRoutes } from "../components/FlowRoutes";
import { TitleEndEditor } from "../components/TitleEndEditor";
import { locationName, locationAddress } from "../domain/flowRoutes";
import { buildProjectNavGraph } from "../domain/projectNavGraph";

interface FlowGraphProps {
  onLocation: (node?: NavGraphNode) => void;
  visible: boolean;
  discPath: string;
  project: QuarkProject;
  onChange: (project: QuarkProject, label: string) => void;
  onTestEnd: (title: string) => void;
  onTestRoute: () => void;
  onOpenIso?: () => void;
  onOpenFolder?: () => void;
  onOpenTemplates?: () => void;
}

function Scripts({ node }: { node: NavGraphNode }) {
  const [qvm, setQvm] = useState(false);
  const sections = [
    { name: "Entry", lines: node.pre, source: node.preQvm },
    { name: "End", lines: node.post, source: node.postQvm },
    { name: "Cell and button commands", lines: node.cell },
  ].filter((s) => s.lines.length);
  if (!sections.length) return null;
  return (
    <details className="flow-scripts">
      <summary>Navigation commands</summary>
      <label title="Toggle between disassembled DVD VM instructions and editable QVM source code">
        <input
          type="checkbox"
          title="Toggle between disassembled DVD VM instructions and editable QVM source code"
          checked={qvm}
          onChange={(e) => setQvm(e.target.checked)}
        />{" "}
        Show QVM source
      </label>
      {sections.map((s) => (
        <section key={s.name}>
          <h4>{s.name}</h4>
          <pre>{qvm && s.source ? s.source : s.lines.join("\n")}</pre>
        </section>
      ))}
    </details>
  );
}

export function FlowGraphView({
  onLocation,
  visible,
  discPath,
  project,
  onChange,
  onTestEnd,
  onTestRoute,
  onOpenIso,
  onOpenFolder,
  onOpenTemplates,
}: FlowGraphProps) {
  const [disc, setDisc] = useState<DiscInspect | null>(null);
  const [discGraph, setDiscGraph] = useState<NavGraphData | null>(null);
  const [sourceMode, setSourceMode] = useState<"project" | "disc">("project");
  const [error, setError] = useState("");
  const projectGraph = useMemo(() => buildProjectNavGraph(project), [project]);
  useEffect(() => {
    setDisc(null);
    setDiscGraph(null);
    setError("");
    setSourceMode(discPath && project.meta.sourceDiscPath !== discPath ? "disc" : "project");
    if (!discPath.trim()) return;
    let live = true;
    Promise.all([inspectDisc(discPath), extractNavGraph(discPath)])
      .then(([info, graph]) => {
        if (live) {
          setDisc(info);
          setDiscGraph(graph);
        }
      })
      .catch((e) => {
        if (live) setError(String(e));
      });
    return () => {
      live = false;
    };
  }, [discPath, project.meta.sourceDiscPath]);
  const graph = sourceMode === "project" ? projectGraph : discGraph;
  const preview = useCallback(
    async (node: NavGraphNode) => {
      if (node.domain === "FP") return "";
      if (sourceMode === "disc") {
        if (node.firstSector === undefined || node.lastSector === undefined) return "";
        return quark.decodeFlowStill(
          discPath,
          node.domain,
          node.vts,
          node.firstSector,
          node.lastSector
        );
      }
      if (node.domain === "VTST") {
        const title = project.titles.find((t) => t.id === node.projectId);
        return title?.videoPath
          ? quark.decodeChapterStill(title.videoPath, title.chapters[0]?.gopIndex ?? 0)
          : "";
      }
      const menu = project.menus.find((m) => m.id === node.projectId);
      if (menu?.backgroundImagePath) {
        const url = await quark.readImageDataUrl(menu.backgroundImagePath).catch(() => "");
        if (url) return url;
      }
      return menu?.videoPath ? quark.decodeMpeg2Preview(menu.videoPath, 0) : "";
    },
    [sourceMode, discPath, project.titles, project.menus]
  );
  return (
    <div className="flow-workspace">
      <header className="flow-header">
        <div className="workspace-heading">
          <h1>Disc Flow</h1>
          <span>
            {sourceMode === "project" ? project.meta.name : disc?.provider || "Compiled disc"}
          </span>
        </div>
        <div className="build-actions">
          {discPath && (
            <div className="flow-switch" aria-label="Graph source">
              <button
                aria-pressed={sourceMode === "project"}
                onClick={() => setSourceMode("project")}
              >
                Project
              </button>
              <button aria-pressed={sourceMode === "disc"} onClick={() => setSourceMode("disc")}>
                Compiled disc
              </button>
            </div>
          )}
          <button onClick={onTestRoute}>Test this route…</button>
          {onOpenTemplates && <button onClick={onOpenTemplates}>Templates…</button>}
          {!discPath && onOpenIso && <button onClick={onOpenIso}>Open ISO…</button>}
          {!discPath && onOpenFolder && <button onClick={onOpenFolder}>Open folder…</button>}
        </div>
      </header>
      {error && <p role="alert">{error}</p>}
      {graph ? (
        <FlowRoutes
          key={JSON.stringify([sourceMode, discPath])}
          graph={graph}
          preview={preview}
          visible={visible}
          onLocation={onLocation}
          inspector={(node) => {
            const title =
              node.domain === "VTST" && project.titles.find((t) => t.id === node.projectId);
            return (
              <>
                <h2>{locationName(node)}</h2>
                <p>
                  {locationAddress(node)}
                  {node.duration && ` · ${node.duration}`}
                </p>
                {node.domain !== "FP" && <p>{node.subtitle}</p>}
                {title && (
                  <TitleEndEditor
                    key={JSON.stringify([title.id, title.postScript])}
                    project={project}
                    title={title}
                    onChange={onChange}
                    onTest={onTestEnd}
                  />
                )}
                {sourceMode === "project" && (
                  <div className="build-actions">
                    {node.domain === "FP" ? (
                      <EditQvm owner={{ kind: "firstPlay" }} />
                    ) : (
                      node.projectId &&
                      (["preScript", "postScript"] as const).map((slot) => (
                        <EditQvm
                          key={slot}
                          label={slot === "preScript" ? "Edit entry QVM…" : "Edit end QVM…"}
                          owner={{
                            kind: node.domain === "VTST" ? "title" : "menu",
                            id: node.projectId!,
                            slot,
                          }}
                        />
                      ))
                    )}
                  </div>
                )}
                <Scripts node={node} />
              </>
            );
          }}
          disc={disc}
        />
      ) : (
        !error && <p role="status">Reading disc navigation…</p>
      )}
    </div>
  );
}
