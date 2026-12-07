import type { Activity, Task } from "../api/model";
import { hex, iso, omit, rng } from "./random";
import type {
  SimAttempt,
  SimNotification,
  SimPlanVersion,
  SimProject,
  SimState,
} from "./state";

const PROVIDERS = [
  "AWS Fargate · simulated",
  "AWS Fargate · simulated",
  "Cloud Run Jobs · simulated",
];
const FAILURES = [
  "acceptance test `contract_roundtrip` failed",
  "candidate changed files outside the declared scope",
  "type check failed in the isolated verifier",
  "model output was incomplete; no candidate commit",
];
const MAX_ATTEMPTS = 3;

export function nextId(state: SimState, prefix: string) {
  state.seq += 1;
  return `${prefix}_${state.seq.toString(36)}`;
}

export function log(
  state: SimState,
  project: SimProject,
  kind: Activity["kind"],
  title: string,
  detail: string,
  task: string | null = null,
) {
  project.activity.unshift({
    id: nextId(state, "evt"),
    sequence: state.seq,
    task,
    at: iso(state.now),
    kind,
    title,
    detail,
  });
  if (project.activity.length > 400) project.activity.length = 400;
  project.revision += 1;
}

export function notify(
  state: SimState,
  n: Omit<SimNotification, "id" | "at" | "read">,
) {
  state.notifications.unshift({
    ...n,
    id: nextId(state, "ntf"),
    at: state.now,
    read: false,
  });
  if (state.notifications.length > 100) state.notifications.length = 100;
}

export const headroom = (p: SimProject) =>
  p.finance.ceiling -
  p.finance.settled -
  p.finance.reserved -
  p.finance.provisional;

const activePlan = (p: SimProject): SimPlanVersion | undefined =>
  p.active
    ? p.plans.find(
        (v) => v.planId === p.active!.planId && v.version === p.active!.version,
      )
    : undefined;

const def = (p: SimProject, id: string) =>
  activePlan(p)?.tasks.find((t) => t.id === id);

/** Starts the runtime of an activated plan. Groups never receive a worker. */
export function activate(
  state: SimState,
  p: SimProject,
  version: SimPlanVersion,
) {
  version.activated = true;
  p.active = { planId: version.planId, version: version.version };
  p.tasks = version.tasks.map((d): Task => ({
    ...omit(d, ["cost", "duration"]),
    status: "planned",
    blockers: [],
  }));
  p.attempts = [];
  p.results = [];
  p.complete = false;
  log(
    state,
    p,
    "security",
    `Plan v${version.version} activated`,
    `${p.tasks.filter((t) => t.kind === "leaf").length} executable tasks frozen. No task can be added after activation.`,
  );
  refresh(state, p);
}

/** Readiness: a leaf waits for its own and its group's dependencies. */
function waiting(p: SimProject, task: Task): string[] {
  const parent = task.parent ? p.tasks.find((t) => t.id === task.parent) : null;
  const deps = [...task.dependencies, ...(parent?.dependencies ?? [])];
  return deps.filter(
    (d) => p.tasks.find((t) => t.id === d)?.status !== "verified",
  );
}

function refresh(state: SimState, p: SimProject) {
  for (const task of p.tasks) {
    if (task.kind !== "leaf") continue;
    if (!["planned", "ready", "blocked"].includes(task.status)) continue;
    const open = waiting(p, task);
    const failed = open.filter(
      (d) => p.tasks.find((t) => t.id === d)?.status === "failed",
    );
    // Waiting for dependencies is normal planning; only a failed
    // prerequisite is a block that needs attention.
    task.status = failed.length ? "blocked" : open.length ? "planned" : "ready";
    task.blockers = failed.length
      ? [`Blocked: prerequisite ${failed.join(", ")} failed verification.`]
      : open.length
        ? [
            `Waits for accepted ${open.join(", ")}. Process exit alone never satisfies a dependency.`,
          ]
        : [];
  }
  for (const group of p.tasks) {
    if (group.kind !== "group") continue;
    const kids = p.tasks.filter((t) => t.parent === group.id);
    const before = group.status;
    if (kids.every((k) => k.status === "verified")) {
      group.status = "verified";
      group.blockers = [];
      if (before !== "verified")
        log(
          state,
          p,
          "verification",
          `Group ${group.id} accepted`,
          "Every required child was independently accepted, then the group acceptance passed.",
          group.id,
        );
    } else if (kids.some((k) => k.status === "failed")) {
      group.status = "blocked";
      group.blockers = [
        "A required child failed; the group cannot be accepted yet.",
      ];
    } else if (
      kids.some((k) => k.status !== "planned" && k.status !== "blocked")
    ) {
      group.status = "awaiting_verification";
      group.blockers = [
        `Waiting for ${kids
          .filter((k) => k.status !== "verified")
          .map((k) => k.id)
          .join(", ")}. A group never receives a worker.`,
      ];
    } else group.status = "planned";
  }
  if (
    !p.complete &&
    p.tasks.length > 0 &&
    p.tasks.every((t) => t.status === "verified")
  ) {
    p.complete = true;
    log(
      state,
      p,
      "verification",
      "Plan complete",
      "Every required task and group is independently accepted. Review the results and close the project.",
    );
    notify(state, {
      project: p.id,
      title: `${p.name}: plan complete`,
      detail: "All tasks were independently verified.",
      tone: "ok",
    });
  }
}

function category(cost: number) {
  const ai = Math.round(cost * 0.64);
  const compute = Math.round(cost * 0.27);
  const storage = Math.round(cost * 0.05);
  return { ai, compute, storage, transfer: cost - ai - compute - storage };
}
function move(
  p: SimProject,
  cost: number,
  from: "reserved" | "provisional" | null,
  to: "reserved" | "provisional" | "settled" | null,
) {
  const parts = category(cost);
  for (const [k, v] of Object.entries(parts) as [
    keyof typeof parts,
    number,
  ][]) {
    if (from) p.finance.categories[k][from] -= v;
    if (to) p.finance.categories[k][to] += v;
  }
  if (from) p.finance[from] -= cost;
  if (to) p.finance[to] += cost;
}

function admit(state: SimState, p: SimProject) {
  if (p.finance.paused || p.closed) return;
  const random = rng(state);
  const running = p.attempts.filter((a) =>
    ["admitted", "running", "awaiting_verification", "unknown"].includes(
      a.state,
    ),
  ).length;
  let slots = p.capacity - running;
  for (const task of p.tasks) {
    if (slots <= 0) break;
    if (task.kind !== "leaf" || task.status !== "ready") continue;
    const d = def(p, task.id);
    if (!d) continue;
    // ADR 0010: an attempt starts only with its full exposure pre-reserved.
    if (headroom(p) < d.cost) {
      p.finance.paused = true;
      log(
        state,
        p,
        "financial",
        "New admission paused: budget headroom is insufficient",
        `Task ${task.id} needs ${(d.cost / 100).toFixed(2)} ${p.finance.currency} reserved. Running attempts keep their reservations; completed work is preserved.`,
        task.id,
      );
      notify(state, {
        project: p.id,
        title: `${p.name}: approval needed`,
        detail:
          "New billable work is paused until the Owner raises the ceiling.",
        tone: "risk",
      });
      return;
    }
    const epoch = p.attempts.filter((a) => a.task === task.id).length + 1;
    const roll = random();
    const outcome: SimAttempt["outcome"] =
      epoch >= MAX_ATTEMPTS
        ? "pass"
        : roll < 0.11
          ? "fail"
          : roll < 0.15
            ? "lost"
            : "pass";
    const duration = d.duration * (0.75 + random() * 0.5);
    const worker = `worker-${hex(state.seq * 7919, 4)}`;
    const attempt: SimAttempt = {
      id: `${task.id}-a${epoch}`,
      task: task.id,
      epoch,
      worker,
      provider: PROVIDERS[Math.floor(random() * PROVIDERS.length)]!,
      connection: task.model?.startsWith("openai")
        ? "conn_openai"
        : "conn_anthropic",
      state: "running",
      admitted: iso(state.now),
      started: iso(state.now),
      ended: null,
      phase: "Admitted · exposure reserved",
      logsAvailable: true,
      leaseUntil: state.now + 60000,
      observedAt: state.now,
      steps: [
        {
          label: "Admitted · exposure reserved",
          at: iso(state.now),
          complete: true,
        },
        { label: "Worker authenticated", at: "", complete: false },
        {
          label: "Workspace prepared from the remote ref",
          at: "",
          complete: false,
        },
        { label: "Candidate submitted", at: "", complete: false },
        { label: "Independent verification", at: "", complete: false },
      ],
      logs: [
        `${iso(state.now)} admitted on ${worker}; ${(d.cost / 100).toFixed(2)} ${p.finance.currency} reserved`,
      ],
      startedAt: state.now,
      finishAt: state.now + duration,
      verifyAt: null,
      outcome,
      cost: d.cost,
      reason: null,
    };
    move(p, d.cost, null, "reserved");
    p.attempts.unshift(attempt);
    task.status = "running";
    slots -= 1;
    log(
      state,
      p,
      "execution",
      `Attempt ${attempt.id} admitted`,
      `${attempt.provider} · ${task.model ?? "model"} · effort ${task.effort ?? "default"}`,
      task.id,
    );
  }
}

function progress(state: SimState, p: SimProject) {
  const random = rng(state);
  for (const a of p.attempts) {
    const task = p.tasks.find((t) => t.id === a.task);
    if (!task) continue;
    if (a.state === "running") {
      a.observedAt = state.now;
      a.leaseUntil = state.now + 60000;
      const f = (state.now - a.startedAt) / (a.finishAt - a.startedAt);
      const done = [0, 0.12, 0.3, 1].filter((x) => f >= x).length;
      for (let i = 1; i < Math.min(done, 4); i++) {
        const s = a.steps[i]!;
        if (!s.complete) {
          s.complete = true;
          s.at = iso(state.now);
          a.phase = s.label;
          a.logs.push(`${iso(state.now)} ${s.label.toLowerCase()}`);
        }
      }
      if (a.outcome === "lost" && f > 0.55) {
        a.state = "unknown";
        a.phase = "Heartbeat lost · lease fencing";
        a.logs.push(
          `${iso(state.now)} heartbeat lost; lease fenced, provider stop requested`,
        );
        p.finance.unknownLiabilities += 1;
        task.status = "unknown";
        p.timers.push({ at: state.now + 14000, kind: "reconcile", ref: a.id });
        log(
          state,
          p,
          "execution",
          `Heartbeat lost for ${a.id}`,
          "The lease was fenced and a provider stop requested. Cost and remote Git state are reconciled before any retry.",
          task.id,
        );
        continue;
      }
      if (f >= 1) {
        a.state = "awaiting_verification";
        a.phase = "Candidate awaits independent verification";
        a.steps[3]!.complete = true;
        a.steps[3]!.at = iso(state.now);
        a.verifyAt = state.now + 5000 + random() * 7000;
        task.status = "awaiting_verification";
        log(
          state,
          p,
          "execution",
          `Candidate submitted by ${a.id}`,
          "A worker exit is not success: the candidate now goes to an isolated verifier.",
          task.id,
        );
      }
    } else if (
      a.state === "awaiting_verification" &&
      a.verifyAt !== null &&
      state.now >= a.verifyAt
    ) {
      const actual = Math.round(a.cost * (0.55 + random() * 0.45));
      move(p, a.cost, "reserved", null);
      move(p, actual, null, "provisional");
      p.timers.push({
        at: state.now + 16000 + random() * 12000,
        kind: `settle:${actual}`,
        ref: a.id,
      });
      a.ended = iso(state.now);
      a.steps[4]!.at = iso(state.now);
      const sha = hex(state.seq * 104729 + a.epoch, 64);
      if (a.outcome === "pass") {
        a.state = "accepted";
        a.phase = "Independently accepted";
        a.steps[4]!.complete = true;
        task.status = "verified";
        const result = {
          id: `res_${a.id}`,
          task: task.id,
          attempt: a.id,
          accepted: true,
          verification: "passed" as const,
          tests: task.criteria.slice(0, 2).map((c) =>
            c
              .split(":")[0]!
              .toLowerCase()
              .replace(/[^a-z0-9]+/g, "_")
              .slice(0, 40),
          ),
          sha256: sha,
          ref: `rolvya/${task.id.toLowerCase()}-a${a.epoch}`,
          published: false,
          at: iso(state.now),
          epoch: a.epoch,
          publicationState: "prepared" as const,
          acceptance: "Independent verifier",
          fingerprint: sha,
        };
        p.results.unshift(result);
        p.timers.push({
          at: state.now + 6000,
          kind: "publish",
          ref: result.id,
        });
        log(
          state,
          p,
          "verification",
          `${task.id} independently accepted`,
          `Acceptance tests passed in an isolated verifier. Measured cost ${(actual / 100).toFixed(2)} ${p.finance.currency}, provisional until the provider bill settles.`,
          task.id,
        );
      } else {
        a.state = "terminated";
        a.reason = FAILURES[Math.floor(random() * FAILURES.length)]!;
        a.phase = `Verification rejected: ${a.reason}`;
        task.status = "failed";
        task.blockers = [`Attempt ${a.epoch} rejected: ${a.reason}.`];
        p.results.unshift({
          id: `res_${a.id}`,
          task: task.id,
          attempt: a.id,
          accepted: false,
          verification: "failed",
          tests: [],
          sha256: sha,
          ref: null,
          published: false,
          at: iso(state.now),
          epoch: a.epoch,
          publicationState: "blocked",
          acceptance: null,
        });
        log(
          state,
          p,
          "verification",
          `${task.id} rejected by the verifier`,
          `${a.reason}. Dependent tasks stay blocked; sibling results remain available.`,
          task.id,
        );
        if (a.epoch < MAX_ATTEMPTS)
          p.timers.push({ at: state.now + 9000, kind: "retry", ref: task.id });
        else
          notify(state, {
            project: p.id,
            title: `${p.name}: ${task.id} needs a decision`,
            detail: `Three attempts failed. Retry or pause the task.`,
            tone: "critical",
          });
      }
    }
  }
}

function timers(state: SimState, p: SimProject) {
  const due = p.timers.filter((t) => t.at <= state.now);
  if (!due.length) return;
  p.timers = p.timers.filter((t) => t.at > state.now);
  for (const t of due) {
    if (t.kind.startsWith("settle:")) {
      const amount = Number(t.kind.slice(7));
      move(p, amount, "provisional", "settled");
      log(
        state,
        p,
        "financial",
        `Provider charge settled for ${t.ref}`,
        `${(amount / 100).toFixed(2)} ${p.finance.currency} moved from provisional to settled.`,
      );
    } else if (t.kind === "publish") {
      const r = p.results.find((x) => x.id === t.ref);
      if (r && r.accepted) {
        r.published = true;
        r.publicationState = "published";
        log(
          state,
          p,
          "publication",
          `Published ${r.ref}`,
          "The trusted Git publisher pushed the accepted candidate to an isolated ref and opened a simulated pull request. No protected branch was written.",
          r.task,
        );
      }
    } else if (t.kind === "retry") {
      const task = p.tasks.find((x) => x.id === t.ref);
      if (task && task.status === "failed") {
        task.status = "ready";
        task.blockers = [];
        log(
          state,
          p,
          "execution",
          `${task.id} reassigned`,
          "The orchestrator retries the same task as a new attempt on another permitted worker. No task node was added.",
          task.id,
        );
      }
    } else if (t.kind === "reconcile") {
      const a = p.attempts.find((x) => x.id === t.ref);
      const task = a && p.tasks.find((x) => x.id === a.task);
      if (a && task) {
        a.state = "fenced";
        a.ended = iso(state.now);
        a.phase = "Fenced · cost and Git reconciled";
        const actual = Math.round(a.cost * 0.4);
        move(p, a.cost, "reserved", null);
        move(p, actual, null, "settled");
        p.finance.unknownLiabilities = Math.max(
          0,
          p.finance.unknownLiabilities - 1,
        );
        task.status = "ready";
        task.blockers = [];
        log(
          state,
          p,
          "execution",
          `${a.id} reconciled`,
          `Provider reported the worker stopped; ${(actual / 100).toFixed(2)} ${p.finance.currency} settled and no remote ref was written. ${task.id} is ready for a new attempt.`,
          task.id,
        );
      }
    }
  }
}

/** Advances one project by the simulated clock already applied to state. */
export function tickProject(state: SimState, p: SimProject) {
  if (!p.active) return;
  timers(state, p);
  progress(state, p);
  refresh(state, p);
  admit(state, p);
}

export function tick(state: SimState, dt: number) {
  state.now += dt;
  for (const p of state.projects) tickProject(state, p);
}

/** Runs the world forward in fixed steps, for seeding a lived-in history. */
export function fastForward(state: SimState, ms: number, step = 1000) {
  for (let t = 0; t < ms; t += step) tick(state, step);
}
