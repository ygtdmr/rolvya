import { useId, useState } from "react";
import { LockKeyhole } from "lucide-react";
import type {
  ActionCommand,
  ActionReceipt,
  BudgetProposal,
} from "../../api/budget";
import type { Finance, Snapshot } from "../../api/model";
import { humanSession } from "../../auth/session";
import { ExactActionSteps, useExactAction } from "../../features/exact-action";
import {
  numberLocale,
  useLang,
  useT,
  type MessageKey,
} from "../../i18n/locale";
import { Dialog, DialogContent } from "../../components/ui/dialog";
import { Button } from "../../components/ui/button";
import { Notice } from "../../components/ui/notice";
import { cn } from "../../lib/cn";
import { big, exponent, MAX, parseMajor, toMajorText, useMoney } from "./money";

type Send = (
  command: ActionCommand<BudgetProposal> | { status: string },
) => Promise<ActionReceipt>;

/**
 * Why the ceiling increase cannot start here, or null when it can. The role
 * comes first: it is the reason a person can act on.
 */
export function approvalBlock(
  snapshot: Snapshot,
  demo: boolean,
): MessageKey | null {
  if (snapshot.role !== "owner") return "costs.off.role";
  if (snapshot.capabilities.budgetIncrease !== true)
    return "costs.off.capability";
  // The demo build's simulated controller accepts the exact ceremony.
  if (demo || (snapshot.provenance !== "controller" && !__DEMO__))
    return "costs.off.demo";
  return null;
}

const STEPS = [
  "costs.step.proposed",
  "costs.step.verified",
  "costs.step.committed",
] as const;

/**
 * The exact Owner ceiling increase: exact new total, impact checks, fresh
 * step-up proof, then commit. Closing the dialog never approves anything;
 * it stays mounted with the page so a prepared action is not lost.
 */
export function ApprovalDialog(props: {
  snapshot: Snapshot;
  finance: Finance;
  /** Commands are allowed only while the snapshot is current. */
  active: boolean;
  demo?: boolean;
  send?: Send;
  onRefresh: () => void;
  open: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const t = useT();
  const lang = useLang();
  const fieldId = useId();
  const helpId = useId();
  const { snapshot, finance } = props;
  const money = useMoney(finance.currency);
  const digits = exponent(finance.currency);
  const [proposed, setProposed] = useState("");
  const [confirmed, setConfirmed] = useState(false);
  const [proposal, setProposal] = useState<BudgetProposal | null>(null);
  const owner = snapshot.role === "owner";
  const blocked = approvalBlock(snapshot, props.demo ?? false);
  const allowed = blocked === null;
  const paused = !props.active;
  const action = useExactAction<BudgetProposal>({
    allowed,
    paused,
    send:
      props.send ??
      ((command) => humanSession.budget(snapshot.project.id, command)),
    onCommitted: props.onRefresh,
    committedMessage: t("costs.committed"),
    deniedMessage: t("costs.denied"),
  });
  const { receipt, busy, uncertain, message, run, proof } = action;
  const total = parseMajor(proposed, digits);
  const ceiling = BigInt(finance.ceiling);
  const valid = total !== null && total > ceiling && total <= MAX;
  const committed = receipt?.state === "committed";
  const stale =
    proposal !== null &&
    (proposal.expectedVersion !== finance.version ||
      proposal.previous !== finance.ceiling ||
      proposal.currency !== finance.currency);
  const forecasts = finance.forecasts;
  const picks = forecasts
    ? [
        {
          key: "costs.pick.expected" as const,
          value: BigInt(forecasts.expected),
        },
        {
          key: "costs.pick.pessimistic" as const,
          value: BigInt(forecasts.pessimistic),
        },
      ].filter((p) => p.value > ceiling)
    : [];
  const used =
    (big(finance.settled) ?? 0n) +
    (big(finance.reserved) ?? 0n) +
    (big(finance.provisional) ?? 0n);
  const after = valid ? total - used : null;
  const step = committed ? 3 : proof ? 2 : proposal ? 1 : 0;
  const shown = proposal ? BigInt(proposal.total) : total;
  const symbol =
    new Intl.NumberFormat(numberLocale(lang), {
      style: "currency",
      currency: finance.currency,
    })
      .formatToParts(0)
      .find((p) => p.type === "currency")?.value ?? finance.currency;
  const reset = () => {
    action.clearRefusal();
    setProposal(null);
    setConfirmed(false);
    setProposed("");
  };
  // A request in flight must finish in view: its outcome decides what to do.
  const close = (open: boolean) => {
    if (open || busy) return;
    action.clearRefusal();
    if (!proposal) reset();
    props.onOpenChange(false);
  };
  const exact: [MessageKey, string][] = [
    ["costs.exact.current", money(proposal ? proposal.previous : ceiling)],
    [
      "costs.exact.new",
      shown !== null && (proposal || valid) ? money(shown) : "—",
    ],
    ["costs.after", after === null ? "—" : money(after)],
    [
      "costs.exact.version",
      String(proposal ? proposal.expectedVersion : finance.version),
    ],
    [
      "costs.unknown",
      t("costs.exact.liabilities", { n: finance.unknownLiabilities }),
    ],
    [
      "costs.exact.actor",
      humanSession.getSnapshot().session?.user ?? t("costs.exact.noActor"),
    ],
  ];
  return (
    <Dialog open={props.open} onOpenChange={close}>
      <DialogContent
        title={t("costs.request.title")}
        description={t("costs.scope")}
        className="w-[min(36rem,calc(100vw-2rem))]"
        data-ui="budget-approval"
      >
        <div className="grid gap-5">
          {/* The hidden copy reserves the pause notice's height. Without it the
              buttons would move under the pointer when a pause starts or ends. */}
          <div className="grid *:[grid-area:1/1]">
            <div aria-hidden className="invisible">
              <Notice tone="wait">{t("costs.revalidating")}</Notice>
            </div>
            {paused ? (
              <Notice tone="wait" role="status">
                {t("costs.revalidating")}
              </Notice>
            ) : (
              <Notice tone="ok">{t("status.bar.live")}</Notice>
            )}
          </div>
          <ol
            aria-label={t("costs.lifecycle")}
            className="flex flex-wrap gap-2"
          >
            {STEPS.map((s, i) => (
              <li
                key={s}
                aria-current={i === step ? "step" : undefined}
                data-state={i < step ? "done" : i === step ? "current" : "next"}
                className={cn(
                  "flex items-center gap-2 rounded-pill border px-3 py-1 text-xs",
                  i < step &&
                    "border-transparent bg-tone-ok-soft text-tone-ok-text",
                  i === step && "border-ink text-ink",
                  i > step && "border-line text-muted",
                )}
              >
                <span
                  aria-hidden
                  className="size-1.5 rounded-full bg-current"
                />
                {t(s)}
              </li>
            ))}
          </ol>
          {!proposal && (
            <div className="grid gap-2">
              <label htmlFor={fieldId} className="text-sm font-medium">
                {t("costs.field.label")}
              </label>
              <div
                data-invalid={!!proposed && !valid}
                className="flex h-12 items-center gap-2 rounded-control border border-line bg-raised px-4 focus-within:border-focus data-[invalid=true]:border-tone-critical"
              >
                <span aria-hidden className="text-muted">
                  {symbol}
                </span>
                <input
                  id={fieldId}
                  inputMode={digits ? "decimal" : "numeric"}
                  autoComplete="off"
                  value={proposed}
                  disabled={!owner}
                  aria-describedby={helpId}
                  aria-invalid={!!proposed && !valid}
                  onChange={(e) => {
                    setProposed(e.target.value);
                    setConfirmed(false);
                  }}
                  className="min-w-0 flex-1 bg-transparent font-mono tabular-nums outline-none focus-visible:shadow-none"
                />
                <span className="text-sm text-muted">{finance.currency}</span>
              </div>
              <p id={helpId} className="text-sm text-muted">
                {valid
                  ? t("costs.field.help", {
                      prev: money(ceiling),
                      delta: money(total - ceiling),
                    })
                  : t("costs.field.invalid", { prev: money(ceiling) })}
              </p>
              {picks.length > 0 && owner && (
                <div className="flex flex-wrap gap-2">
                  {picks.map((p) => (
                    <Button
                      key={p.key}
                      size="sm"
                      variant="secondary"
                      aria-pressed={total === p.value}
                      onClick={() => {
                        setProposed(toMajorText(p.value, digits));
                        setConfirmed(false);
                      }}
                    >
                      {t(p.key)} <strong>{money(p.value)}</strong>
                    </Button>
                  ))}
                </div>
              )}
            </div>
          )}
          <dl
            data-ui="approval-preview"
            className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-2 rounded-control bg-raised p-4 text-sm"
          >
            <dt className="text-muted">{t("costs.exact.project")}</dt>
            <dd>
              <code className="font-mono">{snapshot.project.id}</code>
            </dd>
            {exact.map(([k, v]) => (
              <div key={k} className="contents">
                <dt className="text-muted">{t(k)}</dt>
                <dd className="tabular-nums">{v}</dd>
              </div>
            ))}
          </dl>
          {stale && !committed && (
            <Notice tone="fail" role="alert">
              {t("costs.stale")}
            </Notice>
          )}
          {proposal ? (
            <div className="grid gap-3">
              <ExactActionSteps
                action={action}
                proposal={proposal}
                allowed={allowed}
                paused={paused}
                stale={stale}
                commitLabel={t("costs.commit")}
                heldVerb={t("costs.heldVerb")}
              />
              {(committed ||
                stale ||
                receipt?.state === "held" ||
                receipt?.state === "revoked") && (
                <Button variant="secondary" onClick={reset}>
                  {t("costs.newProposal")}
                </Button>
              )}
            </div>
          ) : (
            owner && (
              <label className="flex items-start gap-3 text-sm">
                <input
                  type="checkbox"
                  className="mt-0.5 size-4 accent-ink"
                  checked={confirmed}
                  disabled={!valid || !allowed}
                  onChange={(e) => setConfirmed(e.target.checked)}
                />
                <span>{t("costs.confirm")}</span>
              </label>
            )
          )}
          {message && (
            <Notice
              tone={uncertain ? "fail" : committed ? "ok" : "info"}
              role={uncertain ? "alert" : "status"}
            >
              {message}
            </Notice>
          )}
          {action.refused && (
            <Notice tone="wait" role="status">
              {t("exact.paused")}
            </Notice>
          )}
          {blocked && props.active && (
            <p className="text-sm text-muted">{t(blocked)}</p>
          )}
          <div className="flex flex-wrap justify-end gap-2">
            <Button
              variant="ghost"
              disabled={busy}
              onClick={() => close(false)}
            >
              {t("costs.cancel")}
            </Button>
            {!proposal && owner && (
              <Button
                variant="primary"
                disabled={!allowed || !valid || !confirmed || uncertain}
                aria-disabled={paused}
                loading={busy}
                onClick={() => {
                  if (total === null || action.refuse()) return;
                  const next: BudgetProposal = {
                    expectedVersion: finance.version,
                    currency: finance.currency,
                    previous: finance.ceiling,
                    total: total.toString(),
                    confirm: true,
                  };
                  setProposal(next);
                  void run({ stage: "prepare", proposal: next });
                }}
              >
                <LockKeyhole aria-hidden className="size-4" />
                {t("costs.approve")}
              </Button>
            )}
          </div>
        </div>
      </DialogContent>
    </Dialog>
  );
}
