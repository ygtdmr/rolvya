import type { PlanEdge, PlanTask, Relation } from "./plan";

export type LayoutMode = "tree" | "flow" | "execution" | "timeline";
export type Direction = "TB" | "LR";
export const LAYOUT_MODES: LayoutMode[] = [
  "tree",
  "flow",
  "execution",
  "timeline",
];
export const NODE_W = 260;
export const NODE_H = 64;

export interface LayoutEdge {
  id: string;
  source: string;
  target: string;
  relation: Relation | "part_of";
}
export interface Layout {
  direction: Direction;
  positions: Map<string, { x: number; y: number }>;
  edges: LayoutEdge[];
  /** Reveal order: layer by layer, then by position inside the layer. */
  order: string[];
  bounds: { x: number; y: number; width: number; height: number };
}

/**
 * Layered (Sugiyama-style) placement: longest-path layers, then barycentric
 * ordering sweeps. Containment can be drawn downwards (tree) or reversed so
 * that work flows into its group and finally into the goal (execution).
 */
export function layout(
  tasks: PlanTask[],
  edges: PlanEdge[],
  mode: LayoutMode,
): Layout {
  const direction: Direction =
    mode === "flow" || mode === "timeline" ? "LR" : "TB";
  const reverse = mode === "execution" || mode === "timeline";
  const kept = reduceRootEdges(tasks, edges);
  const drawn: LayoutEdge[] = kept.map((e) =>
    reverse && e.relation === "contains"
      ? { id: e.id, source: e.target, target: e.source, relation: "part_of" }
      : { ...e },
  );
  const ids = containmentOrder(tasks);
  const out = new Map<string, string[]>(ids.map((id) => [id, []]));
  const inn = new Map<string, string[]>(ids.map((id) => [id, []]));
  for (const e of drawn) {
    out.get(e.source)?.push(e.target);
    inn.get(e.target)?.push(e.source);
  }
  // Longest-path layering over a topological order (Kahn).
  const degree = new Map(ids.map((id) => [id, inn.get(id)?.length ?? 0]));
  const queue = ids.filter((id) => degree.get(id) === 0);
  const layer = new Map<string, number>(queue.map((id) => [id, 0]));
  const seen: string[] = [];
  while (queue.length) {
    const id = queue.shift()!;
    seen.push(id);
    for (const next of out.get(id) ?? []) {
      layer.set(next, Math.max(layer.get(next) ?? 0, (layer.get(id) ?? 0) + 1));
      degree.set(next, (degree.get(next) ?? 0) - 1);
      if (degree.get(next) === 0) queue.push(next);
    }
  }
  // A cycle cannot be activated; place any remainder last instead of looping.
  const deepest = Math.max(0, ...layer.values());
  for (const id of ids) if (!seen.includes(id)) layer.set(id, deepest + 1);

  const layers: string[][] = [];
  for (const id of ids) (layers[layer.get(id)!] ??= []).push(id);
  const index = new Map<string, number>();
  const reindex = () =>
    layers.forEach((row) => row.forEach((id, i) => index.set(id, i)));
  reindex();
  const barycenter = (id: string, neighbours: Map<string, string[]>) => {
    const n = neighbours.get(id) ?? [];
    return n.length
      ? n.reduce((sum, m) => sum + (index.get(m) ?? 0), 0) / n.length
      : (index.get(id) ?? 0);
  };
  const crossings = () => {
    let total = 0;
    for (let l = 0; l + 1 < layers.length; l++) {
      const pairs: [number, number][] = [];
      for (const id of layers[l]!)
        for (const next of out.get(id) ?? [])
          if (layer.get(next) === l + 1)
            pairs.push([index.get(id)!, index.get(next)!]);
      for (let i = 0; i < pairs.length; i++)
        for (let j = i + 1; j < pairs.length; j++) {
          const [a, b] = pairs[i]!;
          const [c, d] = pairs[j]!;
          if ((a - c) * (b - d) < 0) total++;
        }
    }
    return total;
  };
  let best = layers.map((row) => [...row]);
  let fewest = crossings();
  for (let sweep = 0; sweep < 12 && fewest > 0; sweep++) {
    const down = sweep % 2 === 0;
    const rows = down ? layers.slice(1) : layers.slice(0, -1).reverse();
    for (const row of rows) {
      const key = new Map(
        row.map((id) => [id, barycenter(id, down ? inn : out)]),
      );
      row.sort(
        (a, b) => key.get(a)! - key.get(b)! || index.get(a)! - index.get(b)!,
      );
      row.forEach((id, i) => index.set(id, i));
    }
    const now = crossings();
    if (now < fewest) {
      fewest = now;
      best = layers.map((row) => [...row]);
    }
  }
  best.forEach((row, l) => (layers[l] = row));
  reindex();
  const positions = new Map<string, { x: number; y: number }>();
  layers.forEach((row, l) =>
    row.forEach((id, i) => {
      const offset = i - (row.length - 1) / 2;
      positions.set(
        id,
        direction === "TB"
          ? { x: offset * (NODE_W + 48), y: l * (NODE_H + 84) }
          : { x: l * (NODE_W + 104), y: offset * (NODE_H + 40) },
      );
    }),
  );
  const xs = [...positions.values()];
  const bounds = {
    x: Math.min(...xs.map((p) => p.x)),
    y: Math.min(...xs.map((p) => p.y)),
    width:
      Math.max(...xs.map((p) => p.x)) -
      Math.min(...xs.map((p) => p.x)) +
      NODE_W,
    height:
      Math.max(...xs.map((p) => p.y)) -
      Math.min(...xs.map((p) => p.y)) +
      NODE_H,
  };
  return { direction, positions, edges: drawn, order: layers.flat(), bounds };
}

/**
 * The goal contains every top-level task, but an edge from the goal to a task
 * that is already reachable through another top-level task only repeats what
 * the graph shows; drawing it would cross the whole plan.
 */
function reduceRootEdges(tasks: PlanTask[], edges: PlanEdge[]): PlanEdge[] {
  const roots = new Set(
    tasks.filter((t) => t.parent === null).map((t) => t.id),
  );
  const out = new Map<string, string[]>();
  for (const e of edges)
    out.set(e.source, [...(out.get(e.source) ?? []), e.target]);
  const reachable = (from: string, to: string, skip: PlanEdge) => {
    const stack = (out.get(from) ?? []).filter(
      (n) => !(from === skip.source && n === skip.target),
    );
    const seen = new Set<string>();
    while (stack.length) {
      const n = stack.pop()!;
      if (n === to) return true;
      if (seen.has(n)) continue;
      seen.add(n);
      stack.push(...(out.get(n) ?? []));
    }
    return false;
  };
  return edges.filter(
    (e) => !(roots.has(e.source) && reachable(e.source, e.target, e)),
  );
}

/** Depth-first containment order: siblings stay together before ordering sweeps. */
function containmentOrder(tasks: PlanTask[]): string[] {
  const children = new Map<string | null, PlanTask[]>();
  for (const t of tasks)
    children.set(t.parent, [...(children.get(t.parent) ?? []), t]);
  const order: string[] = [];
  const visit = (t: PlanTask) => {
    order.push(t.id);
    for (const c of children.get(t.id) ?? []) visit(c);
  };
  for (const root of children.get(null) ?? []) visit(root);
  for (const t of tasks) if (!order.includes(t.id)) order.push(t.id);
  return order;
}

/** Every task reachable upstream or downstream of `id`, including itself. */
export function lineage(id: string, edges: LayoutEdge[]): Set<string> {
  const related = new Set([id]);
  const walk = (from: string, forward: boolean) => {
    for (const e of edges) {
      const [a, b] = forward ? [e.source, e.target] : [e.target, e.source];
      if (a === from && !related.has(b)) {
        related.add(b);
        walk(b, forward);
      }
    }
  };
  walk(id, true);
  walk(id, false);
  return related;
}
