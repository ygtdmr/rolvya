import { ReadError } from "./client";
import type { Task } from "./model";

/** The exact frozen revision the Owner reviewed (RC-03). */
export interface PlanProposal {
  planId: string;
  version: number;
  fingerprint: string;
  confirm: true;
}
export interface PlanCosts {
  currency: string;
  aiApi: string;
  compute: string;
  storage: string;
  transfer: string;
  total: string;
}
export interface PlanReview {
  planning: "closed" | "synthetic";
  planId: string;
  version: number;
  fingerprint: string;
  state: "draft" | "active";
  /** Only the head draft can be activated. */
  head: boolean;
  /** The Owner's recorded goal for this version, if any. */
  goal: string | null;
  tasks: Task[];
  optimistic: PlanCosts;
  expected: PlanCosts;
  pessimistic: PlanCosts;
  budget: { version: number; currency: string; ceiling: string } | null;
}
export interface PlanDraftReceipt {
  planId: string;
  version: number;
  fingerprint: string;
  tasks: number;
}

const MAX_TASKS = 10000;
const minor = (v: unknown) =>
  typeof v === "string" && /^(0|[1-9][0-9]{0,18})$/.test(v);
const text = (v: unknown, max: number) =>
  typeof v === "string" && v.length > 0 && v.length <= max;
const id = (v: unknown) =>
  typeof v === "string" && /^[A-Za-z0-9][A-Za-z0-9._-]{0,127}$/.test(v);
const fingerprint = (v: unknown) =>
  typeof v === "string" && /^[a-f0-9]{64}$/.test(v);
const version = (v: unknown) => Number.isSafeInteger(v) && Number(v) > 0;

function costs(v: unknown): PlanCosts {
  if (!v || typeof v !== "object") throw new ReadError("invalid");
  const c = v as Record<string, unknown>;
  if (
    !text(c.currency, 3) ||
    !["aiApi", "compute", "storage", "transfer", "total"].every((k) =>
      minor(c[k]),
    )
  )
    throw new ReadError("invalid");
  return c as unknown as PlanCosts;
}

/** Validates the controller's review projection; never infers missing fields. */
export function parsePlanReview(value: Record<string, unknown>): PlanReview {
  if (
    value.schema !== 1 ||
    !["closed", "synthetic"].includes(String(value.planning)) ||
    !id(value.planId) ||
    !version(value.version) ||
    !fingerprint(value.fingerprint) ||
    !["draft", "active"].includes(String(value.state)) ||
    typeof value.head !== "boolean" ||
    !(value.goal === null || text(value.goal, 1024)) ||
    !Array.isArray(value.tasks) ||
    value.tasks.length === 0 ||
    value.tasks.length > MAX_TASKS
  )
    throw new ReadError("invalid");
  const tasks: Task[] = value.tasks.map((raw: unknown) => {
    if (!raw || typeof raw !== "object") throw new ReadError("invalid");
    const t = raw as Record<string, unknown>;
    const leaf = t.kind === "executable_leaf";
    if (
      !id(t.id) ||
      !(leaf || t.kind === "group") ||
      !(t.parent === null || id(t.parent)) ||
      !Array.isArray(t.dependencies) ||
      !t.dependencies.every(id) ||
      !text(t.goal, 4096) ||
      !Array.isArray(t.acceptanceCriteria) ||
      !t.acceptanceCriteria.every((c) => text(c, 4096)) ||
      (leaf &&
        (!text(t.model, 256) ||
          !["api_key", "cli_session"].includes(String(t.accessMode)) ||
          !minor(t.expectedTotal)))
    )
      throw new ReadError("invalid");
    return {
      id: t.id as string,
      title: t.goal as string,
      kind: leaf ? "leaf" : "group",
      parent: t.parent as string | null,
      dependencies: t.dependencies as string[],
      status: "planned",
      model: leaf ? (t.model as string) : null,
      effort: leaf ? String(t.effort) : null,
      mode: leaf ? (t.accessMode === "api_key" ? "api" : "cli") : null,
      scope: [],
      criteria: t.acceptanceCriteria as string[],
      blockers: [],
    };
  });
  const ids = new Set(tasks.map((t) => t.id));
  if (
    ids.size !== tasks.length ||
    tasks.some(
      (t) =>
        (t.parent !== null && !ids.has(t.parent)) ||
        t.dependencies.some((d) => !ids.has(d)),
    )
  )
    throw new ReadError("invalid");
  const budget = value.budget;
  if (
    budget !== null &&
    (!budget ||
      typeof budget !== "object" ||
      !version((budget as Record<string, unknown>).version) ||
      !text((budget as Record<string, unknown>).currency, 3) ||
      !minor((budget as Record<string, unknown>).ceiling))
  )
    throw new ReadError("invalid");
  return {
    planning: value.planning as PlanReview["planning"],
    planId: value.planId as string,
    version: value.version as number,
    fingerprint: value.fingerprint as string,
    state: value.state as PlanReview["state"],
    head: value.head as boolean,
    goal: value.goal as string | null,
    tasks,
    optimistic: costs(value.optimistic),
    expected: costs(value.expected),
    pessimistic: costs(value.pessimistic),
    budget: budget as PlanReview["budget"],
  };
}

export function parsePlanDraft(
  value: Record<string, unknown>,
): PlanDraftReceipt {
  if (
    value.schema !== 1 ||
    value.state !== "draft" ||
    !id(value.planId) ||
    !version(value.version) ||
    !fingerprint(value.fingerprint) ||
    !Number.isSafeInteger(value.tasks) ||
    Number(value.tasks) < 1
  )
    throw new ReadError("invalid");
  return value as unknown as PlanDraftReceipt;
}

/** RC-10: one Owner plan request in a project and its recorded goal. */
export interface PlanConversation {
  planId: string;
  version: number;
  fingerprint: string;
  state: "draft" | "active";
  head: boolean;
  goal: string | null;
  createdAt: string | null;
  archived: boolean;
}
export interface PlanConversations {
  canDraft: boolean;
  /** Why a new plan cannot be requested now. */
  blocked: "active_plan" | "other_plan" | null;
  conversations: PlanConversation[];
  truncated: boolean;
}

const MAX_CONVERSATIONS = 200;
const instant = (v: unknown) =>
  typeof v === "string" &&
  /^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z$/.test(v);

/** Validates the controller's conversation list; never infers missing fields. */
export function parsePlanConversations(
  value: Record<string, unknown>,
): PlanConversations {
  const blocked = value.blocked;
  if (
    value.schema !== 1 ||
    typeof value.canDraft !== "boolean" ||
    !(
      blocked === null ||
      blocked === "active_plan" ||
      blocked === "other_plan"
    ) ||
    value.canDraft !== (blocked === null) ||
    typeof value.truncated !== "boolean" ||
    !Array.isArray(value.conversations) ||
    value.conversations.length > MAX_CONVERSATIONS
  )
    throw new ReadError("invalid");
  const seen = new Set<string>();
  const conversations = value.conversations.map((raw: unknown) => {
    if (!raw || typeof raw !== "object") throw new ReadError("invalid");
    const c = raw as Record<string, unknown>;
    const key = `${String(c.planId)}/${String(c.version)}`;
    if (
      !id(c.planId) ||
      !version(c.version) ||
      !fingerprint(c.fingerprint) ||
      !["draft", "active"].includes(String(c.state)) ||
      typeof c.head !== "boolean" ||
      !(c.goal === null || text(c.goal, 1024)) ||
      !(c.createdAt === null || instant(c.createdAt)) ||
      typeof c.archived !== "boolean" ||
      seen.has(key)
    )
      throw new ReadError("invalid");
    seen.add(key);
    return {
      planId: c.planId as string,
      version: c.version as number,
      fingerprint: c.fingerprint as string,
      state: c.state as PlanConversation["state"],
      head: c.head as boolean,
      goal: c.goal as string | null,
      createdAt: c.createdAt as string | null,
      archived: c.archived as boolean,
    };
  });
  if (
    conversations.filter((c) => c.head).length > 1 ||
    conversations.filter((c) => c.state === "active").length > 1
  )
    throw new ReadError("invalid");
  return {
    canDraft: value.canDraft as boolean,
    blocked: blocked as PlanConversations["blocked"],
    conversations,
    truncated: value.truncated as boolean,
  };
}
