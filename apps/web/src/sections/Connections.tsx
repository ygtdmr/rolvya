import {
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
} from "react";
import type {
  Connection,
  PageResource,
  QualificationDomain,
  Snapshot,
  Task,
} from "../api/model";
import { Icon, kindIcon } from "./graph";
import { useFormat, useT, type MessageKey } from "../i18n/locale";
import { EmptyState } from "../ui/kit";
import { LoadOlder } from "../ui/load-older";

type Go = (section: "execution", task?: string) => void;
type Lane = "repository" | "model" | "worker";
/** Visual tone of a recorded status; the label always names the real status. */
type Look =
  "verified" | "entitlement_unknown" | "expired" | "revoked" | "not_available";

interface Conn {
  id: string;
  lane: Lane;
  icon: string;
  status: Connection["status"];
  look: Look;
  flow: "token" | "scoped" | "unused" | "revoked" | "pull";
  source: Connection;
  tasks: Task[];
}

const LANES: Lane[] = ["repository", "model", "worker"];
const PAGE: Record<Lane, PageResource> = {
  repository: "connections/github",
  model: "connections/model",
  worker: "connections/aws",
};
const LOOK: Record<Connection["status"], Look> = {
  recorded_verified: "verified",
  fixture_verified: "verified",
  registered: "entitlement_unknown",
  unverified: "entitlement_unknown",
  expired: "expired",
  blocked: "expired",
  revoked: "revoked",
  unsupported: "not_available",
  unavailable: "not_available",
};
const STATUS_ICON: Record<Look, string> = {
  verified: "circle-check",
  entitlement_unknown: "shield-alert",
  expired: "circle-x",
  revoked: "ban",
  not_available: "circle-dashed",
};

function project(snapshot: Snapshot): Conn[] {
  const tasks = new Map(snapshot.tasks.map((x) => [x.id, x]));
  return snapshot.connections.map((c) => {
    const lane: Lane =
      c.mode === "repository"
        ? "repository"
        : c.mode === "infrastructure"
          ? "worker"
          : "model";
    const look = LOOK[c.status];
    const used = [
      ...new Set(
        snapshot.attempts
          .filter((a) => a.connection === c.id)
          .map((a) => a.task),
      ),
    ]
      .map((id) => tasks.get(id))
      .filter((x): x is Task => !!x);
    return {
      id: c.id,
      lane,
      icon:
        c.provider === "github"
          ? "git-branch"
          : c.provider === "aws"
            ? "container"
            : c.mode === "cli"
              ? "square-terminal"
              : c.provider === "other"
                ? "plug"
                : "key-round",
      status: c.status,
      look,
      flow:
        look === "revoked"
          ? "revoked"
          : look !== "verified"
            ? "unused"
            : lane === "repository"
              ? "token"
              : lane === "worker"
                ? "pull"
                : "scoped",
      source: c,
      tasks: used,
    };
  });
}

export function ConnectionsSection(props: {
  snapshot: Snapshot;
  onNavigate: Go;
  paging: boolean;
  onLoadOlder: (resource: PageResource, cursor: string) => void;
}) {
  const t = useT();
  const { snapshot, onNavigate } = props;
  const connections = useMemo(() => project(snapshot), [snapshot]);
  const connOf = useMemo(
    () => new Map(connections.map((c) => [c.id, c])),
    [connections],
  );
  const [selected, setSelected] = useState<string | null>(() =>
    // A phone shows the inspector as a sheet, so it opens on demand.
    window.matchMedia("(max-width: 860px)").matches
      ? null
      : (connections[0]?.id ?? null),
  );
  const [hover, setHover] = useState<string | null>(null);
  const conn = selected ? connOf.get(selected) : undefined;
  if (!snapshot.capabilities.connections)
    return (
      <main className="rv-conns">
        <EmptyState icon="eye-off" title={t("conn.hidden")}>
          {t("conn.hidden.d")}
        </EmptyState>
      </main>
    );
  return (
    <main className="rv-conns">
      <header className="rv-costs-head">
        <div>
          <h1 data-page-heading tabIndex={-1}>
            {t("nav.connections")}
          </h1>
          <p className="rv-muted">{t("conn.lead")}</p>
        </div>
        <div className="rv-conns-tools">
          <span className="rv-conns-broker">
            <Icon name="lock-keyhole" /> {t("conn.broker")}
          </span>
          <button
            className="rv-chip-button"
            disabled
            aria-describedby="add-off"
          >
            <Icon name="plus" /> {t("conn.add")}
          </button>
          <span id="add-off" className="rv-sr">
            {t("conn.off")}
          </span>
        </div>
      </header>
      <div className="rv-conns-grid">
        <div className="rv-conns-main">
          <TrustMap
            connections={connections}
            connOf={connOf}
            selected={selected}
            hover={hover}
            onHover={setHover}
            onSelect={setSelected}
          />
          {LANES.map((lane) => (
            <section
              key={lane}
              className="rv-exec-card rv-conns-lane"
              aria-labelledby={`lane-${lane}`}
            >
              <h3 id={`lane-${lane}`}>
                <Icon name={LANE_ICON[lane]} />{" "}
                {t(`conn.lane.${lane}` as MessageKey)}
              </h3>
              {!connections.some((c) => c.lane === lane) && (
                <p className="rv-muted">{t("conn.laneEmpty")}</p>
              )}
              <ul>
                {connections
                  .filter((c) => c.lane === lane)
                  .map((c) => (
                    <li key={c.id}>
                      <button
                        className="rv-conns-row"
                        data-active={c.id === selected}
                        aria-current={c.id === selected ? "true" : undefined}
                        onClick={() => setSelected(c.id)}
                        onMouseEnter={() => setHover(c.id)}
                        onMouseLeave={() => setHover(null)}
                      >
                        <span className="rv-conns-icon" data-status={c.look}>
                          <Icon name={c.icon} />
                        </span>
                        <span className="rv-exec-row-text">
                          <strong>{c.source.label}</strong>
                          <small>{c.source.account}</small>
                        </span>
                        <span className="rv-conns-mode">
                          {t(`conn.mode.${c.source.mode}` as MessageKey)}
                        </span>
                        <StatusPill conn={c} />
                      </button>
                    </li>
                  ))}
              </ul>
              <LoadOlder
                next={snapshot.pages?.[PAGE[lane]]}
                busy={props.paging}
                onLoad={(cursor) => props.onLoadOlder(PAGE[lane], cursor)}
              />
            </section>
          ))}
          <Qualification snapshot={snapshot} />
          <p className="rv-muted rv-costs-scope">{t("conn.footnote")}</p>
        </div>
        {conn && (
          <Inspector
            key={conn.id}
            conn={conn}
            onClose={() => setSelected(null)}
            onNavigate={onNavigate}
          />
        )}
      </div>
    </main>
  );
}

const LANE_ICON: Record<Lane, string> = {
  repository: "git-branch",
  model: "sparkles",
  worker: "container",
};

function StatusPill({ conn }: { conn: Conn }) {
  const t = useT();
  return (
    <span className="rv-conns-status" data-status={conn.look}>
      <Icon name={STATUS_ICON[conn.look]} />
      {t(`conn.status.${conn.status}` as MessageKey)}
    </span>
  );
}

/** Independent qualification of the worker environment (RC gates). */
function Qualification({ snapshot }: { snapshot: Snapshot }) {
  const t = useT();
  const q = snapshot.qualification;
  if (!q) return null;
  return (
    <section
      className="rv-exec-card rv-conns-lane"
      aria-labelledby="qual-title"
      data-ui="qualification"
    >
      <h3 id="qual-title">
        <Icon name="shield-check" /> {t("conn.qual")}
      </h3>
      <dl className="rv-exec-kv">
        <dt>{t("conn.qual.inspected")}</dt>
        <dd>{q.configurationInspected}</dd>
        <dt>{t("conn.qual.simulated")}</dt>
        <dd>{q.simulated}</dd>
        <dt>{t("conn.qual.untrusted")}</dt>
        <dd>{q.untrusted}</dd>
        <dt>{t("conn.qual.qualified")}</dt>
        <dd>{q.independentlyQualified}</dd>
        <dt>{t("conn.qual.paid")}</dt>
        <dd>{t("conn.qual.paidNo")}</dd>
      </dl>
      {q.blockers.length > 0 && (
        <>
          <h4 className="rv-conns-subhead">{t("conn.qual.blockers")}</h4>
          <ul className="rv-conns-perms">
            {q.blockers.map((b: QualificationDomain) => (
              <li key={b} data-allowed={false}>
                <Icon name="circle-dashed" />
                <span>{t(`qual.${b}` as MessageKey)}</span>
              </li>
            ))}
          </ul>
        </>
      )}
    </section>
  );
}

/* ---------- Trust map: who holds what, and what flows where ---------- */

/** A point on a cubic Bézier curve; labels sit nearer the far end. */
function bezier(
  p0: number[],
  c1: number[],
  c2: number[],
  p3: number[],
  u: number,
): [number, number] {
  const at = (k: 0 | 1) =>
    (1 - u) ** 3 * p0[k]! +
    3 * (1 - u) ** 2 * u * c1[k]! +
    3 * (1 - u) * u ** 2 * c2[k]! +
    u ** 3 * p3[k]!;
  return [at(0), at(1)];
}

interface Wire {
  id: string;
  d: string;
  pill: [number, number];
  align: "start" | "center" | "end";
}

function TrustMap(props: {
  connections: Conn[];
  connOf: Map<string, Conn>;
  selected: string | null;
  hover: string | null;
  onHover: (id: string | null) => void;
  onSelect: (id: string) => void;
}) {
  const t = useT();
  const { connections, connOf } = props;
  const box = useRef<HTMLDivElement>(null);
  const hub = useRef<HTMLDivElement>(null);
  const nodes = useRef(new Map<string, HTMLButtonElement>());
  const [wires, setWires] = useState<Wire[]>([]);

  // Wires are measured from the laid-out boxes, so the map reflows freely
  // between the desktop lanes and the stacked phone layout.
  useLayoutEffect(() => {
    const el = box.current;
    if (!el) return;
    const measure = () => {
      const b = el.getBoundingClientRect();
      const h = hub.current!.getBoundingClientRect();
      const hc = [h.left + h.width / 2 - b.left, h.top + h.height / 2 - b.top];
      const next: Wire[] = [];
      for (const c of connections) {
        const n = nodes.current.get(c.id);
        if (!n) continue;
        const r = n.getBoundingClientRect();
        const nc = [
          r.left + r.width / 2 - b.left,
          r.top + r.height / 2 - b.top,
        ];
        const dx = nc[0]! - hc[0]!;
        const dy = nc[1]! - hc[1]!;
        let p0: number[], p3: number[], c1: number[], c2: number[];
        // Worker pools, and every node in the stacked phone layout, sit
        // above or below the controller; the other lanes sit beside it.
        const side =
          c.lane !== "worker" && (r.right < h.left || r.left > h.right);
        if (side) {
          const s = Math.sign(dx);
          p0 = [hc[0]! + (s * h.width) / 2, hc[1]! + dy * 0.12];
          p3 = [nc[0]! - (s * r.width) / 2, nc[1]!];
          const m = (p3[0]! - p0[0]!) / 2;
          c1 = [p0[0]! + m, p0[1]!];
          c2 = [p3[0]! - m, p3[1]!];
        } else {
          const s = Math.sign(dy) || 1;
          p0 = [hc[0]! + dx * 0.1, hc[1]! + (s * h.height) / 2];
          p3 = [nc[0]!, nc[1]! - (s * r.height) / 2];
          const m = (p3[1]! - p0[1]!) / 2;
          c1 = [p0[0]!, p0[1]! + m];
          c2 = [p3[0]!, p3[1]! - m];
        }
        // Side wires carry their label against the connection's end, so
        // wires that share a controller side never stack labels. Wires to
        // the worker lane carry it past the middle, where they fan out.
        next.push({
          id: c.id,
          d: `M${p0[0]},${p0[1]} C${c1[0]},${c1[1]} ${c2[0]},${c2[1]} ${p3[0]},${p3[1]}`,
          pill: side
            ? [p3[0]! - Math.sign(dx) * 8, p3[1]!]
            : bezier(p0, c1, c2, p3, 0.68),
          align: side ? (dx > 0 ? "end" : "start") : "center",
        });
      }
      setWires(next);
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    return () => observer.disconnect();
  }, [connections]);

  const node = (c: Conn) => (
    <button
      key={c.id}
      ref={(el) => {
        if (el) nodes.current.set(c.id, el);
        else nodes.current.delete(c.id);
      }}
      className="rv-conns-node"
      data-status={c.look}
      data-active={c.id === props.selected}
      data-hover={c.id === props.hover}
      onClick={() => props.onSelect(c.id)}
      onMouseEnter={() => props.onHover(c.id)}
      onMouseLeave={() => props.onHover(null)}
      onFocus={() => props.onHover(c.id)}
      onBlur={() => props.onHover(null)}
    >
      <span className="rv-conns-icon" data-status={c.look}>
        <Icon name={c.icon} />
      </span>
      <span className="rv-exec-row-text">
        <strong>{c.source.label}</strong>
        <small>{t(`conn.status.${c.status}` as MessageKey)}</small>
      </span>
    </button>
  );
  const lane = (l: Lane) => (
    <div className="rv-conns-mapLane" data-lane={l}>
      <span className="rv-conns-laneLabel">
        {t(`conn.lane.${l}` as MessageKey)}
      </span>
      {connections.filter((c) => c.lane === l).map(node)}
    </div>
  );
  return (
    <section className="rv-exec-card rv-conns-map" aria-labelledby="map-title">
      <header className="rv-costs-card-head">
        <h2 id="map-title">
          <Icon name="network" /> {t("conn.map")}
        </h2>
        <span className="rv-muted rv-costs-version">{t("conn.map.note")}</span>
      </header>
      <div className="rv-conns-stage" ref={box}>
        <svg className="rv-conns-wires" aria-hidden="true">
          {wires.map((w) => {
            const c = connOf.get(w.id)!;
            return (
              <path
                key={w.id}
                d={w.d}
                className="rv-conns-wire"
                data-status={c.look}
                data-hot={w.id === props.hover || w.id === props.selected}
              />
            );
          })}
        </svg>
        {lane("repository")}
        <div className="rv-conns-hub" ref={hub}>
          <span className="rv-conns-hubIcon">
            <Icon name="shield-check" />
          </span>
          <strong>{t("conn.hub")}</strong>
          <small>{t("conn.hub.d")}</small>
          <ul>
            {(["broker", "scheduler", "publisher"] as const).map((k) => (
              <li key={k}>{t(`conn.hub.${k}` as MessageKey)}</li>
            ))}
          </ul>
        </div>
        {lane("model")}
        {lane("worker")}
        {wires.map((w) => {
          const c = connOf.get(w.id)!;
          return (
            <span
              key={w.id}
              className="rv-conns-flow"
              data-status={c.look}
              data-hot={w.id === props.hover || w.id === props.selected}
              data-align={w.align}
              style={{ left: `${w.pill[0]}px`, top: `${w.pill[1]}px` }}
              aria-hidden="true"
            >
              {t(`conn.flow.${c.flow}` as MessageKey)}
            </span>
          );
        })}
      </div>
    </section>
  );
}

/* ---------- Inspector ---------- */

function Inspector({
  conn,
  onClose,
  onNavigate,
}: {
  conn: Conn;
  onClose: () => void;
  onNavigate: Go;
}) {
  const t = useT();
  const f = useFormat();
  const c = conn.source;
  const onKey = (e: ReactKeyboardEvent) => {
    if (e.key === "Escape") onClose();
  };
  const ref = useRef<HTMLElement>(null);
  useEffect(() => {
    // On a phone the inspector is a sheet; move focus into it.
    if (window.matchMedia("(max-width: 860px)").matches) ref.current?.focus();
  }, []);
  const guarantees: MessageKey[] =
    conn.lane === "repository"
      ? [
          "conn.g.repo.publisher",
          "conn.g.repo.protected",
          "conn.g.repo.workers",
        ]
      : conn.lane === "model"
        ? c.mode === "cli"
          ? ["conn.g.cli.entitlement", "conn.g.model.scoped"]
          : ["conn.g.api.billed", "conn.g.model.scoped"]
        : ["conn.g.worker.pull", "conn.g.worker.budget"];
  return (
    <aside
      className="rv-exec-card rv-conns-inspector"
      aria-label={c.label}
      onKeyDown={onKey}
      tabIndex={-1}
      ref={ref}
    >
      <header>
        <span
          className="rv-conns-icon rv-conns-icon-lg"
          data-status={conn.look}
        >
          <Icon name={conn.icon} />
        </span>
        <div>
          <strong>{c.label}</strong>
          <small>{c.account}</small>
        </div>
        <button
          className="rv-icon-button"
          aria-label={t("inspector.close")}
          onClick={onClose}
        >
          <Icon name="x" />
        </button>
      </header>
      <div className="rv-conns-reason" data-status={conn.look}>
        <StatusPill conn={conn} />
        <p>{c.reason}</p>
      </div>
      <dl className="rv-exec-kv">
        <dt>{t("conn.f.id")}</dt>
        <dd>
          <code>{c.id}</code>
        </dd>
        <dt>{t("conn.f.mode")}</dt>
        <dd>{t(`conn.mode.${c.mode}` as MessageKey)}</dd>
        <dt>{t("conn.f.grant")}</dt>
        <dd>
          <code>{c.scope}</code>
        </dd>
        {c.version > 0 && (
          <>
            <dt>{t("conn.f.version")}</dt>
            <dd>{c.version}</dd>
          </>
        )}
        {c.operational !== undefined && (
          <>
            <dt>{t("conn.f.operational")}</dt>
            <dd>{t(c.operational ? "conn.yes" : "conn.no")}</dd>
          </>
        )}
        {c.verifiedUntil !== undefined && (
          <>
            <dt>{t("conn.f.until")}</dt>
            <dd>
              {c.verifiedUntil === null
                ? t("conn.notVerified")
                : f.date(c.verifiedUntil * 1000)}
            </dd>
          </>
        )}
        {c.models && (
          <>
            <dt>{t("conn.f.models")}</dt>
            <dd>{c.models.length ? c.models.join(", ") : t("conn.none")}</dd>
          </>
        )}
      </dl>
      <h3>{t("conn.guarantees")}</h3>
      <ul className="rv-conns-perms">
        {guarantees.map((g) => (
          <li key={g} data-allowed={true}>
            <Icon name="shield-check" />
            <span>{t(g)}</span>
          </li>
        ))}
      </ul>
      {conn.tasks.length > 0 && (
        <>
          <h3>{t("conn.usedBy")}</h3>
          <div className="rv-conns-tasks">
            {conn.tasks.map((task) => (
              <button
                key={task.id}
                className="rv-task-chip"
                data-kind={task.kind}
                onClick={() => onNavigate("execution", task.id)}
              >
                <Icon name={kindIcon[task.kind]} />
                <code>{task.title}</code>
              </button>
            ))}
          </div>
        </>
      )}
      <footer>
        <button className="rv-chip-button" disabled aria-describedby="conn-off">
          <Icon name="rotate-ccw" /> {t("conn.reverify")}
        </button>
        {conn.look !== "revoked" && (
          <button
            className="rv-chip-button"
            disabled
            aria-describedby="conn-off"
          >
            <Icon name="ban" /> {t("conn.revoke")}
          </button>
        )}
        <p id="conn-off" className="rv-costs-off">
          {t("conn.off")}
        </p>
      </footer>
    </aside>
  );
}
