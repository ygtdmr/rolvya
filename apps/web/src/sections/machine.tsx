import {
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type PointerEvent,
} from "react";
import { Icon, type IconName } from "../components/ui/icon";
import { useT, type MessageKey } from "../i18n/locale";
import {
  duration,
  type MachineState,
  type Transition,
} from "./execution-model";

/**
 * Attempt state machine, drawn as a fixed diagram: every documented state has
 * a place, so a task's history reads the same way across tasks. Reached
 * states show time and visits; transitions show how often they fired.
 */
const CARD_W = 170;
const POP_W = 270;
const COL = 226;
const ROW = [0, 124];
const STAGE = { x: -64, y: -58, w: 1186, h: 248 };
const MAX_ZOOM = 3;

export const STATES: MachineState[] = [
  "ready",
  "admitted",
  "running",
  "awaiting_verification",
  "accepted",
  "blocked",
  "unknown",
  "fenced",
  "terminated",
];
const CELL: Record<MachineState, [number, number]> = {
  ready: [0, 0],
  admitted: [1, 0],
  running: [2, 0],
  awaiting_verification: [3, 0],
  accepted: [4, 0],
  blocked: [0, 1],
  unknown: [2, 1],
  fenced: [3, 1],
  terminated: [4, 1],
};
export const STATE_ICON: Record<MachineState, IconName> = {
  ready: "circle-dashed",
  admitted: "lock-keyhole",
  running: "cloud",
  awaiting_verification: "shield-check",
  accepted: "circle-check",
  blocked: "user-round",
  unknown: "triangle-alert",
  fenced: "shield-off",
  terminated: "circle-x",
};

type Point = [number, number];
interface Anchor {
  x: number;
  y: number;
  below: boolean;
}
interface Route {
  from: MachineState;
  to: MachineState;
  points: Point[];
  pill: Point;
}
const R = (
  from: MachineState,
  to: MachineState,
  points: Point[],
  pill?: Point,
): Route => {
  const [a, b] = [points[0]!, points[points.length - 1]!];
  return {
    from,
    to,
    points,
    pill: pill ?? [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2],
  };
};
const ROUTES: Route[] = [
  R("ready", "admitted", [
    [170, 29],
    [226, 29],
  ]),
  R("admitted", "running", [
    [396, 29],
    [452, 29],
  ]),
  R("running", "awaiting_verification", [
    [622, 29],
    [678, 29],
  ]),
  R("awaiting_verification", "accepted", [
    [848, 29],
    [904, 29],
  ]),
  R("ready", "blocked", [
    [62, 58],
    [62, 124],
  ]),
  R("blocked", "ready", [
    [108, 124],
    [108, 58],
  ]),
  R("running", "unknown", [
    [514, 58],
    [514, 124],
  ]),
  R("unknown", "running", [
    [560, 124],
    [560, 58],
  ]),
  R("unknown", "fenced", [
    [622, 153],
    [678, 153],
  ]),
  R("fenced", "terminated", [
    [848, 153],
    [904, 153],
  ]),
  R(
    "running",
    "fenced",
    [
      [592, 58],
      [592, 80],
      [743, 80],
      [743, 124],
    ],
    [668, 80],
  ),
  R(
    "awaiting_verification",
    "terminated",
    [
      [818, 58],
      [818, 80],
      [969, 80],
      [969, 124],
    ],
    [893, 80],
  ),
  R(
    "running",
    "terminated",
    [
      [607, 58],
      [607, 102],
      [944, 102],
      [944, 124],
    ],
    [790, 102],
  ),
  R(
    "terminated",
    "ready",
    [
      [1074, 153],
      [1104, 153],
      [1104, -36],
      [85, -36],
      [85, 0],
    ],
    [595, -36],
  ),
];

/** Polyline with rounded corners. */
function roundedPath(points: Point[], radius = 9) {
  let d = `M${points[0]![0]},${points[0]![1]}`;
  for (let i = 1; i < points.length - 1; i++) {
    const [px, py] = points[i - 1]!;
    const [x, y] = points[i]!;
    const [nx, ny] = points[i + 1]!;
    const l1 = Math.hypot(x - px, y - py);
    const l2 = Math.hypot(nx - x, ny - y);
    const r = Math.min(radius, l1 / 2, l2 / 2);
    const a: Point = [x - ((x - px) / l1) * r, y - ((y - py) / l1) * r];
    const b: Point = [x + ((nx - x) / l2) * r, y + ((ny - y) / l2) * r];
    d += ` L${a[0]},${a[1]} Q${x},${y} ${b[0]},${b[1]}`;
  }
  const last = points[points.length - 1]!;
  return `${d} L${last[0]},${last[1]}`;
}

export interface MachineProps {
  current: MachineState | null;
  live: boolean;
  /** Seconds and visits per reached state. */
  totals: Map<MachineState, { seconds: number | null; visits: number }>;
  transitions: Map<string, Transition>;
  /** The transition that just fired, with a sequence number to replay it. */
  fired: { key: string; seq: number } | null;
  /** Unique id prefix for SVG definitions. */
  id: string;
}

export function StateMachine(props: MachineProps) {
  const t = useT();
  const outer = useRef<HTMLDivElement>(null);
  const stage = useRef<HTMLDivElement>(null);
  const frame = useRef<HTMLDivElement>(null);
  const [hover, setHover] = useState<
    | { kind: "state"; state: MachineState; at: Anchor }
    | { kind: "edge"; key: string; at: Anchor }
    | null
  >(null);
  // Popovers live outside the scrolling stage, so the card never clips them.
  // They are placed from the hovered element's box, below or above it.
  const anchor = (el: HTMLElement, below: boolean): Anchor => {
    const f = frame.current!.getBoundingClientRect();
    const r = el.getBoundingClientRect();
    const half = POP_W / 2 + 4;
    const x = Math.min(
      Math.max(r.left + r.width / 2 - f.left, half),
      Math.max(half, f.width - half),
    );
    return { x, y: below ? r.bottom - f.top + 8 : r.top - f.top - 8, below };
  };

  // Scale the fixed diagram to the available width; text stays vector. The
  // reader can zoom in from there (buttons, pinch or Ctrl + wheel) and pan
  // by dragging the background or scrolling.
  const [fit, setFit] = useState(1);
  const [zoom, setZoom] = useState(1);
  const scale = fit * zoom;
  // A zoom keeps the point under the pointer (or the frame centre) in place.
  const pivot = useRef<{ x: number; y: number; from: number } | null>(null);
  useLayoutEffect(() => {
    const el = outer.current;
    if (!el) return;
    const measure = () =>
      setFit(Math.min(1, Math.max(0.62, el.clientWidth / STAGE.w)));
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  useLayoutEffect(() => {
    const el = outer.current;
    const st = stage.current;
    if (!el || !st) return;
    st.style.setProperty("--sm-scale", String(scale));
    el.style.setProperty(
      "--sm-height",
      `${Math.min(STAGE.h * scale, Math.max(STAGE.h * fit, 360))}px`,
    );
    const p = pivot.current;
    pivot.current = null;
    if (p) {
      const k = scale / p.from;
      el.scrollLeft = (el.scrollLeft + p.x) * k - p.x;
      el.scrollTop = (el.scrollTop + p.y) * k - p.y;
    }
  }, [scale, fit]);
  const zoomTo = (next: number, at?: { x: number; y: number }) => {
    const el = outer.current;
    const value = Math.min(MAX_ZOOM, Math.max(1, next));
    if (!el || value === zoom) return;
    pivot.current = {
      x: at?.x ?? el.clientWidth / 2,
      y: at?.y ?? el.clientHeight / 2,
      from: scale,
    };
    setZoom(value);
  };
  const zoomValue = useRef(zoom);
  useLayoutEffect(() => {
    zoomValue.current = zoom;
  }, [zoom]);
  const zoomRef = useRef(zoomTo);
  useLayoutEffect(() => {
    zoomRef.current = zoomTo;
  });
  useEffect(() => {
    const el = outer.current;
    if (!el) return;
    // Trackpad pinch arrives as a wheel event with ctrlKey. A plain wheel
    // keeps scrolling the page.
    const wheel = (e: WheelEvent) => {
      if (!e.ctrlKey && !e.metaKey) return;
      e.preventDefault();
      const r = el.getBoundingClientRect();
      const factor = Math.exp(-e.deltaY / 240);
      zoomRef.current(zoomValue.current * factor, {
        x: e.clientX - r.left,
        y: e.clientY - r.top,
      });
    };
    el.addEventListener("wheel", wheel, { passive: false });
    return () => el.removeEventListener("wheel", wheel);
  }, []);

  // Drag the background to pan when the diagram is larger than the frame.
  const drag = useRef<{ id: number; x: number; y: number } | null>(null);
  const [panning, setPanning] = useState(false);
  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    const el = outer.current;
    if (
      !el ||
      e.button !== 0 ||
      (e.target as HTMLElement).closest("button") ||
      (el.scrollWidth <= el.clientWidth && el.scrollHeight <= el.clientHeight)
    )
      return;
    drag.current = { id: e.pointerId, x: e.clientX, y: e.clientY };
    el.setPointerCapture(e.pointerId);
    setPanning(true);
  };
  const onPointerMove = (e: PointerEvent<HTMLDivElement>) => {
    const d = drag.current;
    const el = outer.current;
    if (!d || !el || d.id !== e.pointerId) return;
    el.scrollLeft -= e.clientX - d.x;
    el.scrollTop -= e.clientY - d.y;
    d.x = e.clientX;
    d.y = e.clientY;
  };
  const endDrag = (e: PointerEvent<HTMLDivElement>) => {
    if (drag.current?.id !== e.pointerId) return;
    drag.current = null;
    setPanning(false);
  };

  // When the diagram is wider than the card (phone), keep the current state
  // in view.
  const { current } = props;
  useEffect(() => {
    const el = outer.current;
    if (!el || !current || el.scrollWidth <= el.clientWidth) return;
    const s =
      parseFloat(stage.current?.style.getPropertyValue("--sm-scale") ?? "") ||
      1;
    const [c] = CELL[current];
    const x = (c * COL - STAGE.x + CARD_W / 2) * s - el.clientWidth / 2;
    el.scrollTo({ left: Math.max(0, x), behavior: "smooth" });
  }, [current]);

  useEffect(() => {
    const close = (e: KeyboardEvent) => e.key === "Escape" && setHover(null);
    window.addEventListener("keydown", close);
    const el = outer.current;
    const hide = () => setHover(null);
    el?.addEventListener("scroll", hide, { passive: true });
    return () => {
      window.removeEventListener("keydown", close);
      el?.removeEventListener("scroll", hide);
    };
  }, []);

  const edgeOf = (key: string) => props.transitions.get(key);
  const exits = (s: MachineState) =>
    [...props.transitions.values()].filter((tr) => tr.from === s);

  return (
    <div className="wg-sm-frame" ref={frame}>
      <div
        className="wg-sm"
        ref={outer}
        data-zoomed={zoom > 1}
        data-panning={panning}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={endDrag}
        onPointerCancel={endDrag}
      >
        <div className="wg-sm-stage" ref={stage}>
          <svg
            className="wg-sm-edges"
            viewBox={`${STAGE.x} ${STAGE.y} ${STAGE.w} ${STAGE.h}`}
            width={STAGE.w}
            height={STAGE.h}
            aria-hidden="true"
          >
            <defs>
              <marker
                id={`${props.id}-arrow`}
                viewBox="0 0 8 8"
                refX="7"
                refY="4"
                markerWidth="7"
                markerHeight="7"
                orient="auto-start-reverse"
              >
                <path d="M0,0.8 L7,4 L0,7.2 Z" className="wg-sm-arrow" />
              </marker>
            </defs>
            <circle cx={-50} cy={29} r={4.5} className="wg-sm-entry" />
            <path d="M-45,29 L0,29" className="wg-sm-edge" data-used="true" />
            {ROUTES.map((r) => {
              const key = `${r.from}>${r.to}`;
              const tr = edgeOf(key);
              const d = roundedPath(r.points);
              const highlight =
                hover &&
                ((hover.kind === "edge" && hover.key === key) ||
                  (hover.kind === "state" &&
                    (hover.state === r.from || hover.state === r.to)));
              return (
                <g key={key}>
                  <path
                    d={d}
                    className="wg-sm-edge"
                    data-used={Boolean(tr)}
                    data-highlight={Boolean(highlight)}
                    markerEnd={`url(#${props.id}-arrow)`}
                  />
                  {props.fired?.key === key && (
                    <path
                      key={props.fired.seq}
                      d={d}
                      pathLength={1}
                      className="wg-sm-fire"
                    />
                  )}
                </g>
              );
            })}
          </svg>
          {ROUTES.map((r) => {
            const key = `${r.from}>${r.to}`;
            const tr = edgeOf(key);
            return (
              <button
                key={key}
                className="wg-sm-pill"
                data-used={Boolean(tr)}
                data-fired={props.fired?.key === key}
                style={{
                  left: `${r.pill[0] - STAGE.x}px`,
                  top: `${r.pill[1] - STAGE.y}px`,
                }}
                aria-label={`${t(`sm.${r.from}` as MessageKey)} → ${t(
                  `sm.${r.to}` as MessageKey,
                )}: ${tr?.count ?? 0}×`}
                onMouseEnter={(e) =>
                  setHover({
                    kind: "edge",
                    key,
                    at: anchor(e.currentTarget, r.pill[1] < ROW[1]!),
                  })
                }
                onMouseLeave={() => setHover(null)}
                onFocus={(e) =>
                  setHover({
                    kind: "edge",
                    key,
                    at: anchor(e.currentTarget, r.pill[1] < ROW[1]!),
                  })
                }
                onBlur={() => setHover(null)}
              >
                <span key={`${props.fired?.key === key ? props.fired.seq : 0}`}>
                  {tr?.count ?? 0}×
                </span>
              </button>
            );
          })}
          {STATES.map((s) => {
            const [c, row] = CELL[s];
            const total = props.totals.get(s);
            const isCurrent = current === s;
            return (
              <button
                key={s}
                className="wg-sm-state"
                data-state={s}
                data-reached={Boolean(total)}
                data-current={isCurrent}
                data-live={isCurrent && props.live}
                style={{
                  left: `${c * COL - STAGE.x}px`,
                  top: `${ROW[row]! - STAGE.y}px`,
                }}
                onMouseEnter={(e) =>
                  setHover({
                    kind: "state",
                    state: s,
                    at: anchor(e.currentTarget, row === 0),
                  })
                }
                onMouseLeave={() => setHover(null)}
                onFocus={(e) =>
                  setHover({
                    kind: "state",
                    state: s,
                    at: anchor(e.currentTarget, row === 0),
                  })
                }
                onBlur={() => setHover(null)}
              >
                <span className="wg-sm-name">
                  {isCurrent && props.live && s !== "blocked" ? (
                    <span className="wg-live" aria-hidden="true">
                      {Array.from({ length: 9 }, (_, i) => (
                        <i key={i} />
                      ))}
                    </span>
                  ) : (
                    <span className="wg-sm-dot" aria-hidden="true" />
                  )}
                  {t(`sm.${s}` as MessageKey)}
                </span>
                <span className="wg-sm-sub">
                  {total
                    ? total.seconds === null
                      ? `${total.visits}×`
                      : `${duration(total.seconds)} · ${total.visits}×`
                    : t("sm.notReached")}
                </span>
                <span className="wg-sm-icon">
                  <Icon name={STATE_ICON[s]} />
                </span>
              </button>
            );
          })}
        </div>
      </div>
      <div className="wg-zoom wg-sm-zoom">
        <button
          type="button"
          aria-label={t("canvas.zoomOut")}
          title={t("canvas.zoomOut")}
          disabled={zoom <= 1}
          onClick={() => zoomTo(zoom / 1.25)}
        >
          <Icon name="minus" />
        </button>
        <output aria-live="off">{Math.round(zoom * 100)}%</output>
        <button
          type="button"
          aria-label={t("canvas.zoomIn")}
          title={t("canvas.zoomIn")}
          disabled={zoom >= MAX_ZOOM}
          onClick={() => zoomTo(zoom * 1.25)}
        >
          <Icon name="plus" />
        </button>
        <span className="wg-sep" />
        <button
          type="button"
          aria-label={t("canvas.reset")}
          title={t("canvas.reset")}
          disabled={zoom === 1}
          onClick={() => zoomTo(1)}
        >
          <Icon name="scan" />
        </button>
      </div>
      {hover?.kind === "state" && (
        <StatePopover
          state={hover.state}
          at={hover.at}
          total={props.totals.get(hover.state)}
          exits={exits(hover.state)}
        />
      )}
      {hover?.kind === "edge" && (
        <EdgePopover
          at={hover.at}
          route={ROUTES.find((r) => `${r.from}>${r.to}` === hover.key)!}
          transition={edgeOf(hover.key)}
          exitsFromSource={exits(
            ROUTES.find((r) => `${r.from}>${r.to}` === hover.key)!.from,
          )}
        />
      )}
    </div>
  );
}

function StatePopover({
  state,
  at,
  total,
  exits,
}: {
  state: MachineState;
  at: Anchor;
  total: { seconds: number | null; visits: number } | undefined;
  exits: Transition[];
}) {
  const t = useT();
  return (
    <div
      className="wg-sm-pop"
      data-below={at.below}
      role="tooltip"
      style={{ left: `${at.x}px`, top: `${at.y}px` }}
    >
      <strong>{t(`sm.${state}` as MessageKey)}</strong>
      <p>{t(`sm.${state}.d` as MessageKey)}</p>
      {total ? (
        <dl>
          <dt>{t("sm.time")}</dt>
          <dd>{duration(total.seconds)}</dd>
          <dt>{t("sm.visits")}</dt>
          <dd>{total.visits}×</dd>
          {exits.length > 0 && (
            <>
              <dt>{t("sm.exits")}</dt>
              <dd>
                {exits.map((e) => (
                  <span key={e.to}>
                    → {t(`sm.${e.to}` as MessageKey)} {e.count}×
                  </span>
                ))}
              </dd>
            </>
          )}
        </dl>
      ) : (
        <p className="wg-muted">{t("sm.notReached")}</p>
      )}
    </div>
  );
}

function EdgePopover({
  route,
  at,
  transition,
  exitsFromSource,
}: {
  route: Route;
  at: Anchor;
  transition: Transition | undefined;
  exitsFromSource: Transition[];
}) {
  const t = useT();
  const all = exitsFromSource.reduce((n, e) => n + e.count, 0);
  const share =
    transition && all ? Math.round((transition.count / all) * 100) : 0;
  return (
    <div
      className="wg-sm-pop"
      data-below={at.below}
      role="tooltip"
      style={{ left: `${at.x}px`, top: `${at.y}px` }}
    >
      <strong>
        {t(`sm.${route.from}` as MessageKey)} →{" "}
        {t(`sm.${route.to}` as MessageKey)}
      </strong>
      {transition ? (
        <>
          <dl>
            <dt>{t("sm.fired")}</dt>
            <dd>{transition.count}×</dd>
            <dt>{t("sm.share")}</dt>
            <dd>{share}%</dd>
          </dl>
        </>
      ) : (
        <p className="wg-muted">{t("sm.neverFired")}</p>
      )}
    </div>
  );
}
