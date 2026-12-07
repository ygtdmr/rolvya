import { activate, fastForward, log } from "./engine";
import { planFor } from "./planner";
import { hash, hex } from "./random";
import {
  DEMO_EMAIL,
  DEMO_PASSWORD,
  type SimConnection,
  type SimFinance,
  type SimPlanVersion,
  type SimProject,
  type SimState,
} from "./state";

function finance(ceiling: number): SimFinance {
  const cat = () => ({ settled: 0, reserved: 0, provisional: 0 });
  return {
    currency: "USD",
    version: 1,
    ceiling,
    settled: 0,
    reserved: 0,
    provisional: 0,
    unknownLiabilities: 0,
    paused: false,
    categories: { ai: cat(), compute: cat(), storage: cat(), transfer: cat() },
    approvals: [],
  };
}

export function planVersion(
  goal: string,
  version: number,
  createdAt: number,
  mode: "api" | "cli" = "api",
): SimPlanVersion {
  return {
    planId: "main",
    version,
    fingerprint: hex(hash(goal) + version * 977, 64),
    goal,
    createdAt,
    archived: false,
    deleted: false,
    activated: false,
    tasks: planFor(goal, version, mode),
  };
}

function project(
  id: string,
  workspace: string,
  name: string,
  goal: string,
  repository: string,
  ceiling: number,
  now: number,
  members: SimProject["members"],
): SimProject {
  return {
    id,
    workspace,
    name,
    goal,
    repository,
    createdAt: now,
    members,
    mode: "api",
    capacity: 4,
    plans: [],
    active: null,
    tasks: [],
    attempts: [],
    results: [],
    activity: [],
    finance: finance(ceiling),
    timers: [],
    complete: false,
    closed: false,
    revision: 1,
  };
}

const connection = (
  workspace: string,
  c: Omit<SimConnection, "workspace" | "version" | "operational">,
): SimConnection => ({ ...c, workspace, version: 1, operational: true });

/** A lived-in world: two workspaces, four projects in different states. */
export function seed(): SimState {
  const start = Date.now() - 4 * 60000;
  const me = "usr_owner";
  const state: SimState = {
    v: 1,
    seed: 20261207,
    now: start,
    seq: 100,
    speed: 1,
    me,
    signedIn: false,
    assurance: "primary",
    signedInAt: 0,
    users: [
      {
        id: me,
        name: "Demo Owner",
        email: DEMO_EMAIL,
        password: DEMO_PASSWORD,
        totp: false,
      },
      {
        id: "usr_ada",
        name: "Ada Kaya",
        email: "ada@rolvya.demo",
        password: "x",
        totp: true,
      },
      {
        id: "usr_mert",
        name: "Mert Demir",
        email: "mert@rolvya.demo",
        password: "x",
        totp: false,
      },
      {
        id: "usr_lena",
        name: "Lena Fischer",
        email: "lena@northwind.demo",
        password: "x",
        totp: true,
      },
    ],
    workspaces: [
      {
        id: "ws_labs",
        name: "Rolvya Labs",
        createdAt: start - 30 * 86400000,
        members: [
          { user: me, role: "admin", since: start - 30 * 86400000 },
          { user: "usr_ada", role: "member", since: start - 20 * 86400000 },
          { user: "usr_mert", role: "member", since: start - 6 * 86400000 },
        ],
        invitations: [
          {
            id: "inv_1",
            email: "new.engineer@rolvya.demo",
            role: "member",
            at: start - 3600000,
            by: me,
          },
        ],
        audit: [
          {
            id: "aud_1",
            at: start - 30 * 86400000,
            actor: me,
            title: "Workspace created",
          },
          {
            id: "aud_2",
            at: start - 20 * 86400000,
            actor: me,
            title: "Ada Kaya joined as member",
          },
        ],
      },
      {
        id: "ws_northwind",
        name: "Northwind client",
        createdAt: start - 12 * 86400000,
        members: [
          { user: "usr_lena", role: "admin", since: start - 12 * 86400000 },
          { user: me, role: "member", since: start - 10 * 86400000 },
        ],
        invitations: [],
        audit: [
          {
            id: "aud_3",
            at: start - 12 * 86400000,
            actor: "usr_lena",
            title: "Workspace created",
          },
        ],
      },
    ],
    currentWorkspace: "ws_labs",
    projects: [],
    connections: [
      connection("ws_labs", {
        id: "conn_github",
        provider: "github",
        label: "GitHub App installation",
        account: "rolvya-labs (org)",
        mode: "repository",
        status: "recorded_verified",
        scope: "3 repositories · contents, pull requests",
        reason:
          "Installation token minted per publication; workers never receive it.",
        verifiedUntil: start + 30 * 86400000,
      }),
      connection("ws_labs", {
        id: "conn_anthropic",
        provider: "anthropic",
        label: "Anthropic API",
        account: "labs-team key",
        mode: "api",
        status: "recorded_verified",
        scope: "Messages API",
        reason: "Authorized API key stored encrypted by the Secret Broker.",
        models: ["anthropic/claude · simulated"],
        verifiedUntil: start + 14 * 86400000,
      }),
      connection("ws_labs", {
        id: "conn_openai",
        provider: "openai",
        label: "OpenAI API",
        account: "labs project key",
        mode: "api",
        status: "recorded_verified",
        scope: "Responses API",
        reason: "Authorized API key stored encrypted by the Secret Broker.",
        models: ["openai/gpt · simulated"],
        verifiedUntil: start + 9 * 86400000,
      }),
      connection("ws_labs", {
        id: "conn_aws",
        provider: "aws",
        label: "AWS ECS Fargate",
        account: "eu-central-1 · 1234…7890",
        mode: "infrastructure",
        status: "recorded_verified",
        scope: "Run and stop tasks in the worker cluster",
        reason: "Short-lived role session; network isolated worker subnet.",
        verifiedUntil: start + 7 * 86400000,
      }),
      connection("ws_labs", {
        id: "conn_old",
        provider: "other",
        label: "Legacy CI token",
        account: "ci-bot",
        mode: "repository",
        status: "expired",
        scope: "Read-only",
        reason: "Expired. Verify again or revoke it.",
        verifiedUntil: start - 86400000,
      }),
      connection("ws_northwind", {
        id: "conn_nw_github",
        provider: "github",
        label: "GitHub App installation",
        account: "northwind (org)",
        mode: "repository",
        status: "recorded_verified",
        scope: "1 repository",
        reason: "Installation token minted per publication.",
        verifiedUntil: start + 20 * 86400000,
      }),
      connection("ws_northwind", {
        id: "conn_nw_aws",
        provider: "aws",
        label: "AWS ECS Fargate",
        account: "us-east-1 · 5555…0001",
        mode: "infrastructure",
        status: "recorded_verified",
        scope: "Worker cluster",
        reason: "Short-lived role session.",
        verifiedUntil: start + 20 * 86400000,
      }),
    ],
    notifications: [],
    sessions: [
      {
        id: "ses_1",
        device: "This browser",
        location: "Current session",
        at: start,
        current: true,
      },
      {
        id: "ses_2",
        device: "Firefox on Linux",
        location: "Berlin, DE (approximate)",
        at: start - 2 * 86400000,
        current: false,
      },
      {
        id: "ses_3",
        device: "Safari on iPhone",
        location: "İstanbul, TR (approximate)",
        at: start - 5 * 86400000,
        current: false,
      },
    ],
    actions: [],
  };

  const owners = [
    { user: me, role: "owner" as const },
    { user: "usr_ada", role: "editor" as const },
    { user: "usr_mert", role: "viewer" as const },
  ];
  const atlas = project(
    "prj_atlas",
    "ws_labs",
    "Atlas / developer platform",
    "Ship a dependable developer API with independently verified changes and bounded execution.",
    "rolvya-labs/atlas",
    1900,
    start,
    owners,
  );
  const relay = project(
    "prj_relay",
    "ws_labs",
    "Relay / event gateway",
    "Make event delivery explicit, attributable and resilient under partial failure.",
    "rolvya-labs/relay",
    9000,
    start,
    owners,
  );
  const nova = project(
    "prj_nova",
    "ws_labs",
    "Nova / onboarding",
    "",
    "rolvya-labs/nova",
    4000,
    start,
    owners,
  );
  const harbor = project(
    "prj_harbor",
    "ws_northwind",
    "Harbor / billing export",
    "Export invoices to the accounting system with exact reconciliation.",
    "northwind/harbor",
    12000,
    start,
    [
      { user: "usr_lena", role: "owner" },
      { user: me, role: "editor" },
    ],
  );
  state.projects.push(atlas, relay, nova, harbor);

  // Atlas: an active plan that has run for a while and will soon need approval.
  const v1 = planVersion(
    "A first, smaller plan for the developer API.",
    1,
    start - 40 * 60000,
  );
  v1.archived = true;
  const v2 = planVersion(atlas.goal, 2, start - 35 * 60000);
  atlas.plans.push(v1, v2);
  log(
    state,
    atlas,
    "security",
    "Project created",
    "Remote repository rolvya-labs/atlas attached through the GitHub App installation.",
  );
  activate(state, atlas, v2);
  atlas.finance.approvals.push({
    id: "apr_1",
    actor: me,
    previous: 0,
    total: 1900,
    version: 1,
    at: start - 60000,
  });

  // Harbor: running in another workspace, where the demo user is an editor.
  const h1 = planVersion(harbor.goal, 1, start - 30 * 60000);
  harbor.plans.push(h1);
  activate(state, harbor, h1);

  // Relay: a reviewed draft waiting for activation.
  relay.plans.push(planVersion(relay.goal, 1, start - 10 * 60000));
  log(
    state,
    relay,
    "security",
    "Project created",
    "Remote repository rolvya-labs/relay attached.",
  );

  // Nova: created, no plan requested yet.
  log(
    state,
    nova,
    "security",
    "Project created",
    "Remote repository rolvya-labs/nova attached. Request a plan to begin.",
  );

  fastForward(state, 3 * 60000, 1000);
  state.notifications.forEach((n) => (n.read = true));
  return state;
}
