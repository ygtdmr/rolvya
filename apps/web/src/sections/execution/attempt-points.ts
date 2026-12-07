import type { Attempt, Snapshot, Task, TaskStatus } from "../../api/model";
import type { DotStripPoint } from "../../components/charts/dot-strip";
import type { Tone } from "../../components/ui/tone";
import { sectionPath } from "../../app/route";

/** Attempt state to tone: stopped or lost, waiting, running, accepted. */
export function attemptTone(state: Attempt["state"]): Tone {
  switch (state) {
    case "unknown":
    case "fenced":
    case "terminated":
      return "critical";
    case "blocked":
    case "awaiting_verification":
      return "risk";
    case "running":
    case "admitted":
      return "primary";
    case "accepted":
      return "ok";
    default:
      return "neutral";
  }
}

/** One dot per started attempt; the value is elapsed minutes. */
export function attemptPoints(
  snapshot: Snapshot,
  now: number,
): DotStripPoint[] {
  return snapshot.attempts.flatMap((a) => {
    if (!a.started) return [];
    const start = Date.parse(a.started);
    const end = a.ended ? Date.parse(a.ended) : now;
    if (!Number.isFinite(start) || !Number.isFinite(end)) return [];
    return [
      {
        id: a.id,
        value: Math.max(0, Math.round((end - start) / 60_000)),
        tone: attemptTone(a.state),
        label: a.state,
        to: sectionPath("execution", snapshot.project.id, a.task),
      },
    ];
  });
}

export interface TaskRow {
  id: string;
  title: string;
  kind: Task["kind"];
  status: TaskStatus;
  model: string | null;
  effort: string | null;
  attempts: number;
  issue: string | null;
}

const RANK: Partial<Record<TaskStatus, number>> = {
  blocked: 0,
  failed: 1,
  running: 2,
  verified: 4,
};

/** Executable tasks, most in need of attention first. */
export function taskRows(snapshot: Snapshot): TaskRow[] {
  return snapshot.tasks
    .filter((x) => x.kind === "leaf")
    .map((task) => {
      const attempts = snapshot.attempts.filter((a) => a.task === task.id);
      const last = attempts.at(-1);
      return {
        id: task.id,
        title: task.title,
        kind: task.kind,
        status: task.status,
        model: task.model,
        effort: task.effort,
        attempts: attempts.length,
        issue: task.blockers[0] ?? (last?.phase || null),
      };
    })
    .sort(
      (a, b) =>
        (RANK[a.status] ?? 3) - (RANK[b.status] ?? 3) ||
        a.title.localeCompare(b.title),
    );
}
