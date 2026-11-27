import type { NavGraphData, NavGraphEdge, NavGraphNode } from "../api/types";

export interface Route {
  from: NavGraphNode;
  to: NavGraphNode;
  commands: NavGraphEdge[];
}

export function indexRoutes(graph: NavGraphData) {
  const nodes = new Map(graph.nodes.map((n) => [n.id, n]));
  const outgoing = new Map<string, Route[]>();
  const incoming = new Map<string, Route[]>();
  const pairs = new Map<string, Route>();
  for (const edge of graph.edges) {
    const from = nodes.get(edge.from),
      to = nodes.get(edge.to);
    if (!from || !to) continue;
    const key = JSON.stringify([from.id, to.id]);
    let route = pairs.get(key);
    if (!route) {
      route = { from, to, commands: [] };
      pairs.set(key, route);
      if (!outgoing.has(from.id)) outgoing.set(from.id, []);
      if (!incoming.has(to.id)) incoming.set(to.id, []);
      outgoing.get(from.id)!.push(route);
      incoming.get(to.id)!.push(route);
    }
    route.commands.push(edge);
  }
  return { nodes, outgoing, incoming };
}
export type RouteIndex = ReturnType<typeof indexRoutes>;

// Each location expands only once, at its shortest distance from the first
// play PGC. Cycles and shared destinations still appear at every source.
export function routeForest(index: RouteIndex, vts: number) {
  const visible = [...index.nodes.values()].filter((n) => !vts || n.vts === vts);
  const visibleIds = new Set(visible.map((n) => n.id));
  const parent = new Map<string, string | null>();
  const roots: NavGraphNode[] = [];
  const first = visible.find((n) => n.domain === "FP");
  for (const root of first ? [first, ...visible] : visible) {
    if (parent.has(root.id)) continue;
    roots.push(root);
    parent.set(root.id, null);
    const queue = [root];
    for (let i = 0; i < queue.length; i++) {
      for (const { to } of index.outgoing.get(queue[i].id) ?? []) {
        if (visibleIds.has(to.id) && !parent.has(to.id)) {
          parent.set(to.id, queue[i].id);
          queue.push(to);
        }
      }
    }
  }
  return { visible, roots, parent };
}

export const locationName = (n: NavGraphNode) => (n.domain === "FP" ? "First play" : n.label);
export function locationAddress(n: NavGraphNode) {
  if (n.domain === "FP") return "Disc start";
  if (n.domain === "VMGM") return `Disc menu · PGC ${n.pgcn}`;
  return `VTS ${n.vts} · ${n.domain === "VTST" ? "Title" : "Menu"} PGC ${n.pgcn}`;
}
