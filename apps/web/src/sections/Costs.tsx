import { useState, type CSSProperties, type ReactNode } from "react";
import type { BudgetProposal } from "../api/budget";
import type { Finance, Snapshot } from "../api/model";
import { humanSession } from "../auth/session";
import { ExactActionSteps, useExactAction } from "../features/exact-action";
import {
  formatMoney,
  numberLocale,
  useFormat,
  useLang,
  useT,
  type MessageKey,
} from "../i18n/locale";
import { Icon } from "./graph";
import { EmptyState, Notice } from "../ui/kit";
import { LoadOlder } from "../ui/load-older";

type Go = (section: "execution", task?: string) => void;
type Category = Finance["categories"][number]["id"];
const MAX = 9223372036854775807n;

const big = (v: string | null | undefined): bigint | null =>
  v !== null && v !== undefined && /^-?(0|[1-9][0-9]{0,18})$/.test(v)
    ? BigInt(v)
    : null;

/** Exact minor-unit formatting in the panel language. */
export function useMoney(currency: string) {
  const lang = useLang();
  return (minor: bigint | string | null) =>
    formatMoney(minor === null ? null : String(minor), currency, lang);
}

/** Decimal digits of a currency's minor unit (USD 2, JPY 0, KWD 3). */
function exponent(currency: string): number {
  try {
    return (
      new Intl.NumberFormat("en", {
        style: "currency",
        currency,
      }).resolvedOptions().maximumFractionDigits ?? 2
    );
  } catch {
    return 2;
  }
}

/** "450", "450.5" or "450,50" into exact minor units; no binary floats. */
export function parseMajor(text: string, digits: number): bigint | null {
  const m = new RegExp(
    `^\\s*(\\d{1,16})(?:[.,](\\d{1,${Math.max(digits, 1)}}))?\\s*$`,
  ).exec(text);
  if (!m || (digits === 0 && m[2])) return null;
  const scale = 10n ** BigInt(digits);
  return (
    BigInt(m[1]!) * scale + BigInt((m[2] ?? "").padEnd(digits, "0") || "0")
  );
}

export function toMajorText(minor: bigint, digits: number): string {
  if (digits === 0) return minor.toString();
  const scale = 10n ** BigInt(digits);
  return `${minor / scale}.${String(minor % scale).padStart(digits, "0")}`;
}

export function CostsSection(props: {
  snapshot: Snapshot;
  /** Commands are allowed only while the snapshot is current. */
  active: boolean;
  onRefresh: () => void;
  onNavigate: Go;
  paging: boolean;
  onLoadOlder: (cursor: string) => void;
}) {
  const t = useT();
  const { snapshot } = props;
  const finance = snapshot.finance;
  const [proposed, setProposed] = useState("");
  if (!finance || !snapshot.capabilities.finance)
    return (
      <main className="rv-costs">
        <EmptyState icon="eye-off" title={t("costs.hidden")}>
          {t("costs.hidden.d")}
        </EmptyState>
      </main>
    );
  const digits = exponent(finance.currency);
  const total = parseMajor(proposed, digits);
  const preview =
    total !== null && total > BigInt(finance.ceiling) && total <= MAX
      ? total
      : null;
  return (
    <main className="rv-costs">
      <header className="rv-costs-head">
        <div>
          <h1 data-page-heading tabIndex={-1}>
            {t("nav.costs")}
          </h1>
          <p className="rv-muted">{t("costs.lead")}</p>
        </div>
        <SyncStatus asOf={snapshot.asOf} onRefresh={props.onRefresh} />
      </header>
      <div className="rv-costs-alerts">
        {(finance.recoveryRequired || snapshot.recoveryRequired) && (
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
      </div>
      <div className="rv-costs-grid">
        <IncreaseCard
          snapshot={snapshot}
          finance={finance}
          digits={digits}
          proposed={proposed}
          total={total}
          onProposed={setProposed}
          active={props.active}
          onRefresh={props.onRefresh}
        />
        <BudgetCard finance={finance} preview={preview} />
        <CategoriesCard finance={finance} />
        <HistoryCard
          finance={finance}
          next={snapshot.pages?.approvals ?? null}
          paging={props.paging}
          onLoadOlder={props.onLoadOlder}
        />
      </div>
    </main>
  );
}

function SyncStatus(props: { asOf: string; onRefresh: () => void }) {
  const t = useT();
  const f = useFormat();
  return (
    <div className="rv-costs-sync">
      <span className="rv-sm-dot" aria-hidden="true" />
      {t("costs.asOf", { at: f.date(props.asOf) })}
      <button
        className="rv-icon-button"
        aria-label={t("costs.refresh")}
        title={t("costs.refresh")}
        onClick={props.onRefresh}
      >
        <Icon name="rotate-ccw" />
      </button>
    </div>
  );
}

/* ---------- Ceiling increase (exact Owner action) ---------- */

function IncreaseCard(props: {
  snapshot: Snapshot;
  finance: Finance;
  digits: number;
  proposed: string;
  total: bigint | null;
  onProposed: (v: string) => void;
  active: boolean;
  onRefresh: () => void;
}) {
  const t = useT();
  const { snapshot, finance, total, digits } = props;
  const money = useMoney(finance.currency);
  const lang = useLang();
  const [confirmed, setConfirmed] = useState(false);
  const [proposal, setProposal] = useState<BudgetProposal | null>(null);
  const owner = snapshot.role === "owner";
  const allowed =
    props.active &&
    !__DEMO__ &&
    snapshot.provenance === "controller" &&
    owner &&
    snapshot.capabilities.budgetIncrease === true;
  const action = useExactAction<BudgetProposal>({
    allowed,
    send: (command) => humanSession.budget(snapshot.project.id, command),
    onCommitted: props.onRefresh,
    committedMessage: t("costs.committed"),
    deniedMessage: t("costs.denied"),
  });
  const { receipt, busy, uncertain, message, run, proof } = action;
  const ceiling = BigInt(finance.ceiling);
  const valid = total !== null && total > ceiling && total <= MAX;
  const committed = receipt?.state === "committed";
  const stale =
    proposal !== null &&
    (proposal.expectedVersion !== finance.version ||
      proposal.previous !== finance.ceiling ||
      proposal.currency !== finance.currency);
  const forecasts = finance.forecasts;
  const picks: { key: MessageKey; value: bigint }[] = forecasts
    ? [
        {
          key: "costs.pick.expected" as MessageKey,
          value: BigInt(forecasts.expected),
        },
        {
          key: "costs.pick.pessimistic" as MessageKey,
          value: BigInt(forecasts.pessimistic),
        },
      ].filter((p) => p.value > ceiling)
    : [];
  const used =
    (big(finance.settled) ?? 0n) +
    (big(finance.reserved) ?? 0n) +
    (big(finance.provisional) ?? 0n);
  const after = valid ? total - used : null;
  const step = committed ? 3 : proof ? 2 : proposal ? 1 : 0;
  const shown = proposal ? BigInt(proposal.total) : total;
  const symbol =
    new Intl.NumberFormat(numberLocale(lang), {
      style: "currency",
      currency: finance.currency,
    })
      .formatToParts(0)
      .find((p) => p.type === "currency")?.value ?? finance.currency;
  return (
    <section
      className="rv-exec-card rv-costs-request"
      aria-labelledby="request-title"
      data-ui="budget-approval"
    >
      <header>
        <span className="rv-exec-wait-icon">
          <Icon name={owner ? "user-round" : "eye"} />
        </span>
        <div>
          <small className="rv-costs-eyebrow">
            {t(owner ? "costs.request.eyebrow" : "costs.request.readonly")}
          </small>
          <h2 id="request-title">{t("costs.request.title")}</h2>
        </div>
      </header>
      <p className="rv-costs-why">{t("costs.scope")}</p>
      {!props.active && (
        <Notice tone="wait" role="status">
          {t("costs.revalidating")}
        </Notice>
      )}
      <ol className="rv-costs-steps" aria-label={t("costs.lifecycle")}>
        {(
          [
            "costs.step.proposed",
            "costs.step.verified",
            "costs.step.committed",
          ] as const
        ).map((s, i) => (
          <li
            key={s}
            data-state={i < step ? "done" : i === step ? "current" : "next"}
            aria-current={i === step ? "step" : undefined}
          >
            <span className="rv-costs-step-dot" aria-hidden="true" />
            <span>{t(s)}</span>
          </li>
        ))}
      </ol>
      {!proposal ? (
        <div className="rv-costs-field">
          <label htmlFor="proposed-total">{t("costs.field.label")}</label>
          <div
            className="rv-costs-input"
            data-invalid={!!props.proposed && !valid}
          >
            <span aria-hidden="true">{symbol}</span>
            <input
              id="proposed-total"
              inputMode={digits ? "decimal" : "numeric"}
              autoComplete="off"
              value={props.proposed}
              disabled={!owner}
              aria-describedby="proposed-help"
              aria-invalid={!!props.proposed && !valid}
              onChange={(e) => {
                props.onProposed(e.target.value);
                setConfirmed(false);
              }}
            />
            <span className="rv-muted">{finance.currency}</span>
          </div>
          <p id="proposed-help" className="rv-muted">
            {valid
              ? t("costs.field.help", {
                  prev: money(ceiling),
                  delta: money(total - ceiling),
                })
              : t("costs.field.invalid", { prev: money(ceiling) })}
          </p>
          {picks.length > 0 && owner && (
            <div className="rv-costs-picks">
              {picks.map((p) => (
                <button
                  key={p.key}
                  className="rv-chip-button"
                  aria-pressed={total === p.value}
                  onClick={() => {
                    props.onProposed(toMajorText(p.value, digits));
                    setConfirmed(false);
                  }}
                >
                  {t(p.key)} <strong>{money(p.value)}</strong>
                </button>
              ))}
            </div>
          )}
        </div>
      ) : null}
      <dl className="rv-costs-exact" data-ui="approval-preview">
        <dt>{t("costs.exact.project")}</dt>
        <dd>
          <code>{snapshot.project.id}</code>
        </dd>
        <dt>{t("costs.exact.current")}</dt>
        <dd>{money(proposal ? proposal.previous : ceiling)}</dd>
        <dt>{t("costs.exact.new")}</dt>
        <dd>{shown !== null && (proposal || valid) ? money(shown) : "—"}</dd>
        <dt>{t("costs.after")}</dt>
        <dd>{after === null ? "—" : money(after)}</dd>
        <dt>{t("costs.exact.version")}</dt>
        <dd>{proposal ? proposal.expectedVersion : finance.version}</dd>
        <dt>{t("costs.unknown")}</dt>
        <dd>
          {t("costs.exact.liabilities", { n: finance.unknownLiabilities })}
        </dd>
        <dt>{t("costs.exact.actor")}</dt>
        <dd>
          {humanSession.getSnapshot().session?.user ?? t("costs.exact.noActor")}
        </dd>
      </dl>
      {stale && !committed && (
        <Notice tone="fail" role="alert">
          {t("costs.stale")}
        </Notice>
      )}
      {!proposal ? (
        owner && (
          <>
            <label className="rv-check">
              <input
                type="checkbox"
                checked={confirmed}
                disabled={!valid || !allowed}
                onChange={(e) => setConfirmed(e.target.checked)}
              />
              <span>{t("costs.confirm")}</span>
            </label>
            <footer>
              <button
                className="rv-costs-approve"
                disabled={!allowed || !valid || !confirmed || uncertain || busy}
                onClick={() => {
                  if (total === null) return;
                  const exact: BudgetProposal = {
                    expectedVersion: finance.version,
                    currency: finance.currency,
                    previous: finance.ceiling,
                    total: total.toString(),
                    confirm: true,
                  };
                  setProposal(exact);
                  void run({ stage: "prepare", proposal: exact });
                }}
              >
                <Icon name="lock-keyhole" /> {t("costs.approve")}
              </button>
            </footer>
          </>
        )
      ) : (
        <div className="rv-exact-steps">
          <ExactActionSteps
            action={action}
            proposal={proposal}
            allowed={allowed}
            stale={stale}
            commitLabel={t("costs.commit")}
            heldVerb={t("costs.heldVerb")}
          />
          {(committed ||
            stale ||
            receipt?.state === "held" ||
            receipt?.state === "revoked") && (
            <button
              className="rv-chip-button"
              onClick={() => {
                setProposal(null);
                setConfirmed(false);
                props.onProposed("");
              }}
            >
              {t("costs.newProposal")}
            </button>
          )}
        </div>
      )}
      {message && (
        <Notice
          tone={uncertain ? "fail" : committed ? "ok" : "info"}
          role={uncertain ? "alert" : "status"}
        >
          {message}
        </Notice>
      )}
      {!allowed && props.active && (
        <p className="rv-costs-off">
          {t(
            __DEMO__ || snapshot.provenance !== "controller"
              ? "costs.off.demo"
              : !owner
                ? "costs.off.role"
                : "costs.off.capability",
          )}
        </p>
      )}
    </section>
  );
}

/* ---------- Budget envelope on one axis ---------- */

type Part = "settled" | "reserved" | "provisional" | "headroom";

function BudgetCard({
  finance: f,
  preview,
}: {
  finance: Finance;
  preview: bigint | null;
}) {
  const t = useT();
  const money = useMoney(f.currency);
  const [view, setView] = useState<"chart" | "table">("chart");
  const [tip, setTip] = useState<{
    part: string;
    x: number;
    row: number;
  } | null>(null);
  const ceiling = BigInt(f.ceiling);
  const settled = big(f.settled) ?? 0n;
  const reserved = big(f.reserved) ?? 0n;
  const provisional = big(f.provisional) ?? 0n;
  const committed = settled + reserved + provisional;
  const headroom = big(f.available);
  const forecast = f.forecasts
    ? {
        optimistic: BigInt(f.forecasts.optimistic),
        expected: BigInt(f.forecasts.expected),
        pessimistic: BigInt(f.forecasts.pessimistic),
      }
    : null;
  // Plain arithmetic over a handful of bigints; no memo needed.
  const max = (() => {
    const top = [ceiling, committed];
    if (forecast) top.push(forecast.pessimistic);
    if (preview) top.push(preview);
    const m = top.reduce((a, b) => (b > a ? b : a));
    return Math.max(1, Number(m) * 1.06);
  })();
  const pct = (v: bigint) => (Number(v) / max) * 100;
  const parts: { id: Part; from: bigint; to: bigint }[] = [
    { id: "settled", from: 0n, to: settled },
    { id: "reserved", from: settled, to: settled + reserved },
    { id: "provisional", from: settled + reserved, to: committed },
    ...(headroom !== null && headroom > 0n
      ? [{ id: "headroom" as const, from: committed, to: committed + headroom }]
      : []),
  ];
  const amount = (id: Part): bigint | null =>
    id === "settled"
      ? settled
      : id === "reserved"
        ? reserved
        : id === "provisional"
          ? provisional
          : headroom;
  const tipBody = (part: string): ReactNode => {
    if (part === "forecast" && forecast)
      return (
        <>
          <strong>{t("costs.forecast")}</strong>
          <dl>
            <dt>{t("costs.f.optimistic")}</dt>
            <dd>{money(forecast.optimistic)}</dd>
            <dt>{t("costs.f.expected")}</dt>
            <dd>{money(forecast.expected)}</dd>
            <dt>{t("costs.f.pessimistic")}</dt>
            <dd>{money(forecast.pessimistic)}</dd>
          </dl>
          <p className="rv-muted">{t("costs.forecast.note")}</p>
        </>
      );
    const id = part as Part;
    return (
      <>
        <strong>{t(`costs.part.${id}` as MessageKey)}</strong>
        <p>{t(`costs.part.${id}.d` as MessageKey)}</p>
        <dl>
          <dt>{t("costs.amount")}</dt>
          <dd>{money(amount(id))}</dd>
          <dt>{t("costs.ofCeiling")}</dt>
          <dd>
            {amount(id) === null || ceiling === 0n
              ? "—"
              : `${Math.round((Number(amount(id)) / Number(ceiling)) * 1000) / 10}%`}
          </dd>
        </dl>
      </>
    );
  };
  // Chart marks are a pointer-only visual aid: every amount is also in the
  // metrics list above and in the table view, so marks are not focus stops
  // (a 2 px segment could never meet the WCAG 2.5.8 target size).
  const hover = (part: string, row: number, x: number) => ({
    "aria-hidden": true as const,
    onMouseEnter: () => setTip({ part, x, row }),
    onMouseLeave: () => setTip(null),
  });
  return (
    <section
      className="rv-exec-card rv-costs-budget"
      aria-labelledby="budget-title"
    >
      <header className="rv-costs-card-head">
        <h2 id="budget-title">
          <Icon name="lock" /> {t("costs.budget")}
        </h2>
        <span className="rv-muted rv-costs-version">
          {t("costs.version", { v: f.version })}
        </span>
        <div
          className="rv-costs-toggle"
          role="tablist"
          aria-label={t("costs.budget")}
        >
          {(["chart", "table"] as const).map((v) => (
            <button
              key={v}
              role="tab"
              aria-selected={view === v}
              onClick={() => setView(v)}
            >
              {t(`costs.view.${v}` as MessageKey)}
            </button>
          ))}
        </div>
      </header>
      <dl className="rv-costs-metrics">
        <div>
          <dt>{t("costs.ceiling")}</dt>
          <dd>{money(f.ceiling)}</dd>
        </div>
        {(["settled", "reserved", "provisional"] as const).map((id) => (
          <div key={id}>
            <dt>
              <span className="rv-costs-swatch" data-part={id} />
              {t(`costs.part.${id}` as MessageKey)}
            </dt>
            <dd>{money(amount(id))}</dd>
          </div>
        ))}
        <div data-tone="wait">
          <dt>
            <span className="rv-costs-swatch" data-part="headroom" />
            {t("costs.part.headroom")}
          </dt>
          <dd>
            {headroom === null ? t("costs.unknownAmount") : money(headroom)}
          </dd>
        </div>
        <div data-tone={f.unknownLiabilities > 0 ? "fail" : undefined}>
          <dt>{t("costs.unknown")}</dt>
          <dd>
            {f.unknownLiabilities}{" "}
            <small className="rv-muted">
              {t(
                f.unknownLiabilities > 0
                  ? "costs.unknown.open"
                  : "costs.unknown.note",
              )}
            </small>
          </dd>
        </div>
      </dl>
      {view === "chart" ? (
        <div className="rv-costs-axis" onMouseLeave={() => setTip(null)}>
          <Marker at={pct(ceiling)} kind="ceiling">
            {t("costs.ceiling")} {money(ceiling)}
          </Marker>
          {preview && (
            <Marker at={pct(preview)} kind="proposed">
              {t("costs.proposed")} {money(preview)}
            </Marker>
          )}
          <div className="rv-costs-row">
            <span className="rv-costs-row-label">{t("costs.now")}</span>
            <div className="rv-costs-track">
              {parts.map((p) => (
                <span
                  key={p.id}
                  className="rv-costs-seg"
                  data-part={p.id}
                  style={{
                    left: `${pct(p.from)}%`,
                    width: `${pct(p.to - p.from)}%`,
                  }}
                  {...hover(p.id, 0, pct(p.from) + pct(p.to - p.from) / 2)}
                />
              ))}
            </div>
          </div>
          {forecast && (
            <div className="rv-costs-row">
              <span className="rv-costs-row-label">{t("costs.finish")}</span>
              <span className="rv-sr">
                {`${t("costs.forecast")}: ${money(forecast.optimistic)} – ${money(forecast.pessimistic)}`}
              </span>
              <div className="rv-costs-track" data-plain="true">
                <span
                  className="rv-costs-range"
                  style={{
                    left: `${pct(forecast.optimistic)}%`,
                    width: `${pct(forecast.pessimistic - forecast.optimistic)}%`,
                  }}
                  {...hover("forecast", 1, pct(forecast.expected))}
                >
                  <span
                    className="rv-costs-expected"
                    style={{
                      left: `${
                        (Number(forecast.expected - forecast.optimistic) /
                          Math.max(
                            1,
                            Number(forecast.pessimistic - forecast.optimistic),
                          )) *
                        100
                      }%`,
                    }}
                  />
                </span>
              </div>
            </div>
          )}
          {tip && (
            <div
              className="rv-sm-pop"
              data-below="true"
              role="tooltip"
              style={{
                left: `clamp(140px, calc(var(--label-w) + (100% - var(--label-w)) * ${tip.x / 100}), calc(100% - 140px))`,
                top: tip.row === 0 ? "108px" : "150px",
              }}
            >
              {tipBody(tip.part)}
            </div>
          )}
        </div>
      ) : (
        <table className="rv-costs-table">
          <caption className="rv-sr">{t("costs.budget")}</caption>
          <tbody>
            <tr>
              <th scope="row">{t("costs.ceiling")}</th>
              <td>{money(ceiling)}</td>
            </tr>
            {(["settled", "reserved", "provisional", "headroom"] as const).map(
              (id) => (
                <tr key={id}>
                  <th scope="row">{t(`costs.part.${id}` as MessageKey)}</th>
                  <td>
                    {amount(id) === null
                      ? t("costs.unknownAmount")
                      : money(amount(id))}
                  </td>
                </tr>
              ),
            )}
            {forecast &&
              (["optimistic", "expected", "pessimistic"] as const).map((k) => (
                <tr key={k}>
                  <th scope="row">
                    {t("costs.forecast")} · {t(`costs.f.${k}` as MessageKey)}
                  </th>
                  <td>{money(forecast[k])}</td>
                </tr>
              ))}
          </tbody>
        </table>
      )}
      <ul className="rv-costs-legend">
        {(["settled", "reserved", "provisional", "headroom"] as const).map(
          (id) => (
            <li key={id}>
              <span className="rv-costs-swatch" data-part={id} />
              {t(`costs.part.${id}` as MessageKey)}
            </li>
          ),
        )}
        <li>
          <span className="rv-costs-swatch" data-part="forecast" />
          {t("costs.forecast")}
        </li>
      </ul>
      <p className="rv-muted rv-costs-scope">{t("costs.forecast.note")}</p>
    </section>
  );
}

function Marker({
  at,
  kind,
  children,
}: {
  at: number;
  kind: "ceiling" | "proposed";
  children: ReactNode;
}) {
  return (
    <div
      className="rv-costs-marker"
      data-kind={kind}
      data-end={at > 72}
      style={{ "--at": at / 100 } as CSSProperties}
    >
      <span>{children}</span>
    </div>
  );
}

/* ---------- Categories and history ---------- */

const CAT_ICON: Record<Category, string> = {
  ai: "sparkles",
  compute: "cloud",
  storage: "database",
  transfer: "arrow-left-right",
};

function CategoriesCard({ finance }: { finance: Finance }) {
  const t = useT();
  const money = useMoney(finance.currency);
  const cats = finance.categories.map((c) => ({
    ...c,
    s: big(c.settled),
    r: big(c.reserved) ?? 0n,
    p: big(c.provisional),
    f: big(c.forecast),
  }));
  const max = Math.max(
    1,
    ...cats.map((c) =>
      Number(
        [c.f ?? 0n, (c.s ?? 0n) + c.r + (c.p ?? 0n)].reduce((a, b) =>
          b > a ? b : a,
        ),
      ),
    ),
  );
  const width = (v: bigint | null) =>
    ({ "--w": `${(Number(v ?? 0n) / max) * 100}%` }) as CSSProperties;
  return (
    <section className="rv-exec-card rv-costs-cats" aria-labelledby="cat-title">
      <h3 id="cat-title">
        <Icon name="list-tree" /> {t("costs.categories")}
      </h3>
      <div className="rv-table-scroll">
        <table>
          <thead>
            <tr>
              <th scope="col">{t("costs.category")}</th>
              <th scope="col">{t("costs.part.settled")}</th>
              <th scope="col">{t("costs.part.reserved")}</th>
              <th scope="col">{t("costs.part.provisional")}</th>
              <th scope="col">{t("costs.f.expected")}</th>
            </tr>
          </thead>
          <tbody>
            {cats.map((c) => (
              <tr key={c.id}>
                <th scope="row">
                  <span className="rv-costs-cat">
                    <Icon name={CAT_ICON[c.id]} />
                    {t(`costs.cat.${c.id}` as MessageKey)}
                  </span>
                  <span className="rv-costs-mini" aria-hidden="true">
                    <i data-part="settled" style={width(c.s)} />
                    <i data-part="reserved" style={width(c.r)} />
                    <i data-part="provisional" style={width(c.p)} />
                  </span>
                </th>
                <td>{c.s === null ? t("costs.unknownAmount") : money(c.s)}</td>
                <td>{money(c.r)}</td>
                <td>
                  {c.provisional === undefined
                    ? "—"
                    : c.p === null
                      ? t("costs.unknownAmount")
                      : money(c.p)}
                </td>
                <td className="rv-muted">{c.f === null ? "—" : money(c.f)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </section>
  );
}

function HistoryCard(props: {
  finance: Finance;
  next: string | null;
  paging: boolean;
  onLoadOlder: (cursor: string) => void;
}) {
  const t = useT();
  const f = useFormat();
  const money = useMoney(props.finance.currency);
  return (
    <section
      className="rv-exec-card rv-costs-history"
      aria-labelledby="hist-title"
    >
      <h3 id="hist-title">
        <Icon name="timer" /> {t("costs.history")}
      </h3>
      {props.finance.approvals.length ? (
        <ol>
          {props.finance.approvals.map((a) => (
            <li key={a.id}>
              <span className="rv-costs-hist-dot" aria-hidden="true" />
              <div>
                <strong>
                  {money(a.previous)} → {money(a.total)}
                </strong>
                <small>
                  {t("costs.version", { v: a.version })} · {a.actor}
                </small>
              </div>
              <span className="rv-muted">
                <code>{a.id}</code> · {f.date(a.at)}
              </span>
            </li>
          ))}
        </ol>
      ) : (
        <p className="rv-muted">{t("costs.history.none")}</p>
      )}
      <LoadOlder
        next={props.next}
        busy={props.paging}
        onLoad={props.onLoadOlder}
      />
      <p className="rv-muted rv-costs-scope">{t("costs.history.note")}</p>
    </section>
  );
}
