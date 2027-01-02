import { useCallback, useEffect, useId, useState } from "react";
import { RotateCcw } from "lucide-react";
import { BudgetFailure } from "../api/budget";
import {
  cents,
  type ModelSetup,
  type PermitProposal,
} from "../api/model-access";
import type { RepositoryProposal } from "../api/repository";
import { humanSession } from "../auth/session";
import { Button } from "../components/ui/button";
import {
  Card,
  CardDescription,
  CardHeader,
  CardTitle,
} from "../components/ui/card";
import { Checkbox } from "../components/ui/checkbox";
import { Field } from "../components/ui/field";
import { Notice } from "../components/ui/notice";
import { Select } from "../components/ui/select";
import { Table, Td, Th, Tr } from "../components/ui/table";
import { useFormat, useT, type MessageKey } from "../i18n/locale";
import { ExactActionSteps, useExactAction } from "./exact-action";

type State =
  | { phase: "quiet" }
  | { phase: "failed" }
  | { phase: "ready"; setup: ModelSetup; read: number };

/**
 * ADR 0059: the model account of this controller and an Owner's permit for paid
 * calls. Shows nothing without a configured account or for another role.
 */
export function ModelAccess({ project }: { project: string }) {
  const t = useT();
  const [state, setState] = useState<State>({ phase: "quiet" });
  const load = useCallback(
    async (current: () => boolean = () => true) => {
      try {
        const setup = await humanSession.modelSetup(project);
        if (!current()) return;
        setState((s) =>
          setup
            ? {
                phase: "ready",
                setup,
                read: s.phase === "ready" ? s.read + 1 : 0,
              }
            : { phase: "quiet" },
        );
      } catch (error) {
        if (!current()) return;
        setState({
          phase:
            error instanceof BudgetFailure &&
            (error.status === 401 || error.status === 403)
              ? "quiet"
              : "failed",
        });
      }
    },
    [project],
  );
  useEffect(() => {
    let mounted = true;
    void load(() => mounted);
    return () => {
      mounted = false;
    };
  }, [load]);
  if (state.phase === "quiet") return null;
  if (state.phase === "failed")
    return (
      <Notice
        tone="wait"
        role="status"
        className="mb-4"
        action={
          <Button variant="ghost" size="sm" onClick={() => void load()}>
            {t("models.again")}
          </Button>
        }
      >
        {t("models.failed")}
      </Notice>
    );
  return (
    <Account
      // Every new reading starts a new decision; nothing prepared carries over.
      key={state.read}
      project={project}
      setup={state.setup}
      onChanged={() => void load()}
    />
  );
}

interface StepProps {
  project: string;
  setup: ModelSetup;
  onChanged: () => void;
}

function Facts({ facts }: { facts: [MessageKey, string][] }) {
  const t = useT();
  return (
    <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-2 text-sm">
      {facts.map(([name, value]) => (
        <div key={name} className="contents">
          <dt className="text-muted">{t(name)}</dt>
          <dd className="min-w-0 break-words">{value}</dd>
        </div>
      ))}
    </dl>
  );
}

function Account({ project, setup, onChanged }: StepProps) {
  const t = useT();
  const f = useFormat();
  const title = useId();
  const { step, credentialVersion, connection } = setup;
  const facts: [MessageKey, string][] = [
    ["models.provider", setup.provider],
    ["models.account", setup.account],
  ];
  if (credentialVersion !== null)
    facts.push(["models.key", t("models.key.n", { n: credentialVersion })]);
  if (connection?.checkedUntil)
    facts.push([
      "models.checked",
      `${f.date(connection.checkedUntil * 1000)} UTC`,
    ]);
  return (
    <Card aria-labelledby={title} className="mb-4" data-ui="model-access">
      <CardHeader>
        <div className="min-w-0">
          <CardTitle id={title}>{t("models.title")}</CardTitle>
          <CardDescription>{t("models.lead")}</CardDescription>
        </div>
      </CardHeader>
      <div className="grid gap-4">
        <Facts facts={facts} />
        <Prices setup={setup} />
        <Permit project={project} setup={setup} onChanged={onChanged} />
        {step !== "permit" && (
          <Notice tone="wait" role="status">
            {t(`models.step.${step}` as MessageKey)}
          </Notice>
        )}
        {step === "connect" && (
          <Connect project={project} onChanged={onChanged} />
        )}
        {step === "check" && <Check project={project} onChanged={onChanged} />}
        {step === "permit" && (
          <NewPermit project={project} setup={setup} onChanged={onChanged} />
        )}
        <Button variant="ghost" onClick={onChanged}>
          <RotateCcw aria-hidden className="size-4" />
          {t("models.again")}
        </Button>
      </div>
    </Card>
  );
}

function Prices({ setup }: { setup: ModelSetup }) {
  const t = useT();
  const f = useFormat();
  const note = useId();
  return (
    <section className="grid gap-2">
      <h3 className="text-sm font-medium">{t("models.prices")}</h3>
      <Table label={t("models.prices")} aria-describedby={note}>
        <thead>
          <tr>
            <Th>{t("models.model")}</Th>
            <Th numeric>{t("models.limit")}</Th>
            <Th numeric>{t("models.input")}</Th>
            <Th numeric>{t("models.output")}</Th>
          </tr>
        </thead>
        <tbody>
          {setup.prices.lines.map((line) => (
            <Tr key={`${line.model}/${line.inputLimit}`}>
              <Td>{line.model}</Td>
              <Td numeric>
                {t("models.limit.n", { n: f.number(line.inputLimit) })}
              </Td>
              <Td numeric>{f.money(String(line.input), "USD")}</Td>
              <Td numeric>{f.money(String(line.output), "USD")}</Td>
            </Tr>
          ))}
        </tbody>
      </Table>
      <p id={note} className="text-sm text-muted">
        {t("models.prices.d", { date: setup.prices.checked })}
      </p>
    </section>
  );
}

function Permit({ project, setup, onChanged }: StepProps) {
  const t = useT();
  const f = useFormat();
  const [busy, setBusy] = useState(false);
  const [failed, setFailed] = useState(false);
  const { permit } = setup;
  if (!permit)
    return (
      <Notice tone="wait" role="status">
        {t("models.permit.none")}
      </Notice>
    );
  const active = permit.status === "active";
  const cancel = async () => {
    setBusy(true);
    setFailed(false);
    try {
      await humanSession.modelCancel(project, permit.id);
      onChanged();
    } catch {
      setFailed(true);
      setBusy(false);
    }
  };
  return (
    <section className="grid gap-3">
      <Notice tone={active ? "ok" : "wait"} role="status">
        {t(`models.permit.${permit.status}` as MessageKey)}
      </Notice>
      <Facts
        facts={[
          ["models.permit.models", permit.models.join(", ")],
          [
            "models.permit.used",
            t("models.permit.used.n", {
              used: f.money(String(permit.used), "USD"),
              amount: f.money(String(permit.amount), "USD"),
              calls: f.number(permit.calls),
            }),
          ],
          ["models.permit.until", `${f.date(permit.expiresAt * 1000)} UTC`],
        ]}
      />
      {active && (
        <div className="grid gap-2">
          <Button
            variant="secondary"
            loading={busy}
            onClick={() => void cancel()}
          >
            {t("models.permit.cancel")}
          </Button>
          <p className="text-sm text-muted">{t("models.permit.cancel.d")}</p>
        </div>
      )}
      {failed && (
        <Notice tone="fail" role="alert">
          {t("models.permit.cancelFailed")}
        </Notice>
      )}
    </section>
  );
}

function Connect({ project, onChanged }: Omit<StepProps, "setup">) {
  const t = useT();
  const [confirmed, setConfirmed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [refused, setRefused] = useState(false);
  const [proposal, setProposal] = useState<RepositoryProposal | null>(null);
  const action = useExactAction<RepositoryProposal>({
    allowed: true,
    send: (command) => humanSession.modelConnect(project, command),
    onCommitted: onChanged,
    committedMessage: t("models.step.check"),
    deniedMessage: t("models.connect.denied"),
  });
  const prepare = async () => {
    setBusy(true);
    setRefused(false);
    try {
      const staged = await humanSession.modelPrepare(project);
      setProposal(staged);
      await action.run({ stage: "prepare", proposal: staged });
    } catch {
      setRefused(true);
    } finally {
      setBusy(false);
    }
  };
  return (
    <>
      {!proposal ? (
        <>
          <Checkbox
            label={t("models.connect.confirm")}
            checked={confirmed}
            onChange={(e) => setConfirmed(e.target.checked)}
          />
          <Button
            variant="primary"
            loading={busy}
            disabled={!confirmed}
            onClick={() => void prepare()}
          >
            {t("models.connect.prepare")}
          </Button>
        </>
      ) : (
        <ExactActionSteps
          action={action}
          proposal={proposal}
          allowed
          stale={false}
          commitLabel={t("models.connect.commit")}
          heldVerb={t("models.connect.heldVerb")}
        />
      )}
      <Outcome
        uncertain={action.uncertain}
        message={refused ? t("models.connect.denied") : action.message}
      />
    </>
  );
}

function Outcome({
  uncertain,
  message,
}: {
  uncertain: boolean;
  message: string;
}) {
  if (!message) return null;
  return (
    <Notice
      tone={uncertain ? "fail" : "info"}
      role={uncertain ? "alert" : "status"}
    >
      {message}
    </Notice>
  );
}

function Check({ project, onChanged }: Omit<StepProps, "setup">) {
  const t = useT();
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const check = async () => {
    setBusy(true);
    setMessage("");
    try {
      await humanSession.modelCheck(project);
      onChanged();
    } catch (error) {
      setMessage(
        t(
          error instanceof BudgetFailure && error.status === 403
            ? "models.check.refused"
            : "models.check.failed",
        ),
      );
      setBusy(false);
    }
  };
  return (
    <>
      <Button variant="primary" loading={busy} onClick={() => void check()}>
        {t("models.check")}
      </Button>
      <Outcome uncertain={false} message={message} />
    </>
  );
}

function NewPermit({ project, setup, onChanged }: StepProps) {
  const t = useT();
  const f = useFormat();
  const [open, setOpen] = useState(setup.permit?.status !== "active");
  const [models, setModels] = useState<string[]>([]);
  const [amount, setAmount] = useState("");
  const [days, setDays] = useState("1");
  const [confirmed, setConfirmed] = useState(false);
  const [invalid, setInvalid] = useState(false);
  const [proposal, setProposal] = useState<PermitProposal | null>(null);
  const action = useExactAction<PermitProposal>({
    allowed: true,
    send: (command) => humanSession.modelPermit(project, command),
    onCommitted: onChanged,
    committedMessage: t("models.permit.active"),
    deniedMessage: t("models.permit.denied"),
  });
  const { connection, credentialVersion } = setup;
  if (!connection || credentialVersion === null) return null;
  const max = f.money(String(setup.limits.amount), "USD");
  if (!open)
    return (
      <Button variant="secondary" onClick={() => setOpen(true)}>
        {t("models.permit.new")}
      </Button>
    );
  const prepare = () => {
    const total = cents(amount);
    if (!total || total > setup.limits.amount) return setInvalid(true);
    const exact: PermitProposal = {
      terms: {
        connection: connection.id,
        credentialVersion,
        models: setup.models.filter((m) => models.includes(m)),
        prices: setup.prices.digest,
        amount: total,
        days: Number(days),
      },
      confirm: true,
    };
    setProposal(exact);
    void action.run({ stage: "prepare", proposal: exact });
  };
  return (
    <section className="grid gap-3">
      <h3 className="text-sm font-medium">{t("models.permit.new")}</h3>
      {!proposal ? (
        <form
          className="grid gap-3"
          onSubmit={(e) => {
            e.preventDefault();
            prepare();
          }}
        >
          <fieldset className="grid gap-2">
            <legend className="mb-2 text-sm text-muted">
              {t("models.permit.models")}
            </legend>
            {setup.models.map((model) => (
              <Checkbox
                key={model}
                label={model}
                checked={models.includes(model)}
                onChange={(e) =>
                  setModels((chosen) =>
                    e.target.checked
                      ? [...chosen, model]
                      : chosen.filter((m) => m !== model),
                  )
                }
              />
            ))}
          </fieldset>
          <Field
            label={t("models.permit.amount")}
            hint={t("models.permit.amount.d", { max })}
            error={invalid ? t("models.permit.amount.bad", { max }) : null}
            value={amount}
            onChange={(e) => {
              setAmount(e.target.value);
              setInvalid(false);
            }}
            inputMode="decimal"
            autoComplete="off"
            required
            maxLength={8}
          />
          <Select
            label={t("models.permit.days")}
            value={days}
            onChange={setDays}
            options={Array.from({ length: setup.limits.days }, (_, i) => ({
              value: String(i + 1),
              label: t("models.permit.days.n", { n: i + 1 }),
            }))}
          />
          <p className="text-sm text-muted">{t("models.permit.rules")}</p>
          <Checkbox
            label={t("models.permit.confirm")}
            checked={confirmed}
            onChange={(e) => setConfirmed(e.target.checked)}
          />
          <Button
            type="submit"
            variant="primary"
            disabled={!confirmed || models.length === 0}
          >
            {t("models.permit.prepare")}
          </Button>
        </form>
      ) : (
        <>
          <Facts
            facts={[
              ["models.permit.models", proposal.terms.models.join(", ")],
              [
                "models.permit.amount",
                f.money(String(proposal.terms.amount), "USD"),
              ],
              [
                "models.permit.days",
                t("models.permit.days.n", { n: proposal.terms.days }),
              ],
            ]}
          />
          <ExactActionSteps
            action={action}
            proposal={proposal}
            allowed
            stale={false}
            commitLabel={t("models.permit.commit")}
            heldVerb={t("models.permit.heldVerb")}
          />
        </>
      )}
      <Outcome uncertain={action.uncertain} message={action.message} />
    </section>
  );
}
