import { ReadError } from "./client";

export const RESTORE_CHECKS = ["work", "cloud", "spending", "github"] as const;
export type RestoreCheck = (typeof RESTORE_CHECKS)[number];

/** The exact state the Owner reviewed and confirms (ADR 0056). */
export interface RestoreProposal {
  restore: string;
  evidence: string;
  confirm: true;
}
export interface RestoreHold {
  restore: string;
  evidence: string;
  /** Unix seconds; `backupAt` is null when the backup did not record its start. */
  restores: { backupAt: number | null; restoredAt: number }[];
  checks: { name: RestoreCheck; total: number; open: number }[];
  blocked: boolean;
}

const digest = (v: unknown): v is string =>
  typeof v === "string" && /^[a-f0-9]{64}$/.test(v);
const count = (v: unknown): v is number =>
  Number.isSafeInteger(v) && Number(v) >= 0;
const record = (v: unknown): Record<string, unknown> => {
  if (!v || typeof v !== "object" || Array.isArray(v))
    throw new ReadError("invalid");
  return v as Record<string, unknown>;
};

/** `null` when nothing holds the project. Never guesses a missing check. */
export function parseRestoreHold(
  value: Record<string, unknown>,
): RestoreHold | null {
  if (value.schema !== 1 || value.hold === undefined)
    throw new ReadError("invalid");
  if (value.hold === null) return null;
  const h = record(value.hold);
  if (
    !digest(h.restore) ||
    !digest(h.evidence) ||
    !Array.isArray(h.restores) ||
    h.restores.length === 0 ||
    !Array.isArray(h.checks) ||
    h.checks.length !== RESTORE_CHECKS.length
  )
    throw new ReadError("invalid");
  const restores = h.restores.map((raw) => {
    const { backupAt, restoredAt } = record(raw);
    if (!(backupAt === null || count(backupAt)) || !count(restoredAt))
      throw new ReadError("invalid");
    return { backupAt, restoredAt };
  });
  const checks = h.checks.map((raw, i) => {
    const { name, total, open } = record(raw);
    if (
      name !== RESTORE_CHECKS[i] ||
      !count(total) ||
      !count(open) ||
      open > total
    )
      throw new ReadError("invalid");
    return { name: RESTORE_CHECKS[i]!, total, open };
  });
  if (h.blocked !== checks.some((c) => c.open > 0))
    throw new ReadError("invalid");
  return {
    restore: h.restore,
    evidence: h.evidence,
    restores,
    checks,
    blocked: h.blocked,
  };
}
