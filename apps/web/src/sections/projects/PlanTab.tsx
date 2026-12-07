import {
  useCallback,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
} from "react";
import { ReactFlowProvider } from "@xyflow/react";
import type { Snapshot, TaskStatus } from "../../api/model";
import { planView, statusCounts, type PlanTask, type PlanView } from "../plan";
import { layout as computeLayout, type LayoutMode } from "../layout";
import { Canvas, Icon, StatusMark, kindIcon } from "../graph";
import { useFormat, useT, type MessageKey } from "../../i18n/locale";
import { reducedMotion } from "../../platform/motion";
import {
  Conversations,
  sameConversation,
  type ConversationKey,
} from "../../features/conversations";
import type { PlanReview } from "../../api/plan";
import { humanSession } from "../../auth/session";
import { Notice } from "../../components/ui/notice";
import { Skeleton } from "../../components/ui/skeleton";
import {
  Card,
  CardDescription,
  CardHeader,
  CardTitle,
} from "../../components/ui/card";
import { TaskTree } from "./TaskTree";

const STEP_MS = 520;
const REVEAL_START = 600;
const REVEAL_MS = 90;
const WORD_MS = 30;
const RECORD_LINES = 4;
const ANSWER_START = STEP_MS * RECORD_LINES + 150;

/**
 * One clock drives the replay: plan record, graph reveal and the summary.
 * It plays once per mount or replay; live snapshot updates never restart it.
 */
function useReplay(total: number) {
  const [clock, setClock] = useState(0);
  const [finished, setFinished] = useState(() => reducedMotion());
  const [run, setRun] = useState(0);
  const totalRef = useRef(total);
  totalRef.current = total;
  useEffect(() => {
    if (reducedMotion()) {
      setFinished(true);
      return;
    }
    setFinished(false);
    const start = performance.now();
    let frame = 0;
    const tick = () => {
      const now = performance.now() - start;
      setClock(now);
      if (now < totalRef.current) frame = requestAnimationFrame(tick);
      else setFinished(true);
    };
    frame = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(frame);
  }, [run]);
  return {
    clock: finished ? total : Math.min(clock, total),
    replay: () => setRun((r) => r + 1),
    skip: () => setFinished(true),
  };
}

type Segment = { text: string } | { task: string };

const ORDER: TaskStatus[] = [
  "verified",
  "running",
  "awaiting_verification",
  "ready",
  "planned",
  "blocked",
  "paused",
  "failed",
  "unknown",
];

/** A plain-language summary of the activated plan, with task links. */
function useSummary(view: PlanView): Segment[] {
  const t = useT();
  return useMemo(() => {
    const counts = statusCounts(view);
    const leaves = view.tasks.filter((x) => x.kind === "leaf");
    const groups = view.tasks.filter((x) => x.kind === "group").length;
    const parts = ORDER.filter((s) => counts[s]).map(
      (s) => `${counts[s]} ${t(`status.${s}` as MessageKey).toLowerCase()}`,
    );
    const out: Segment[] = [
      { text: `**${t("panel.summary.lead", { v: view.plan.version })}** — ` },
      {
        text: t("panel.summary.counts", {
          groups,
          tasks: leaves.length,
        }),
      },
    ];
    if (parts.length) out.push({ text: ` ${parts.join(", ")}.` });
    const attention = leaves.filter((x) =>
      ["failed", "blocked", "paused", "unknown"].includes(x.status),
    );
    const running = leaves.filter((x) => x.status === "running");
    if (running.length) {
      out.push({ text: ` ${t("panel.summary.running")} ` });
      running.slice(0, 4).forEach((x) => out.push({ task: x.id }));
    }
    if (attention.length) {
      out.push({ text: ` ${t("panel.summary.attention")} ` });
      attention.slice(0, 4).forEach((x) => out.push({ task: x.id }));
    }
    if (!running.length && !attention.length)
      out.push({ text: ` ${t("panel.summary.calm")}` });
    return out;
  }, [view, t]);
}

function tokens(segments: Segment[]): Segment[] {
  return segments.flatMap((s): Segment[] =>
    "task" in s ? [s] : s.text.split(/(?<= )/).map((w) => ({ text: w })),
  );
}

/** The Plan tab: narrative record, React Flow DAG and the accessible tree. */
export function PlanTab(props: {
  snapshot: Snapshot;
  selected: string | null;
  onSelect: (id: string | null) => void;
  onOpenExecution: (id: string) => void;
}) {
  const t = useT();
  const treeId = useId();
  const [mode, setMode] = useState<LayoutMode>("tree");
  const view = useMemo(() => planView(props.snapshot), [props.snapshot]);
  const tasks = view.tasks;
  // The layout depends on structure only, so live status updates do not
  // move cards around.
  const shape = tasks
    .map((x) => `${x.id}<${x.parent ?? ""}<${x.deps.join(",")}`)
    .join("|");
  const layout = useMemo(
    () => computeLayout(tasks, view.edges, mode),
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [shape, mode],
  );
  const answer = useSummary(view);
  const answerTokens = useMemo(() => tokens(answer), [answer]);
  // Large plans reveal faster so the whole graph appears within ~2 seconds.
  const revealMs = Math.min(REVEAL_MS, 1800 / Math.max(1, tasks.length));
  const revealEnd = REVEAL_START + tasks.length * revealMs;
  const total =
    Math.max(revealEnd, ANSWER_START + answerTokens.length * WORD_MS) + 120;
  const { clock, replay, skip } = useReplay(total);
  const revealed =
    clock < REVEAL_START
      ? 0
      : Math.min(
          tasks.length,
          Math.floor((clock - REVEAL_START) / revealMs) + 1,
        );
  const shownTokens =
    clock < ANSWER_START
      ? 0
      : Math.min(
          answerTokens.length,
          Math.floor((clock - ANSWER_START) / WORD_MS) + 1,
        );
  const building = clock < total;
  const selected =
    props.selected && view.byId.has(props.selected) ? props.selected : null;
  const setSelected = props.onSelect;
  const [hovered, setHovered] = useState<string | null>(null);
  const [focus, setFocus] = useState<{ id: string; seq: number } | null>(null);
  // On a narrow desktop the diagram gets the room; the panel opens on demand.
  const [panelOpen, setPanelOpen] = useState(
    () =>
      typeof matchMedia !== "function" ||
      matchMedia("(min-width: 1440px)").matches,
  );
  const [mobileTab, setMobileTab] = useState<"plan" | "graph">("plan");
  const tabsRef = useRef<HTMLDivElement>(null);
  const workspaceRef = useRef<HTMLDivElement>(null);
  const focusTask = useCallback(
    (id: string) => {
      setSelected(id);
      setMobileTab("graph");
      setFocus((f) => ({ id, seq: (f?.seq ?? 0) + 1 }));
      // A task picked outside the diagram (the tree below it) brings the
      // whole plan workspace into view, aligned to its top, so the selected
      // node and its inspector are both on screen. Nothing moves when the
      // workspace is already fully visible.
      const workspace = workspaceRef.current;
      if (!workspace) return;
      const box = workspace.getBoundingClientRect();
      if (box.top >= 0 && box.bottom <= innerHeight) return;
      const tabs = tabsRef.current;
      const target = tabs && tabs.offsetParent !== null ? tabs : workspace;
      target.scrollIntoView({
        block: "start",
        behavior: reducedMotion() ? "auto" : "smooth",
      });
    },
    [setSelected],
  );

  return (
    <>
      <div
        ref={tabsRef}
        className="wg-mobile-tabs"
        role="tablist"
        aria-label={t("canvas.view")}
      >
        <button
          role="tab"
          aria-selected={mobileTab === "plan"}
          onClick={() => setMobileTab("plan")}
        >
          {t("panel.record")}
        </button>
        <button
          role="tab"
          aria-selected={mobileTab === "graph"}
          onClick={() => setMobileTab("graph")}
        >
          {t("canvas.graph")}
        </button>
      </div>
      <div
        ref={workspaceRef}
        className="wg-main"
        data-panel={panelOpen}
        data-mobile={mobileTab}
      >
        <PlanPanel
          view={view}
          snapshot={props.snapshot}
          clock={clock}
          building={building}
          tokens={answerTokens.slice(0, shownTokens)}
          streaming={shownTokens > 0 && shownTokens < answerTokens.length}
          onReplay={() => {
            setSelected(null);
            replay();
          }}
          onSkip={skip}
          onHover={setHovered}
          onFocus={focusTask}
          onClose={() => setPanelOpen(false)}
          selected={selected}
        />
        <ReactFlowProvider>
          <Canvas
            view={view}
            tasks={tasks}
            layout={layout}
            mode={mode}
            onMode={setMode}
            revealed={revealed}
            building={building}
            selected={selected}
            onSelect={setSelected}
            hovered={hovered}
            onHover={setHovered}
            focus={focus}
            panelOpen={panelOpen}
            onOpenPanel={() => setPanelOpen(true)}
            onOpenExecution={props.onOpenExecution}
          />
        </ReactFlowProvider>
      </div>
      <Card aria-labelledby={treeId} className="mt-4">
        <CardHeader>
          <div>
            <CardTitle id={treeId}>{t("proj.tree")}</CardTitle>
            <CardDescription>{t("proj.tree.d")}</CardDescription>
          </div>
        </CardHeader>
        <TaskTree view={view} selected={selected} onSelect={focusTask} />
      </Card>
    </>
  );
}

function TaskChip({
  task,
  onHover,
  onFocus,
  active,
}: {
  task: PlanTask;
  onHover: (id: string | null) => void;
  onFocus: (id: string) => void;
  active: boolean;
}) {
  return (
    <button
      className="wg-task-chip"
      data-kind={task.kind}
      data-active={active}
      onMouseEnter={() => onHover(task.id)}
      onMouseLeave={() => onHover(null)}
      onFocus={() => onHover(task.id)}
      onBlur={() => onHover(null)}
      onClick={() => onFocus(task.id)}
    >
      <Icon name={kindIcon[task.kind]} />
      <code>{task.title}</code>
    </button>
  );
}

function PlanPanel(props: {
  view: PlanView;
  snapshot: Snapshot;
  clock: number;
  building: boolean;
  tokens: Segment[];
  streaming: boolean;
  onReplay: () => void;
  onSkip: () => void;
  onHover: (id: string | null) => void;
  onFocus: (id: string) => void;
  onClose: () => void;
  selected: string | null;
}) {
  const t = useT();
  const f = useFormat();
  const { view } = props;
  const linesDone = Math.min(RECORD_LINES, Math.floor(props.clock / STEP_MS));
  const reading = linesDone < RECORD_LINES;
  const [recordOpen, setRecordOpen] = useState(false);
  const chip = (id: string) => {
    const task = view.byId.get(id);
    return task ? (
      <TaskChip
        task={task}
        onHover={props.onHover}
        onFocus={props.onFocus}
        active={props.selected === id}
      />
    ) : null;
  };
  const [conversations, setConversations] = useState(false);
  const [peek, setPeek] = useState<ConversationKey | null>(null);
  const owner = props.snapshot.role === "owner";
  const active: ConversationKey = {
    planId: view.plan.id,
    version: view.plan.version,
  };
  const leaves = view.tasks.filter((x) => x.kind === "leaf");
  const groups = view.tasks.filter((x) => x.kind === "group");
  const fp = view.plan.fingerprint;
  const record: { label: string; code: string }[] = [
    {
      label: t("panel.record.plan"),
      code: `${view.plan.id} · v${view.plan.version} · ${t(view.plan.complete ? "panel.record.complete" : "panel.record.incomplete")}`,
    },
    { label: t("panel.record.fingerprint"), code: `sha256:${fp}` },
    {
      label: t("panel.record.shape"),
      code: t("panel.record.shape.v", {
        groups: groups.length,
        tasks: leaves.length,
        links: view.edges.filter((e) => e.relation === "enables").length,
      }),
    },
    { label: t("panel.record.asOf"), code: f.date(props.snapshot.asOf) },
  ];
  // Sections: each top-level group with its descendants, then loose tasks.
  const top = view.tasks.filter((x) => x.parent === view.goalId);
  const descendants = (id: string): PlanTask[] =>
    view.tasks
      .filter((x) => x.parent === id)
      .flatMap((x) => [x, ...descendants(x.id)]);
  const sections = [
    ...top
      .filter((x) => x.kind === "group")
      .map((g) => ({ key: g.id, title: g.title, items: descendants(g.id) })),
    ...(top.some((x) => x.kind === "leaf")
      ? [
          {
            key: "loose",
            title: t("panel.loose"),
            items: top.filter((x) => x.kind === "leaf"),
          },
        ]
      : []),
  ];
  const answerDone = !props.building && props.tokens.length > 0;
  return (
    <section className="wg-panel" aria-label={view.project.name}>
      <header className="wg-panel-head">
        <h2 className="text-card-title font-medium">{t("pm.active")}</h2>
        <div className="wg-panel-tools">
          {owner && (
            <button
              className="wg-icon-button"
              aria-label={t("conv.open")}
              title={t("conv.title")}
              aria-pressed={conversations}
              onClick={() => {
                setConversations((open) => !open);
                setPeek(null);
              }}
            >
              <Icon name="messages-square" />
            </button>
          )}
          <button
            className="wg-icon-button"
            aria-label={t("panel.collapse")}
            onClick={props.onClose}
          >
            <Icon name="x" />
          </button>
        </div>
      </header>
      {conversations ? (
        <div className="wg-thread wg-thread-conv">
          {peek ? (
            <DraftPeek
              project={props.snapshot.project.id}
              target={peek}
              onBack={() => setPeek(null)}
            />
          ) : (
            <Conversations
              project={props.snapshot.project.id}
              selected={active}
              onNew={() => undefined}
              onSelect={(c) => {
                if (sameConversation(c, active)) setConversations(false);
                else setPeek({ planId: c.planId, version: c.version });
              }}
            />
          )}
        </div>
      ) : (
        <div className="wg-thread">
          {view.project.goal.trim() && (
            <p className="wg-bubble">{view.project.goal}</p>
          )}
          {reading || recordOpen ? (
            <div className="wg-steps">
              <button
                className="wg-steps-toggle"
                onClick={() => !reading && setRecordOpen(false)}
                aria-expanded
              >
                {t("panel.record")}
                <Icon name="chevron-down" />
              </button>
              {record.map((s, i) =>
                i > linesDone ? null : (
                  <div
                    className="wg-step"
                    key={s.label}
                    data-state={i < linesDone ? "done" : "active"}
                  >
                    <div className="wg-step-title">
                      <span className="wg-step-mark" aria-hidden="true" />
                      {s.label}
                    </div>
                    <pre>
                      <code>{s.code}</code>
                    </pre>
                  </div>
                ),
              )}
            </div>
          ) : (
            <button
              className="wg-steps-toggle"
              aria-expanded={false}
              onClick={() => setRecordOpen(true)}
            >
              {t("panel.record")}
              <Icon name="chevron-right" />
            </button>
          )}
          {props.tokens.length > 0 && (
            <div className="wg-answer" data-streaming={props.streaming}>
              <p>
                {props.tokens.map((s, i) =>
                  "task" in s ? (
                    <span key={i}> {chip(s.task)} </span>
                  ) : (
                    <Bold key={i} text={s.text} />
                  ),
                )}
              </p>
              {answerDone && (
                <div className="wg-sections">
                  {sections.map((g) => (
                    <div key={g.key}>
                      <h4>{g.title}</h4>
                      {g.items.map((task) => (
                        <div className="wg-row" key={task.id}>
                          <span className="wg-muted">
                            {t(`kind.${task.kind}` as MessageKey)}
                          </span>
                          {chip(task.id)}
                          <span className="wg-status" data-status={task.status}>
                            <StatusMark status={task.status} />
                            {t(`status.${task.status}` as MessageKey)}
                          </span>
                        </div>
                      ))}
                    </div>
                  ))}
                  <p className="wg-muted">{t("panel.footer")}</p>
                </div>
              )}
            </div>
          )}
        </div>
      )}
      <footer className="wg-panel-foot">
        <p>
          <Icon name="lock" />
          {t("panel.immutable")}
        </p>
        {props.building ? (
          <button className="wg-stop" onClick={props.onSkip}>
            {t("panel.skip")} <span aria-hidden="true">■</span>
          </button>
        ) : (
          <button className="wg-chip-button" onClick={props.onReplay}>
            <Icon name="rotate-ccw" />
            {t("panel.replay")}
          </button>
        )}
      </footer>
    </section>
  );
}

function Bold({ text }: { text: string }) {
  const parts = text.split("**");
  return <>{parts.map((p, i) => (i % 2 ? <strong key={i}>{p}</strong> : p))}</>;
}

/**
 * RC-10: a read-only look at an earlier draft beside the active plan. It can
 * never be activated from here; supersession is not implemented.
 */
function DraftPeek(props: {
  project: string;
  target: ConversationKey;
  onBack: () => void;
}) {
  const t = useT();
  const [review, setReview] = useState<PlanReview | null | "failed">(null);
  const [loaded, setLoaded] = useState(false);
  const { project, target } = props;
  useEffect(() => {
    let live = true;
    setLoaded(false);
    humanSession
      .planReviewAt(project, target.planId, target.version)
      .then((r) => live && setReview(r))
      .catch(() => live && setReview("failed"))
      .finally(() => live && setLoaded(true));
    return () => {
      live = false;
    };
  }, [project, target]);
  return (
    <div className="wg-peek">
      <button className="wg-steps-toggle" onClick={props.onBack}>
        <Icon name="arrow-left" />
        {t("conv.back")}
      </button>
      {!loaded ? (
        <Skeleton label={t("conv.loading")} />
      ) : review === "failed" ? (
        <Notice tone="fail" role="alert">
          {t("conv.failed")}
        </Notice>
      ) : review === null ? (
        <p className="wg-muted">{t("conv.gone")}</p>
      ) : (
        <>
          <p className="wg-bubble" data-missing={review.goal === null}>
            {review.goal ?? t("conv.noGoal")}
          </p>
          <p className="wg-muted">
            {t("conv.meta", {
              v: review.version,
              state: t(review.head ? "conv.state.head" : "conv.state.draft"),
            })}
          </p>
          <Notice tone="wait" role="status">
            {t("conv.peek.note")}
          </Notice>
          <h4>{t("conv.peek.tasks", { n: review.tasks.length })}</h4>
          <ul className="wg-peek-tasks">
            {review.tasks.map((task) => (
              <li key={task.id}>
                <span className="wg-muted">
                  {t(`kind.${task.kind}` as MessageKey)}
                </span>
                <span>{task.title}</span>
              </li>
            ))}
          </ul>
        </>
      )}
    </div>
  );
}
