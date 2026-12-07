import { useId, useMemo, useState } from "react";
import { EyeOff } from "lucide-react";
import type { Snapshot } from "../../api/model";
import { useT } from "../../i18n/locale";
import { PageHeader } from "../../components/ui/page-header";
import { EmptyState } from "../../components/ui/empty-state";
import {
  Card,
  CardDescription,
  CardHeader,
  CardTitle,
} from "../../components/ui/card";
import { DotStrip } from "../../components/charts/dot-strip";
import type { Tone } from "../../components/ui/tone";
import { attemptPoints, taskRows } from "./attempt-points";
import { TaskTable } from "./TaskTable";
import { TaskSheet } from "./TaskSheet";

const LEGEND = [
  "critical",
  "risk",
  "primary",
  "ok",
  "neutral",
] as const satisfies readonly Tone[];

/** Execution: attempts by elapsed time, the task table and a task sheet. */
export function ExecutionPage(props: {
  snapshot: Snapshot;
  task: string | null;
  onTask: (id: string | null) => void;
  onNavigate: (section: "costs" | "projects") => void;
}) {
  const t = useT();
  const stripId = useId();
  const tableId = useId();
  const { snapshot } = props;
  // One clock per snapshot, so running attempts age only on refresh.
  const [now] = useState(() => Date.now());
  const points = useMemo(() => attemptPoints(snapshot, now), [snapshot, now]);
  const rows = useMemo(() => taskRows(snapshot), [snapshot]);
  const max = Math.max(10, ...points.map((p) => p.value));
  const task =
    snapshot.tasks.find((x) => x.kind === "leaf" && x.id === props.task) ??
    null;
  if (snapshot.capabilities.execution === false)
    return (
      <main>
        <PageHeader title={t("nav.execution")} />
        <EmptyState icon={EyeOff} title={t("exec.hidden")}>
          {t("exec.hidden.d")}
        </EmptyState>
      </main>
    );
  return (
    <main data-stagger className="grid grid-cols-1 gap-4">
      <PageHeader title={t("nav.execution")} meta={t("exec.lead")} />
      <Card aria-labelledby={stripId}>
        <CardHeader>
          <div>
            <CardTitle id={stripId}>{t("exec.strip")}</CardTitle>
            <CardDescription>{t("exec.strip.d")}</CardDescription>
          </div>
        </CardHeader>
        {points.length ? (
          <DotStrip
            points={points}
            domain={[0, max]}
            format={(n) => t("exec.minutes", { n })}
            legend={LEGEND.map((tone) => ({
              tone,
              label: t(`exec.legend.${tone}`),
            }))}
            label={t("exec.strip")}
          />
        ) : (
          <p className="text-sm text-muted">{t("exec.strip.empty")}</p>
        )}
      </Card>
      <Card aria-labelledby={tableId}>
        <CardHeader>
          <div>
            <CardTitle id={tableId}>{t("exec.table")}</CardTitle>
            <CardDescription>{t("exec.table.d")}</CardDescription>
          </div>
        </CardHeader>
        {rows.length ? (
          <TaskTable
            rows={rows}
            selected={props.task}
            onSelect={props.onTask}
          />
        ) : (
          <p className="text-sm text-muted">{t("exec.noLeaves")}</p>
        )}
      </Card>
      <TaskSheet
        snapshot={snapshot}
        task={task}
        onClose={() => props.onTask(null)}
        onNavigate={props.onNavigate}
      />
    </main>
  );
}
