import { useEffect, useMemo, useRef, useState } from "react";
import type { Snapshot, Task } from "../api/model";
import {
  aggregate,
  duration,
  groupOf,
  historyOf,
  type Group,
  type History,
  type MachineState,
} from "./execution-model";
import { Icon, kindIcon } from "./graph";
import { useFormat, useT, type MessageKey } from "../i18n/locale";
import { STATE_ICON, StateMachine } from "./machine";
import { reducedMotion } from "../platform/motion";
import { EmptyState } from "../ui/kit";

const STEP_MS = 300;
const reduced = reducedMotion;
const GROUPS: Group[] = ["waiting", "live", "finished", "notStarted"];

export function ExecutionSection(props: {
  snapshot: Snapshot;
  task: string | null;
  onTask: (id: string) => void;
  onNavigate: (section: "costs" | "projects") => void;
}) {
  const t = useT();
  const { snapshot } = props;
  // Executable leaves only: groups never receive attempts (ADR 0009).
  const leaves = useMemo(
    () => snapshot.tasks.filter((x) => x.kind === "leaf"),
    [snapshot.tasks],
  );
  const histories = useMemo(
    () => new Map(leaves.map((l) => [l.id, historyOf(snapshot, l.id)])),
    [leaves, snapshot],
  );
  const fallback =
    leaves.find((l) => histories.get(l.id)?.live) ??
    leaves.find((l) => histories.get(l.id)) ??
    leaves[0];
  const selected =
    props.task && leaves.some((l) => l.id === props.task)
      ? props.task
      : fallback?.id;
  const task = leaves.find((l) => l.id === selected);
  const history = selected ? histories.get(selected) : undefined;
  const main = useRef<HTMLElement>(null);
  // On a phone the detail sits above the list; bring it into view.
  useEffect(() => {
    main.current?.scrollTo({ top: 0, behavior: reduced() ? "auto" : "smooth" });
  }, [selected]);
  if (snapshot.capabilities.execution === false)
    return (
      <main className="rv-exec">
        <EmptyState icon="eye-off" title={t("exec.hidden")}>
          {t("exec.hidden.d")}
        </EmptyState>
      </main>
    );
  return (
    <main className="rv-exec" ref={main}>
      <aside className="rv-exec-list" aria-label={t("exec.list")}>
        <header>
          <h1 data-page-heading tabIndex={-1}>
            {t("nav.execution")}
          </h1>
          <p className="rv-muted">{t("exec.lead")}</p>
        </header>
        {GROUPS.map((g) => {
          const items = leaves.filter(
            (l) => groupOf(l, histories.get(l.id)) === g,
          );
          if (!items.length) return null;
          return (
            <section key={g}>
              <h2>{t(`exec.group.${g}` as MessageKey)}</h2>
              {items.map((l) => (
                <TaskRow
                  key={l.id}
                  task={l}
                  history={histories.get(l.id)}
                  group={g}
                  active={l.id === selected}
                  onSelect={() => props.onTask(l.id)}
                />
              ))}
            </section>
          );
        })}
        {!leaves.length && <p className="rv-muted">{t("exec.noLeaves")}</p>}
      </aside>
      <section className="rv-exec-detail">
        {task && history ? (
          <Detail
            key={`${task.id}:${history.attempts.length}`}
            task={task}
            history={history}
            snapshot={snapshot}
            onNavigate={props.onNavigate}
          />
        ) : task ? (
          <div className="rv-exec-card rv-exec-empty">
            <TaskTitle task={task} />
            <p>{t("exec.noAttempt")}</p>
            {task.blockers.map((b) => (
              <p key={b} className="rv-muted">
                {b}
              </p>
            ))}
            <button
              className="rv-chip-button"
              onClick={() => props.onNavigate("projects")}
            >
              {t("exec.openPlan")} <Icon name="arrow-right" />
            </button>
          </div>
        ) : null}
      </section>
    </main>
  );
}

function TaskRow(props: {
  task: Task;
  history: History | undefined;
  group: Group;
  active: boolean;
  onSelect: () => void;
}) {
  const t = useT();
  const h = props.history;
  const last = h?.visits[h.visits.length - 1]?.state;
  return (
    <button
      className="rv-exec-row"
      data-active={props.active}
      data-group={props.group}
      data-kind={props.task.kind}
      aria-current={props.active ? "true" : undefined}
      onClick={props.onSelect}
    >
      <span className="rv-node-icon">
        <Icon name={kindIcon[props.task.kind]} />
      </span>
      <span className="rv-exec-row-text">
        <strong>{props.task.title}</strong>
        <small>
          {props.task.id}
          {h
            ? ` · ${t("exec.attemptCount", { n: h.attempts.length })}`
            : ` · ${t("exec.noAttemptShort")}`}
        </small>
      </span>
      {last && (
        <span className="rv-exec-state" data-state={last}>
          {props.group === "live" && last === "running" ? (
            <span className="rv-live" aria-hidden="true">
              {Array.from({ length: 9 }, (_, i) => (
                <i key={i} />
              ))}
            </span>
          ) : (
            <Icon name={STATE_ICON[last]} />
          )}
          {t(`sm.${last}` as MessageKey)}
        </span>
      )}
    </button>
  );
}

function TaskTitle({ task }: { task: Task }) {
  return (
    <div className="rv-exec-title">
      <span className="rv-node-icon" data-kind={task.kind}>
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
function usePlayback(history: History) {
  const end = history.visits.length - 1;
  const [step, setStep] = useState(() => (reduced() ? end : 0));
  const [run, setRun] = useState(0);
  useEffect(() => {
    if (reduced()) {
      setStep(end);
      return;
    }
    let i = 0;
    setStep(0);
    const timer = window.setInterval(() => {
      i += 1;
      setStep(Math.min(i, end));
      if (i >= end) window.clearInterval(timer);
    }, STEP_MS);
    return () => window.clearInterval(timer);
  }, [end, run]);
  return { step: Math.min(step, end), end, replay: () => setRun((r) => r + 1) };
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
      <div className="rv-exec-card">
        <header className="rv-sm-head">
          <TaskTitle task={props.task} />
          <span className="rv-muted rv-sm-count">
            {step} {t("sm.transitions")}
          </span>
          <StatusPill state={current} live={live} phase={phase} />
          <button
            className="rv-icon-button"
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
        <p className="rv-muted rv-exec-note">{t("exec.derived")}</p>
        <SrSummary visits={visits.slice(0, step + 1)} />
      </div>
      <div className="rv-exec-below">
        {waiting && done && (
          <div className="rv-exec-card rv-exec-wait">
            <span className="rv-exec-wait-icon">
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
                  className="rv-chip-button"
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
    <span className="rv-sm-status" data-state={state} aria-live="polite">
      <span className="rv-sm-dot" aria-hidden="true" />
      {state === "blocked"
        ? t("sm.waitingForYou")
        : t(`sm.${state}` as MessageKey)}
      {live && phase && <span className="rv-sm-phase">· {phase}</span>}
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
    <div className="rv-exec-card rv-exec-live">
      <h3>
        <Icon name="heart-pulse" /> {t("exec.live.title")}
      </h3>
      <dl className="rv-exec-kv">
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
        <ol className="rv-exec-phases">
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
        <p className="rv-muted rv-exec-note">{t("exec.logs.none")}</p>
      ) : (
        a.logs.length > 0 && (
          <details className="rv-exec-logs">
            <summary>{t("exec.logs")}</summary>
            <pre>{a.logs.join("\n")}</pre>
          </details>
        )
      )}
      <p className="rv-muted rv-exec-note">{t("exec.live.note")}</p>
    </div>
  );
}

function AttemptsCard({ history, step }: { history: History; step: number }) {
  const t = useT();
  const f = useFormat();
  const visits = history.visits;
  return (
    <div className="rv-exec-card rv-exec-attempts">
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
          <div key={a.id} className="rv-exec-attempt">
            <div className="rv-exec-attempt-head">
              <strong>
                {t("sm.attempt")} {a.n}
              </strong>
              <span className="rv-muted">
                {t("exec.live.epoch")} {a.epoch}
                {a.worker ? ` · ${a.worker}` : ""}
                {started ? ` · ${f.date(started)}` : ""}
              </span>
              {outcome && (
                <span className="rv-exec-outcome" data-outcome={outcome}>
                  {t(`exec.outcome.${outcome}` as MessageKey)}
                </span>
              )}
            </div>
            <div
              className="rv-exec-bar"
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
    <ol className="rv-sr">
      {visits.map((v, i) => (
        <li key={i}>
          {t("sm.attempt")} {v.attempt}: {t(`sm.${v.state}` as MessageKey)}{" "}
          {duration(v.seconds)}
        </li>
      ))}
    </ol>
  );
}
