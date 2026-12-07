import { ReadError } from "../api/client";
import type { ReadSource, Role, Snapshot, Finance } from "../api/model";
import { launchBenchmark } from "./benchmark";
import { iso, omit } from "./random";
import { latency, world } from "./store";
import type { SimProject, SimState } from "./state";

const money = (n: number) => String(Math.max(0, Math.round(n)));

export function myRole(s: SimState, p: SimProject): Role | null {
  return p.members.find((m) => m.user === s.me)?.role ?? null;
}

/** Projects of the current workspace that the signed-in user belongs to. */
export function visibleProjects(s: SimState) {
  return s.projects.filter(
    (p) => p.workspace === s.currentWorkspace && myRole(s, p) !== null,
  );
}

function finance(p: SimProject): Finance {
  const f = p.finance;
  const available = f.ceiling - f.settled - f.reserved - f.provisional;
  const plan = p.active
    ? p.plans.find(
        (v) => v.planId === p.active!.planId && v.version === p.active!.version,
      )
    : undefined;
  const remaining = (plan?.tasks ?? [])
    .filter(
      (t) =>
        t.kind === "leaf" &&
        p.tasks.find((x) => x.id === t.id)?.status !== "verified",
    )
    .reduce((sum, t) => sum + t.cost, 0);
  const spent = f.settled + f.provisional + f.reserved;
  const cats = (["ai", "compute", "storage", "transfer"] as const).map((id) => {
    const c = f.categories[id];
    const share = { ai: 0.64, compute: 0.27, storage: 0.05, transfer: 0.04 }[
      id
    ];
    return {
      id,
      settled: money(c.settled),
      reserved: money(c.reserved),
      provisional: money(c.provisional),
      forecast: money(
        c.settled + c.provisional + c.reserved + remaining * share,
      ),
    };
  });
  return {
    currency: f.currency,
    version: f.version,
    ceiling: money(f.ceiling),
    reserved: money(f.reserved),
    settled: money(f.settled),
    provisional: money(f.provisional),
    available: available >= 0 ? money(available) : "0",
    unknownLiabilities: f.unknownLiabilities,
    paused: f.paused,
    overCeiling: available < 0,
    forecasts: {
      optimistic: money(spent + remaining * 0.7),
      expected: money(spent + remaining * 1.05),
      pessimistic: money(spent + remaining * 1.7),
    },
    categories: cats,
    approvals: f.approvals
      .map((a) => ({
        id: a.id,
        actor: world().users.find((u) => u.id === a.actor)?.name ?? a.actor,
        previous: money(a.previous),
        total: money(a.total),
        version: a.version,
        at: iso(a.at),
      }))
      .reverse(),
  };
}

export function snapshotOf(s: SimState, p: SimProject): Snapshot {
  const role = myRole(s, p) ?? "viewer";
  const plan = p.plans.find(
    (v) => v.planId === p.active!.planId && v.version === p.active!.version,
  )!;
  return {
    schema: 1,
    provenance: "demo",
    revision: p.revision,
    cursor: p.revision,
    asOf: iso(s.now),
    role,
    project: {
      id: p.id,
      name: p.name,
      goal: plan.goal ?? p.goal,
      repository: p.repository,
      repositoryId: String(900000 + s.projects.indexOf(p)),
    },
    plan: {
      id: plan.planId,
      version: plan.version,
      fingerprint: plan.fingerprint,
      complete: true,
    },
    tasks: structuredClone(p.tasks),
    attempts: p.attempts.map((a) =>
      structuredClone(
        omit(a, [
          "startedAt",
          "finishAt",
          "verifyAt",
          "outcome",
          "cost",
          "reason",
        ]),
      ),
    ),
    finance: finance(p),
    connections: s.connections
      .filter((c) => c.workspace === p.workspace)
      .map((c) => omit(c, ["workspace"])),
    results: structuredClone(p.results),
    activity: structuredClone(p.activity.slice(0, 200)),
    capabilities: {
      execution: true,
      activity: true,
      budgetIncrease: role === "owner",
      events: true,
      finance: true,
      connections: true,
      results: true,
      mutations: false,
    },
  };
}

/** Project list as the controller would answer it now (synchronous). */
export function projectList(s: SimState) {
  return visibleProjects(s).map((p) => ({
    id: p.id,
    name: p.name,
    detail: p.active
      ? `${p.complete ? "Complete" : "Running"} · plan v${p.active.version}`
      : p.plans.some((v) => !v.deleted)
        ? "Draft plan awaiting activation"
        : "No plan yet",
  }));
}

/** The current snapshot of a visible, activated project, or null. */
export function liveSnapshot(project: string): Snapshot | null {
  const s = world();
  const p = visibleProjects(s).find((x) => x.id === project);
  return s.signedIn && p?.active ? withBenchmark(snapshotOf(s, p)) : null;
}
/** `npm run measure` only: the synthetic plan chosen at launch, if any. */
function withBenchmark(snapshot: Snapshot): Snapshot {
  const tasks = launchBenchmark();
  return tasks ? { ...snapshot, tasks } : snapshot;
}

/** The demo read source: the panel's production code reads the simulation. */
export const simSource: ReadSource = {
  async projects(signal) {
    await latency(120);
    signal.throwIfAborted();
    const s = world();
    if (!s.signedIn) throw new ReadError("unauthorized");
    return projectList(s);
  },
  async snapshot(project, signal) {
    await latency(90);
    signal.throwIfAborted();
    const s = world();
    if (!s.signedIn) throw new ReadError("unauthorized");
    const p = visibleProjects(s).find((x) => x.id === project);
    if (!p) throw new ReadError("forbidden");
    // No activated plan yet: the Owner plan review takes over (RC-03).
    if (!p.active) throw new ReadError("unavailable");
    return withBenchmark(snapshotOf(s, p));
  },
};
