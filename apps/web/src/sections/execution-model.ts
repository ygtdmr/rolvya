import type { Attempt, Snapshot, Task } from "../api/model";

/**
 * Attempt lifecycle projected from recorded attempts. The controller records
 * each attempt's current state, not every transition, so the path shown is
 * the documented lifecycle that leads to that state. Durations appear only
 * where start and end times are recorded.
 */
export type MachineState =
  | "ready"
  | "blocked"
  | "admitted"
  | "running"
  | "unknown"
  | "awaiting_verification"
  | "fenced"
  | "accepted"
  | "terminated";

export interface Visit {
  state: MachineState;
  /** Attempt number the visit belongs to (0 before the first admission). */
  attempt: number;
  /** Seconds in the state when recorded, else null. */
  seconds: number | null;
  /** ISO time the state was entered, when recorded. */
  at: string | null;
}

export interface AttemptInfo {
  n: number;
  id: string;
  epoch: number;
  worker: string | null;
  provider: string | null;
  outcome: "accepted" | "terminated" | "running" | "unknown";
  attempt: Attempt;
}

export interface History {
  task: string;
  visits: Visit[];
  attempts: AttemptInfo[];
  /** The latest attempt is still in progress. */
  live: boolean;
}

const LIVE: Attempt["state"][] = [
  "running",
  "admitted",
  "unknown",
  "awaiting_verification",
];

function seconds(from: string | null, to: string | null): number | null {
  if (!from || !to) return null;
  const s = (Date.parse(to) - Date.parse(from)) / 1000;
  return Number.isFinite(s) && s >= 0 ? s : null;
}

/** The documented path from admission to the attempt's recorded state. */
function path(a: Attempt): MachineState[] {
  switch (a.state) {
    case "blocked":
      return ["blocked"];
    case "admitted":
      return ["admitted"];
    case "running":
      return ["admitted", "running"];
    case "unknown":
      return ["admitted", "running", "unknown"];
    case "fenced":
      return ["admitted", "running", "fenced"];
    case "awaiting_verification":
      return ["admitted", "running", "awaiting_verification"];
    case "accepted":
      return ["admitted", "running", "awaiting_verification", "accepted"];
    case "terminated":
      return ["admitted", "running", "terminated"];
  }
}

export function historyOf(
  snapshot: Snapshot,
  task: string,
): History | undefined {
  const attempts = snapshot.attempts
    .filter((a) => a.task === task)
    .sort(
      (x, y) =>
        x.epoch - y.epoch ||
        (x.started ?? "").localeCompare(y.started ?? "") ||
        x.id.localeCompare(y.id),
    );
  if (!attempts.length) return undefined;
  const visits: Visit[] = [
    { state: "ready", attempt: 0, seconds: null, at: null },
  ];
  attempts.forEach((a, i) => {
    const n = i + 1;
    if (i > 0)
      visits.push({ state: "ready", attempt: n - 1, seconds: null, at: null });
    for (const state of path(a)) {
      const running = state === "running";
      const end = a.ended ?? (LIVE.includes(a.state) ? snapshot.asOf : null);
      visits.push({
        state,
        attempt: n,
        seconds: running ? seconds(a.started, end) : null,
        at:
          state === "admitted"
            ? (a.admitted ?? null)
            : running
              ? a.started
              : null,
      });
    }
  });
  const last = attempts[attempts.length - 1]!;
  return {
    task,
    visits,
    live: LIVE.includes(last.state),
    attempts: attempts.map((a, i) => ({
      n: i + 1,
      id: a.id,
      epoch: a.epoch,
      worker: a.worker,
      provider: a.provider,
      outcome:
        a.state === "accepted"
          ? "accepted"
          : a.state === "terminated" || a.state === "fenced"
            ? "terminated"
            : a.state === "unknown"
              ? "unknown"
              : "running",
      attempt: a,
    })),
  };
}

export type Group = "live" | "waiting" | "finished" | "notStarted";
export function groupOf(task: Task, history: History | undefined): Group {
  if (["blocked", "paused"].includes(task.status)) return "waiting";
  if (
    ["running", "awaiting_verification"].includes(task.status) ||
    history?.live
  )
    return "live";
  if (["verified", "failed"].includes(task.status) || history)
    return "finished";
  return "notStarted";
}

export interface Transition {
  from: MachineState;
  to: MachineState;
  count: number;
}

/** Aggregates visits [0, upto] into transitions and per-state totals. */
export function aggregate(visits: Visit[], upto: number) {
  const shown = visits.slice(0, upto + 1);
  const transitions = new Map<string, Transition>();
  const totals = new Map<
    MachineState,
    { seconds: number | null; visits: number }
  >();
  shown.forEach((v, i) => {
    const total = totals.get(v.state) ?? { seconds: null, visits: 0 };
    if (v.seconds !== null) total.seconds = (total.seconds ?? 0) + v.seconds;
    total.visits += 1;
    totals.set(v.state, total);
    const next = shown[i + 1];
    if (!next) return;
    const key = `${v.state}>${next.state}`;
    const tr = transitions.get(key) ?? {
      from: v.state,
      to: next.state,
      count: 0,
    };
    tr.count += 1;
    transitions.set(key, tr);
  });
  return { transitions, totals };
}

export function duration(seconds: number | null) {
  if (seconds === null) return "—";
  const s = Math.round(seconds);
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}m ${String(s % 60).padStart(2, "0")}s`;
  return `${Math.floor(m / 60)}h ${String(m % 60).padStart(2, "0")}m`;
}
