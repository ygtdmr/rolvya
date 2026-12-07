import { useId, useMemo } from "react";
import type { Snapshot, TaskStatus } from "../../api/model";
import { useFormat, useT, type MessageKey } from "../../i18n/locale";
import {
  Card,
  CardHeader,
  CardTitle,
  CardDescription,
} from "../../components/ui/card";
import { Kpi } from "../../components/ui/kpi";
import { HighlightCard } from "../../components/ui/highlight-card";
import { NeedsYouList } from "../../components/ui/needs-you";
import { HatchedBars } from "../../components/charts/hatched-bars";
import { statusTone } from "../status-tone";
import { cn } from "../../lib/cn";
import { budgetItems, needsYou } from "./needs-you";
import { provenHeadroom } from "../costs/budget-steps";

const STATUS_ORDER: TaskStatus[] = [
  "verified",
  "awaiting_verification",
  "running",
  "ready",
  "planned",
  "paused",
  "blocked",
  "failed",
  "unknown",
];
/** Project overview: headroom, task progress and what waits for a person. */
export function Overview({ snapshot }: { snapshot: Snapshot }) {
  const t = useT();
  const f = useFormat();
  const headroomId = useId();
  const progressId = useId();
  const needsId = useId();
  const project = snapshot.project.id;
  const items = useMemo(
    () => needsYou(snapshot, project, t),
    [snapshot, project, t],
  );
  const budget = budgetItems(items);
  const finance = snapshot.finance;
  const leaves = snapshot.tasks.filter((x) => x.kind === "leaf");
  const verified = leaves.filter((x) => x.status === "verified").length;
  const bars = STATUS_ORDER.flatMap((status) => {
    const n = leaves.filter((x) => x.status === status).length;
    return n
      ? [
          {
            key: status,
            label: t(`status.${status}` as MessageKey),
            value: n,
            tone: statusTone(status),
          },
        ]
      : [];
  });
  const proven = provenHeadroom(finance);
  const headroom =
    finance && proven !== null
      ? f.money(proven, finance.currency)
      : t("proj.headroom.unknown");
  const first = budget[0];
  return (
    <div data-stagger className="grid grid-cols-1 gap-4 lg:grid-cols-3">
      <Card aria-labelledby={headroomId}>
        <CardHeader>
          <CardTitle id={headroomId}>{t("proj.headroom")}</CardTitle>
        </CardHeader>
        <Kpi
          value={headroom}
          {...(finance
            ? {
                caption: t("pm.ceiling", {
                  v: f.money(finance.ceiling, finance.currency),
                }),
              }
            : { caption: t("pm.budgetHidden") })}
        />
        <p className="mt-4 text-sm text-muted">{t("proj.headroom.note")}</p>
      </Card>
      <Card aria-labelledby={progressId} className="lg:col-span-2">
        <CardHeader>
          <div>
            <CardTitle id={progressId}>{t("proj.progress")}</CardTitle>
            <CardDescription>
              {t("proj.progress.line", {
                done: verified,
                total: leaves.length,
              })}
            </CardDescription>
          </div>
        </CardHeader>
        <HatchedBars
          data={bars}
          format={(n) => f.number(n)}
          label={t("proj.progress.chart")}
          height={200}
        />
      </Card>
      <Card
        aria-labelledby={needsId}
        className={cn(first ? "lg:col-span-2" : "lg:col-span-3")}
      >
        <CardHeader>
          <CardTitle id={needsId}>{t("proj.needs")}</CardTitle>
        </CardHeader>
        <NeedsYouList items={items} emptyLabel={t("proj.needs.empty")} />
      </Card>
      {first && (
        <HighlightCard
          chip={t("proj.highlight.chip")}
          counter={t("proj.highlight.counter", { n: budget.length })}
          value={headroom}
          title={first.title}
          body={first.detail}
          action={{ label: t("proj.highlight.action"), to: first.to }}
        />
      )}
    </div>
  );
}
