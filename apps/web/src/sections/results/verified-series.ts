import type { Result } from "../../api/model";
import type { StepPoint } from "../../components/charts/step-line";

/** Cumulative count of results whose checks passed, per UTC day. */
export function verifiedSeries(results: Result[]): StepPoint[] {
  const days = new Map<number, number>();
  for (const r of results) {
    if (r.verification !== "passed") continue;
    const at = Date.parse(r.at);
    if (!Number.isFinite(at)) continue;
    const day = Math.floor(at / 86_400_000) * 86_400_000;
    days.set(day, (days.get(day) ?? 0) + 1);
  }
  let total = 0;
  return [...days.entries()]
    .sort(([a], [b]) => a - b)
    .map(([day, n]) => ({ x: new Date(day), y: (total += n) }));
}
