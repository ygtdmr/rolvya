import { Ban, RotateCcw, ShieldCheck } from "lucide-react";
import { useFormat, useT, type MessageKey } from "../../i18n/locale";
import { Sheet, SheetContent } from "../../components/ui/sheet";
import { StatusChip } from "../../components/ui/status-chip";
import { Button } from "../../components/ui/button";
import { STATUS_TONE, type Conn } from "./model";
import { Notice } from "../../components/ui/notice";
import { useExtras } from "../../app/extras";
import { useAction } from "../../app/use-action";

function guarantees(conn: Conn): MessageKey[] {
  if (conn.lane === "repository")
    return [
      "conn.g.repo.publisher",
      "conn.g.repo.protected",
      "conn.g.repo.workers",
    ];
  if (conn.lane === "model")
    return conn.source.mode === "cli"
      ? ["conn.g.cli.entitlement", "conn.g.model.scoped"]
      : ["conn.g.api.billed", "conn.g.model.scoped"];
  return ["conn.g.worker.pull", "conn.g.worker.budget"];
}

/** Connection detail: grant, models, version, reason, guarantees, users. */
export function ConnectionSheet(props: {
  conn: Conn | null;
  onClose: () => void;
  onOpenTask: (id: string) => void;
}) {
  const t = useT();
  const f = useFormat();
  const conn = props.conn;
  return (
    <Sheet
      open={conn !== null}
      onOpenChange={(open) => !open && props.onClose()}
    >
      {conn && (
        <SheetContent
          title={conn.source.label}
          description={conn.source.account}
        >
          <Detail
            conn={conn}
            onOpenTask={props.onOpenTask}
            date={f.date}
            t={t}
          />
        </SheetContent>
      )}
    </Sheet>
  );
}

function Detail({
  conn,
  onOpenTask,
  date,
  t,
}: {
  conn: Conn;
  onOpenTask: (id: string) => void;
  date: (v: string | number) => string;
  t: ReturnType<typeof useT>;
}) {
  const x = useExtras();
  const action = useAction();
  const c = conn.source;
  const rows: [MessageKey, React.ReactNode][] = [
    ["conn.f.id", <code className="font-mono">{c.id}</code>],
    ["conn.f.mode", t(`conn.mode.${c.mode}`)],
    ["conn.f.grant", <code className="font-mono">{c.scope}</code>],
  ];
  if (c.version > 0) rows.push(["conn.f.version", c.version]);
  if (c.operational !== undefined)
    rows.push([
      "conn.f.operational",
      t(c.operational ? "conn.yes" : "conn.no"),
    ]);
  if (c.verifiedUntil !== undefined)
    rows.push([
      "conn.f.until",
      c.verifiedUntil === null
        ? t("conn.notVerified")
        : date(c.verifiedUntil * 1000),
    ]);
  if (c.models)
    rows.push([
      "conn.f.models",
      c.models.length ? c.models.join(", ") : t("conn.none"),
    ]);
  return (
    <div className="grid gap-6">
      <div className="grid gap-2">
        <StatusChip tone={STATUS_TONE[c.status]} className="justify-self-start">
          {t(`conn.status.${c.status}` as MessageKey)}
        </StatusChip>
        <p className="text-sm text-muted">{c.reason}</p>
      </div>
      <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-2 text-sm">
        {rows.map(([k, v]) => (
          <div key={k} className="contents">
            <dt className="text-muted">{t(k)}</dt>
            <dd className="min-w-0 break-words">{v}</dd>
          </div>
        ))}
      </dl>
      <section className="grid gap-2">
        <h3 className="text-sm font-medium">{t("conn.guarantees")}</h3>
        <ul className="grid gap-1.5 text-sm">
          {guarantees(conn).map((g) => (
            <li key={g} className="flex items-start gap-2">
              <ShieldCheck
                aria-hidden
                className="mt-0.5 size-4 shrink-0 text-tone-ok"
              />
              {t(g)}
            </li>
          ))}
        </ul>
      </section>
      {conn.tasks.length > 0 && (
        <section className="grid gap-2">
          <h3 className="text-sm font-medium">{t("conn.usedBy")}</h3>
          <div className="flex flex-wrap gap-2">
            {conn.tasks.map((task) => (
              <Button
                key={task.id}
                size="sm"
                variant="secondary"
                onClick={() => onOpenTask(task.id)}
              >
                {task.title}
              </Button>
            ))}
          </div>
        </section>
      )}
      {action.error && (
        <Notice tone="fail" role="alert">
          {t(action.error as MessageKey)}
        </Notice>
      )}
      <div className="flex flex-wrap gap-2">
        <Button
          variant="secondary"
          loading={action.busy}
          {...(x && c.status !== "revoked"
            ? { onClick: () => void action.run(() => x.verifyConnection(c.id)) }
            : { disabledReason: t(x ? "x.conn.revoked" : "conn.off") })}
        >
          <RotateCcw aria-hidden className="size-4" />
          {t("conn.reverify")}
        </Button>
        {c.status !== "revoked" && (
          <Button
            variant="danger"
            {...(x
              ? {
                  onClick: () =>
                    void action.run(() => x.revokeConnection(c.id)),
                }
              : { disabledReason: t("conn.off") })}
          >
            <Ban aria-hidden className="size-4" />
            {t("conn.revoke")}
          </Button>
        )}
      </div>
    </div>
  );
}
