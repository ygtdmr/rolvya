import { ReadError } from "./client";
export interface BudgetProposal {
  expectedVersion: number;
  currency: string;
  previous: string;
  total: string;
  confirm: true;
}
/** One stage of the shared exact-action ceremony for proposal kind `P`. */
export type ActionCommand<P> =
  | { stage: "prepare"; proposal: P }
  | {
      stage: "password";
      proposal: P;
      action: string;
      password: string;
      totp: string | null;
    }
  | {
      stage: "email";
      proposal: P;
      action: string;
      kind: "otp" | "magic_link";
    }
  | {
      stage: "email_confirm";
      proposal: P;
      action: string;
      challenge: string;
      kind: "otp" | "magic_link";
      secret: string;
      totp: string | null;
    }
  | { stage: "execute"; proposal: P; action: string };
export type BudgetCommand = ActionCommand<BudgetProposal>;
export type ActionReceipt =
  | {
      state: "pending" | "held" | "revoked";
      action: string;
      password: boolean;
      email: boolean;
      totp: boolean;
      proofExpiresAt: number | null;
      serverNow: number;
    }
  | { state: "email_pending"; action: string; challenge: string }
  | {
      state: "committed";
      action: string;
      financialSequence: number | null;
      activationSequence?: number;
    };
export type BudgetReceipt = ActionReceipt;
export class BudgetFailure extends Error {
  constructor(readonly status: number) {
    super("Budget operation was not confirmed");
  }
}
export function parseBudgetReceipt(
  value: Record<string, unknown>,
): BudgetReceipt {
  return parseActionReceipt(value, "budget");
}
/** A committed budget carries a financial event; a committed plan activation
 * carries an activation receipt and no financial effect; a committed restore
 * release, repository consent or model decision carries neither. */
export function parseActionReceipt(
  value: Record<string, unknown>,
  kind: "budget" | "plan" | "restore" | "repository" | "model",
): ActionReceipt {
  const hex = (v: unknown) => typeof v === "string" && /^[a-f0-9]{32}$/.test(v);
  const integer = (v: unknown) => Number.isSafeInteger(v) && Number(v) >= 0;
  const positive = (v: unknown) => integer(v) && Number(v) > 0;
  if (value.schema !== 1 || !hex(value.action)) throw new ReadError("invalid");
  if (
    value.state === "committed" &&
    (kind === "budget"
      ? positive(value.financialSequence) &&
        value.activationSequence === undefined
      : value.financialSequence === null &&
        (kind === "plan"
          ? positive(value.activationSequence)
          : value.activationSequence === undefined))
  )
    return value as unknown as ActionReceipt;
  if (value.state === "email_pending" && hex(value.challenge))
    return value as unknown as BudgetReceipt;
  if (
    ["pending", "held", "revoked"].includes(String(value.state)) &&
    ["password", "email", "totp"].every(
      (key) => typeof value[key] === "boolean",
    ) &&
    integer(value.serverNow) &&
    (value.proofExpiresAt === null || integer(value.proofExpiresAt)) &&
    !(value.password && value.email)
  )
    return value as unknown as ActionReceipt;
  throw new ReadError("invalid");
}
