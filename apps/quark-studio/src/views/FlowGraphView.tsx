import { useEffect, useMemo, useState } from "react";
import {
  DiscInspect,
  NavGraphData,
  NavGraphNode,
  QuarkProject,
  extractNavGraph,
  inspectDisc,
} from "../api/quark";
import { buildProjectNavGraph } from "../domain/projectNavGraph";

const COL_X: Record<NavGraphNode["domain"], number> = {
  FP: 24,
  VMGM: 230,
  VTSM: 460,
  VTST: 690,
};

const DOMAIN_COLOR: Record<NavGraphNode["domain"], string> = {
  FP: "#5b8cff",
  VMGM: "#f0b429",
  VTSM: "#38c976",
  VTST: "#a78bfa",
};

const NODE_W = 190;
const NODE_H = 54;
const ROW_GAP = 16;

interface FlowGraphProps {
  discPath: string;
  project: QuarkProject;
  onOpenIso?: () => void;
  onOpenFolder?: () => void;
  onOpenTemplates?: () => void;
}

export function FlowGraphView({
  discPath,
  project,
  onOpenIso,
  onOpenFolder,
  onOpenTemplates,
}: FlowGraphProps) {
  const [disc, setDisc] = useState<DiscInspect | null>(null);
  const [discGraph, setDiscGraph] = useState<NavGraphData | null>(null);
  const [sourceMode, setSourceMode] = useState<"project" | "disc">("project");
  const [error, setError] = useState<string | null>(null);
  const [vtsFilter, setVtsFilter] = useState<number>(0); // 0 = All VTS
  const [selectedId, setSelectedId] = useState<string>("FP");
  const [viewQvm, setViewQvm] = useState<boolean>(false);

  const projectGraph = useMemo(() => buildProjectNavGraph(project), [project]);

  useEffect(() => {
    setError(null);
    if (!discPath.trim()) {
      setDisc(null);
      setDiscGraph(null);
      setSourceMode("project");
      return;
    }
    let cancelled = false;
    setSourceMode("disc");
    Promise.all([inspectDisc(discPath), extractNavGraph(discPath)])
      .then(([d, g]) => {
        if (cancelled) return;
        setDisc(d);
        setDiscGraph(g);
        setVtsFilter(0);
        setSelectedId("FP");
      })
      .catch((e) => {
        if (cancelled) return;
        setDisc(null);
        setDiscGraph(null);
        setError(String(e));
      });
    return () => {
      cancelled = true;
    };
  }, [discPath]);

  const activeMode: "project" | "disc" = sourceMode === "disc" && discPath.trim() ? "disc" : "project";
  const graph = activeMode === "disc" ? discGraph : projectGraph;

  const { visibleNodes, positions, svgHeight, visibleEdges } = useMemo(() => {
    if (!graph) {
      return {
        visibleNodes: [] as NavGraphNode[],
        positions: new Map<string, { x: number; y: number }>(),
        svgHeight: 360,
        visibleEdges: [] as NavGraphData["edges"],
      };
    }
    const nodes = graph.nodes.filter(
      (n) => vtsFilter === 0 || n.vts === 0 || n.vts === vtsFilter
    );
    const colCounts: Record<NavGraphNode["domain"], number> = {
      FP: 0,
      VMGM: 0,
      VTSM: 0,
      VTST: 0,
    };
    const pos = new Map<string, { x: number; y: number }>();
    for (const n of nodes) {
      const row = colCounts[n.domain]++;
      pos.set(n.id, {
        x: COL_X[n.domain],
        y: 44 + row * (NODE_H + ROW_GAP),
      });
    }
    const maxRows = Math.max(1, colCounts.FP, colCounts.VMGM, colCounts.VTSM, colCounts.VTST);
    const height = Math.max(360, 64 + maxRows * (NODE_H + ROW_GAP));
    const visibleIds = new Set(nodes.map((n) => n.id));
    const edges = graph.edges.filter((e) => visibleIds.has(e.from) && visibleIds.has(e.to));
    return { visibleNodes: nodes, positions: pos, svgHeight: height, visibleEdges: edges };
  }, [graph, vtsFilter]);

  const selectedNode = graph?.nodes.find((n) => n.id === selectedId) ?? null;
  const selectedEdges = visibleEdges.filter(
    (e) => e.from === selectedId || e.to === selectedId
  );

  return (
    <div style={{ display: "grid", gridTemplateColumns: "1.6fr 1fr", gap: 16 }}>
      <div className="card" style={{ display: "flex", flexDirection: "column", gap: 10 }}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
          <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
            <h3 style={{ margin: 0 }}>
              DVD-Video Navigation Graph
              {graph ? ` (${visibleNodes.length} PGCs · ${visibleEdges.length} edges)` : ""}
            </h3>
            <span className={`badge ${activeMode === "disc" ? "ok" : "warn"}`}>
              {activeMode === "disc" ? "Compiled Disc / ISO" : `Project: ${project.meta.name}`}
            </span>
          </div>
          <div style={{ display: "flex", gap: 6, alignItems: "center", flexWrap: "wrap" }}>
            {discPath.trim() && (
              <>
                <button
                  type="button"
                  className={activeMode === "project" ? "primary" : "secondary"}
                  style={{ padding: "3px 8px", fontSize: 11 }}
                  onClick={() => setSourceMode("project")}
                >
                  Project
                </button>
                <button
                  type="button"
                  className={activeMode === "disc" ? "primary" : "secondary"}
                  style={{ padding: "3px 8px", fontSize: 11 }}
                  onClick={() => setSourceMode("disc")}
                >
                  Compiled Disc
                </button>
              </>
            )}
            {onOpenTemplates && (
              <button
                type="button"
                className="secondary"
                style={{ padding: "3px 8px", fontSize: 11 }}
                onClick={onOpenTemplates}
              >
                Templates…
              </button>
            )}
            {!discPath.trim() && onOpenIso && (
              <button
                type="button"
                className="secondary"
                style={{ padding: "3px 8px", fontSize: 11 }}
                onClick={onOpenIso}
              >
                Open ISO…
              </button>
            )}
            {!discPath.trim() && onOpenFolder && (
              <button
                type="button"
                className="secondary"
                style={{ padding: "3px 8px", fontSize: 11 }}
                onClick={onOpenFolder}
              >
                Open Folder…
              </button>
            )}
          </div>
        </div>
        {graph && graph.vtsCount > 1 && (
          <div style={{ display: "flex", gap: 4, flexWrap: "wrap" }}>
            <button
              className={vtsFilter === 0 ? "primary" : "secondary"}
              style={{ padding: "3px 8px", fontSize: 11 }}
              onClick={() => setVtsFilter(0)}
            >
              All ({graph.vtsCount} VTS)
            </button>
            {Array.from({ length: graph.vtsCount }, (_, i) => i + 1).map((v) => (
              <button
                key={v}
                className={vtsFilter === v ? "primary" : "secondary"}
                style={{ padding: "3px 8px", fontSize: 11 }}
                onClick={() => setVtsFilter(v)}
              >
                VTS {v}
              </button>
            ))}
          </div>
        )}

        {error && <div className="badge err">{error}</div>}

        <div style={{ overflow: "auto", maxHeight: 560, borderRadius: 8, border: "1px solid var(--border)", background: "#0b0d12" }}>
          <svg viewBox={`0 0 910 ${svgHeight}`} style={{ width: "100%", minWidth: 760, display: "block" }}>
            <defs>
              <marker id="arrow" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
                <path d="M 0 1 L 10 5 L 0 9 z" fill="#5b8cff" />
              </marker>
              <marker id="arrow-hi" viewBox="0 0 10 10" refX="8" refY="5" markerWidth="6" markerHeight="6" orient="auto-start-reverse">
                <path d="M 0 1 L 10 5 L 0 9 z" fill="#f0b429" />
              </marker>
            </defs>

            {/* Column Headers */}
            {(["FP", "VMGM", "VTSM", "VTST"] as const).map((dom) => (
              <text
                key={dom}
                x={COL_X[dom] + NODE_W / 2}
                y={24}
                textAnchor="middle"
                fill={DOMAIN_COLOR[dom]}
                fontSize="12"
                fontWeight="700"
              >
                {dom === "FP" ? "FIRST-PLAY" : dom === "VMGM" ? "VMGM MENUS" : dom === "VTSM" ? "VTSM MENUS" : "VTS TITLES"}
              </text>
            ))}

            {/* Edges */}
            {visibleEdges.map((edge, idx) => {
              const p1 = positions.get(edge.from);
              const p2 = positions.get(edge.to);
              if (!p1 || !p2) return null;
              const isHi = edge.from === selectedId || edge.to === selectedId;
              const x1 = p1.x + NODE_W;
              const y1 = p1.y + NODE_H / 2;
              const x2 = p2.x;
              const y2 = p2.y + NODE_H / 2;
              const sameCol = p1.x === p2.x;
              const skipsCol = Math.abs(p2.x - p1.x) > 250;
              const d = sameCol
                ? `M ${p1.x + NODE_W} ${y1} C ${p1.x + NODE_W + 38} ${y1}, ${p2.x + NODE_W + 38} ${y2}, ${p2.x + NODE_W} ${y2}`
                : skipsCol && Math.abs(y1 - y2) < 10
                ? `M ${x1} ${y1 - 8} C ${x1 + 40} ${y1 - 46}, ${x2 - 40} ${y2 - 46}, ${x2} ${y2 - 8}`
                : x1 <= x2
                ? `M ${x1} ${y1} C ${(x1 + x2) / 2} ${y1}, ${(x1 + x2) / 2} ${y2}, ${x2} ${y2}`
                : `M ${p1.x} ${y1} C ${(p1.x + p2.x + NODE_W) / 2} ${y1 + 32}, ${(p1.x + p2.x + NODE_W) / 2} ${y2 + 32}, ${p2.x + NODE_W} ${y2}`;
              return (
                <path
                  key={`${edge.from}-${edge.to}-${idx}`}
                  d={d}
                  fill="none"
                  stroke={isHi ? "#f0b429" : "#3a4a78"}
                  strokeWidth={isHi ? 2.2 : 1.2}
                  strokeOpacity={isHi ? 0.95 : 0.55}
                  markerEnd={isHi ? "url(#arrow-hi)" : "url(#arrow)"}
                />
              );
            })}

            {/* Nodes */}
            {visibleNodes.map((n) => {
              const pos = positions.get(n.id);
              if (!pos) return null;
              const isSel = n.id === selectedId;
              const color = DOMAIN_COLOR[n.domain];
              return (
                <g key={n.id} style={{ cursor: "pointer" }} onClick={() => setSelectedId(n.id)}>
                  <rect
                    x={pos.x}
                    y={pos.y}
                    width={NODE_W}
                    height={NODE_H}
                    rx="7"
                    fill={isSel ? "#252b3f" : "#171b27"}
                    stroke={isSel ? "#f0b429" : color}
                    strokeWidth={isSel ? 2.5 : 1.5}
                  />
                  <text
                    x={pos.x + NODE_W / 2}
                    y={pos.y + 22}
                    textAnchor="middle"
                    fill="#e6e9f2"
                    fontSize="11.5"
                    fontWeight="700"
                  >
                    {n.label.length > 26 ? `${n.label.slice(0, 25)}…` : n.label}
                  </text>
                  <text
                    x={pos.x + NODE_W / 2}
                    y={pos.y + 40}
                    textAnchor="middle"
                    fill="#939bb5"
                    fontSize="10"
                  >
                    {n.subtitle} · {n.pre.length} pre / {n.post.length} post
                  </text>
                </g>
              );
            })}
          </svg>
        </div>
      </div>

      <div style={{ display: "grid", gap: 16, alignContent: "start" }}>
        {selectedNode && (
          <div className="card">
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: 8 }}>
              <h3 style={{ margin: 0 }}>{selectedNode.label}</h3>
              <button
                className={viewQvm ? "primary" : "secondary"}
                style={{ padding: "3px 8px", fontSize: 11 }}
                onClick={() => setViewQvm(!viewQvm)}
              >
                {viewQvm ? "Showing .qvm Script" : "Decompile to .qvm"}
              </button>
            </div>
            <div className="mono" style={{ display: "grid", gap: 8, fontSize: 12 }}>
              <div style={{ color: "var(--muted)" }}>
                Domain: {selectedNode.domain} · {selectedNode.subtitle}
              </div>
              {selectedEdges.length > 0 && (
                <div>
                  <div style={{ color: "var(--muted)", marginBottom: 4 }}>Connected Branches</div>
                  {selectedEdges.map((e, i) => (
                    <div key={i} style={{ padding: "3px 6px", background: "var(--bg)", borderRadius: 4, marginBottom: 3 }}>
                      {e.from} → {e.to}: <span style={{ color: "var(--accent)" }}>{e.label}</span>
                    </div>
                  ))}
                </div>
              )}
              {selectedNode.pre.length > 0 && (
                <div>
                  <div style={{ color: "var(--muted)", marginBottom: 4 }}>
                    Pre-Commands ({selectedNode.pre.length}) {viewQvm ? "— .qvm" : ""}
                  </div>
                  <pre style={{ margin: 0, padding: 8, background: "var(--bg)", borderRadius: 6, maxHeight: 160, overflow: "auto" }}>
                    {viewQvm && selectedNode.preQvm
                      ? selectedNode.preQvm
                      : selectedNode.pre.map((c, i) => `[${String(i + 1).padStart(2, "0")}] ${c}`).join("\n")}
                  </pre>
                </div>
              )}
              {selectedNode.post.length > 0 && (
                <div>
                  <div style={{ color: "var(--muted)", marginBottom: 4 }}>
                    Post-Commands ({selectedNode.post.length}) {viewQvm ? "— .qvm" : ""}
                  </div>
                  <pre style={{ margin: 0, padding: 8, background: "var(--bg)", borderRadius: 6, maxHeight: 160, overflow: "auto" }}>
                    {viewQvm && selectedNode.postQvm
                      ? selectedNode.postQvm
                      : selectedNode.post.map((c, i) => `[${String(i + 1).padStart(2, "0")}] ${c}`).join("\n")}
                  </pre>
                </div>
              )}
              {selectedNode.cell.length > 0 && (
                <div>
                  <div style={{ color: "var(--muted)", marginBottom: 4 }}>Cell-Commands ({selectedNode.cell.length})</div>
                  <pre style={{ margin: 0, padding: 8, background: "var(--bg)", borderRadius: 6, maxHeight: 120, overflow: "auto" }}>
                    {selectedNode.cell.map((c, i) => `[${String(i + 1).padStart(2, "0")}] ${c}`).join("\n")}
                  </pre>
                </div>
              )}
            </div>
          </div>
        )}

        <div className="card">
          <h3 style={{ marginTop: 0 }}>Disc Structure Summary</h3>
          {disc ? (
            <div className="mono" style={{ display: "grid", gap: 8, fontSize: 12 }}>
              <div>Spec Version: {disc.specVersion} · Provider: {disc.provider || "(none)"}</div>
              <div>Video Title Sets: {disc.vtsCount} · Titles: {disc.titles.length}</div>
              <div style={{ display: "grid", gap: 6, maxHeight: 260, overflow: "auto" }}>
                {disc.vts.map((v) => (
                  <div
                    key={v.vts}
                    onClick={() => setVtsFilter(vtsFilter === v.vts ? 0 : v.vts)}
                    style={{
                      padding: 8,
                      background: vtsFilter === v.vts ? "var(--bg)" : "var(--panel-alt)",
                      border: `1px solid ${vtsFilter === v.vts ? "var(--accent)" : "var(--border)"}`,
                      borderRadius: 6,
                      cursor: "pointer",
                    }}
                  >
                    <strong>VTS_{String(v.vts).padStart(2, "0")}</strong> — {v.standard} · {v.aspect}
                    <br />
                    Audio: {v.audioStreams} · Subp: {v.subpStreams} · PGCs: {v.pgcCount} · VOBUs: {v.vobuCount}
                  </div>
                ))}
              </div>
            </div>
          ) : (
            <p className="mono" style={{ color: "var(--muted)" }}>
              Enter or browse to a VIDEO_TS folder or .iso image to inspect its full navigation graph.
            </p>
          )}
        </div>
      </div>
    </div>
  );
}
