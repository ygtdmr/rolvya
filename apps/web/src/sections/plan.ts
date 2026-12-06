import type { Attempt, Snapshot, TaskStatus } from "../api/model";

/**
 * Display projection of the activated plan for the graph, table and panel.
 * Built only from the authoritative snapshot; nothing here is inferred
 * authority. The project goal becomes one synthetic root node so groups and
 * root tasks have a visible parent; it is never an executable task.
 */
export type Kind = "goal" | "group" | "leaf";
export type Relation = "contains" | "enables";

export interface PlanTask {
  id: string;
  title: string;
  kind: Kind;
  parent: string | null;
  deps: string[];
  status: TaskStatus | "goal";
  model: string | null;
  mode: "api" | "cli" | null;
  effort: string | null;
  scope: string[];
  criteria: string[];
  blockers: string[];
  /** Recorded attempts for this task in the snapshot (leaves only). */
  attempts: number | null;
  /** Goal text for the root node. */
  detail?: string;
}

export interface PlanEdge {
  id: string;
  source: string;
  target: string;
  relation: Relation;
}

export interface PlanView {
  goalId: string;
  tasks: PlanTask[];
  byId: Map<string, PlanTask>;
  edges: PlanEdge[];
  plan: Snapshot["plan"];
  project: Snapshot["project"];
}

/** A root id that can never collide with a real task id. */
function goalIdFor(ids: Set<string>): string {
  let id = "goal";
  for (let n = 2; ids.has(id); n++) id = `goal-${n}`;
  return id;
}

export function planView(snapshot: Snapshot): PlanView {
  return buildView(snapshot);
}

/** Also used for a frozen draft under review, which has no attempts yet. */
export function buildView(snapshot: {
  project: Snapshot["project"];
  plan: Snapshot["plan"];
  tasks: Snapshot["tasks"];
  attempts: Attempt[];
}): PlanView {
  const ids = new Set(snapshot.tasks.map((t) => t.id));
  const goalId = goalIdFor(ids);
  const attempts = new Map<string, number>();
  for (const a of snapshot.attempts)
    attempts.set(a.task, (attempts.get(a.task) ?? 0) + 1);
  const goal: PlanTask = {
    id: goalId,
    title: snapshot.project.name,
    kind: "goal",
    parent: null,
    deps: [],
    status: "goal",
    model: null,
    mode: null,
    effort: null,
    scope: snapshot.project.repository ? [snapshot.project.repository] : [],
    criteria: [],
    blockers: [],
    attempts: null,
    detail: snapshot.project.goal,
  };
  const tasks: PlanTask[] = [
    goal,
    ...snapshot.tasks.map((t): PlanTask => ({
      id: t.id,
      title: t.title,
      kind: t.kind,
      parent: t.parent && ids.has(t.parent) ? t.parent : goalId,
      deps: t.dependencies.filter((d) => ids.has(d)),
      status: t.status,
      model: t.model,
      mode: t.mode,
      effort: t.effort,
      scope: t.scope,
      criteria: t.criteria,
      blockers: t.blockers,
      attempts: t.kind === "leaf" ? (attempts.get(t.id) ?? 0) : null,
    })),
  ];
  return {
    goalId,
    tasks,
    byId: new Map(tasks.map((t) => [t.id, t])),
    edges: planEdges(tasks),
    plan: snapshot.plan,
    project: snapshot.project,
  };
}

export function planEdges(list: PlanTask[]): PlanEdge[] {
  const edges: PlanEdge[] = [];
  for (const t of list) {
    if (t.parent)
      edges.push({
        id: `c-${t.parent}-${t.id}`,
        source: t.parent,
        target: t.id,
        relation: "contains",
      });
    for (const d of t.deps)
      edges.push({
        id: `e-${d}-${t.id}`,
        source: d,
        target: t.id,
        relation: "enables",
      });
  }
  return edges;
}

/** Depth below the goal, for indented hierarchy rows. */
export function depthOf(view: PlanView, id: string): number {
  let depth = 0;
  let at = view.byId.get(id);
  while (at?.parent && depth < 64) {
    depth++;
    at = view.byId.get(at.parent);
  }
  return depth;
}

/** Hierarchy order: each parent followed by its children, depth first. */
export function hierarchyOrder(view: PlanView): PlanTask[] {
  const children = new Map<string, PlanTask[]>();
  for (const t of view.tasks)
    if (t.parent)
      children.set(t.parent, [...(children.get(t.parent) ?? []), t]);
  const out: PlanTask[] = [];
  const walk = (id: string, guard: number) => {
    const t = view.byId.get(id);
    if (!t || guard > 64) return;
    out.push(t);
    for (const c of children.get(id) ?? []) walk(c.id, guard + 1);
  };
  walk(view.goalId, 0);
  return out;
}

export function statusCounts(view: PlanView) {
  const counts: Partial<Record<TaskStatus, number>> = {};
  for (const t of view.tasks)
    if (t.kind === "leaf")
      counts[t.status as TaskStatus] =
        (counts[t.status as TaskStatus] ?? 0) + 1;
  return counts;
}
