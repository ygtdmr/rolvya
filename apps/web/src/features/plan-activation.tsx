import { useCallback, useEffect, useState } from "react";
import { BudgetFailure } from "../api/budget";
import type { PlanCosts, PlanProposal, PlanReview } from "../api/plan";
import { humanSession } from "../auth/session";
import { TaskGraph } from "../graph/TaskGraph";
import { formatMoney, useLocale } from "../i18n/locale";
import { Button, Checkbox, Tabs, TextField } from "../ui/controls";
import {
  Badge,
  DataTable,
  EmptyState,
  Metric,
  PageHeader,
  Skeleton,
  Surface,
} from "../ui/data";
import { TaskTree } from "../ui/patterns";
import { ExactActionSteps, useExactAction } from "./exact-action";

type Load =
  | { phase: "loading" }
  | { phase: "none" }
  | { phase: "forbidden" }
  | { phase: "failed" }
  | { phase: "review"; review: PlanReview };

/**
 * RC-03: a bound project without an active plan. The Owner requests a frozen
 * draft from the installed planner, reviews it, and activates the exact
 * revision through the shared exact-action ceremony. Nothing here admits,
 * dispatches or spends; the activated plan is then read as an ordinary snapshot.
 */
export function PlanActivation({
  project,
  onActivated,
}: {
  project: string;
  onActivated: () => void;
}) {
  const [load, setLoad] = useState<Load>({ phase: "loading" });
  const reload = useCallback(async () => {
    try {
      const review = await humanSession.planReview(project);
      setLoad(review ? { phase: "review", review } : { phase: "none" });
    } catch (error) {
      setLoad(
        error instanceof BudgetFailure && error.status === 403
          ? { phase: "forbidden" }
          : { phase: "failed" },
      );
    }
  }, [project]);
  useEffect(() => {
    setLoad({ phase: "loading" });
    void reload();
  }, [reload]);
  if (load.phase === "loading") return <Skeleton />;
  return (
    <div className="rv-section-stack" data-ui="plan-activation">
      <PageHeader
        section="01 / Project control"
        title={project}
        description="One frozen plan, reviewed and activated by an Owner before any task can run."
        actions={
          load.phase === "review" ? (
            <Badge icon="lock" tone="accent">
              Plan v{load.review.version} · {load.review.state}
            </Badge>
          ) : undefined
        }
      />
      {load.phase === "forbidden" ? (
        <EmptyState title="Awaiting Owner plan activation">
          This project has no active plan. Only a current Owner can request,
          review and activate one. No draft details are shown to other roles.
        </EmptyState>
      ) : load.phase === "failed" ? (
        <EmptyState
          title="Plan review unavailable"
          action={<Button onClick={() => void reload()}>Retry</Button>}
        >
          The controller did not confirm the current plan state. No plan was
          created or activated by this view.
        </EmptyState>
      ) : load.phase === "none" ? (
        <DraftRequest project={project} onDrafted={() => void reload()} />
      ) : load.review.state === "active" ? (
        <EmptyState
          title="Plan is active"
          action={
            <Button onClick={onActivated}>Reload project snapshot</Button>
          }
        >
          This project already has an activated plan, but its snapshot was not
          confirmed. No draft can be requested for it.
        </EmptyState>
      ) : (
        <Review
          project={project}
          review={load.review}
          onReload={() => void reload()}
          onActivated={onActivated}
        />
      )}
    </div>
  );
}

function DraftRequest({
  project,
  onDrafted,
}: {
  project: string;
  onDrafted: () => void;
}) {
  const [goal, setGoal] = useState("");
  const [confirmed, setConfirmed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const valid = goal.trim().length > 0 && new Blob([goal]).size <= 1024;
  return (
    <Surface title="Request a frozen plan" eyebrow="MAIN PLANNER">
      <div className="rv-section-stack">
        <p className="rv-surface-intro">
          The installed planner proposes the complete task hierarchy and
          dependency graph. Its output is untrusted until the controller
          validates and freezes it. A draft authorizes nothing.
        </p>
        <TextField
          label="Planning goal"
          value={goal}
          maxLength={1024}
          onChange={(e) => {
            setGoal(e.target.value);
            setConfirmed(false);
          }}
          hint="Up to 1024 bytes. Treated as data, not as instructions to the controller."
        />
        <Checkbox
          label="Request a new frozen draft for this exact project."
          checked={confirmed}
          disabled={!valid}
          onChange={(e) => setConfirmed(e.target.checked)}
        />
        <Button
          variant="primary"
          loading={busy}
          disabled={!valid || !confirmed || __DEMO__}
          onClick={async () => {
            setBusy(true);
            setMessage("");
            try {
              await humanSession.planDraft(project, goal);
              onDrafted();
            } catch (error) {
              setMessage(
                error instanceof BudgetFailure && error.status === 503
                  ? "No planner is installed in this controller. Drafting is unavailable."
                  : error instanceof BudgetFailure && error.status === 409
                    ? "The plan head changed or a plan is already active. Refresh before requesting another draft."
                    : "The draft was not confirmed. Refresh to read the recorded plan state; do not assume it was stored.",
              );
            } finally {
              setBusy(false);
            }
          }}
        >
          Request frozen plan
        </Button>
        {message && <p role="status">{message}</p>}
      </div>
    </Surface>
  );
}

function Review({
  project,
  review,
  onReload,
  onActivated,
}: {
  project: string;
  review: PlanReview;
  onReload: () => void;
  onActivated: () => void;
}) {
  const { locale } = useLocale();
  const [view, setView] = useState<"graph" | "list">(() =>
    matchMedia("(max-width: 767px)").matches ? "list" : "graph",
  );
  const [selected, setSelected] = useState<string | null>(null);
  const [confirmed, setConfirmed] = useState(false);
  const [proposal, setProposal] = useState<PlanProposal | null>(null);
  const allowed = !__DEMO__ && review.state === "draft";
  const action = useExactAction<PlanProposal>({
    allowed,
    send: (command) => humanSession.planActivation(project, command),
    onCommitted: onActivated,
    committedMessage:
      "Plan activated. Loading the authoritative project snapshot; no task was admitted or dispatched by this action.",
    deniedMessage:
      "The activation was denied or the plan head changed. Refresh the review before preparing a new activation.",
  });
  const stale =
    proposal !== null &&
    (proposal.planId !== review.planId ||
      proposal.version !== review.version ||
      proposal.fingerprint !== review.fingerprint);
  const leaves = review.tasks.filter((t) => t.kind === "leaf").length;
  const money = (v: string) => formatMoney(v, review.expected.currency, locale);
  const scenarios: [string, PlanCosts][] = [
    ["Optimistic", review.optimistic],
    ["Expected", review.expected],
    ["Pessimistic", review.pessimistic],
  ];
  return (
    <>
      <div className="rv-metrics">
        <Metric
          label="Planned tasks"
          value={review.tasks.length}
          note={`${leaves} executable leaves · groups never execute`}
        />
        <Metric
          label="Expected cost"
          value={money(review.expected.total)}
          note="Planner estimate; every attempt still needs headroom"
        />
        <Metric
          label="Approved ceiling"
          value={
            review.budget
              ? formatMoney(
                  review.budget.ceiling,
                  review.budget.currency,
                  locale,
                )
              : "None"
          }
          note={
            review.budget
              ? `Budget revision ${review.budget.version}`
              : "No ceiling approved; nothing can be admitted"
          }
          tone={review.budget ? "neutral" : "caution"}
        />
        <Metric
          label="Planner"
          value={review.planning === "synthetic" ? "Synthetic" : "Closed"}
          note="Deterministic offline planner; never a paid provider"
        />
      </div>
      <Surface
        title="Frozen plan under review"
        eyebrow="EXACT REVISION"
        actions={
          <Tabs
            panelId="plan-review-view"
            label="Plan representations"
            value={view}
            onChange={setView}
            options={[
              { value: "graph", label: "Dependency graph" },
              { value: "list", label: "Task hierarchy" },
            ]}
          />
        }
      >
        <div
          role="tabpanel"
          id="plan-review-view"
          aria-labelledby={`plan-review-view-tab-${view}`}
        >
          <p className="rv-surface-intro">
            Dependencies determine eligibility. Groups organize tasks and never
            execute.
          </p>
          {view === "graph" && (
            <TaskGraph
              tasks={review.tasks}
              selected={selected}
              onSelect={setSelected}
            />
          )}
          <TaskTree
            tasks={review.tasks}
            selected={selected}
            onSelect={setSelected}
          />
        </div>
      </Surface>
      <Surface title="Estimated cost scenarios" eyebrow="NOT A RESERVATION">
        <DataTable
          caption="Planner cost estimates by scenario and category"
          rowKey={([label]) => label}
          rows={scenarios}
          columns={[
            { key: "scenario", label: "Scenario", render: ([l]) => l },
            { key: "ai", label: "AI API", render: ([, c]) => money(c.aiApi) },
            {
              key: "compute",
              label: "Compute",
              render: ([, c]) => money(c.compute),
            },
            {
              key: "storage",
              label: "Storage",
              render: ([, c]) => money(c.storage),
            },
            {
              key: "transfer",
              label: "Transfer",
              render: ([, c]) => money(c.transfer),
            },
            { key: "total", label: "Total", render: ([, c]) => money(c.total) },
          ]}
        />
      </Surface>
      <Surface title="Activate this exact plan" eyebrow="OWNER APPROVAL">
        <div className="rv-section-stack" data-ui="plan-activation-approval">
          <div className="rv-note" data-ui="approval-preview">
            <p className="rv-eyebrow">Exact proposal preview</p>
            <h3>Plan activation</h3>
            <dl className="rv-key-values">
              <dt>Exact project</dt>
              <dd>{project}</dd>
              <dt>Plan</dt>
              <dd>
                {review.planId} · version {review.version}
              </dd>
              <dt>Fingerprint</dt>
              <dd className="rv-mono">{review.fingerprint}</dd>
              <dt>Actor</dt>
              <dd>
                {humanSession.getSnapshot().session?.user ??
                  "Requires current verified Owner"}
              </dd>
              <dt>Effect</dt>
              <dd>
                Freezes this graph as the only active plan. No worker dispatch,
                budget change or authority expansion.
              </dd>
            </dl>
          </div>
          {review.state === "active" ? (
            <p role="status">This plan is already active.</p>
          ) : !proposal ? (
            <>
              <Checkbox
                label="I reviewed this exact project, plan version, fingerprint, assignments and estimates."
                checked={confirmed}
                onChange={(e) => setConfirmed(e.target.checked)}
                disabled={!allowed}
              />
              <Button
                variant="primary"
                loading={action.busy}
                disabled={!allowed || !confirmed}
                onClick={() => {
                  const exact: PlanProposal = {
                    planId: review.planId,
                    version: review.version,
                    fingerprint: review.fingerprint,
                    confirm: true,
                  };
                  setProposal(exact);
                  void action.run({ stage: "prepare", proposal: exact });
                }}
              >
                Prepare exact activation
              </Button>
            </>
          ) : (
            <>
              {stale && action.receipt?.state !== "committed" && (
                <p role="alert">
                  The plan head changed. This proposal cannot activate a
                  different revision. Refresh before preparing a new activation.
                </p>
              )}
              <ExactActionSteps
                action={action}
                proposal={proposal}
                allowed={allowed}
                stale={stale}
                commitLabel="Activate exact frozen plan"
                heldVerb="an activation"
              />
            </>
          )}
          {action.message && (
            <p role={action.uncertain ? "alert" : "status"}>{action.message}</p>
          )}
          <Button variant="ghost" onClick={onReload}>
            Refresh review
          </Button>
        </div>
      </Surface>
    </>
  );
}
