import type { PlanTaskDef } from "./state";
import { hash, step } from "./random";

/** Work packages the simulated planning agent draws from, in delivery order. */
const PACKAGES: { group: string; leaves: string[] }[] = [
  {
    group: "Discovery and contracts",
    leaves: [
      "Map the current modules and their owners",
      "Write the interface contract and fixtures",
      "Agree acceptance tests for the contract",
    ],
  },
  {
    group: "Core implementation",
    leaves: [
      "Implement the domain model",
      "Add input validation and typed errors",
      "Implement the persistence layer",
      "Wire the request handlers",
    ],
  },
  {
    group: "Quality and safety",
    leaves: [
      "Add property and regression tests",
      "Review permissions and secret handling",
      "Add structured logs and metrics",
    ],
  },
  {
    group: "User-facing delivery",
    leaves: [
      "Build the main screens",
      "Add accessibility and keyboard support",
      "Write the user documentation",
    ],
  },
];
const MODELS = [
  { model: "anthropic/claude · simulated", effort: "high" },
  { model: "openai/gpt · simulated", effort: "medium" },
  { model: "anthropic/claude · simulated", effort: "bounded thinking" },
  { model: "openai/gpt · simulated", effort: "high" },
];

/**
 * The simulated main planning agent: a complete nested plan with groups,
 * executable leaves, explicit dependencies, acceptance criteria, model and
 * effort per task. Stable for the same goal and seed.
 */
export function planFor(goal: string, salt = 0, mode: "api" | "cli" = "api") {
  let s = hash(goal) ^ salt;
  const next = () => {
    const [v, n] = step(s);
    s = n;
    return v;
  };
  const groups = 2 + Math.floor(next() * 3);
  const chosen = PACKAGES.slice(0, groups);
  const tasks: PlanTaskDef[] = [];
  let previousGroup: string | null = null;
  chosen.forEach((pkg, gi) => {
    const gid = `G${gi + 1}`;
    const count = 2 + Math.floor(next() * (pkg.leaves.length - 1));
    const leaves = pkg.leaves.slice(0, count);
    tasks.push({
      id: gid,
      title: pkg.group,
      kind: "group",
      parent: null,
      dependencies: previousGroup && gi > 1 ? [previousGroup] : [],
      status: "planned",
      model: null,
      effort: null,
      mode: null,
      scope: [],
      criteria: [
        "Every required child independently accepted",
        "Group acceptance verified",
      ],
      blockers: [],
      cost: 0,
      duration: 0,
    });
    leaves.forEach((title, li) => {
      const m = MODELS[Math.floor(next() * MODELS.length)]!;
      const id = `${gid}-${li + 1}`;
      tasks.push({
        id,
        title,
        kind: "leaf",
        parent: gid,
        // The first leaf of a group gates the rest; later groups wait on G1.
        dependencies: [
          ...(li > 0 && next() < 0.55 ? [`${gid}-1`] : []),
          ...(gi === 1 && li === 0 ? ["G1"] : []),
        ],
        status: "planned",
        model: m.model,
        effort: m.effort,
        mode,
        scope: [`src/${gid.toLowerCase()}/`, `tests/${gid.toLowerCase()}/`],
        criteria: [
          `${title}: acceptance tests pass in an isolated verifier`,
          "No change outside the declared scope",
        ],
        blockers: [],
        cost: 90 + Math.floor(next() * 380),
        duration: 16000 + Math.floor(next() * 38000),
      });
    });
    previousGroup = gid;
  });
  const lastGroups = chosen.map((_, i) => `G${i + 1}`);
  tasks.push({
    id: "I",
    title: "Integrate and verify the whole goal",
    kind: "leaf",
    parent: null,
    dependencies: lastGroups,
    status: "planned",
    model: MODELS[0]!.model,
    effort: "high",
    mode,
    scope: ["tests/integration/"],
    criteria: [
      "End-to-end acceptance suite passes",
      "Every group accepted before integration starts",
    ],
    blockers: [],
    cost: 240 + Math.floor(next() * 200),
    duration: 30000 + Math.floor(next() * 20000),
  });
  return tasks;
}

/** Three cost scenarios across the four categories, from the leaf estimates. */
export function planCosts(tasks: PlanTaskDef[], currency: string) {
  const base = tasks.reduce((sum, t) => sum + t.cost, 0);
  const split = (total: number) => {
    const ai = Math.round(total * 0.62);
    const compute = Math.round(total * 0.27);
    const storage = Math.round(total * 0.06);
    const transfer = total - ai - compute - storage;
    return {
      currency,
      aiApi: String(ai),
      compute: String(compute),
      storage: String(storage),
      transfer: String(transfer),
      total: String(total),
    };
  };
  return {
    optimistic: split(Math.round(base * 0.8)),
    expected: split(Math.round(base * 1.15)),
    pessimistic: split(Math.round(base * 1.9)),
  };
}
