import { useCallback, useEffect, useMemo, useState } from "react";
import { ReactFlowProvider } from "@xyflow/react";
import { BudgetFailure } from "../api/budget";
import type { PlanCosts, PlanProposal, PlanReview } from "../api/plan";
import { humanSession } from "../auth/session";
import { useFormat, useT, type MessageKey } from "../i18n/locale";
import {
  Button,
  Card,
  Checkbox,
  EmptyState,
  Notice,
  Skeleton,
} from "../ui/kit";
import { Field } from "../ui/form";
import { Canvas } from "../sections/graph";
import { buildView } from "../sections/plan";
import { layout as computeLayout, type LayoutMode } from "../sections/layout";
import { ExactActionSteps, useExactAction } from "./exact-action";
import { Conversations, type ConversationKey } from "./conversations";

type Load =
  | { phase: "loading" }
  | { phase: "none" }
  | { phase: "gone" }
  | { phase: "forbidden" }
  | { phase: "failed" }
  | { phase: "review"; review: PlanReview };

/** What the main area shows: the head, a new request, or one stored version. */
type View =
  | { kind: "head" }
  | { kind: "new" }
  | { kind: "version"; key: ConversationKey };

/**
 * RC-03: a bound project without an active plan. The Owner requests a frozen
 * draft from the installed planner, reviews it, and activates the exact
 * revision through the shared exact-action ceremony. Nothing here admits,
 * dispatches or spends; the activated plan is then read as an ordinary snapshot.
 */
export function PlanActivation({
  project,
  name,
  onActivated,
}: {
  project: string;
  name: string;
  onActivated: () => void;
}) {
  const t = useT();
  const [load, setLoad] = useState<Load>({ phase: "loading" });
  const [view, setView] = useState<View>({ kind: "head" });
  const [revision, setRevision] = useState(0);
  const reload = useCallback(async () => {
    if (view.kind === "new") return;
    try {
      const review =
        view.kind === "head"
          ? await humanSession.planReview(project)
          : await humanSession.planReviewAt(
              project,
              view.key.planId,
              view.key.version,
            );
      setLoad(
        review
          ? { phase: "review", review }
          : { phase: view.kind === "head" ? "none" : "gone" },
      );
    } catch (error) {
      setLoad(
        error instanceof BudgetFailure && error.status === 403
          ? { phase: "forbidden" }
          : { phase: "failed" },
      );
    }
  }, [project, view]);
  useEffect(() => {
    setLoad({ phase: "loading" });
    void reload();
  }, [reload]);
  const drafted = () => {
    setView({ kind: "head" });
    setRevision((r) => r + 1);
  };
  const shown: ConversationKey | null =
    view.kind === "version"
      ? view.key
      : view.kind === "head" && load.phase === "review"
        ? { planId: load.review.planId, version: load.review.version }
        : null;
  return (
    <main className="rv-costs rv-plan" data-ui="plan-activation">
      <header className="rv-costs-head">
        <div>
          <h1 data-page-heading tabIndex={-1}>
            {name}
          </h1>
          <p className="rv-muted">{t("plan.lead")}</p>
        </div>
        {view.kind !== "new" && load.phase === "review" && (
          <span className="rv-chip-button rv-plan-badge">
            {t("plan.badge", {
              v: load.review.version,
              state: t(`plan.state.${load.review.state}` as MessageKey),
            })}
          </span>
        )}
      </header>
      <div className="rv-plan-split">
        <Conversations
          project={project}
          selected={shown}
          newOpen={view.kind === "new"}
          revision={revision}
          onNew={() => setView({ kind: "new" })}
          onSelect={(c) =>
            setView(
              c.head
                ? { kind: "head" }
                : {
                    kind: "version",
                    key: { planId: c.planId, version: c.version },
                  },
            )
          }
          onDeleted={() => setView({ kind: "head" })}
        />
        <div className="rv-plan-main">
          {view.kind === "new" ? (
            <DraftRequest project={project} onDrafted={drafted} />
          ) : load.phase === "loading" ? (
            <Skeleton label={t("plan.loading")} />
          ) : load.phase === "forbidden" ? (
            <EmptyState icon="lock" title={t("plan.forbidden")}>
              {t("plan.forbidden.d")}
            </EmptyState>
          ) : load.phase === "failed" ? (
            <EmptyState
              icon="triangle-alert"
              title={t("plan.failed")}
              action={
                <Button onClick={() => void reload()}>{t("plan.retry")}</Button>
              }
            >
              {t("plan.failed.d")}
            </EmptyState>
          ) : load.phase === "gone" ? (
            <EmptyState icon="circle-dashed" title={t("conv.gone")} />
          ) : load.phase === "none" ? (
            <DraftRequest project={project} onDrafted={drafted} />
          ) : load.review.state === "active" ? (
            <EmptyState
              icon="circle-check"
              title={t("plan.active")}
              action={
                <Button onClick={onActivated}>
                  {t("plan.reloadSnapshot")}
                </Button>
              }
            >
              {t("plan.active.d")}
            </EmptyState>
          ) : (
            <Review
              project={project}
              name={name}
              review={load.review}
              onReload={() => void reload()}
              onActivated={onActivated}
            />
          )}
        </div>
      </div>
    </main>
  );
}

function DraftRequest({
  project,
  onDrafted,
}: {
  project: string;
  onDrafted: () => void;
}) {
  const t = useT();
  const [goal, setGoal] = useState("");
  const [confirmed, setConfirmed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const valid = goal.trim().length > 0 && new Blob([goal]).size <= 1024;
  return (
    <div className="rv-plan-grid">
      <Card icon="sparkles" title={t("plan.draft")} lead={t("plan.draft.d")}>
        <div className="rv-exact-form">
          <Field
            label={t("plan.goal")}
            value={goal}
            maxLength={1024}
            onChange={(e) => {
              setGoal(e.target.value);
              setConfirmed(false);
            }}
            hint={t("plan.goal.hint")}
          />
          <Checkbox
            label={t("plan.draft.confirm")}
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
                  t(
                    error instanceof BudgetFailure && error.status === 503
                      ? "plan.draft.noPlanner"
                      : error instanceof BudgetFailure && error.status === 409
                        ? "plan.draft.conflict"
                        : "plan.draft.unconfirmed",
                  ),
                );
              } finally {
                setBusy(false);
              }
            }}
          >
            {t("plan.draft.submit")}
          </Button>
          {message && (
            <Notice tone="wait" role="status">
              {message}
            </Notice>
          )}
        </div>
      </Card>
    </div>
  );
}

function Review({
  project,
  name,
  review,
  onReload,
  onActivated,
}: {
  project: string;
  name: string;
  review: PlanReview;
  onReload: () => void;
  onActivated: () => void;
}) {
  const t = useT();
  const f = useFormat();
  const [selected, setSelected] = useState<string | null>(null);
  const [hovered, setHovered] = useState<string | null>(null);
  const [mode, setMode] = useState<LayoutMode>("tree");
  const [confirmed, setConfirmed] = useState(false);
  const [proposal, setProposal] = useState<PlanProposal | null>(null);
  const allowed = !__DEMO__ && review.state === "draft" && review.head;
  const view = useMemo(
    () =>
      buildView({
        project: {
          id: project,
          name,
          goal: "",
          repository: null,
          repositoryId: null,
        },
        plan: {
          id: review.planId,
          version: review.version,
          fingerprint: review.fingerprint,
          complete: true,
        },
        tasks: review.tasks,
        attempts: [],
      }),
    [project, name, review],
  );
  const layout = useMemo(
    () => computeLayout(view.tasks, view.edges, mode),
    [view, mode],
  );
  const action = useExactAction<PlanProposal>({
    allowed,
    send: (command) => humanSession.planActivation(project, command),
    onCommitted: onActivated,
    committedMessage: t("plan.committed"),
    deniedMessage: t("plan.denied"),
  });
  const stale =
    proposal !== null &&
    (proposal.planId !== review.planId ||
      proposal.version !== review.version ||
      proposal.fingerprint !== review.fingerprint);
  const leaves = review.tasks.filter((x) => x.kind === "leaf").length;
  const money = (v: string, currency = review.expected.currency) =>
    f.money(v, currency);
  const scenarios: [MessageKey, PlanCosts][] = [
    ["costs.f.optimistic", review.optimistic],
    ["costs.f.expected", review.expected],
    ["costs.f.pessimistic", review.pessimistic],
  ];
  return (
    <div className="rv-plan-grid">
      {review.goal && (
        <blockquote className="rv-plan-goal">
          <span className="rv-muted">{t("conv.goalLabel")}</span>
          <p>{review.goal}</p>
        </blockquote>
      )}
      {review.state === "draft" && !review.head && (
        <Notice tone="wait" role="status">
          {t("conv.stale")}
        </Notice>
      )}
      <dl className="rv-costs-metrics rv-plan-metrics">
        <div>
          <dt>{t("plan.m.tasks")}</dt>
          <dd>
            {review.tasks.length}{" "}
            <small className="rv-muted">
              {t("plan.m.leaves", { n: leaves })}
            </small>
          </dd>
        </div>
        <div>
          <dt>{t("plan.m.expected")}</dt>
          <dd>{money(review.expected.total)}</dd>
        </div>
        <div data-tone={review.budget ? undefined : "wait"}>
          <dt>{t("plan.m.ceiling")}</dt>
          <dd>
            {review.budget
              ? money(review.budget.ceiling, review.budget.currency)
              : t("plan.m.noCeiling")}
          </dd>
        </div>
        <div>
          <dt>{t("plan.m.planner")}</dt>
          <dd>{t(`plan.planner.${review.planning}` as MessageKey)}</dd>
        </div>
      </dl>
      <section
        className="rv-exec-card rv-plan-graph"
        aria-label={t("plan.review")}
      >
        <ReactFlowProvider>
          <Canvas
            draft={review.state === "draft"}
            view={view}
            tasks={view.tasks}
            layout={layout}
            mode={mode}
            onMode={setMode}
            revealed={view.tasks.length}
            building={false}
            selected={selected}
            onSelect={setSelected}
            hovered={hovered}
            onHover={setHovered}
            focus={null}
            panelOpen
            onOpenPanel={() => undefined}
          />
        </ReactFlowProvider>
      </section>
      <Card
        icon="calculator"
        title={t("plan.estimates")}
        lead={t("plan.estimates.d")}
      >
        <div className="rv-table-scroll">
          <table className="rv-plan-table">
            <caption className="rv-sr">{t("plan.estimates")}</caption>
            <thead>
              <tr>
                <th scope="col">{t("plan.scenario")}</th>
                <th scope="col">{t("costs.cat.ai")}</th>
                <th scope="col">{t("costs.cat.compute")}</th>
                <th scope="col">{t("costs.cat.storage")}</th>
                <th scope="col">{t("costs.cat.transfer")}</th>
                <th scope="col">{t("plan.total")}</th>
              </tr>
            </thead>
            <tbody>
              {scenarios.map(([label, c]) => (
                <tr key={label}>
                  <th scope="row">{t(label)}</th>
                  <td>{money(c.aiApi, c.currency)}</td>
                  <td>{money(c.compute, c.currency)}</td>
                  <td>{money(c.storage, c.currency)}</td>
                  <td>{money(c.transfer, c.currency)}</td>
                  <td>
                    <strong>{money(c.total, c.currency)}</strong>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </Card>
      <Card icon="lock-keyhole" title={t("plan.activate")}>
        <div className="rv-exact-form" data-ui="plan-activation-approval">
          <dl className="rv-costs-exact" data-ui="approval-preview">
            <dt>{t("costs.exact.project")}</dt>
            <dd>
              <code>{project}</code>
            </dd>
            <dt>{t("plan.exact.plan")}</dt>
            <dd>
              <code>{review.planId}</code> · v{review.version}
            </dd>
            <dt>{t("panel.record.fingerprint")}</dt>
            <dd>
              <code className="rv-break">{review.fingerprint}</code>
            </dd>
            <dt>{t("costs.exact.actor")}</dt>
            <dd>
              {humanSession.getSnapshot().session?.user ??
                t("costs.exact.noActor")}
            </dd>
          </dl>
          <p className="rv-muted">{t("plan.effect")}</p>
          {!proposal ? (
            <>
              <Checkbox
                label={t("plan.confirm")}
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
                {t("plan.prepare")}
              </Button>
            </>
          ) : (
            <>
              {stale && action.receipt?.state !== "committed" && (
                <Notice tone="fail" role="alert">
                  {t("plan.stale")}
                </Notice>
              )}
              <ExactActionSteps
                action={action}
                proposal={proposal}
                allowed={allowed}
                stale={stale}
                commitLabel={t("plan.commit")}
                heldVerb={t("plan.heldVerb")}
              />
            </>
          )}
          {action.message && (
            <Notice
              tone={action.uncertain ? "fail" : "info"}
              role={action.uncertain ? "alert" : "status"}
            >
              {action.message}
            </Notice>
          )}
          <Button variant="ghost" icon="rotate-ccw" onClick={onReload}>
            {t("plan.refresh")}
          </Button>
        </div>
      </Card>
    </div>
  );
}
