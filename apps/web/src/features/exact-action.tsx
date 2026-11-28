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
import { Button, TextField } from "../ui/controls";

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
}
export function useExactAction<P>({
  allowed,
  send,
  onCommitted,
  committedMessage,
  deniedMessage,
}: {
  allowed: boolean;
  send: (
    command: ActionCommand<P> | { status: string },
  ) => Promise<ActionReceipt>;
  onCommitted: (receipt: ActionReceipt) => void;
  committedMessage: string;
  deniedMessage: string;
}): ExactAction<P> {
  const [receipt, setReceipt] = useState<ActionReceipt | null>(null);
  const [message, setMessage] = useState("");
  const [busy, setBusy] = useState(false);
  const [uncertain, setUncertain] = useState(false);
  const [remaining, setRemaining] = useState(0);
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
  const run = async (command: ActionCommand<P> | { status: string }) => {
    if (inFlight.current || !allowed) return;
    inFlight.current = true;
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
        setMessage(
          error.status === 422
            ? "Fresh verification was denied. Check the current password and any required authenticator code."
            : deniedMessage,
        );
      } else {
        setUncertain(true);
        setMessage(
          "The response was lost or could not be verified. The effect is unconfirmed. Inspect its recorded status; do not repeat the approval.",
        );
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
  };
}

/** Proof, commit and recovery steps for an already prepared exact proposal. */
export function ExactActionSteps<P>({
  action,
  proposal,
  allowed,
  stale,
  commitLabel,
  heldVerb,
}: {
  action: ExactAction<P>;
  proposal: P;
  allowed: boolean;
  /** The authoritative state changed: this proposal can no longer authorize. */
  stale: boolean;
  commitLabel: string;
  heldVerb: string;
}): ReactNode {
  const { receipt, busy, uncertain, proof, remaining, run } = action;
  const [emailKind, setEmailKind] = useState<"otp" | "magic_link">(
    "magic_link",
  );
  const submitProof = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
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
            <form className="rv-section-stack" onSubmit={submitProof}>
              <TextField
                label="Current password · fresh Owner verification"
                name="password"
                type="password"
                autoComplete="current-password"
                required
                maxLength={1024}
              />
              {receipt.totp && (
                <TextField
                  label="Fresh authenticator code"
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
                variant="primary"
              >
                Verify this action
              </Button>
            </form>
          ) : receipt.email ? (
            <div className="rv-section-stack">
              <p>
                Your email-only account requires a newly delivered
                action-specific challenge.
              </p>
              <Button
                loading={busy}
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
                Send action confirmation
              </Button>
              <Button
                loading={busy}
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
                Use email code instead
              </Button>
            </div>
          ) : (
            <p role="status">
              No approved fresh verification method is operationally available.
              No approval has been granted.
            </p>
          )}
        </>
      )}
      {receipt?.state === "email_pending" && !stale && !uncertain && (
        <form
          className="rv-section-stack"
          onSubmit={(e) => {
            e.preventDefault();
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
            label={
              emailKind === "otp"
                ? "Action email code"
                : "Action confirmation token"
            }
            name="secret"
            autoComplete="off"
            type="password"
            required
            maxLength={128}
          />
          <TextField
            label="Authenticator code, if already enrolled"
            name="totp"
            inputMode="numeric"
            autoComplete="one-time-code"
            maxLength={6}
          />
          <Button type="submit" loading={busy} disabled={!allowed}>
            Confirm delivered proof
          </Button>
        </form>
      )}
      {proof && !stale && (
        <>
          <p role="status">
            Fresh action proof:{" "}
            {remaining > 0
              ? `${remaining} seconds remaining`
              : "expired; prepare a new action"}
            . Session renewal cannot extend this deadline.
          </p>
          <Button
            variant="primary"
            loading={busy}
            disabled={remaining === 0 || uncertain || !allowed}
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
        <p role="alert">
          This action is {receipt.state}. It cannot authorize {heldVerb}.
        </p>
      )}
      {uncertain && receipt && (
        <Button
          loading={busy}
          disabled={!allowed}
          onClick={() => void run({ status: receipt.action })}
        >
          Inspect recorded approval status
        </Button>
      )}
      {!receipt && !busy && (
        <Button
          disabled={!allowed}
          onClick={() => void run({ stage: "prepare", proposal })}
        >
          Recover prepared proposal
        </Button>
      )}
    </>
  );
}
