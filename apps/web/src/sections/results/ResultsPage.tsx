import { useId, useMemo, useState } from "react";
import { ChevronsDown, EyeOff } from "lucide-react";
import type { PageResource, Snapshot } from "../../api/model";
import { useFormat, useT } from "../../i18n/locale";
import { PageHeader } from "../../components/ui/page-header";
import { EmptyState } from "../../components/ui/empty-state";
import { Button } from "../../components/ui/button";
import {
  Card,
  CardDescription,
  CardHeader,
  CardTitle,
} from "../../components/ui/card";
import { StepLine } from "../../components/charts/step-line";
import { verifiedSeries } from "./verified-series";
import { ResultsTable } from "./ResultsTable";
import { ProvenanceSheet } from "./ProvenanceSheet";
import { Select } from "../../components/ui/select";

/** Filter value for every task (a menu value cannot be empty). */
const ALL = "__all";
import { ActivityFeed, type EventKind } from "./ActivityFeed";

/** Results & Activity: verified trend, results with provenance, audit feed. */
export function ResultsPage(props: {
  snapshot: Snapshot;
  task: string | null;
  kind: EventKind | null;
  onTask: (id: string | null) => void;
  onKind: (kind: EventKind | null) => void;
  onOpenTask: (id: string) => void;
  paging: boolean;
  onLoadOlder: (resource: PageResource, cursor: string) => void;
}) {
  const t = useT();
  const f = useFormat();
  const trendId = useId();
  const tableId = useId();
  const { snapshot } = props;
  const tasks = useMemo(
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
      ].filter((id) => tasks.has(id)),
    [snapshot, tasks],
  );
  const task = props.task && tasks.has(props.task) ? props.task : null;
  const [open, setOpen] = useState<string | null>(null);
  const canResults = snapshot.capabilities.results;
  const results = canResults
    ? snapshot.results.filter((r) => !task || r.task === task)
    : [];
  const series = useMemo(
    () => verifiedSeries(canResults ? snapshot.results : []),
    [canResults, snapshot.results],
  );
  const result = results.find((r) => r.id === open) ?? null;
  const resultsNext = snapshot.pages?.results ?? null;
  if (!canResults && snapshot.capabilities.activity === false)
    return (
      <main>
        <PageHeader title={t("nav.results")} />
        <EmptyState icon={EyeOff} title={t("res.hidden")}>
          {t("res.hidden.d")}
        </EmptyState>
      </main>
    );
  return (
    <main data-stagger className="grid grid-cols-1 gap-4">
      <PageHeader
        title={t("nav.results")}
        meta={t("res.lead")}
        actions={
          <div className="flex items-center gap-2 text-sm">
            <span className="text-muted" aria-hidden>
              {t("res.filter")}
            </span>
            <Select
              label={t("res.filter")}
              value={task ?? ALL}
              onChange={(v) => props.onTask(v === ALL ? null : v)}
              className="rounded-pill"
              options={[
                { value: ALL, label: t("res.all") },
                ...taskIds.map((id) => ({
                  value: id,
                  label: `${id} · ${tasks.get(id)!.title}`,
                })),
              ]}
            />
          </div>
        }
      />
      {series.length >= 2 && (
        <Card aria-labelledby={trendId}>
          <CardHeader>
            <div>
              <CardTitle id={trendId}>{t("res.series")}</CardTitle>
              <CardDescription>{t("res.series.d")}</CardDescription>
            </div>
          </CardHeader>
          <StepLine
            points={series}
            format={(n) => f.number(n)}
            label={t("res.series")}
            emptyLabel={t("res.series.empty")}
          />
        </Card>
      )}
      <div
        data-stagger
        className="grid grid-cols-1 gap-4 xl:grid-cols-[3fr_2fr]"
      >
        <Card aria-labelledby={tableId}>
          <CardHeader>
            <div>
              <CardTitle id={tableId}>{t("res.table")}</CardTitle>
              <CardDescription>{t("res.table.d")}</CardDescription>
            </div>
          </CardHeader>
          {!canResults ? (
            <p className="text-sm text-muted">{t("res.resultsHidden")}</p>
          ) : results.length === 0 ? (
            <p className="text-sm text-muted">{t("res.none")}</p>
          ) : (
            <ResultsTable results={results} tasks={tasks} onSelect={setOpen} />
          )}
          {resultsNext && (
            <Button
              variant="ghost"
              className="mt-3"
              loading={props.paging}
              onClick={() => props.onLoadOlder("results", resultsNext)}
            >
              <ChevronsDown aria-hidden className="size-4" />
              {t("page.older")}
            </Button>
          )}
        </Card>
        {snapshot.capabilities.activity !== false && (
          <ActivityFeed
            key={task ?? "all"}
            activity={snapshot.activity}
            tasks={tasks}
            kind={props.kind}
            task={task}
            onKind={props.onKind}
            onOpenTask={props.onOpenTask}
            pages={snapshot.pages ?? {}}
            paging={props.paging}
            onLoadOlder={props.onLoadOlder}
          />
        )}
      </div>
      <ProvenanceSheet
        result={result}
        task={result ? tasks.get(result.task) : undefined}
        onClose={() => setOpen(null)}
        onOpenTask={props.onOpenTask}
      />
    </main>
  );
}
