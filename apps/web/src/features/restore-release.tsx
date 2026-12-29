import { useCallback, useEffect, useId, useState } from "react";
import { CircleCheck, Hourglass, RotateCcw } from "lucide-react";
import { BudgetFailure } from "../api/budget";
import type { RestoreHold, RestoreProposal } from "../api/restore";
import { humanSession } from "../auth/session";
import { Button } from "../components/ui/button";
import {
  Card,
  CardDescription,
  CardHeader,
  CardTitle,
} from "../components/ui/card";
import { Checkbox } from "../components/ui/checkbox";
import { Notice } from "../components/ui/notice";
import { useFormat, useT, type MessageKey } from "../i18n/locale";
import { ExactActionSteps, useExactAction } from "./exact-action";

type State =
  | { phase: "quiet" }
  | { phase: "failed" }
  | { phase: "released" }
  | { phase: "held"; hold: RestoreHold; read: number };

/**
 * ADR 0056: what still holds a restored project, and its release by an Owner.
 * Shows nothing for a project that is not held or for another role.
 */
export function RestoreRelease({
  project,
  onReleased,
}: {
  project: string;
  onReleased: () => void;
}) {
  const t = useT();
  const [state, setState] = useState<State>({ phase: "quiet" });
  const load = useCallback(
    async (current: () => boolean = () => true) => {
      try {
        const hold = await humanSession.restoreHold(project);
        if (!current()) return;
        setState((s) =>
          hold
            ? { phase: "held", hold, read: s.phase === "held" ? s.read + 1 : 0 }
            : { phase: "quiet" },
        );
      } catch (error) {
        if (!current()) return;
        // Another role has no part in this decision; the status line still says
        // why spending is blocked.
        setState({
          phase:
            error instanceof BudgetFailure && error.status === 403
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
  if (state.phase === "released")
    return (
      <Notice tone="ok" role="status" className="mb-4">
        {t("restore.committed")}
      </Notice>
    );
  if (state.phase === "failed")
    return (
      <Notice
        tone="wait"
        role="status"
        className="mb-4"
        action={
          <Button variant="ghost" size="sm" onClick={() => void load()}>
            {t("restore.again")}
          </Button>
        }
      >
        {t("restore.failed")}
      </Notice>
    );
  return (
    <Held
      // Every new reading starts a new decision; nothing prepared carries over.
      key={`${state.hold.evidence}/${state.read}`}
      project={project}
      hold={state.hold}
      onAgain={() => void load()}
      onCommitted={() => {
        setState({ phase: "released" });
        onReleased();
      }}
    />
  );
}

function Held({
  project,
  hold,
  onAgain,
  onCommitted,
}: {
  project: string;
  hold: RestoreHold;
  onAgain: () => void;
  onCommitted: () => void;
}) {
  const t = useT();
  const f = useFormat();
  const title = useId();
  const [confirmed, setConfirmed] = useState(false);
  const [proposal, setProposal] = useState<RestoreProposal | null>(null);
  const action = useExactAction<RestoreProposal>({
    allowed: !hold.blocked,
    send: (command) => humanSession.restoreRelease(project, command),
    onCommitted,
    committedMessage: t("restore.committed"),
    deniedMessage: t("restore.denied"),
  });
  return (
    <Card aria-labelledby={title} className="mb-4" data-ui="restore-release">
      <CardHeader>
        <div>
          <CardTitle id={title}>{t("restore.title")}</CardTitle>
          <CardDescription>{t("restore.lead")}</CardDescription>
        </div>
      </CardHeader>
      <div className="grid gap-4">
        <ul className="grid gap-1 text-sm">
          {hold.restores.map((r, i) => (
            <li key={i}>
              {r.backupAt === null
                ? t("restore.timeUnknown", {
                    restored: f.date(r.restoredAt * 1000),
                  })
                : t("restore.time", {
                    backup: f.date(r.backupAt * 1000),
                    restored: f.date(r.restoredAt * 1000),
                  })}
            </li>
          ))}
        </ul>
        <ul className="grid gap-2 text-sm">
          {hold.checks.map((c) => {
            const Icon = c.open ? Hourglass : CircleCheck;
            return (
              <li key={c.name} className="flex items-start gap-2">
                <Icon
                  aria-hidden
                  className={
                    c.open
                      ? "mt-0.5 size-4 shrink-0 text-tone-risk-text"
                      : "mt-0.5 size-4 shrink-0 text-tone-ok-text"
                  }
                />
                <span>
                  {t(`restore.check.${c.name}` as MessageKey)}{" "}
                  <span className="text-muted">
                    {c.open
                      ? t("restore.open", { open: c.open, total: c.total })
                      : t("restore.clear")}
                  </span>
                </span>
              </li>
            );
          })}
        </ul>
        {hold.blocked ? (
          <Notice tone="wait" role="status">
            {t("restore.blocked")}
          </Notice>
        ) : !proposal ? (
          <>
            <Checkbox
              label={t("restore.confirm")}
              checked={confirmed}
              onChange={(e) => setConfirmed(e.target.checked)}
            />
            <Button
              variant="primary"
              disabled={!confirmed}
              onClick={() => {
                const exact: RestoreProposal = {
                  restore: hold.restore,
                  evidence: hold.evidence,
                  confirm: true,
                };
                setProposal(exact);
                void action.run({ stage: "prepare", proposal: exact });
              }}
            >
              {t("restore.prepare")}
            </Button>
          </>
        ) : (
          <ExactActionSteps
            action={action}
            proposal={proposal}
            allowed
            stale={false}
            commitLabel={t("restore.commit")}
            heldVerb={t("restore.heldVerb")}
          />
        )}
        {action.message && (
          <Notice
            tone={action.uncertain ? "fail" : "info"}
            role={action.uncertain ? "alert" : "status"}
          >
            {action.message}
          </Notice>
        )}
        <Button variant="ghost" onClick={onAgain}>
          <RotateCcw aria-hidden className="size-4" />
          {t("restore.again")}
        </Button>
      </div>
    </Card>
  );
}
