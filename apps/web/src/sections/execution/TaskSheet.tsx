import { useEffect, useMemo, useRef, useState } from "react";
import type { Snapshot, Task } from "../../api/model";
import {
  aggregate,
  duration,
  historyOf,
  type History,
  type MachineState,
} from "../execution-model";
import { Icon, kindIcon } from "../graph";
import { useFormat, useT, type MessageKey } from "../../i18n/locale";
import { StateMachine } from "../machine";
import { reducedMotion } from "../../platform/motion";
import { Sheet, SheetContent } from "../../components/ui/sheet";
import { Pause, Play, RotateCcw } from "lucide-react";
import { Button } from "../../components/ui/button";
import { Notice } from "../../components/ui/notice";
import { useExtras } from "../../app/extras";
import { useAction } from "../../app/use-action";

const STEP_MS = 300;
const reduced = reducedMotion;

/**
 * Task detail in a side sheet: the attempt state machine, live attempt and
 * history (restyled from the v2 Execution detail).
 */
export function TaskSheet(props: {
  snapshot: Snapshot;
  task: Task | null;
  onClose: () => void;
  onNavigate: (section: "costs" | "projects") => void;
}) {
  const t = useT();
  const { snapshot, task } = props;
  const history = useMemo(
    () => (task ? historyOf(snapshot, task.id) : undefined),
    [snapshot, task],
  );
  return (
    <Sheet
      open={task !== null}
      onOpenChange={(open) => !open && props.onClose()}
    >
      {task && (
        <SheetContent
          title={task.title}
          description={[task.id, task.model].filter(Boolean).join(" · ")}
          className="w-[min(52rem,100vw)] wg-exec-sheet"
        >
          <TaskControls snapshot={snapshot} task={task} />
          {history ? (
            <div className="wg-exec-stack">
              <Detail
                key={task.id}
                task={task}
                history={history}
                snapshot={snapshot}
                onNavigate={props.onNavigate}
              />
            </div>
          ) : (
            <div className="wg-exec-card wg-exec-empty">
              <p>{t("exec.noAttempt")}</p>
              {task.blockers.map((b) => (
                <p key={b} className="wg-muted">
                  {b}
                </p>
              ))}
              <button
                className="wg-chip-button"
                onClick={() => props.onNavigate("projects")}
              >
                {t("exec.openPlan")} <Icon name="arrow-right" />
              </button>
            </div>
          )}
        </SheetContent>
      )}
    </Sheet>
  );
}

function TaskTitle({ task }: { task: Task }) {
  return (
    <div className="wg-exec-title">
      <span className="wg-node-icon" data-kind={task.kind}>
        <Icon name={kindIcon[task.kind]} />
      </span>
      <div>
        <small>{[task.id, task.model].filter(Boolean).join(" · ")}</small>
        <strong>{task.title}</strong>
      </div>
    </div>
  );
}

/** Steps through the derived path once, then rests on the current state. */
/**
 * Shows the task where it is: opening the sheet starts at the latest state.
 * Only transitions that arrive while the sheet is open animate, from the
 * last shown state; the replay button plays the whole history from the start.
 */
function usePlayback(history: History) {
  const end = history.visits.length - 1;
  const [step, setStep] = useState(end);
  const [run, setRun] = useState(0);
  const shown = useRef(end);
  const from = useRef<number | null>(null);
  useEffect(() => {
    const start = from.current ?? Math.min(shown.current, end);
    from.current = null;
    if (reduced() || start >= end) {
      shown.current = end;
      setStep(end);
      return;
    }
    let i = start;
    setStep(i);
    const timer = window.setInterval(() => {
      i += 1;
      setStep(Math.min(i, end));
      if (i >= end) {
        shown.current = end;
        window.clearInterval(timer);
      }
    }, STEP_MS);
    return () => window.clearInterval(timer);
  }, [end, run]);
  return {
    step: Math.min(step, end),
    end,
    replay: () => {
      from.current = 0;
      setRun((r) => r + 1);
    },
  };
}

function Detail(props: {
  task: Task;
  history: History;
  snapshot: Snapshot;
  onNavigate: (section: "costs" | "projects") => void;
}) {
  const t = useT();
  const { history } = props;
  const { step, end, replay } = usePlayback(history);
  const done = step >= end;
  const visits = history.visits;
  const { transitions, totals } = useMemo(
    () => aggregate(visits, step),
    [visits, step],
  );
  const current = visits[step]!.state;
  const prev = step > 0 ? visits[step - 1]!.state : null;
  const fired = prev ? { key: `${prev}>${current}`, seq: step } : null;
  const latest = history.attempts[history.attempts.length - 1]!;
  const live = history.live && done;
  const phase = live ? latest.attempt.phase || undefined : undefined;
  const waiting = ["blocked", "paused"].includes(props.task.status);
  return (
    <>
      <div className="wg-exec-card">
        <header className="wg-sm-head">
          <TaskTitle task={props.task} />
          <span className="wg-muted wg-sm-count">
            {step} {t("sm.transitions")}
          </span>
          <StatusPill state={current} live={live} phase={phase} />
          <button
            className="wg-icon-button"
            aria-label={t("exec.replay")}
            title={t("exec.replay")}
            onClick={replay}
          >
            <Icon name="rotate-ccw" />
          </button>
        </header>
        <StateMachine
          id={`sm-${props.task.id}`}
          current={current}
          live={live}
          totals={totals}
          transitions={transitions}
          fired={fired}
        />
        <p className="wg-muted wg-exec-note">{t("exec.derived")}</p>
        <SrSummary visits={visits.slice(0, step + 1)} />
      </div>
      <div className="wg-exec-below">
        {waiting && done && (
          <div className="wg-exec-card wg-exec-wait">
            <span className="wg-exec-wait-icon">
              <Icon name="user-round" />
            </span>
            <div>
              <strong>{t(`status.${props.task.status}` as MessageKey)}</strong>
              {props.task.blockers.length ? (
                props.task.blockers.map((b) => <p key={b}>{b}</p>)
              ) : (
                <p>{t("exec.wait.none")}</p>
              )}
              {props.snapshot.finance?.paused && (
                <button
                  className="wg-chip-button"
                  onClick={() => props.onNavigate("costs")}
                >
                  {t("exec.wait.action")} <Icon name="arrow-right" />
                </button>
              )}
            </div>
          </div>
        )}
        {live && <LiveCard info={latest} />}
        <AttemptsCard history={history} step={step} />
        <FactsCard task={props.task} snapshot={props.snapshot} />
      </div>
    </>
  );
}

function StatusPill({
  state,
  live,
  phase,
}: {
  state: MachineState;
  live: boolean;
  phase: string | undefined;
}) {
  const t = useT();
  return (
    <span className="wg-sm-status" data-state={state} aria-live="polite">
      <span className="wg-sm-dot" aria-hidden="true" />
      {state === "blocked"
        ? t("sm.waitingForYou")
        : t(`sm.${state}` as MessageKey)}
      {live && phase && <span className="wg-sm-phase">· {phase}</span>}
    </span>
  );
}

function LiveCard({ info }: { info: History["attempts"][number] }) {
  const t = useT();
  const f = useFormat();
  const a = info.attempt;
  const stamp = (v: number | undefined) =>
    v !== undefined && v <= 253402300799
      ? f.date(v * 1000)
      : t("exec.notRecorded");
  const current = a.steps.findIndex((s) => !s.complete);
  return (
    <div className="wg-exec-card wg-exec-live">
      <h3>
        <Icon name="heart-pulse" /> {t("exec.live.title")}
      </h3>
      <dl className="wg-exec-kv">
        <dt>{t("exec.live.worker")}</dt>
        <dd>
          {[info.worker, info.provider].filter(Boolean).join(" · ") || "—"}
        </dd>
        <dt>{t("exec.live.epoch")}</dt>
        <dd>
          <code>{info.epoch}</code>
        </dd>
        <dt>{t("exec.live.heartbeat")}</dt>
        <dd>{stamp(a.observedAt)}</dd>
        <dt>{t("exec.live.lease")}</dt>
        <dd>{stamp(a.leaseUntil)}</dd>
      </dl>
      {a.steps.length > 0 && (
        <ol className="wg-exec-phases">
          {a.steps.map((p, i) => (
            <li
              key={`${p.label}-${i}`}
              data-done={p.complete}
              data-current={i === current}
            >
              {p.label}
            </li>
          ))}
        </ol>
      )}
      {a.logsAvailable === false ? (
        <p className="wg-muted wg-exec-note">{t("exec.logs.none")}</p>
      ) : (
        a.logs.length > 0 && (
          <details className="wg-exec-logs">
            <summary>{t("exec.logs")}</summary>
            <pre>{a.logs.join("\n")}</pre>
          </details>
        )
      )}
      <p className="wg-muted wg-exec-note">{t("exec.live.note")}</p>
    </div>
  );
}

/** What the plan fixed for this task: model, dependencies, scope, criteria. */
function FactsCard({ task, snapshot }: { task: Task; snapshot: Snapshot }) {
  const t = useT();
  const byId = new Map(snapshot.tasks.map((x) => [x.id, x]));
  return (
    <div className="wg-exec-card wg-exec-facts">
      <h3>
        <Icon name="file-text" /> {t("exec.facts")}
      </h3>
      <dl className="wg-exec-kv">
        <dt>{t("inspector.model")}</dt>
        <dd>
          {[task.model, task.effort, task.mode?.toUpperCase()]
            .filter(Boolean)
            .join(" · ") || "—"}
        </dd>
        <dt>{t("exec.dependsOn")}</dt>
        <dd>
          {task.dependencies.length === 0 ? (
            t("exec.noDependencies")
          ) : (
            <ul className="wg-exec-deps">
              {task.dependencies.map((d) => {
                const dep = byId.get(d);
                return (
                  <li key={d}>
                    <code>{d}</code> {dep?.title}
                    {dep && (
                      <span className="wg-muted">
                        {" "}
                        · {t(`status.${dep.status}` as MessageKey)}
                      </span>
                    )}
                  </li>
                );
              })}
            </ul>
          )}
        </dd>
      </dl>
      {task.scope.length > 0 && (
        <>
          <h4>{t("inspector.scope")}</h4>
          <pre className="wg-exec-scope">{task.scope.join("\n")}</pre>
        </>
      )}
      {task.criteria.length > 0 && (
        <>
          <h4>{t("inspector.criteria")}</h4>
          <ul className="wg-exec-criteria">
            {task.criteria.map((c) => (
              <li key={c}>{c}</li>
            ))}
          </ul>
        </>
      )}
    </div>
  );
}

function AttemptsCard({ history, step }: { history: History; step: number }) {
  const t = useT();
  const f = useFormat();
  const visits = history.visits;
  return (
    <div className="wg-exec-card wg-exec-attempts">
      <h3>
        <Icon name="timer" /> {t("exec.attempts")}
      </h3>
      {history.attempts.map((a) => {
        const own = visits
          .map((v, i) => ({ ...v, i }))
          .filter((v) => v.attempt === a.n && v.state !== "ready");
        const shown = own.filter((v) => v.i <= step);
        const outcome =
          shown.length === own.length
            ? a.outcome
            : shown.length > 0
              ? "running"
              : null;
        const started = a.attempt.started;
        return (
          <div key={a.id} className="wg-exec-attempt">
            <div className="wg-exec-attempt-head">
              <strong>
                {t("sm.attempt")} {a.n}
              </strong>
              <span className="wg-muted">
                {t("exec.live.epoch")} {a.epoch}
                {a.worker ? ` · ${a.worker}` : ""}
                {started ? ` · ${f.date(started)}` : ""}
              </span>
              {outcome && (
                <span className="wg-exec-outcome" data-outcome={outcome}>
                  {t(`exec.outcome.${outcome}` as MessageKey)}
                </span>
              )}
            </div>
            <div
              className="wg-exec-bar"
              role="img"
              aria-label={own
                .map(
                  (v) =>
                    `${t(`sm.${v.state}` as MessageKey)} ${duration(v.seconds)}`,
                )
                .join(", ")}
            >
              {shown.map((v) => (
                <span
                  key={v.i}
                  data-state={v.state}
                  title={`${t(`sm.${v.state}` as MessageKey)} · ${duration(v.seconds)}`}
                />
              ))}
            </div>
          </div>
        );
      })}
    </div>
  );
}

/** Text equivalent of the diagram for screen readers. */
function SrSummary({ visits }: { visits: History["visits"] }) {
  const t = useT();
  return (
    <ol className="wg-sr">
      {visits.map((v, i) => (
        <li key={i}>
          {t("sm.attempt")} {v.attempt}: {t(`sm.${v.state}` as MessageKey)}{" "}
          {duration(v.seconds)}
        </li>
      ))}
    </ol>
  );
}

/** Demo build only: person-driven retry and pause of the same task. */
function TaskControls({ snapshot, task }: { snapshot: Snapshot; task: Task }) {
  const t = useT();
  const x = useExtras();
  const action = useAction();
  if (!x || task.kind !== "leaf") return null;
  const project = snapshot.project.id;
  const viewer = snapshot.role === "viewer";
  const can = {
    retry: task.status === "failed",
    pause: ["ready", "planned", "blocked", "failed"].includes(task.status),
    resume: task.status === "paused",
  };
  if (!can.retry && !can.pause && !can.resume) return null;
  const reason = viewer ? { disabledReason: t("x.err.role") } : {};
  return (
    <div className="mb-4 grid gap-2">
      <div className="flex flex-wrap gap-2">
        {can.retry && (
          <Button
            variant="primary"
            size="sm"
            loading={action.busy}
            {...reason}
            {...(viewer
              ? {}
              : {
                  onClick: () =>
                    void action.run(() => x.retryTask(project, task.id)),
                })}
          >
            <RotateCcw aria-hidden className="size-4" />
            {t("x.task.retry")}
          </Button>
        )}
        {can.pause && (
          <Button
            size="sm"
            {...reason}
            {...(viewer
              ? {}
              : {
                  onClick: () =>
                    void action.run(() => x.pauseTask(project, task.id)),
                })}
          >
            <Pause aria-hidden className="size-4" />
            {t("x.task.pause")}
          </Button>
        )}
        {can.resume && (
          <Button
            variant="primary"
            size="sm"
            {...reason}
            {...(viewer
              ? {}
              : {
                  onClick: () =>
                    void action.run(() => x.resumeTask(project, task.id)),
                })}
          >
            <Play aria-hidden className="size-4" />
            {t("x.task.resume")}
          </Button>
        )}
      </div>
      <p className="text-xs text-muted">{t("x.task.note")}</p>
      {action.error && (
        <Notice tone="fail" role="alert">
          {t(action.error as MessageKey)}
        </Notice>
      )}
    </div>
  );
}
