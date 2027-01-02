import { ReadError } from "./client";

export const MODEL_STEPS = [
  "key",
  "connect",
  "check",
  "permit",
  "revoked",
] as const;
export type ModelStep = (typeof MODEL_STEPS)[number];
export const PERMIT_STATUSES = [
  "active",
  "expired",
  "cancelled",
  "replaced",
] as const;
export type PermitStatus = (typeof PERMIT_STATUSES)[number];

/** US cents for a million tokens, for prompts up to `inputLimit` tokens. */
export interface ModelPriceLine {
  provider: string;
  model: string;
  input: number;
  output: number;
  inputLimit: number;
}
export interface ModelPermit {
  id: string;
  status: PermitStatus;
  models: string[];
  /** US cents. `used` counts every call at the most it can cost. */
  amount: number;
  used: number;
  calls: number;
  /** Unix seconds. */
  expiresAt: number;
}
/** ADR 0059: the one model account that the controller host names. */
export interface ModelSetup {
  provider: string;
  account: string;
  models: string[];
  step: ModelStep;
  credentialVersion: number | null;
  connection: { id: string; checkedUntil: number | null } | null;
  prices: { checked: string; digest: string; lines: ModelPriceLine[] };
  limits: { amount: number; days: number };
  permit: ModelPermit | null;
}
/** The exact terms that the Owner proves with the password. */
export interface PermitProposal {
  terms: {
    connection: string;
    credentialVersion: number;
    models: string[];
    prices: string;
    amount: number;
    days: number;
  };
  confirm: true;
}

const record = (v: unknown): Record<string, unknown> => {
  if (!v || typeof v !== "object" || Array.isArray(v))
    throw new ReadError("invalid");
  return v as Record<string, unknown>;
};
const count = (v: unknown): v is number =>
  Number.isSafeInteger(v) && Number(v) >= 0;
const positive = (v: unknown): v is number => count(v) && v > 0;
const text = (v: unknown): v is string =>
  typeof v === "string" && v.length > 0 && v.length <= 128;
const names = (v: unknown): v is string[] =>
  Array.isArray(v) && v.length > 0 && v.length <= 8 && v.every(text);

function permit(raw: unknown): ModelPermit {
  const { id, status, models, amount, used, calls, expiresAt } = record(raw);
  if (
    typeof id !== "string" ||
    !/^[a-f0-9]{32}$/.test(id) ||
    !PERMIT_STATUSES.includes(status as PermitStatus) ||
    !names(models) ||
    !positive(amount) ||
    !count(used) ||
    used > amount ||
    !count(calls) ||
    !positive(expiresAt)
  )
    throw new ReadError("invalid");
  return {
    id,
    status: status as PermitStatus,
    models,
    amount,
    used,
    calls,
    expiresAt,
  };
}
/** `null` when this controller has no model account. */
export function parseModelSetup(
  value: Record<string, unknown>,
): ModelSetup | null {
  if (value.schema !== 1 || value.setup === undefined)
    throw new ReadError("invalid");
  if (value.setup === null) return null;
  const s = record(value.setup);
  const { provider, account, models, step, credentialVersion } = s;
  const prices = record(s.prices);
  const limits = record(s.limits);
  if (
    !text(provider) ||
    !text(account) ||
    !names(models) ||
    !MODEL_STEPS.includes(step as ModelStep) ||
    !(credentialVersion === null || positive(credentialVersion)) ||
    s.connection === undefined ||
    s.permit === undefined ||
    typeof prices.checked !== "string" ||
    !/^\d{4}-\d{2}-\d{2}$/.test(prices.checked) ||
    typeof prices.digest !== "string" ||
    !/^[a-f0-9]{64}$/.test(prices.digest) ||
    !Array.isArray(prices.lines) ||
    !positive(limits.amount) ||
    !positive(limits.days)
  )
    throw new ReadError("invalid");
  const lines = prices.lines.map((raw) => {
    const line = record(raw);
    if (
      !text(line.provider) ||
      !text(line.model) ||
      !positive(line.input) ||
      !positive(line.output) ||
      !positive(line.inputLimit)
    )
      throw new ReadError("invalid");
    return {
      provider: line.provider,
      model: line.model,
      input: line.input,
      output: line.output,
      inputLimit: line.inputLimit,
    };
  });
  // An Owner never approves a model whose price is not shown.
  if (!models.every((m) => lines.some((l) => l.model === m)))
    throw new ReadError("invalid");
  let connection: ModelSetup["connection"] = null;
  if (s.connection !== null) {
    const { id, checkedUntil } = record(s.connection);
    if (!text(id) || !(checkedUntil === null || positive(checkedUntil)))
      throw new ReadError("invalid");
    connection = { id, checkedUntil };
  }
  if (step === "permit" && (!connection || credentialVersion === null))
    throw new ReadError("invalid");
  return {
    provider,
    account,
    models,
    step: step as ModelStep,
    credentialVersion,
    connection,
    prices: { checked: prices.checked, digest: prices.digest, lines },
    limits: { amount: limits.amount, days: limits.days },
    permit: s.permit === null ? null : permit(s.permit),
  };
}
/** The one answer of a command that has no receipt. */
export function parseDone(
  value: Record<string, unknown>,
  state: "checked" | "cancelled",
): void {
  if (value.schema !== 1 || value.state !== state)
    throw new ReadError("invalid");
}
/** Exact cents of "2", "2.5" or "2,50"; `null` for anything else. */
export function cents(input: string): number | null {
  const m = /^(\d{1,5})(?:[.,](\d{1,2}))?$/.exec(input.trim());
  return m ? Number(m[1]) * 100 + Number((m[2] ?? "").padEnd(2, "0")) : null;
}
