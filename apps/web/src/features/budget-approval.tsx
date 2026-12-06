import { useState } from "react";
import type { BudgetProposal } from "../api/budget";
import type { Snapshot } from "../api/model";
import { humanSession } from "../auth/session";
import { Button, Checkbox, TextField } from "../ui/controls";
import { ApprovalPreview } from "../ui/patterns";
import { ExactActionSteps, useExactAction } from "./exact-action";

/** Presentation of one exact action. No optimistic ledger writes or automatic mutation retries. */
export function BudgetApproval({
  snapshot,
  onRefresh,
  active = true,
}: {
  snapshot: Snapshot;
  onRefresh: () => void;
  active?: boolean;
}) {
  const finance = snapshot.finance!;
  const [total, setTotal] = useState("");
  const [confirmed, setConfirmed] = useState(false);
  const [proposal, setProposal] = useState<BudgetProposal | null>(null);
  const allowed =
    active &&
    !__DEMO__ &&
    snapshot.provenance === "controller" &&
    snapshot.role === "owner" &&
    snapshot.capabilities.budgetIncrease === true;
  const action = useExactAction<BudgetProposal>({
    allowed,
    send: (command) => humanSession.budget(snapshot.project.id, command),
    onCommitted: onRefresh,
    committedMessage:
      "Ceiling increase committed. Refreshing the authoritative ledger; no worker was launched.",
    deniedMessage:
      "The operation was denied or its versions changed. Refresh the ledger before preparing a new proposal.",
  });
  const { receipt, busy, uncertain, message, run } = action;
  const stale =
    proposal !== null &&
    (proposal.expectedVersion !== finance.version ||
      proposal.previous !== finance.ceiling ||
      proposal.currency !== finance.currency);
  const valid =
    /^(0|[1-9][0-9]{0,18})$/.test(total) &&
    BigInt(total) > BigInt(finance.ceiling) &&
    BigInt(total) <= 9223372036854775807n;
  return (
    <div className="rv-section-stack" data-ui="budget-approval">
      {!active && (
        <p role="status">
          Revalidating current project authority. Approval commands are paused
          and resume when the snapshot is current; nothing was submitted.
        </p>
      )}
      <p className="rv-note">
        This increases the total approved ceiling only. Existing holds and
        unknown external liabilities remain. Dispatch and admission require
        separate controller authorization.
      </p>
      {!proposal ? (
        <>
          <TextField
            label="New total ceiling · integer minor units"
            inputMode="numeric"
            value={total}
            maxLength={19}
            onChange={(e) => {
              setTotal(e.target.value);
              setConfirmed(false);
            }}
            error={
              total && !valid
                ? "Enter an integer total greater than the current ceiling, within signed 64-bit bounds."
                : undefined
            }
          />
          <ApprovalPreview
            finance={finance}
            actor={humanSession.getSnapshot().session?.user}
            project={snapshot.project.id}
            total={total}
          />
          <Checkbox
            label="I confirm this exact project, currency, new total and budget revision."
            checked={confirmed}
            onChange={(e) => setConfirmed(e.target.checked)}
            disabled={!valid || !allowed}
          />
          <Button
            variant="primary"
            loading={busy}
            disabled={!allowed || !valid || !confirmed || uncertain}
            onClick={() => {
              const exact: BudgetProposal = {
                expectedVersion: finance.version,
                currency: finance.currency,
                previous: finance.ceiling,
                total,
                confirm: true,
              };
              setProposal(exact);
              void run({ stage: "prepare", proposal: exact });
            }}
          >
            Prepare exact approval
          </Button>
        </>
      ) : (
        <>
          <ApprovalPreview
            finance={{
              ...finance,
              version: proposal.expectedVersion,
              ceiling: proposal.previous,
            }}
            actor={humanSession.getSnapshot().session?.user}
            project={snapshot.project.id}
            total={proposal.total}
          />
          {stale && receipt?.state !== "committed" && (
            <p role="alert">
              The financial revision changed. This preview cannot authorize a
              different ceiling. Close and refresh before creating a fresh
              proposal.
            </p>
          )}
          <ExactActionSteps
            action={action}
            proposal={proposal}
            allowed={allowed}
            stale={stale}
            commitLabel="Commit exact ceiling increase"
            heldVerb="an increase"
          />
        </>
      )}
      {message && <p role={uncertain ? "alert" : "status"}>{message}</p>}
      {/* A revalidation pause is announced above; it is not a missing permission (#92). */}
      {!allowed && active && (
        <p className="rv-note">
          This is a read-only preview. A current authenticated Owner and the
          trusted browser command adapter are required.
        </p>
      )}
    </div>
  );
}
