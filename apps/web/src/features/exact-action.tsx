import {
  useEffect,
  useRef,
  useState,
  type FormEvent,
  type ReactNode,
} from "react";
import {
  BudgetFailure,
  type ActionCommand,
  type ActionReceipt,
} from "../api/budget";
import { Button } from "../components/ui/button";
import { Notice } from "../components/ui/notice";
import { Field as TextField } from "../components/ui/field";
import { useT } from "../i18n/locale";

/**
 * The one shared exact-action ceremony: prepare → fresh proof → commit, with
 * lost-acknowledgement inspection. No optimistic writes and no automatic
 * mutation retries. Used by the budget increase and the plan activation.
 */
export interface ExactAction<P> {
  receipt: ActionReceipt | null;
  busy: boolean;
  uncertain: boolean;
  message: string;
  remaining: number;
  /** A fresh, unexpired proof is attached to the pending action. */
  proof: boolean;
  run: (command: ActionCommand<P> | { status: string }) => Promise<void>;
  /** The person pressed a command while commands were paused; nothing was sent. */
  refused: boolean;
  /** Records such a press and returns true while commands are paused. */
  refuse: () => boolean;
  clearRefusal: () => void;
}
export function useExactAction<P>({
  allowed,
  paused = false,
  send,
  onCommitted,
  committedMessage,
  deniedMessage,
}: {
  /** The person has the authority this action needs. */
  allowed: boolean;
  /** Authority is being revalidated: say so instead of sending a command. */
  paused?: boolean;
  send: (
    command: ActionCommand<P> | { status: string },
  ) => Promise<ActionReceipt>;
  onCommitted: (receipt: ActionReceipt) => void;
  committedMessage: string;
  deniedMessage: string;
}): ExactAction<P> {
  const t = useT();
  const [receipt, setReceipt] = useState<ActionReceipt | null>(null);
  const [message, setMessage] = useState("");
  const [busy, setBusy] = useState(false);
  const [uncertain, setUncertain] = useState(false);
  const [remaining, setRemaining] = useState(0);
  const [refused, setRefused] = useState(false);
  const inFlight = useRef(false);
  const deadline = useRef(0);
  const mounted = useRef(true);
  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
    };
  }, []);
  useEffect(() => {
    if (
      !receipt ||
      !("proofExpiresAt" in receipt) ||
      receipt.proofExpiresAt === null
    )
      return;
    deadline.current =
      performance.now() +
      Math.max(0, receipt.proofExpiresAt - receipt.serverNow) * 1000;
    const update = () =>
      setRemaining(
        Math.max(0, Math.ceil((deadline.current - performance.now()) / 1000)),
      );
    update();
    const timer = setInterval(update, 1000);
    return () => clearInterval(timer);
  }, [receipt]);
  const refuse = () => {
    if (paused) setRefused(true);
    return paused;
  };
  const run = async (command: ActionCommand<P> | { status: string }) => {
    if (inFlight.current || !allowed || refuse()) return;
    inFlight.current = true;
    setRefused(false);
    setBusy(true);
    setMessage("");
    try {
      const next = await send(command);
      if (!mounted.current) return;
      setReceipt(next);
      setUncertain(false);
      if (next.state === "committed") {
        setMessage(committedMessage);
        onCommitted(next);
      }
    } catch (error) {
      if (!mounted.current) return;
      if (error instanceof BudgetFailure && error.status < 500) {
        setMessage(error.status === 422 ? t("exact.denied") : deniedMessage);
      } else {
        setUncertain(true);
        setMessage(t("exact.lost"));
      }
    } finally {
      inFlight.current = false;
      if (mounted.current) setBusy(false);
    }
  };
  return {
    receipt,
    busy,
    uncertain,
    message,
    remaining,
    proof: receipt?.state === "pending" && receipt.proofExpiresAt !== null,
    run,
    refused,
    refuse,
    clearRefusal: () => setRefused(false),
  };
}

/** Proof, commit and recovery steps for an already prepared exact proposal. */
export function ExactActionSteps<P>({
  action,
  proposal,
  allowed,
  paused = false,
  stale,
  commitLabel,
  heldVerb,
}: {
  action: ExactAction<P>;
  proposal: P;
  allowed: boolean;
  /**
   * Commands are paused for a moment. The buttons look and announce as
   * disabled but still receive the press, so it can be answered: a natively
   * disabled button would drop it silently (#92).
   */
  paused?: boolean;
  /** The authoritative state changed: this proposal can no longer authorize. */
  stale: boolean;
  commitLabel: string;
  heldVerb: string;
}): ReactNode {
  const t = useT();
  const { receipt, busy, uncertain, proof, remaining, run, refuse } = action;
  const [emailKind, setEmailKind] = useState<"otp" | "magic_link">(
    "magic_link",
  );
  const submitProof = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (refuse()) return;
    const form = event.currentTarget;
    const data = new FormData(form);
    form.reset();
    if (!receipt || receipt.state !== "pending" || stale || uncertain) return;
    void run({
      stage: "password",
      action: receipt.action,
      proposal,
      password: String(data.get("password") ?? ""),
      totp: receipt.totp ? String(data.get("totp") ?? "") : null,
    });
  };
  return (
    <>
      {receipt?.state === "pending" && !proof && !stale && !uncertain && (
        <>
          {receipt.password ? (
            <form className="grid gap-3" onSubmit={submitProof}>
              <TextField
                label={t("exact.password")}
                reveal
                name="password"
                autoComplete="current-password"
                required
                maxLength={1024}
              />
              {receipt.totp && (
                <TextField
                  label={t("exact.totp")}
                  name="totp"
                  inputMode="numeric"
                  autoComplete="one-time-code"
                  pattern="[0-9]{6}"
                  required
                  maxLength={6}
                />
              )}
              <Button
                type="submit"
                loading={busy}
                disabled={!allowed}
                aria-disabled={paused}
                variant="primary"
              >
                {t("exact.verify")}
              </Button>
            </form>
          ) : receipt.email ? (
            <div className="grid gap-3">
              <p className="text-sm text-muted">{t("exact.emailOnly")}</p>
              <Button
                loading={busy}
                disabled={!allowed}
                aria-disabled={paused}
                onClick={() => {
                  setEmailKind("magic_link");
                  void run({
                    stage: "email",
                    proposal,
                    action: receipt.action,
                    kind: "magic_link",
                  });
                }}
              >
                {t("exact.sendLink")}
              </Button>
              <Button
                loading={busy}
                disabled={!allowed}
                aria-disabled={paused}
                variant="ghost"
                onClick={() => {
                  setEmailKind("otp");
                  void run({
                    stage: "email",
                    proposal,
                    action: receipt.action,
                    kind: "otp",
                  });
                }}
              >
                {t("exact.sendCode")}
              </Button>
            </div>
          ) : (
            <Notice tone="wait" role="status">
              {t("exact.noMethod")}
            </Notice>
          )}
        </>
      )}
      {receipt?.state === "email_pending" && !stale && !uncertain && (
        <form
          className="grid gap-3"
          onSubmit={(e) => {
            e.preventDefault();
            if (refuse()) return;
            const form = e.currentTarget,
              data = new FormData(form);
            form.reset();
            void run({
              stage: "email_confirm",
              proposal,
              action: receipt.action,
              challenge: receipt.challenge,
              kind: emailKind,
              secret: String(data.get("secret") ?? ""),
              totp: String(data.get("totp") ?? "") || null,
            });
          }}
        >
          <TextField
            label={t(
              emailKind === "otp" ? "exact.emailCode" : "exact.emailToken",
            )}
            name="secret"
            autoComplete="off"
            reveal
            required
            maxLength={128}
          />
          <TextField
            label={t("exact.totpOptional")}
            name="totp"
            inputMode="numeric"
            autoComplete="one-time-code"
            maxLength={6}
          />
          <Button
            type="submit"
            loading={busy}
            disabled={!allowed}
            aria-disabled={paused}
          >
            {t("exact.confirmProof")}
          </Button>
        </form>
      )}
      {proof && !stale && (
        <>
          <Notice tone={remaining > 0 ? "ok" : "wait"} role="status">
            {remaining > 0
              ? t("exact.proofLeft", { s: remaining })
              : t("exact.proofExpired")}
          </Notice>
          <Button
            variant="primary"
            loading={busy}
            disabled={remaining === 0 || uncertain || !allowed}
            aria-disabled={paused}
            onClick={() => {
              if (receipt)
                void run({
                  stage: "execute",
                  proposal,
                  action: receipt.action,
                });
            }}
          >
            {commitLabel}
          </Button>
        </>
      )}
      {receipt && ["held", "revoked"].includes(receipt.state) && (
        <Notice tone="fail" role="alert">
          {t(receipt.state === "held" ? "exact.held" : "exact.revoked", {
            what: heldVerb,
          })}
        </Notice>
      )}
      {uncertain && receipt && (
        <Button
          loading={busy}
          disabled={!allowed}
          aria-disabled={paused}
          onClick={() => void run({ status: receipt.action })}
        >
          {t("exact.inspect")}
        </Button>
      )}
      {!receipt && !busy && (
        <Button
          disabled={!allowed}
          aria-disabled={paused}
          onClick={() => void run({ stage: "prepare", proposal })}
        >
          {t("exact.recover")}
        </Button>
      )}
    </>
  );
}
