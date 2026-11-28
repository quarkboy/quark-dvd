import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type { DiscInspect, NavGraphData, NavGraphNode } from "../api/types";
import {
  indexRoutes,
  locationAddress,
  locationName,
  routeForest,
  type Route,
} from "../domain/flowRoutes";

function Location({ node, image }: { node: NavGraphNode; image?: string }) {
  return (
    <span className="flow-location" data-domain={node.domain}>
      {image && <img className="flow-still" src={image} alt="" />}
      <span>
        <strong>{locationName(node)}</strong>
        <small>{locationAddress(node)}</small>
      </span>
    </span>
  );
}

async function thumbnail(url: string) {
  if (!url) return "";
  const image = new Image();
  image.src = url;
  await image.decode();
  const canvas = document.createElement("canvas");
  canvas.width = 144;
  canvas.height = Math.max(1, Math.min(144, Math.round((144 * image.height) / image.width)));
  const ctx = canvas.getContext("2d");
  if (!ctx) return "";
  ctx.drawImage(image, 0, 0, canvas.width, canvas.height);
  return canvas.toDataURL("image/jpeg", 0.8);
}

function routeLabel(route: Route) {
  const first = route.commands[0];
  return first.trigger ?? first.label;
}

export function FlowRoutes({
  graph,
  inspector,
  disc,
  preview,
  visible,
  onLocation,
}: {
  onLocation: (node?: NavGraphNode) => void;
  disc: DiscInspect | null;
  visible: boolean;
  preview: (node: NavGraphNode) => Promise<string>;
  graph: NavGraphData;
  inspector: (node: NavGraphNode) => ReactNode;
}) {
  const index = useMemo(() => indexRoutes(graph), [graph]);
  const sets = useMemo(
    () => [...new Set(graph.nodes.map((n) => n.vts).filter(Boolean))].sort((a, b) => a - b),
    [graph]
  );
  const [requestedVts, setVts] = useState(0);
  const vts = sets.includes(requestedVts) ? requestedVts : 0;
  const [mode, setMode] = useState<"map" | "trace">("map");
  const [incoming, setIncoming] = useState(false);
  const [trail, setTrail] = useState<Array<{ id: string; scope: number }>>([]);
  const [folds, setFolds] = useState(new Map<string, boolean>());
  const forest = useMemo(() => routeForest(index, vts), [index, vts]);
  const current = index.nodes.get(trail.at(-1)?.id ?? "") ?? forest.roots[0];
  useEffect(() => {
    if (visible) onLocation(current);
    return () => {
      if (visible) onLocation(undefined);
    };
  }, [visible, current, onLocation]);
  const cache = useRef(new Map<string, string>());
  const [images, setImages] = useState(new Map<string, string>());
  useEffect(() => {
    cache.current = new Map();
    setImages(new Map());
  }, [preview]);
  useEffect(() => {
    if (!visible || !current) return;
    let live = true;
    const neighbors =
      incoming && mode === "trace"
        ? index.incoming.get(current.id)?.map((r) => r.from)
        : index.outgoing.get(current.id)?.map((r) => r.to);
    async function load() {
      for (const node of [current, ...(neighbors ?? [])]) {
        if (node.domain === "FP" || cache.current.has(node.id)) continue;
        const image = await preview(node)
          .then(thumbnail)
          .catch(() => "");
        if (!live) return;
        cache.current.set(node.id, image);
        if (image) setImages(new Map(cache.current));
      }
    }
    void load();
    return () => {
      live = false;
    };
  }, [visible, current, incoming, mode, index, preview]);
  if (!current) return <p>No navigation locations in this source.</p>;

  function startTrace(node: NavGraphNode) {
    const scope = vts ? node.vts : 0;
    setVts(scope);
    setTrail([{ id: node.id, scope }]);
    setIncoming(false);
    setMode("trace");
  }

  function follow(node: NavGraphNode) {
    const scope = vts ? node.vts : 0;
    setVts(scope);
    setTrail((path) => {
      const base =
        path.length && index.nodes.has(path[path.length - 1].id)
          ? path
          : [{ id: current.id, scope: vts }];
      return [...base, { id: node.id, scope }];
    });
    setMode("trace");
  }

  function back() {
    setVts(trail[trail.length - 2].scope);
    setTrail((t) => t.slice(0, -1));
  }

  function filter(value: number) {
    setVts(value);
    setTrail([]);
    setMode("map");
  }

  function branch(node: NavGraphNode, ancestors: string[], via?: Route): ReactNode {
    const isReference = via && forest.parent.get(node.id) !== via.from.id;
    const links = index.outgoing.get(node.id) ?? [];
    const expandable = !isReference && links.length > 0;
    const expanded = folds.get(node.id) ?? ancestors.length < (forest.visible.length < 20 ? 5 : 2);
    return (
      <li key={node.id}>
        <div className="flow-branch">
          {expandable ? (
            <button
              type="button"
              className="flow-fold"
              aria-expanded={expanded}
              aria-label={`${expanded ? "Collapse" : "Expand"} ${locationName(node)}`}
              onClick={() => setFolds((prev) => new Map(prev).set(node.id, !expanded))}
            >
              {expanded ? "▾" : "▸"}
            </button>
          ) : (
            <span className="flow-fold-space" />
          )}
          <button
            className="flow-stop"
            onClick={() => startTrace(node)}
            title={`Trace ${locationName(node)}`}
          >
            <Location node={node} image={images.get(node.id)} />
            {via && (
              <span className="flow-via">
                {routeLabel(via)}
                {via.commands.length > 1 && ` (+${via.commands.length - 1})`}
              </span>
            )}
            {isReference && (
              <small className="flow-ref">
                {node.id === via.from.id
                  ? "↺ Repeat"
                  : ancestors.includes(node.id)
                    ? "↩ Return"
                    : !forest.parent.has(node.id)
                      ? "↗ Outside this set"
                      : "↗ Shared destination"}
              </small>
            )}
          </button>
        </div>
        {expandable && expanded && (
          <ul>{links.map((link) => branch(link.to, [...ancestors, node.id], link))}</ul>
        )}
      </li>
    );
  }

  const outgoing = index.outgoing.get(current.id) ?? [];
  const arriving = index.incoming.get(current.id) ?? [];
  const routes = incoming ? arriving : outgoing;
  return (
    <div className="disc-flow">
      <section className="card flow-map" aria-label="Navigation routes">
        <div className="flow-tools">
          <div className="flow-switch" aria-label="Display">
            <button aria-pressed={mode === "map"} onClick={() => setMode("map")}>
              Disc map
            </button>
            <button aria-pressed={mode === "trace"} onClick={() => setMode("trace")}>
              Trace links
            </button>
          </div>
          {sets.length > 1 && (
            <label>
              Title set
              <select
                title="Filter the navigation graph to a single Video Title Set (VTS) or show all"
                value={vts}
                onChange={(e) => filter(Number(e.target.value))}
              >
                <option value={0}>All title sets</option>
                {sets.map((set) => (
                  <option value={set} key={set}>
                    VTS {set}
                  </option>
                ))}
              </select>
            </label>
          )}
          <label>
            Go to
            <select
              aria-label="Go to location"
              title="Jump directly to any menu or title node in the disc flow"
              value={current.id}
              onChange={(e) => startTrace(index.nodes.get(e.target.value)!)}
            >
              {forest.visible.map((n) => (
                <option key={n.id} value={n.id}>
                  {locationName(n)} · {locationAddress(n)}
                </option>
              ))}
            </select>
          </label>
        </div>
        {mode === "map" ? (
          <div className="flow-canvas">
            <ul className="flow-tree">
              {(vts ? forest.roots : forest.roots.slice(0, 1)).map((root) => branch(root, []))}
            </ul>
            {!vts && forest.roots.length > 1 && (
              <details className="flow-other">
                <summary>Other menus and titles ({forest.roots.length - 1} branches)</summary>
                <ul className="flow-tree">
                  {forest.roots.slice(1).map((root) => branch(root, []))}
                </ul>
              </details>
            )}
          </div>
        ) : (
          <div className="flow-trace">
            {trail.length > 1 && (
              <nav className="flow-history" aria-label="Trace history">
                <button onClick={back}>← Back</button>
                <span>
                  {trail.length > 4 && "… › "}
                  {trail
                    .slice(-4)
                    .map((step) => index.nodes.get(step.id))
                    .filter((n) => !!n)
                    .map(locationName)
                    .join(" › ")}
                </span>
              </nav>
            )}
            <div className="flow-current">
              <Location node={current} image={images.get(current.id)} />
            </div>
            <div className="flow-directions">
              <button aria-pressed={!incoming} onClick={() => setIncoming(false)}>
                Leads to ({outgoing.length})
              </button>
              <button aria-pressed={incoming} onClick={() => setIncoming(true)}>
                Reached from ({arriving.length})
              </button>
            </div>
            <ul className="flow-neighbors">
              {routes.map((route) => {
                const peer = incoming ? route.from : route.to;
                const repeats = peer.id === current.id;
                return (
                  <li key={peer.id}>
                    <button className="flow-stop" onClick={() => follow(peer)} disabled={repeats}>
                      <span aria-hidden="true" className="flow-arrow">
                        {repeats ? "↺" : incoming ? "←" : "→"}
                      </span>
                      <Location node={peer} image={images.get(peer.id)} />
                      <span className="flow-via">{routeLabel(route)}</span>
                    </button>
                    {(route.commands.length > 1 || route.commands[0].trigger) && (
                      <details>
                        <summary>
                          {route.commands.length === 1
                            ? "View command"
                            : `View all ${route.commands.length} commands`}
                        </summary>
                        <ul>
                          {route.commands.map((cmd, i) => (
                            <li key={i}>
                              {route.commands.length > 1 && cmd.trigger && (
                                <strong>{cmd.trigger}</strong>
                              )}
                              <code>{cmd.label}</code>
                            </li>
                          ))}
                        </ul>
                      </details>
                    )}
                  </li>
                );
              })}
            </ul>
            {!routes.length && <p>No direct {incoming ? "incoming" : "outgoing"} links found.</p>}
          </div>
        )}
      </section>
      <aside className="card flow-inspector">
        {inspector(current)}
        {disc && (
          <details className="flow-scripts">
            <summary>Disc structure</summary>
            <p>
              {disc.provider} · DVD {disc.specVersion} · {disc.titles.length} titles
            </p>
            {disc.vts.map((v) => (
              <button
                className="flow-set"
                key={v.vts}
                onClick={() => filter(vts === v.vts ? 0 : v.vts)}
              >
                VTS {v.vts} · {v.standard} · {v.aspect}
                <small>
                  {v.audioStreams} audio · {v.subpStreams} subtitle · {v.pgcCount} PGCs ·{" "}
                  {v.vobuCount} VOBUs
                </small>
              </button>
            ))}
          </details>
        )}
      </aside>
    </div>
  );
}
