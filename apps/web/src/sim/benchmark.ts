import type { Task } from "../api/model";

/**
 * Development measurement only (`npm run measure`): `?nodes=200|1000|5000`
 * replaces the plan with a synthetic chain of that many tasks, so the panel's
 * graph rendering can be timed at scale. Any other value changes nothing.
 */
export function benchmarkTasks(search: string): Task[] | null {
  const n = Number(new URLSearchParams(search).get("nodes"));
  if (![200, 1000, 5000].includes(n)) return null;
  return Array.from({ length: n }, (_, i) => ({
    id: `T_${i}`,
    title: `Benchmark task ${i}`,
    kind: "leaf",
    parent: null,
    dependencies: i >= 100 ? [`T_${i - 100}`] : [],
    status: i % 3 === 0 ? "verified" : "planned",
    model: "Synthetic benchmark model",
    effort: "medium",
    mode: "api",
    scope: ["src/"],
    criteria: ["Deterministic fixture"],
    blockers: [],
  }));
}

// Read once when the demo source loads, before the router rewrites the
// address: it drops unknown search parameters, so later reads would miss it.
// Marked pure so the production build, which never uses the simulation,
// drops it.
const atLaunch = /* @__PURE__ */ readAtLaunch();
function readAtLaunch(): Task[] | null {
  return typeof location === "undefined"
    ? null
    : benchmarkTasks(location.search);
}
/** The benchmark chosen by the URL the page was opened with, if any. */
export function launchBenchmark(): Task[] | null {
  return atLaunch;
}
