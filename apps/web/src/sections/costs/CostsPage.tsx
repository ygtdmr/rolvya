import { useId, useState, type ReactNode } from "react";
import { ChevronsDown, EyeOff, LockKeyhole, RotateCcw } from "lucide-react";
import type { Finance, Snapshot } from "../../api/model";
import {
  numberLocale,
  useFormat,
  useLang,
  useT,
  type MessageKey,
} from "../../i18n/locale";
import { PageHeader } from "../../components/ui/page-header";
import { EmptyState } from "../../components/ui/empty-state";
import {
  Card,
  CardDescription,
  CardHeader,
  CardTitle,
} from "../../components/ui/card";
import { Kpi } from "../../components/ui/kpi";
import { Notice } from "../../components/ui/notice";
import { StatusChip } from "../../components/ui/status-chip";
import { Button } from "../../components/ui/button";
import { Table, Td, Th, Tr } from "../../components/ui/table";
import { Waterfall } from "../../components/charts/waterfall";
import { HatchedBars } from "../../components/charts/hatched-bars";
import { budgetSteps, provenHeadroom } from "./budget-steps";
import { ApprovalDialog, approvalBlock } from "./ApprovalDialog";
import { big, exponent, useMoney } from "./money";

const PARTS = ["settled", "reserved", "provisional"] as const;
const FORECASTS = ["optimistic", "expected", "pessimistic"] as const;

/** Whole major units in the panel language, for chart axes and tips. */
function useMajor(currency: string) {
  const lang = useLang();
  const nf = new Intl.NumberFormat(numberLocale(lang), {
    style: "currency",
    currency,
    maximumFractionDigits: 0,
  });
  return (n: number) => nf.format(n);
}

function Section(props: {
  title: string;
  description?: string;
  className?: string;
  action?: ReactNode;
  children: ReactNode;
}) {
  const id = useId();
  return (
    <Card aria-labelledby={id} className={props.className}>
      <CardHeader>
        <div>
          <CardTitle id={id}>{props.title}</CardTitle>
          {props.description && (
            <CardDescription>{props.description}</CardDescription>
          )}
        </div>
        {props.action}
      </CardHeader>
      {props.children}
    </Card>
  );
}

/** Costs & Approvals: headroom, where the budget went, forecast, approvals. */
export function CostsPage(props: {
  snapshot: Snapshot;
  /** Commands are allowed only while the snapshot is current. */
  active: boolean;
  onRefresh: () => void;
  paging: boolean;
  onLoadOlder: (cursor: string) => void;
}) {
  const t = useT();
  const f = useFormat();
  const { snapshot } = props;
  const finance = snapshot.finance;
  const [open, setOpen] = useState(false);
  if (!finance || !snapshot.capabilities.finance)
    return (
      <main>
        <PageHeader title={t("nav.costs")} />
        <EmptyState icon={EyeOff} title={t("costs.hidden")}>
          {t("costs.hidden.d")}
        </EmptyState>
      </main>
    );
  const recovery = finance.recoveryRequired || snapshot.recoveryRequired;
  const blocked = approvalBlock(snapshot, false);
  return (
    <main data-stagger className="grid grid-cols-1 gap-4">
      <PageHeader
        title={t("nav.costs")}
        meta={t("costs.asOf", { at: f.date(snapshot.asOf) })}
        status={
          <>
            {finance.paused && (
              <StatusChip tone="risk">{t("costs.chip.paused")}</StatusChip>
            )}
            {finance.overCeiling && (
              <StatusChip tone="critical">{t("costs.chip.over")}</StatusChip>
            )}
            {recovery && (
              <StatusChip tone="critical">
                {t("costs.chip.recovery")}
              </StatusChip>
            )}
          </>
        }
        actions={
          <Button variant="secondary" onClick={props.onRefresh}>
            <RotateCcw aria-hidden className="size-4" />
            {t("costs.refresh")}
          </Button>
        }
      />
      {recovery && (
        <Notice tone="fail" role="alert" title={t("costs.recovery")}>
          {t("costs.recovery.d")}
        </Notice>
      )}
      {finance.paused && (
        <Notice tone="wait" title={t("costs.paused")}>
          {t("costs.paused.d")}
        </Notice>
      )}
      {finance.overCeiling && (
        <Notice tone="fail" title={t("costs.over")}>
          {t("costs.over.d")}
        </Notice>
      )}
      <div data-stagger className="grid grid-cols-1 gap-4 lg:grid-cols-3">
        <HeadroomCard finance={finance} />
        <WaterfallCard finance={finance} />
        <CategoriesCard finance={finance} />
        <ForecastCard finance={finance} />
        <Section
          title={t("costs.approvals")}
          description={t("costs.raise.d")}
          className="lg:col-span-3"
          action={
            <Button
              variant="primary"
              disabledReason={blocked ? t(blocked) : undefined}
              onClick={() => setOpen(true)}
            >
              <LockKeyhole aria-hidden className="size-4" />
              {t("costs.raise")}
            </Button>
          }
        >
          <History
            finance={finance}
            next={snapshot.pages?.approvals ?? null}
            paging={props.paging}
            onLoadOlder={props.onLoadOlder}
          />
        </Section>
      </div>
      {!blocked && (
        <ApprovalDialog
          snapshot={snapshot}
          finance={finance}
          active={props.active}
          onRefresh={props.onRefresh}
          open={open}
          onOpenChange={setOpen}
        />
      )}
    </main>
  );
}

function HeadroomCard({ finance }: { finance: Finance }) {
  const t = useT();
  const money = useMoney(finance.currency);
  return (
    <Section title={t("proj.headroom")}>
      <Kpi
        value={(() => {
          const proven = provenHeadroom(finance);
          return proven === null ? t("costs.unknownAmount") : money(proven);
        })()}
        caption={t("pm.ceiling", { v: money(finance.ceiling) })}
      />
      <p className="mt-4 text-sm text-muted">
        {finance.unknownLiabilities > 0
          ? `${t("costs.unknown")}: ${finance.unknownLiabilities} · ${t("costs.unknown.open")}`
          : t("costs.part.headroom.d")}
      </p>
    </Section>
  );
}

function WaterfallCard({ finance }: { finance: Finance }) {
  const t = useT();
  const money = useMoney(finance.currency);
  const major = useMajor(finance.currency);
  const steps = budgetSteps(finance);
  const label = (key: string): string =>
    key === "ceiling"
      ? t("costs.ceiling")
      : t(`costs.part.${key === "available" ? "headroom" : key}` as MessageKey);
  return (
    <Section
      title={t("costs.waterfall")}
      description={t("costs.waterfall.d")}
      className="lg:col-span-2"
    >
      {steps ? (
        <Waterfall
          steps={steps.map((s) => ({ ...s, label: label(s.key) }))}
          format={major}
          label={t("costs.waterfall.label")}
        />
      ) : (
        <div className="grid grid-cols-1 gap-4">
          <Notice tone="wait" role="status">
            {t("costs.waterfall.unknown")}
          </Notice>
          <Table label={t("costs.waterfall.label")}>
            <caption className="sr-only">{t("costs.waterfall")}</caption>
            <tbody>
              <Tr>
                <Th scope="row">{t("costs.ceiling")}</Th>
                <Td numeric>{money(finance.ceiling)}</Td>
              </Tr>
              {PARTS.map((id) => (
                <Tr key={id}>
                  <Th scope="row">{t(`costs.part.${id}`)}</Th>
                  <Td numeric>{money(finance[id])}</Td>
                </Tr>
              ))}
              <Tr>
                <Th scope="row">{t("costs.part.headroom")}</Th>
                <Td numeric>{t("costs.unknownAmount")}</Td>
              </Tr>
            </tbody>
          </Table>
        </div>
      )}
    </Section>
  );
}

function CategoriesCard({ finance }: { finance: Finance }) {
  const t = useT();
  const money = useMoney(finance.currency);
  const major = useMajor(finance.currency);
  const scale = 10 ** exponent(finance.currency);
  return (
    <Section title={t("costs.categories")} className="lg:col-span-2">
      <HatchedBars
        data={finance.categories.map((c) => ({
          key: c.id,
          label: t(`costs.cat.${c.id}`),
          value: Number(big(c.reserved) ?? 0n) / scale,
          tone: "primary",
        }))}
        format={major}
        label={t("costs.cats.chart")}
        height={180}
      />
      <Table className="mt-4" label={t("costs.categories")}>
        <thead>
          <tr>
            <Th>{t("costs.category")}</Th>
            {PARTS.map((id) => (
              <Th key={id} numeric>
                {t(`costs.part.${id}`)}
              </Th>
            ))}
            <Th numeric>{t("costs.f.expected")}</Th>
          </tr>
        </thead>
        <tbody>
          {finance.categories.map((c) => (
            <Tr key={c.id}>
              <Th scope="row">{t(`costs.cat.${c.id}`)}</Th>
              <Td numeric>
                {c.settled === null
                  ? t("costs.unknownAmount")
                  : money(c.settled)}
              </Td>
              <Td numeric>{money(c.reserved)}</Td>
              <Td numeric>
                {c.provisional === undefined
                  ? "—"
                  : big(c.provisional) === null
                    ? t("costs.unknownAmount")
                    : money(c.provisional)}
              </Td>
              <Td numeric className="text-muted">
                {c.forecast === null ? "—" : money(c.forecast)}
              </Td>
            </Tr>
          ))}
        </tbody>
      </Table>
    </Section>
  );
}

function ForecastCard({ finance }: { finance: Finance }) {
  const t = useT();
  const money = useMoney(finance.currency);
  const forecasts = finance.forecasts;
  return (
    <Section
      title={t("costs.forecastCard")}
      description={t("costs.forecast.note")}
    >
      {forecasts ? (
        <dl className="grid gap-3">
          {FORECASTS.map((k) => (
            <div
              key={k}
              className="flex items-baseline justify-between gap-4 border-b border-line pb-3 last:border-0"
            >
              <dt className="text-sm text-muted">{t(`costs.f.${k}`)}</dt>
              <dd className="font-mono text-lg tabular-nums">
                {money(forecasts[k])}
              </dd>
            </div>
          ))}
        </dl>
      ) : (
        <p className="text-sm text-muted">{t("costs.forecast.none")}</p>
      )}
    </Section>
  );
}

function History(props: {
  finance: Finance;
  next: string | null;
  paging: boolean;
  onLoadOlder: (cursor: string) => void;
}) {
  const t = useT();
  const f = useFormat();
  const money = useMoney(props.finance.currency);
  const next = props.next;
  return (
    <div className="grid gap-3">
      <h3 className="text-sm font-medium">{t("costs.history")}</h3>
      {props.finance.approvals.length ? (
        <ol className="grid gap-2">
          {props.finance.approvals.map((a) => (
            <li
              key={a.id}
              className="flex flex-wrap items-baseline justify-between gap-2 rounded-control bg-raised px-4 py-3 text-sm"
            >
              <span>
                <strong className="font-medium tabular-nums">
                  {money(a.previous)} → {money(a.total)}
                </strong>
                <span className="ms-2 text-muted">
                  {t("costs.version", { v: a.version })} · {a.actor}
                </span>
              </span>
              <span className="text-muted">
                <code className="font-mono">{a.id}</code> · {f.date(a.at)}
              </span>
            </li>
          ))}
        </ol>
      ) : (
        <p className="text-sm text-muted">{t("costs.history.none")}</p>
      )}
      {next && (
        <Button
          variant="ghost"
          className="justify-self-start"
          loading={props.paging}
          onClick={() => props.onLoadOlder(next)}
        >
          <ChevronsDown aria-hidden className="size-4" />
          {t("page.older")}
        </Button>
      )}
      <p className="text-xs text-muted">{t("costs.history.note")}</p>
    </div>
  );
}
