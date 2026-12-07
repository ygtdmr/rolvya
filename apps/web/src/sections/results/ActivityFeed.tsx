import { useId, useMemo, useState } from "react";
import {
  Cloud,
  GitPullRequest,
  Lock,
  LockKeyhole,
  ShieldCheck,
  type LucideIcon,
} from "lucide-react";
import type { Activity, PageResource, Task } from "../../api/model";
import { useFormat, useT, type MessageKey } from "../../i18n/locale";
import { Segmented } from "../../components/ui/segmented";
import { Button } from "../../components/ui/button";
import {
  Card,
  CardDescription,
  CardHeader,
  CardTitle,
} from "../../components/ui/card";

export type EventKind = Activity["kind"];
export const KINDS: EventKind[] = [
  "execution",
  "verification",
  "financial",
  "security",
  "publication",
];
const KIND_ICON: Record<EventKind, LucideIcon> = {
  execution: Cloud,
  verification: ShieldCheck,
  financial: Lock,
  security: LockKeyhole,
  publication: GitPullRequest,
};
const PAGE = 8;

/** Ledger order: newest first by time, then by ledger sequence. */
export function orderActivity(list: Activity[]): Activity[] {
  return list
    .map((e, i) => ({ e, i }))
    .sort(
      (a, b) =>
        (b.e.at ?? "").localeCompare(a.e.at ?? "") ||
        (b.e.sequence ?? 0) - (a.e.sequence ?? 0) ||
        a.i - b.i,
    )
    .map((x) => x.e);
}

/** The audit feed with a kind filter (URL `kind`) and server paging. */
export function ActivityFeed(props: {
  activity: Activity[];
  tasks: Map<string, Task>;
  kind: EventKind | null;
  task: string | null;
  onKind: (kind: EventKind | null) => void;
  onOpenTask: (id: string) => void;
  pages: Partial<Record<PageResource, string | null>>;
  paging: boolean;
  onLoadOlder: (resource: PageResource, cursor: string) => void;
}) {
  const t = useT();
  const f = useFormat();
  const id = useId();
  const [count, setCount] = useState(PAGE);
  const list = useMemo(
    () =>
      orderActivity(props.activity).filter(
        (e) =>
          (!props.kind || e.kind === props.kind) &&
          (!props.task || e.task === props.task),
      ),
    [props.activity, props.kind, props.task],
  );
  const older = Object.entries(props.pages).filter(
    ([k, v]) => k.startsWith("activity/") && v,
  ) as [PageResource, string][];
  return (
    <Card aria-labelledby={id}>
      <CardHeader>
        <div>
          <CardTitle id={id}>{t("res.tab.activity")}</CardTitle>
          <CardDescription>
            {t("res.count", { n: list.length })}
          </CardDescription>
        </div>
      </CardHeader>
      <Segmented
        label={t("res.kinds")}
        value={props.kind ?? "all"}
        options={[
          { value: "all", label: t("res.kind.all") },
          ...KINDS.map((k) => ({
            value: k,
            label: t(`res.kind.${k}` as MessageKey),
          })),
        ]}
        onChange={(v) => {
          setCount(PAGE);
          props.onKind(v === "all" ? null : v);
        }}
        className="mb-4 flex-wrap"
      />
      <ol
        data-stagger
        aria-label={t("res.tab.activity")}
        className="grid gap-1"
      >
        {list.slice(0, count).map((e) => {
          const Icon = KIND_ICON[e.kind];
          const task = e.task ? props.tasks.get(e.task) : undefined;
          return (
            <li
              key={`${e.source ?? ""}:${e.id}`}
              data-kind-event={e.kind}
              className="flex gap-3 rounded-control px-2 py-3 hover:bg-ink/[0.03]"
            >
              <span
                aria-hidden
                className="grid size-8 shrink-0 place-items-center rounded-pill bg-raised"
              >
                <Icon className="size-4" />
              </span>
              <div className="min-w-0 flex-1 text-sm">
                <div className="flex flex-wrap items-baseline justify-between gap-2">
                  <strong className="font-medium">{e.title}</strong>
                  {e.at ? (
                    <time dateTime={e.at} className="text-xs text-muted">
                      {f.date(e.at)}
                    </time>
                  ) : (
                    <span className="text-xs text-muted">
                      {t("exec.notRecorded")}
                    </span>
                  )}
                </div>
                <p className="text-muted">{e.detail}</p>
                <div className="mt-1 flex flex-wrap gap-3 text-xs text-muted">
                  {e.sequence !== undefined && (
                    <code className="font-mono">#{e.sequence}</code>
                  )}
                  <span>{t(`res.kind.${e.kind}` as MessageKey)}</span>
                  {task && (
                    <button
                      type="button"
                      className="underline-offset-2 hover:underline"
                      onClick={() => props.onOpenTask(task.id)}
                    >
                      {task.id} · {task.title}
                    </button>
                  )}
                </div>
              </div>
            </li>
          );
        })}
      </ol>
      {list.length === 0 && (
        <p className="text-sm text-muted">{t("res.noEvents")}</p>
      )}
      <div className="mt-3 flex flex-wrap gap-2">
        {count < list.length && (
          <Button variant="ghost" onClick={() => setCount((c) => c + PAGE)}>
            {t("res.older", { n: list.length - count })}
          </Button>
        )}
        {count >= list.length &&
          older.map(([resource, cursor]) => (
            <Button
              key={resource}
              variant="ghost"
              loading={props.paging}
              onClick={() => props.onLoadOlder(resource, cursor)}
            >
              {t("res.olderFrom", {
                source: t(`res.source.${resource.slice(9)}` as MessageKey),
              })}
            </Button>
          ))}
      </div>
    </Card>
  );
}
