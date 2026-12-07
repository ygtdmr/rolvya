import { useId, useMemo, useState } from "react";
import {
  ChevronsDown,
  EyeOff,
  LockKeyhole,
  Plus,
  ShieldCheck,
} from "lucide-react";
import type { PageResource, Snapshot } from "../../api/model";
import { useFormat, useT, type MessageKey } from "../../i18n/locale";
import { PageHeader } from "../../components/ui/page-header";
import { EmptyState } from "../../components/ui/empty-state";
import { Card, CardHeader, CardTitle } from "../../components/ui/card";
import { StatusChip } from "../../components/ui/status-chip";
import { Button } from "../../components/ui/button";
import { useExtras } from "../../app/extras";
import { AddConnectionDialog } from "../../features/x/AddConnectionDialog";
import { cn } from "../../lib/cn";
import {
  connections,
  LANE_PAGE,
  LANES,
  STATUS_TONE,
  type Conn,
  type Lane,
} from "./model";
import { ConnectionSheet } from "./ConnectionSheet";

/** Connections: repository, model access and worker cards; a detail sheet. */
export function ConnectionsPage(props: {
  snapshot: Snapshot;
  onOpenTask: (id: string) => void;
  paging: boolean;
  onLoadOlder: (resource: PageResource, cursor: string) => void;
}) {
  const t = useT();
  const { snapshot } = props;
  const all = useMemo(() => connections(snapshot), [snapshot]);
  const [selected, setSelected] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const x = useExtras();
  const conn = all.find((c) => c.source.id === selected) ?? null;
  if (!snapshot.capabilities.connections)
    return (
      <main>
        <PageHeader title={t("nav.connections")} />
        <EmptyState icon={EyeOff} title={t("conn.hidden")}>
          {t("conn.hidden.d")}
        </EmptyState>
      </main>
    );
  return (
    <main data-stagger className="grid grid-cols-1 gap-4">
      <PageHeader
        title={t("nav.connections")}
        meta={t("conn.lead")}
        status={
          <StatusChip tone="neutral">
            <LockKeyhole aria-hidden className="size-3" />
            {t("conn.broker")}
          </StatusChip>
        }
        actions={
          <Button
            variant="secondary"
            {...(x
              ? x.current().role === "admin"
                ? { onClick: () => setAdding(true) }
                : { disabledReason: t("x.err.admin") }
              : { disabledReason: t("conn.off") })}
          >
            <Plus aria-hidden className="size-4" />
            {t("conn.add")}
          </Button>
        }
      />
      {LANES.map((lane) => (
        <LaneCard
          key={lane}
          lane={lane}
          items={all.filter((c) => c.lane === lane)}
          next={snapshot.pages?.[LANE_PAGE[lane]] ?? null}
          paging={props.paging}
          onLoadOlder={(cursor) => props.onLoadOlder(LANE_PAGE[lane], cursor)}
          onSelect={setSelected}
        />
      ))}
      <Qualification snapshot={snapshot} />
      <p className="text-xs text-muted">{t("conn.footnote")}</p>
      <ConnectionSheet
        conn={conn}
        onClose={() => setSelected(null)}
        onOpenTask={props.onOpenTask}
      />
      <AddConnectionDialog open={adding} onOpenChange={setAdding} />
    </main>
  );
}

function LaneCard(props: {
  lane: Lane;
  items: Conn[];
  next: string | null;
  paging: boolean;
  onLoadOlder: (cursor: string) => void;
  onSelect: (id: string) => void;
}) {
  const t = useT();
  const f = useFormat();
  const id = useId();
  const next = props.next;
  return (
    <Card aria-labelledby={id}>
      <CardHeader>
        <CardTitle id={id}>{t(`conn.lane.${props.lane}`)}</CardTitle>
      </CardHeader>
      {props.items.length ? (
        <ul data-stagger className="grid gap-3 sm:grid-cols-2 xl:grid-cols-3">
          {props.items.map(({ source: c, icon: Icon }) => (
            <li key={c.id}>
              <button
                type="button"
                data-id={c.id}
                onClick={() => props.onSelect(c.id)}
                className="motion-lift grid h-full w-full gap-3 rounded-control border border-line bg-raised p-4 text-left hover:border-ink/30"
              >
                <span className="flex items-start gap-3">
                  <span
                    aria-hidden
                    className="grid size-9 shrink-0 place-items-center rounded-pill bg-card text-ink"
                  >
                    <Icon className="size-4" />
                  </span>
                  <span className="min-w-0 flex-1">
                    <span className="block truncate font-medium">
                      {c.label}
                    </span>
                    <code className="block truncate font-mono text-xs text-muted">
                      {c.account}
                    </code>
                  </span>
                </span>
                <span className="flex flex-wrap items-center justify-between gap-2 text-xs text-muted">
                  <StatusChip tone={STATUS_TONE[c.status]}>
                    {t(`conn.status.${c.status}` as MessageKey)}
                  </StatusChip>
                  {c.verifiedUntil !== undefined && (
                    <span>
                      {t("conn.f.until")}:{" "}
                      {c.verifiedUntil === null
                        ? t("conn.notVerified")
                        : f.date(c.verifiedUntil * 1000)}
                    </span>
                  )}
                </span>
              </button>
            </li>
          ))}
        </ul>
      ) : (
        <p className="text-sm text-muted">{t("conn.laneEmpty")}</p>
      )}
      {next && (
        <Button
          variant="ghost"
          className={cn("mt-3")}
          loading={props.paging}
          onClick={() => props.onLoadOlder(next)}
        >
          <ChevronsDown aria-hidden className="size-4" />
          {t("page.older")}
        </Button>
      )}
    </Card>
  );
}

/** Independent qualification of the worker environment (RC gates). */
function Qualification({ snapshot }: { snapshot: Snapshot }) {
  const t = useT();
  const id = useId();
  const q = snapshot.qualification;
  if (!q) return null;
  const rows: [MessageKey, string | number][] = [
    ["conn.qual.inspected", q.configurationInspected],
    ["conn.qual.simulated", q.simulated],
    ["conn.qual.untrusted", q.untrusted],
    ["conn.qual.qualified", q.independentlyQualified],
    ["conn.qual.paid", t("conn.qual.paidNo")],
  ];
  return (
    <Card aria-labelledby={id} data-ui="qualification">
      <CardHeader>
        <CardTitle id={id}>{t("conn.qual")}</CardTitle>
      </CardHeader>
      <dl className="grid grid-cols-2 gap-3 sm:grid-cols-5">
        {rows.map(([k, v]) => (
          <div key={k} className="rounded-control bg-raised p-3">
            <dt className="text-xs text-muted">{t(k)}</dt>
            <dd className="mt-1 font-mono text-lg tabular-nums">{v}</dd>
          </div>
        ))}
      </dl>
      {q.blockers.length > 0 && (
        <>
          <h3 className="mt-4 mb-2 text-sm font-medium">
            {t("conn.qual.blockers")}
          </h3>
          <ul className="grid gap-1.5 text-sm">
            {q.blockers.map((b) => (
              <li key={b} className="flex items-center gap-2 text-muted">
                <ShieldCheck aria-hidden className="size-4 text-subtle" />
                {t(`qual.${b}` as MessageKey)}
              </li>
            ))}
          </ul>
        </>
      )}
    </Card>
  );
}
