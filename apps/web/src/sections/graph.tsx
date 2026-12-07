import {
  memo,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
} from "react";
import {
  Background,
  BackgroundVariant,
  EdgeLabelRenderer,
  Handle,
  Position,
  ReactFlow,
  getBezierPath,
  useReactFlow,
  useViewport,
  type Edge,
  type EdgeProps,
  type Node,
  type NodeChange,
  type NodeProps,
} from "@xyflow/react";
import {
  depthOf,
  hierarchyOrder,
  type Kind,
  type PlanTask,
  type PlanView,
} from "./plan";
import { Icon, type IconName } from "../components/ui/icon";
import { reducedMotion } from "../platform/motion";
import {
  LAYOUT_MODES,
  NODE_H,
  NODE_W,
  lineage,
  type Direction,
  type Layout,
  type LayoutMode,
} from "./layout";
import { useT, type MessageKey } from "../i18n/locale";

export { Icon };
export const kindIcon: Record<Kind, IconName> = {
  goal: "target",
  group: "boxes",
  leaf: "code-xml",
};

type Flags = {
  dim: boolean;
  selected: boolean;
  revealed: boolean;
};
type TaskNodeData = Flags & { task: PlanTask; direction: Direction };
type TaskNodeType = Node<TaskNodeData, "task">;
type RelEdgeData = {
  from: Kind;
  to: Kind;
  label: string;
  relation: string;
  dim: boolean;
  revealed: boolean;
};
type RelEdgeType = Edge<RelEdgeData, "rel">;

export function StatusMark({ status }: { status: PlanTask["status"] }) {
  return status === "running" ? (
    <span className="wg-live" aria-hidden="true">
      {Array.from({ length: 9 }, (_, i) => (
        <i key={i} />
      ))}
    </span>
  ) : (
    <span className="wg-dot" data-status={status} aria-hidden="true" />
  );
}

const TaskNode = memo(function TaskNode({ data }: NodeProps<TaskNodeType>) {
  const t = useT();
  const task = data.task;
  const vertical = data.direction === "TB";
  return (
    <div
      className="wg-node"
      data-kind={task.kind}
      data-status={task.status}
      data-dim={data.dim}
      data-selected={data.selected}
      data-revealed={data.revealed}
    >
      <Handle
        type="target"
        position={vertical ? Position.Top : Position.Left}
        isConnectable={false}
        className="wg-handle"
      />
      <span className="wg-node-icon">
        <Icon name={kindIcon[task.kind]} />
      </span>
      <span className="wg-node-text">
        <small>
          {t(`kind.${task.kind}` as MessageKey)}
          {task.kind !== "goal" && <b>{task.id}</b>}
        </small>
        <strong>{task.title}</strong>
      </span>
      {task.kind !== "goal" && (
        <span
          className="wg-node-status"
          title={t(`status.${task.status}` as MessageKey)}
        >
          <StatusMark status={task.status} />
        </span>
      )}
      <Handle
        type="source"
        position={vertical ? Position.Bottom : Position.Right}
        isConnectable={false}
        className="wg-handle"
      />
    </div>
  );
});

const RelEdge = memo(function RelEdge(props: EdgeProps<RelEdgeType>) {
  const { id, data } = props;
  const [path, lx, ly] = getBezierPath({
    sourceX: props.sourceX,
    sourceY: props.sourceY,
    sourcePosition: props.sourcePosition,
    targetX: props.targetX,
    targetY: props.targetY,
    targetPosition: props.targetPosition,
    curvature: 0.32,
  });
  if (!data) return null;
  return (
    <>
      <defs>
        <linearGradient
          id={`g-${id}`}
          gradientUnits="userSpaceOnUse"
          x1={props.sourceX}
          y1={props.sourceY}
          x2={props.targetX}
          y2={props.targetY}
        >
          <stop offset="0" className={`wg-stop-${data.from}`} />
          <stop offset="1" className={`wg-stop-${data.to}`} />
        </linearGradient>
      </defs>
      <path
        d={path}
        pathLength={1}
        fill="none"
        stroke={`url(#g-${id})`}
        className="wg-edge"
        data-relation={data.relation}
        data-dim={data.dim}
        data-revealed={data.revealed}
      />
      {data.relation === "enables" && (
        <EdgeLabelRenderer>
          <div
            className="wg-edge-label"
            data-dim={data.dim}
            data-revealed={data.revealed}
            style={{
              transform: `translate(-50%, -50%) translate(${lx}px, ${ly}px)`,
            }}
          >
            {data.label}
          </div>
        </EdgeLabelRenderer>
      )}
    </>
  );
});

const nodeTypes = { task: TaskNode };
const reduced = reducedMotion;
const easeInOut = (p: number) =>
  p < 0.5 ? 4 * p * p * p : 1 - Math.pow(-2 * p + 2, 3) / 2;
/** Overshooting ease (back-out) for the spring home after a drag. */
const springOut = (p: number) => {
  const c1 = 1.70158 * 1.15;
  const c3 = c1 + 1;
  return 1 + c3 * Math.pow(p - 1, 3) + c1 * Math.pow(p - 1, 2);
};
const edgeTypes = { rel: RelEdge };

export interface CanvasProps {
  /** A frozen draft under Owner review, not yet the activated plan. */
  draft?: boolean;
  view: PlanView;
  tasks: PlanTask[];
  layout: Layout;
  mode: LayoutMode;
  onMode: (mode: LayoutMode) => void;
  revealed: number;
  building: boolean;
  selected: string | null;
  onSelect: (id: string | null) => void;
  hovered: string | null;
  onHover: (id: string | null) => void;
  focus: { id: string; seq: number } | null;
  panelOpen: boolean;
  onOpenPanel: () => void;
  /** Absent for a draft under review: no task can run yet. */
  onOpenExecution?: ((id: string) => void) | undefined;
}

export function Canvas(props: CanvasProps) {
  const t = useT();
  const flow = useReactFlow<TaskNodeType, RelEdgeType>();
  const wrapper = useRef<HTMLDivElement>(null);
  // Promote the viewport to a GPU layer only while it moves (smooth pan and
  // zoom), then drop it so the browser repaints sharply at the final scale.
  // Set on the element directly: a React state change here would re-render
  // the whole canvas twice per gesture.
  const onMoveStart = useCallback(() => {
    if (wrapper.current) wrapper.current.dataset.moving = "true";
  }, []);
  const onMoveEnd = useCallback(() => {
    if (wrapper.current) delete wrapper.current.dataset.moving;
  }, []);
  const [view, setView] = useState<"graph" | "table">("graph");
  const { layout } = props;
  const order = useMemo(
    () => new Map(layout.order.map((id, i) => [id, i])),
    [layout],
  );
  const isRevealed = useCallback(
    (id: string) => (order.get(id) ?? 0) < props.revealed,
    [order, props.revealed],
  );
  const highlight = props.hovered ?? props.selected;
  const related = useMemo(
    () => (highlight ? lineage(highlight, layout.edges) : null),
    [highlight, layout],
  );
  const kinds = useMemo(
    () => new Map(props.tasks.map((task) => [task.id, task.kind])),
    [props.tasks],
  );

  // A hidden canvas has no size; fitting it would produce a NaN viewport.
  const visible = () => (wrapper.current?.clientWidth ?? 0) > 0;
  // Positions live in state so that layout changes and the drag spring can be
  // animated frame by frame; edges then follow every node exactly.
  const [positions, setPositions] = useState(() => new Map(layout.positions));
  const [measured, setMeasured] = useState(
    () => new Map<string, { width: number; height: number }>(),
  );
  const [dragging, setDragging] = useState<string | null>(null);
  const positionsRef = useRef(positions);
  positionsRef.current = positions;
  const frame = useRef(0);
  const animateTo = useCallback(
    (
      targets: Map<string, { x: number; y: number }>,
      ms: number,
      ease: (p: number) => number,
    ) => {
      cancelAnimationFrame(frame.current);
      const from = new Map(positionsRef.current);
      if (ms === 0 || reduced()) {
        setPositions(new Map(targets));
        return;
      }
      const start = performance.now();
      const step = () => {
        const p = Math.min(1, (performance.now() - start) / ms);
        const e = ease(p);
        const next = new Map<string, { x: number; y: number }>();
        for (const [id, b] of targets) {
          const a = from.get(id) ?? b;
          next.set(id, { x: a.x + (b.x - a.x) * e, y: a.y + (b.y - a.y) * e });
        }
        setPositions(next);
        if (p < 1) frame.current = requestAnimationFrame(step);
      };
      frame.current = requestAnimationFrame(step);
    },
    [],
  );
  useEffect(() => () => cancelAnimationFrame(frame.current), []);

  const nodes = useMemo<TaskNodeType[]>(
    () =>
      props.tasks.map((task) => ({
        id: task.id,
        type: "task",
        position: positions.get(task.id) ?? { x: 0, y: 0 },
        width: NODE_W,
        height: NODE_H,
        ...(measured.has(task.id) ? { measured: measured.get(task.id)! } : {}),
        selected: props.selected === task.id,
        dragging: dragging === task.id,
        data: {
          task,
          direction: layout.direction,
          dim: related ? !related.has(task.id) : false,
          selected: props.selected === task.id,
          revealed: isRevealed(task.id),
        },
      })),
    [
      props.tasks,
      positions,
      measured,
      props.selected,
      dragging,
      layout,
      related,
      isRevealed,
    ],
  );

  const edges = useMemo<RelEdgeType[]>(
    () =>
      layout.edges.map((e) => ({
        id: e.id,
        source: e.source,
        target: e.target,
        type: "rel",
        selectable: false,
        focusable: false,
        data: {
          from: kinds.get(e.source) ?? "leaf",
          to: kinds.get(e.target) ?? "leaf",
          label: t(`rel.${e.relation}` as MessageKey),
          relation: e.relation,
          dim: related
            ? !(related.has(e.source) && related.has(e.target))
            : false,
          revealed: isRevealed(e.source) && isRevealed(e.target),
        },
      })),
    [layout, kinds, related, isRevealed, t],
  );

  // Layout change: every card glides to its new place, then the view refits.
  const firstLayout = useRef(true);
  useEffect(() => {
    if (firstLayout.current) {
      firstLayout.current = false;
      return;
    }
    animateTo(layout.positions, 650, easeInOut);
    // Fit the destination, not the frame in between.
    if (visible())
      void flow.fitBounds(layout.bounds, { duration: 650, padding: 0.16 });
  }, [layout, flow, animateTo]);

  // The canvas can be hidden (phone tab) or resized (collapsed panel). Refit
  // when it appears or changes width, unless a focus request is waiting: then
  // the requested task wins.
  const pendingFocus = useRef<string | null>(null);
  const layoutRef = useRef(layout);
  layoutRef.current = layout;
  useEffect(() => {
    const el = wrapper.current;
    if (!el) return;
    let width = el.clientWidth;
    const observer = new ResizeObserver(() => {
      const now = el.clientWidth;
      const appeared = width === 0 && now > 0;
      const resized = width > 0 && Math.abs(now - width) > 40;
      width = now;
      if (!appeared && !resized) return;
      const id = pendingFocus.current;
      pendingFocus.current = null;
      const p = id ? layoutRef.current.positions.get(id) : undefined;
      if (p)
        void flow.setCenter(p.x + NODE_W / 2, p.y + NODE_H / 2, {
          zoom: 1.3,
          duration: 450,
        });
      else
        void flow.fitBounds(layoutRef.current.bounds, {
          duration: 300,
          padding: 0.18,
        });
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, [flow, view]);

  // Keep the growing plan in view while it is being built.
  useEffect(() => {
    if (props.building && props.revealed > 0 && visible())
      void flow.fitView({ duration: 350, padding: 0.22, maxZoom: 1 });
  }, [props.building, props.revealed, flow]);

  // Focus requests from the narrative panel. Only a new request moves the view.
  useEffect(() => {
    if (!props.focus) return;
    if (!visible()) {
      pendingFocus.current = props.focus.id;
      return;
    }
    const p = layoutRef.current.positions.get(props.focus.id);
    if (p)
      void flow.setCenter(p.x + NODE_W / 2, p.y + NODE_H / 2, {
        zoom: 1.3,
        duration: 650,
      });
  }, [props.focus, flow]);

  // Drag: the card tilts with its horizontal velocity and springs back home.
  const drag = useRef<{ x: number; t: number; tilt: number; timer?: number }>({
    x: 0,
    t: 0,
    tilt: 0,
  });
  const cardOf = (id: string) =>
    wrapper.current?.querySelector<HTMLElement>(
      `.react-flow__node[data-id="${CSS.escape(id)}"] .wg-node`,
    );
  const onNodesChange = useCallback((changes: NodeChange<TaskNodeType>[]) => {
    const moved = changes.filter(
      (c): c is Extract<NodeChange<TaskNodeType>, { type: "position" }> =>
        c.type === "position" && c.position !== undefined,
    );
    if (moved.length)
      setPositions((m) => {
        const next = new Map(m);
        for (const c of moved) next.set(c.id, c.position!);
        return next;
      });
    const sized = changes.filter(
      (c): c is Extract<NodeChange<TaskNodeType>, { type: "dimensions" }> =>
        c.type === "dimensions" && c.dimensions !== undefined,
    );
    if (sized.length)
      setMeasured((m) => {
        const next = new Map(m);
        for (const c of sized) next.set(c.id, c.dimensions!);
        return next;
      });
  }, []);
  const onNodeDragStart = useCallback((_: unknown, node: TaskNodeType) => {
    cancelAnimationFrame(frame.current);
    setDragging(node.id);
    drag.current = { x: node.position.x, t: performance.now(), tilt: 0 };
  }, []);
  const onNodeDrag = useCallback((_: unknown, node: TaskNodeType) => {
    const d = drag.current;
    const now = performance.now();
    const velocity = (node.position.x - d.x) / Math.max(8, now - d.t);
    const target = Math.max(-14, Math.min(14, velocity * 16));
    d.tilt = d.tilt * 0.55 + target * 0.45;
    d.x = node.position.x;
    d.t = now;
    cardOf(node.id)?.style.setProperty("--tilt", `${d.tilt.toFixed(2)}deg`);
    window.clearTimeout(d.timer);
    d.timer = window.setTimeout(() => {
      d.tilt = 0;
      cardOf(node.id)?.style.setProperty("--tilt", "0deg");
    }, 90);
  }, []);
  const onNodeDragStop = useCallback(
    (_: unknown, node: TaskNodeType) => {
      window.clearTimeout(drag.current.timer);
      cardOf(node.id)?.style.setProperty("--tilt", "0deg");
      setDragging(null);
      // The activated plan is immutable: a dragged card always returns home.
      animateTo(layout.positions, 620, springOut);
    },
    [layout, animateTo],
  );

  return (
    <section
      className="wg-canvas"
      aria-label={t(props.draft ? "canvas.labelDraft" : "canvas.label", {
        plan: props.view.plan.id,
      })}
    >
      <QueryBar
        building={props.building}
        draft={props.draft === true}
        plan={props.view.plan}
      />
      <div className="wg-segment" role="tablist" aria-label={t("canvas.view")}>
        {(["graph", "table"] as const).map((v) => (
          <button
            key={v}
            role="tab"
            aria-selected={view === v}
            onClick={() => setView(v)}
          >
            {t(v === "graph" ? "canvas.graph" : "canvas.hierarchy")}
          </button>
        ))}
      </div>
      {view === "graph" ? (
        <div className="wg-flow" ref={wrapper}>
          <ReactFlow<TaskNodeType, RelEdgeType>
            nodes={nodes}
            edges={edges}
            nodeTypes={nodeTypes}
            edgeTypes={edgeTypes}
            onNodesChange={onNodesChange}
            onNodeDragStart={onNodeDragStart}
            onNodeDrag={onNodeDrag}
            onNodeDragStop={onNodeDragStop}
            onNodeClick={(_, n) => props.onSelect(n.id)}
            onNodeMouseEnter={(_, n) => props.onHover(n.id)}
            onNodeMouseLeave={() => props.onHover(null)}
            onPaneClick={() => props.onSelect(null)}
            nodesConnectable={false}
            elementsSelectable
            fitView
            fitViewOptions={{ padding: 0.22, maxZoom: 1 }}
            onMoveStart={onMoveStart}
            onMoveEnd={onMoveEnd}
            minZoom={0.25}
            maxZoom={2.6}
            proOptions={{ hideAttribution: true }}
          >
            <Background
              variant={BackgroundVariant.Dots}
              gap={22}
              size={1.2}
              className="wg-dots"
            />
          </ReactFlow>
          {props.revealed === 0 && (
            <div className="wg-traversing" role="status">
              <span className="wg-spinner" aria-hidden="true" />
              {t("canvas.traversing")}
            </div>
          )}
          <div className="wg-bottom-left">
            {!props.panelOpen && (
              <button className="wg-chip-button" onClick={props.onOpenPanel}>
                <Icon name="panel-left" />
                {t("panel.open")}
              </button>
            )}
            <LayoutMenu mode={props.mode} onMode={props.onMode} />
          </div>
          <ZoomBar />
          {props.selected && (
            <Inspector
              view={props.view}
              task={props.tasks.find((x) => x.id === props.selected)!}
              onClose={() => props.onSelect(null)}
              onOpenExecution={props.onOpenExecution}
            />
          )}
        </div>
      ) : (
        <PlanTable
          view={props.view}
          tasks={props.tasks}
          layout={layout}
          onSelect={(id) => {
            props.onSelect(id);
            setView("graph");
          }}
        />
      )}
    </section>
  );
}

function QueryBar({
  building,
  draft,
  plan,
}: {
  building: boolean;
  draft: boolean;
  plan: PlanView["plan"];
}) {
  const t = useT();
  const fp = plan.fingerprint;
  return (
    <div className="wg-query" tabIndex={0}>
      <code className="wg-query-line">
        <span className="tok-k">PLAN</span>{" "}
        <span className="tok-l">{plan.id}</span>
        <span className="tok-p">(</span>
        <span className="tok-r">v{plan.version}</span>
        <span className="tok-p">) · </span>
        <span className="tok-k">sha256</span>
        <span className="tok-p">:</span>
        <span className="tok-s">{fp}</span>
      </code>
      <div className="wg-query-full" aria-hidden="true">
        <code>
          <span className="tok-k">PLAN</span>{" "}
          <span className="tok-l">{plan.id}</span>{" "}
          <span className="tok-p">{"{"}</span>
          {"\n  "}
          <span className="tok-r">{t("canvas.query.version")}</span>:{" "}
          <span className="tok-s">{plan.version}</span>
          {"\n  "}
          <span className="tok-r">{t("canvas.query.complete")}</span>:{" "}
          <span className="tok-s">{String(plan.complete)}</span>
          {"\n  "}
          <span className="tok-r">{t("canvas.query.fingerprint")}</span>:{" "}
          <span className="tok-s">{fp}</span>
          {"\n"}
          <span className="tok-p">{"}"}</span>
        </code>
      </div>
      <span
        className="wg-run-state"
        data-state={building ? "building" : draft ? "draft" : "done"}
      >
        <i aria-hidden="true" />
        {t(
          building
            ? "canvas.building"
            : draft
              ? "canvas.draft"
              : "canvas.activated",
        )}
      </span>
    </div>
  );
}

function LayoutMenu({
  mode,
  onMode,
}: {
  mode: LayoutMode;
  onMode: (m: LayoutMode) => void;
}) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const menu = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement;
      if (target.closest("input, textarea, [contenteditable]")) return;
      const index = Number(e.key) - 1;
      const chosen = LAYOUT_MODES[index];
      if (chosen) {
        onMode(chosen);
        setOpen(false);
      } else if (e.key === "l" || e.key === "L") setOpen((o) => !o);
      else if (e.key === "Escape") setOpen(false);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onMode]);
  useEffect(() => {
    if (!open) return;
    const close = (e: PointerEvent) => {
      if (!menu.current?.contains(e.target as globalThis.Node)) setOpen(false);
    };
    window.addEventListener("pointerdown", close);
    return () => window.removeEventListener("pointerdown", close);
  }, [open]);
  return (
    <div className="wg-layout" ref={menu}>
      <button
        className="wg-chip-button"
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => setOpen((o) => !o)}
      >
        <kbd>L</kbd>
        <span className="wg-muted">{t("canvas.layout")}</span>
        {t(`layout.${mode}` as MessageKey)}
      </button>
      <div className="wg-menu" role="menu" data-open={open}>
        {LAYOUT_MODES.map((m, i) => (
          <button
            key={m}
            role="menuitemradio"
            aria-checked={m === mode}
            tabIndex={open ? 0 : -1}
            onClick={() => {
              onMode(m);
              setOpen(false);
            }}
          >
            <LayoutGlyph mode={m} />
            <span>
              <strong>{t(`layout.${m}` as MessageKey)}</strong>
              <small>{t(`layout.${m}.d` as MessageKey)}</small>
            </span>
            <kbd>{i + 1}</kbd>
          </button>
        ))}
      </div>
    </div>
  );
}

/** Small drawn previews of each layout, in the node-kind colors. */
function LayoutGlyph({ mode }: { mode: LayoutMode }) {
  const tb = mode === "tree" || mode === "execution";
  const rev = mode === "execution" || mode === "timeline";
  const k = rev
    ? ["leaf", "leaf", "group", "goal"]
    : ["goal", "group", "leaf", "leaf"];
  const cells = tb
    ? [
        [9, 2],
        [9, 9],
        [3, 16],
        [15, 16],
      ]
    : [
        [2, 9],
        [9, 9],
        [16, 3],
        [16, 15],
      ];
  if (rev) cells.reverse();
  return (
    <svg className="wg-glyph" viewBox="0 0 22 22" aria-hidden="true">
      {cells.map(([x, y], i) => (
        <rect
          key={i}
          x={x}
          y={y}
          width="5"
          height="4"
          rx="1.2"
          className={`wg-fill-${k[i]}`}
        />
      ))}
    </svg>
  );
}

function ZoomBar() {
  const t = useT();
  const flow = useReactFlow();
  const { zoom } = useViewport();
  return (
    <div className="wg-zoom">
      <button
        aria-label={t("canvas.zoomOut")}
        onClick={() => void flow.zoomOut({ duration: 200 })}
      >
        <Icon name="minus" />
      </button>
      <output aria-live="off">{Math.round(zoom * 100)}%</output>
      <button
        aria-label={t("canvas.zoomIn")}
        onClick={() => void flow.zoomIn({ duration: 200 })}
      >
        <Icon name="plus" />
      </button>
      <span className="wg-sep" />
      <button
        aria-label={t("canvas.reset")}
        onClick={() => void flow.zoomTo(1, { duration: 300 })}
      >
        100%
      </button>
      <button
        aria-label={t("canvas.fit")}
        onClick={() => void flow.fitView({ duration: 500, padding: 0.18 })}
      >
        <Icon name="scan" />
      </button>
    </div>
  );
}

function Inspector({
  view,
  task,
  onClose,
  onOpenExecution,
}: {
  view: PlanView;
  task: PlanTask;
  onClose: () => void;
  /** Absent for a draft under review: no task can run yet. */
  onOpenExecution?: ((id: string) => void) | undefined;
}) {
  const t = useT();
  // Keyboard focus moves to the inspector without scrolling the page: the
  // browser would otherwise scroll the close button into view, wherever the
  // reader was (a task picked in the tree below the diagram).
  const closeRef = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    closeRef.current?.focus({ preventScroll: true });
  }, [task.id]);
  // Whatever opened the inspector gets focus back when it closes.
  const [opener] = useState(() =>
    document.activeElement instanceof HTMLElement
      ? document.activeElement
      : null,
  );
  const close = () => {
    onClose();
    requestAnimationFrame(() => {
      // A table row opener is gone once the graph shows; fall back to the
      // task's own node so keyboard users keep their place.
      const target = opener?.isConnected
        ? opener
        : document.querySelector<HTMLElement>(
            `.react-flow__node[data-id="${CSS.escape(task.id)}"]`,
          );
      target?.focus({ preventScroll: true });
    });
  };
  const onKey = (e: ReactKeyboardEvent) => {
    if (e.key === "Escape") close();
  };
  return (
    <aside
      className="wg-inspector"
      aria-label={task.title}
      onKeyDown={onKey}
      key={task.id}
    >
      <header>
        <span className="wg-muted">{t("inspector.count")}</span>
        <button
          ref={closeRef}
          aria-label={t("inspector.close")}
          onClick={close}
        >
          <Icon name="x" />
        </button>
      </header>
      <div className="wg-inspector-title">
        <strong>{task.title}</strong>
        <code>
          {task.kind === "goal"
            ? view.project.id
            : `${view.plan.id}/${task.id}`}
        </code>
      </div>
      <div className="wg-tags">
        <span className="wg-tag" data-kind={task.kind}>
          <Icon name={kindIcon[task.kind]} />
          {t(`kind.${task.kind}` as MessageKey)}
        </span>
        {task.kind !== "goal" && (
          <span className="wg-status" data-status={task.status}>
            <StatusMark status={task.status} />
            {t(`status.${task.status}` as MessageKey)}
          </span>
        )}
      </div>
      {task.kind === "group" && (
        <p className="wg-note">{t("inspector.group")}</p>
      )}
      {task.detail && (
        <Field label={t("inspector.goal")}>
          <span>{task.detail}</span>
        </Field>
      )}
      {task.scope.length > 0 && (
        <Field label={t("inspector.scope")}>
          {task.scope.map((s) => (
            <code key={s}>{s}</code>
          ))}
        </Field>
      )}
      {task.criteria.length > 0 && (
        <Field label={t("inspector.criteria")}>
          {task.criteria.map((s) => (
            <span key={s}>{s}</span>
          ))}
        </Field>
      )}
      {task.model && (
        <Field label={t("inspector.model")}>
          <span>
            {[task.model, task.mode?.toUpperCase(), task.effort]
              .filter(Boolean)
              .join(" · ")}
          </span>
        </Field>
      )}
      {task.attempts !== null && (
        <Field label={t("inspector.attempts")}>
          <span>{task.attempts}</span>
        </Field>
      )}
      {task.blockers.length > 0 && (
        <Field label={t("inspector.blockers")}>
          {task.blockers.map((s) => (
            <span key={s}>{s}</span>
          ))}
        </Field>
      )}
      {task.kind === "leaf" && onOpenExecution && (
        <footer>
          <button
            className="wg-chip-button"
            onClick={() => onOpenExecution(task.id)}
          >
            {t("inspector.open")} <Icon name="arrow-right" />
          </button>
        </footer>
      )}
    </aside>
  );
}

function Field({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="wg-field">
      <span>{label}</span>
      <div>{children}</div>
    </div>
  );
}

function PlanTable({
  view,
  tasks,
  layout,
  onSelect,
}: {
  view: PlanView;
  tasks: PlanTask[];
  layout: Layout;
  onSelect: (id: string) => void;
}) {
  const t = useT();
  const title = new Map(tasks.map((x) => [x.id, x.title]));
  return (
    <div className="wg-tables">
      <section className="wg-table-card">
        <h3>
          {t("table.tasks")} <span className="wg-count">{tasks.length}</span>
        </h3>
        <table>
          <thead>
            <tr>
              <th>{t("table.kind")}</th>
              <th>{t("table.id")}</th>
              <th>{t("table.title")}</th>
              <th>{t("table.status")}</th>
              <th>{t("table.attempts")}</th>
            </tr>
          </thead>
          <tbody>
            {hierarchyOrder(view).map((x) => (
              <tr key={x.id} data-ui="task-row">
                <td
                  style={{ paddingInlineStart: 14 + depthOf(view, x.id) * 16 }}
                >
                  <span className="wg-kind-dot" data-kind={x.kind} />
                  {t(`kind.${x.kind}` as MessageKey)}
                </td>
                <td>
                  <button className="wg-link" onClick={() => onSelect(x.id)}>
                    <code>{x.id}</code>
                  </button>
                </td>
                <td>{x.title}</td>
                <td>
                  {x.kind !== "goal" && (
                    <span className="wg-status" data-status={x.status}>
                      <StatusMark status={x.status} />
                      {t(`status.${x.status}` as MessageKey)}
                    </span>
                  )}
                </td>
                <td>
                  <code>{x.attempts ?? "—"}</code>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </section>
      <section className="wg-table-card">
        <h3>
          {t("table.relations")}{" "}
          <span className="wg-count">{layout.edges.length}</span>
        </h3>
        <table>
          <thead>
            <tr>
              <th>{t("table.from")}</th>
              <th>{t("table.relation")}</th>
              <th>{t("table.to")}</th>
            </tr>
          </thead>
          <tbody>
            {layout.edges.map((e) => (
              <tr key={e.id}>
                <td>{title.get(e.source)}</td>
                <td>
                  <code className="wg-rel" data-relation={e.relation}>
                    {t(`rel.${e.relation}` as MessageKey)}
                  </code>
                </td>
                <td>{title.get(e.target)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </section>
    </div>
  );
}
