import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import type {
  Activity as AuditEvent,
  PageResource,
  Result as ResultRecord,
  Snapshot,
  Task,
} from "../api/model";
import { Icon, kindIcon } from "./graph";
import { useFormat, useT, type MessageKey } from "../i18n/locale";
import { EmptyState } from "../ui/kit";
import { LoadOlder } from "../ui/load-older";
import { reducedMotion } from "../platform/motion";

type Go = (section: "execution", task?: string) => void;
type EventKind = AuditEvent["kind"];
type Paging = {
  busy: boolean;
  load: (resource: PageResource, cursor: string) => void;
};

const PAGE = 8;
const KINDS: EventKind[] = [
  "execution",
  "verification",
  "financial",
  "security",
  "publication",
];
const KIND_ICON: Record<EventKind, string> = {
  execution: "cloud",
  verification: "shield-check",
  financial: "lock",
  security: "lock-keyhole",
  publication: "git-pull-request",
};
export function ResultsSection(props: {
  snapshot: Snapshot;
  task: string | null;
  onTask: (id: string | null) => void;
  onNavigate: Go;
  paging: Paging;
}) {
  const t = useT();
  const { snapshot, onNavigate } = props;
  const byId = useMemo(
    () => new Map(snapshot.tasks.map((x) => [x.id, x])),
    [snapshot.tasks],
  );
  const taskIds = useMemo(
    () =>
      [
        ...new Set([
          ...snapshot.results.map((r) => r.task),
          ...snapshot.activity.flatMap((e) => (e.task ? [e.task] : [])),
        ]),
      ].filter((id) => byId.has(id)),
    [snapshot, byId],
  );
  const task = props.task && byId.has(props.task) ? props.task : null;
  const setTask = props.onTask;
  const [focus, setFocus] = useState<string | null>(null);
  const [tab, setTab] = useState<"results" | "activity">("results");
  const results = snapshot.capabilities.results ? snapshot.results : [];
  const shown = results.filter((r) => !task || r.task === task);
  if (
    !snapshot.capabilities.results &&
    snapshot.capabilities.activity === false
  )
    return (
      <main className="rv-results">
        <EmptyState icon="eye-off" title={t("res.hidden")}>
          {t("res.hidden.d")}
        </EmptyState>
      </main>
    );
  return (
    <main className="rv-results">
      <header className="rv-costs-head">
        <div>
          <h1 data-page-heading tabIndex={-1}>
            {t("nav.results")}
          </h1>
          <p className="rv-muted">{t("res.lead")}</p>
        </div>
      </header>
      <div
        className="rv-results-filter"
        role="group"
        aria-label={t("res.filter")}
      >
        <button
          className="rv-chip-button"
          aria-pressed={task === null}
          onClick={() => setTask(null)}
        >
          {t("res.all")}
        </button>
        {taskIds.map((id) => (
          <button
            key={id}
            className="rv-chip-button"
            aria-pressed={task === id}
            onClick={() => setTask(task === id ? null : id)}
          >
            <span className="rv-results-taskid">{id}</span>
            {byId.get(id)!.title}
          </button>
        ))}
      </div>
      <div
        className="rv-mobile-tabs rv-results-tabs"
        role="tablist"
        aria-label={t("nav.results")}
      >
        {(["results", "activity"] as const).map((v) => (
          <button
            key={v}
            role="tab"
            aria-selected={tab === v}
            onClick={() => setTab(v)}
          >
            {t(`res.tab.${v}` as MessageKey)}
          </button>
        ))}
      </div>
      <div className="rv-results-grid" data-tab={tab}>
        <section className="rv-results-list" aria-label={t("res.tab.results")}>
          {!snapshot.capabilities.results ? (
            <div className="rv-exec-card rv-muted">
              {t("res.resultsHidden")}
            </div>
          ) : shown.length === 0 ? (
            <div className="rv-exec-card rv-muted">{t("res.none")}</div>
          ) : (
            shown.map((r, i) => (
              <ResultCard
                key={r.id}
                result={r}
                task={byId.get(r.task)}
                index={i}
                focused={focus === r.id}
                onFocus={() => {
                  // Show this result's task history in the activity feed.
                  setFocus(r.id);
                  setTask(r.task);
                  setTab("activity");
                }}
                onNavigate={onNavigate}
              />
            ))
          )}
          <LoadOlder
            next={snapshot.pages?.results}
            busy={props.paging.busy}
            onLoad={(cursor) => props.paging.load("results", cursor)}
          />
        </section>
        <Activity
          key={task ?? "all"}
          snapshot={snapshot}
          byId={byId}
          paging={props.paging}
          task={task}
          onNavigate={onNavigate}
        />
      </div>
    </main>
  );
}

/* ---------- Result provenance ---------- */

type StepState = "ok" | "fail" | "off";

function ResultCard(props: {
  result: ResultRecord;
  task: Task | undefined;
  index: number;
  focused: boolean;
  onFocus: () => void;
  onNavigate: Go;
}) {
  const t = useT();
  const f = useFormat();
  const r = props.result;
  const task = props.task;
  const ref = useRef<HTMLElement>(null);
  useEffect(() => {
    if (props.focused)
      ref.current?.scrollIntoView({
        block: "nearest",
        behavior: reducedMotion() ? "auto" : "smooth",
      });
  }, [props.focused]);
  const published = r.published || r.publicationState === "published";
  const pubState =
    r.publicationState ?? (published ? "published" : "not_prepared");
  const steps: {
    key: MessageKey;
    state: StepState;
    value: ReactNode;
  }[] = [
    {
      key: "res.step.attempt",
      state: "ok",
      value: (
        <button
          className="rv-results-link"
          onClick={() => props.onNavigate("execution", r.task)}
        >
          <code>{r.attempt}</code>
        </button>
      ),
    },
    {
      key: "res.step.manifest",
      state: "ok",
      value: (
        <code title={r.sha256}>
          {r.sha256.slice(0, 8)}…{r.sha256.slice(-4)}
        </code>
      ),
    },
    {
      key: "res.step.checks",
      state:
        r.verification === "passed"
          ? "ok"
          : r.verification === "failed"
            ? "fail"
            : "off",
      value: (
        <span>
          {t(`res.verification.${r.verification}` as MessageKey)}
          {r.tests.length > 0 && ` · ${t("res.tests", { n: r.tests.length })}`}
        </span>
      ),
    },
    {
      key: "res.step.acceptance",
      state: r.accepted ? "ok" : "fail",
      value: (
        <span>
          {t(
            r.accepted
              ? "res.accepted"
              : r.verification === "pending"
                ? "res.pending"
                : "res.rejected",
          )}
        </span>
      ),
    },
    {
      key: "res.step.publication",
      state: published
        ? "ok"
        : pubState === "blocked" || pubState === "unknown"
          ? "fail"
          : "off",
      value: (
        <>
          <span>{t(`res.pub.${pubState}` as MessageKey)}</span>
          {r.ref && <code>{r.ref}</code>}
        </>
      ),
    },
  ];
  return (
    <article
      ref={ref}
      className="rv-exec-card rv-results-card"
      data-accepted={r.accepted}
      data-focused={props.focused}
      style={{ animationDelay: `${Math.min(props.index, 8) * 70}ms` }}
      aria-labelledby={`${r.id}-title`}
      data-ui="result"
    >
      <header>
        <span className="rv-node-icon" data-kind={task?.kind ?? "leaf"}>
          <Icon name={kindIcon[task?.kind ?? "leaf"]} />
        </span>
        <div className="rv-exec-title">
          <div>
            <small>
              {r.task} · <code>{r.id}</code>
              {r.epoch !== undefined &&
                ` · ${t("exec.live.epoch")} ${r.epoch}`}{" "}
              · {f.date(r.at)}
            </small>
            <strong id={`${r.id}-title`}>{task?.title ?? r.task}</strong>
          </div>
        </div>
        <span className="rv-results-badge" data-accepted={r.accepted}>
          <Icon name={r.accepted ? "circle-check" : "circle-x"} />
          {t(r.accepted ? "res.badge.accepted" : "res.badge.unverified")}
        </span>
        <button
          className="rv-icon-button"
          aria-pressed={props.focused}
          aria-label={t("res.showEvents")}
          title={t("res.showEvents")}
          onClick={props.onFocus}
        >
          <Icon name="list-tree" />
        </button>
      </header>
      <ol className="rv-results-chain" aria-label={t("res.chain")}>
        {steps.map((s, i) => (
          <li
            key={s.key}
            data-state={s.state}
            style={{
              animationDelay: `${Math.min(props.index, 8) * 70 + i * 90}ms`,
            }}
          >
            <span className="rv-results-node" aria-hidden="true">
              <Icon
                name={
                  s.state === "ok"
                    ? "circle-check"
                    : s.state === "fail"
                      ? "circle-x"
                      : "circle-dashed"
                }
              />
            </span>
            <small>{t(s.key)}</small>
            <span className="rv-results-value">{s.value}</span>
          </li>
        ))}
      </ol>
      {r.tests.length > 0 && (
        <details className="rv-results-tests">
          <summary>{t("res.tests", { n: r.tests.length })}</summary>
          <ul>
            {r.tests.map((x) => (
              <li key={x}>
                <code>{x}</code>
              </li>
            ))}
          </ul>
        </details>
      )}
      {r.acceptance && (
        <p className="rv-muted rv-results-acc">{r.acceptance}</p>
      )}
      {r.verification === "failed" && (
        <p className="rv-results-why">
          <Icon name="triangle-alert" />
          <span>{t("res.failedNote")}</span>
        </p>
      )}
    </article>
  );
}

/* ---------- Activity ---------- */

function Activity(props: {
  snapshot: Snapshot;
  byId: Map<string, Task>;
  paging: Paging;
  task: string | null;
  onNavigate: Go;
}) {
  const t = useT();
  const [kinds, setKinds] = useState<Set<EventKind>>(() => new Set(KINDS));
  const [count, setCount] = useState(PAGE);
  const hidden = props.snapshot.capabilities.activity === false;
  const activity = props.snapshot.activity;
  // Newest first; records without a time keep their recorded order last.
  const list = useMemo(
    () =>
      (hidden ? [] : activity)
        .map((e, i) => ({ e, i }))
        .sort(
          (a, b) =>
            (b.e.at ?? "").localeCompare(a.e.at ?? "") ||
            (b.e.sequence ?? 0) - (a.e.sequence ?? 0) ||
            a.i - b.i,
        )
        .map((x) => x.e)
        .filter(
          (e) => kinds.has(e.kind) && (!props.task || e.task === props.task),
        ),
    [hidden, activity, kinds, props.task],
  );
  const older = Object.entries(props.snapshot.pages ?? {}).filter(
    ([k, v]) => k.startsWith("activity/") && v,
  ) as [PageResource, string][];
  const toggle = (k: EventKind) =>
    setKinds((prev) => {
      const next = new Set(prev);
      if (next.has(k) && next.size > 1) next.delete(k);
      else next.add(k);
      return next;
    });
  return (
    <section
      className="rv-exec-card rv-results-activity"
      aria-labelledby="activity-title"
    >
      <header className="rv-costs-card-head">
        <h2 id="activity-title">
          <Icon name="timer" /> {t("res.tab.activity")}
        </h2>
        <span className="rv-muted rv-costs-version">
          {t("res.count", { n: list.length })}
        </span>
      </header>
      <div
        className="rv-results-kinds"
        role="group"
        aria-label={t("res.kinds")}
      >
        {KINDS.map((k) => (
          <button
            key={k}
            className="rv-results-kind"
            data-kind-event={k}
            aria-pressed={kinds.has(k)}
            onClick={() => toggle(k)}
          >
            <Icon name={KIND_ICON[k]} />
            {t(`res.kind.${k}` as MessageKey)}
          </button>
        ))}
      </div>
      <ol className="rv-results-feed">
        {list.slice(0, count).map((e) => (
          <EventRow
            key={`${e.source ?? ""}:${e.id}`}
            event={e}
            task={e.task ? props.byId.get(e.task) : undefined}
            linked={false}
            onNavigate={props.onNavigate}
          />
        ))}
      </ol>
      {list.length === 0 && <p className="rv-muted">{t("res.noEvents")}</p>}
      {count < list.length && (
        <button
          className="rv-chip-button rv-results-more"
          onClick={() => setCount((c) => c + PAGE)}
        >
          {t("res.older", { n: list.length - count })}
        </button>
      )}
      {count >= list.length &&
        older.map(([resource, cursor]) => (
          <button
            key={resource}
            className="rv-chip-button rv-results-more"
            disabled={props.paging.busy}
            onClick={() => props.paging.load(resource, cursor)}
          >
            {t("res.olderFrom", {
              source: t(`res.source.${resource.slice(9)}` as MessageKey),
            })}
          </button>
        ))}
    </section>
  );
}

function EventRow({
  event: e,
  task,
  linked,
  onNavigate,
}: {
  event: AuditEvent;
  task: Task | undefined;
  linked: boolean;
  onNavigate: Go;
}) {
  const t = useT();
  const f = useFormat();
  return (
    <li
      className="rv-results-event"
      data-kind-event={e.kind}
      data-linked={linked}
    >
      <span className="rv-results-eventIcon">
        <Icon name={KIND_ICON[e.kind]} />
      </span>
      <div>
        <div className="rv-results-eventHead">
          <strong>{e.title}</strong>
          {e.at ? (
            <time dateTime={e.at}>{f.date(e.at)}</time>
          ) : (
            <time>{t("exec.notRecorded")}</time>
          )}
        </div>
        <p>{e.detail}</p>
        <div className="rv-results-eventMeta">
          {e.sequence !== undefined && <code>#{e.sequence}</code>}
          <span>{t(`res.kind.${e.kind}` as MessageKey)}</span>
          {task && (
            <button onClick={() => onNavigate("execution", task.id)}>
              {task.id} · {task.title}
            </button>
          )}
        </div>
      </div>
    </li>
  );
}
