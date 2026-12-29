import { useCallback, useEffect, useId, useState, type FormEvent } from "react";
import { RotateCcw } from "lucide-react";
import { BudgetFailure } from "../api/budget";
import {
  folders,
  repositoryBinding,
  type RepositoryProposal,
  type RepositorySetup,
} from "../api/repository";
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
import { useFormat, useT, type MessageKey } from "../i18n/locale";
import { ExactActionSteps, useExactAction } from "./exact-action";

type State =
  | { phase: "quiet" }
  | { phase: "failed" }
  | { phase: "ready"; setup: RepositorySetup; read: number };

const DAYS = ["30", "90", "365"] as const;

/**
 * PROD-04: an Owner's consent to the one GitHub repository this controller is
 * configured for. Shows nothing without a configuration or for another role.
 */
export function RepositoryConsent({
  project,
  onCommitted,
}: {
  project: string;
  onCommitted: () => void;
}) {
  const t = useT();
  const [state, setState] = useState<State>({ phase: "quiet" });
  const load = useCallback(
    async (current: () => boolean = () => true) => {
      try {
        const setup = await humanSession.repositorySetup(project);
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
            {t("repo.again")}
          </Button>
        }
      >
        {t("repo.failed")}
      </Notice>
    );
  return (
    <Setup
      // Every new reading starts a new decision; nothing prepared carries over.
      key={state.read}
      project={project}
      setup={state.setup}
      onAgain={() => void load()}
      onCommitted={() => {
        void load();
        onCommitted();
      }}
    />
  );
}

function Setup({
  project,
  setup,
  onAgain,
  onCommitted,
}: {
  project: string;
  setup: RepositorySetup;
  onAgain: () => void;
  onCommitted: () => void;
}) {
  const t = useT();
  const f = useFormat();
  const title = useId();
  const { consent } = setup;
  const active = consent?.status === "registered" && consent.matches;
  const [editing, setEditing] = useState(!active);
  const facts: [MessageKey, string][] = [
    ["repo.app", String(setup.app)],
    ["repo.installation", String(setup.installation)],
    ["repo.repository", String(setup.repository)],
    ["repo.mode", t(`repo.mode.${setup.mode}` as MessageKey)],
  ];
  if (consent) {
    facts.push(
      ["repo.location", consent.location],
      ["repo.branch", consent.branch],
      ["repo.folders", consent.prefixes.join(", ")],
      ["repo.until", `${f.date(consent.until * 1000)} UTC`],
    );
  }
  return (
    <Card aria-labelledby={title} className="mb-4" data-ui="repository-consent">
      <CardHeader>
        <div className="min-w-0">
          <CardTitle id={title}>{t("repo.title")}</CardTitle>
          <CardDescription>{t("repo.lead")}</CardDescription>
        </div>
      </CardHeader>
      <div className="grid gap-4">
        <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-2 text-sm">
          {facts.map(([name, value]) => (
            <div key={name} className="contents">
              <dt className="text-muted">{t(name)}</dt>
              <dd className="min-w-0 break-words">{value}</dd>
            </div>
          ))}
        </dl>
        <Notice tone={active ? "ok" : "wait"} role="status">
          {t(
            active
              ? "repo.active"
              : !setup.keys
                ? "repo.noKeys"
                : !consent
                  ? "repo.none"
                  : !consent.matches
                    ? "repo.other"
                    : consent.status === "expired"
                      ? "repo.expired"
                      : "repo.revoked",
          )}
        </Notice>
        {setup.keys && editing ? (
          <Decision project={project} setup={setup} onCommitted={onCommitted} />
        ) : (
          setup.keys && (
            <Button variant="secondary" onClick={() => setEditing(true)}>
              {t("repo.renew")}
            </Button>
          )
        )}
        <Button variant="ghost" onClick={onAgain}>
          <RotateCcw aria-hidden className="size-4" />
          {t("repo.again")}
        </Button>
      </div>
    </Card>
  );
}

function Decision({
  project,
  setup,
  onCommitted,
}: {
  project: string;
  setup: RepositorySetup;
  onCommitted: () => void;
}) {
  const t = useT();
  const [days, setDays] = useState<(typeof DAYS)[number]>("90");
  const [confirmed, setConfirmed] = useState(false);
  const [busy, setBusy] = useState(false);
  const [refused, setRefused] = useState(false);
  const [proposal, setProposal] = useState<RepositoryProposal | null>(null);
  const action = useExactAction<RepositoryProposal>({
    allowed: true,
    send: (command) => humanSession.repositoryConsent(project, command),
    onCommitted,
    committedMessage: t("repo.active"),
    deniedMessage: t("repo.denied"),
  });
  const prepare = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const data = new FormData(event.currentTarget);
    const value = (name: string) => String(data.get(name) ?? "").trim();
    setBusy(true);
    setRefused(false);
    try {
      const staged = await humanSession.repositoryPrepare(
        project,
        repositoryBinding(project, setup, {
          location: value("location"),
          branch: value("branch"),
          prefixes: folders(value("folders")),
          days: Number(days),
        }),
      );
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
        <form className="grid gap-3" onSubmit={(e) => void prepare(e)}>
          <Field
            label={t("repo.location")}
            hint={t("repo.location.d")}
            name="location"
            defaultValue={setup.consent?.location}
            pattern="[A-Za-z0-9_.\-]+/[A-Za-z0-9_.\-]+"
            autoComplete="off"
            spellCheck={false}
            required
            maxLength={201}
          />
          <Field
            label={t("repo.branch")}
            name="branch"
            defaultValue={setup.consent?.branch ?? "main"}
            autoComplete="off"
            spellCheck={false}
            required
            maxLength={120}
          />
          <Field
            label={t("repo.folders")}
            hint={t("repo.folders.d")}
            name="folders"
            defaultValue={setup.consent?.prefixes.join(", ")}
            autoComplete="off"
            spellCheck={false}
            required
            maxLength={1000}
          />
          <Select
            label={t("repo.days")}
            value={days}
            onChange={setDays}
            options={DAYS.map((d) => ({
              value: d,
              label: t("repo.days.n", { n: d }),
            }))}
          />
          <p className="text-sm text-muted">{t("repo.permissions")}</p>
          <Checkbox
            label={t("repo.confirm")}
            checked={confirmed}
            onChange={(e) => setConfirmed(e.target.checked)}
          />
          <Button
            type="submit"
            variant="primary"
            loading={busy}
            disabled={!confirmed}
          >
            {t("repo.prepare")}
          </Button>
        </form>
      ) : (
        <ExactActionSteps
          action={action}
          proposal={proposal}
          allowed
          stale={false}
          commitLabel={t("repo.commit")}
          heldVerb={t("repo.heldVerb")}
        />
      )}
      {(refused || action.message) && (
        <Notice
          tone={action.uncertain ? "fail" : "info"}
          role={action.uncertain ? "alert" : "status"}
        >
          {refused ? t("repo.denied") : action.message}
        </Notice>
      )}
    </>
  );
}
