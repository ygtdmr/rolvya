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
