import { useCallback, useEffect, useId, useState } from "react";
import { BudgetFailure } from "../api/budget";
import type { PlanConversation, PlanConversations } from "../api/plan";
import { humanSession } from "../auth/session";
import { useFormat, useT, type MessageKey } from "../i18n/locale";
import { Button, Icon, Notice, Skeleton, Tabs } from "../ui/kit";

export type ConversationKey = { planId: string; version: number };
export const sameConversation = (
  a: ConversationKey | null,
  b: ConversationKey | null,
) => !!a && !!b && a.planId === b.planId && a.version === b.version;

type Load =
  | { phase: "loading" }
  | { phase: "forbidden" }
  | { phase: "failed" }
  | { phase: "ready"; list: PlanConversations };

/**
 * RC-10 plan conversations: the Owner's plan requests in one project, newest
 * first. A conversation is one stored plan version and the goal it was
 * requested with. Archiving is reversible; only never-activated drafts can be
 * deleted. Nothing here drafts, activates or spends.
 */
export function Conversations(props: {
  project: string;
  selected: ConversationKey | null;
  onSelect: (c: PlanConversation) => void;
  /** Opens the new-plan request; disabled with its reason when blocked. */
  onNew: () => void;
  newOpen?: boolean;
  /** Bump to reload after a draft was requested elsewhere. */
  revision?: number;
  /** Called after the list loads or changes. */
  onLoaded?: (list: PlanConversations) => void;
  /** Called after a draft was deleted. */
  onDeleted?: (c: PlanConversation) => void;
}) {
  const t = useT();
  const { project, revision, onLoaded } = props;
  const [load, setLoad] = useState<Load>({ phase: "loading" });
  const [tab, setTab] = useState<"current" | "archived">("current");
  const [confirming, setConfirming] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);
  const [message, setMessage] = useState<MessageKey | null>(null);
  const panelId = useId();
  const reload = useCallback(async () => {
    try {
      const list = await humanSession.planConversations(project);
      setLoad({ phase: "ready", list });
      onLoaded?.(list);
    } catch (error) {
      setLoad(
        error instanceof BudgetFailure && error.status === 403
          ? { phase: "forbidden" }
          : { phase: "failed" },
      );
    }
  }, [project, onLoaded]);
  useEffect(() => {
    if (__DEMO__) return;
    void reload();
  }, [reload, revision]);
  if (__DEMO__)
    return (
      <aside className="rv-conv" aria-label={t("conv.title")}>
        <p className="rv-muted rv-conv-note">{t("conv.demo")}</p>
      </aside>
    );
  const act = async (
    c: PlanConversation,
    run: () => Promise<void>,
    after?: () => void,
  ) => {
    const key = `${c.planId}/${c.version}`;
    setBusy(key);
    setMessage(null);
    try {
      await run();
      setConfirming(null);
      after?.();
    } catch (error) {
      setMessage(
        error instanceof BudgetFailure && error.status === 409
          ? "conv.changed"
          : "conv.actionFailed",
      );
    } finally {
      setBusy(null);
      await reload();
    }
  };
  const list = load.phase === "ready" ? load.list : null;
  const shown =
    list?.conversations.filter((c) => c.archived === (tab === "archived")) ??
    [];
  return (
    <aside className="rv-conv" aria-label={t("conv.title")}>
      <header className="rv-conv-head">
        <h2>{t("conv.title")}</h2>
        <Button
          icon="plus"
          aria-pressed={props.newOpen ?? false}
          disabled={!list?.canDraft}
          onClick={props.onNew}
        >
          {t("conv.new")}
        </Button>
      </header>
      {list?.blocked && (
        <p className="rv-muted rv-conv-note">
          {t(`conv.blocked.${list.blocked}` as MessageKey)}
        </p>
      )}
      <Tabs
        label={t("conv.title")}
        value={tab}
        onChange={setTab}
        panelId={panelId}
        options={[
          { value: "current", label: t("conv.tab.current") },
          { value: "archived", label: t("conv.tab.archived") },
        ]}
      />
      {message && (
        <Notice tone="wait" role="status">
          {t(message)}
        </Notice>
      )}
      <div
        className="rv-conv-panel"
        role="tabpanel"
        id={panelId}
        aria-labelledby={`${panelId}-tab-${tab}`}
      >
        {load.phase === "loading" ? (
          <Skeleton label={t("conv.loading")} />
        ) : load.phase === "forbidden" ? (
          <p className="rv-muted rv-conv-note">{t("conv.ownerOnly")}</p>
        ) : load.phase === "failed" ? (
          <Notice
            tone="fail"
            role="alert"
            action={
              <Button onClick={() => void reload()}>{t("conv.retry")}</Button>
            }
          >
            {t("conv.failed")}
          </Notice>
        ) : shown.length === 0 ? (
          <p className="rv-muted rv-conv-note">
            {t(tab === "archived" ? "conv.emptyArchived" : "conv.empty")}
          </p>
        ) : (
          <ul className="rv-conv-list">
            {shown.map((c) => {
              const key = `${c.planId}/${c.version}`;
              return (
                <Item
                  key={key}
                  c={c}
                  selected={sameConversation(props.selected, c)}
                  busy={busy === key}
                  confirming={confirming === key}
                  onSelect={() => props.onSelect(c)}
                  onArchive={() =>
                    void act(c, () =>
                      humanSession.planConversationArchive(
                        project,
                        c,
                        !c.archived,
                      ),
                    )
                  }
                  onAskDelete={() => setConfirming(key)}
                  onCancelDelete={() => setConfirming(null)}
                  onDelete={() =>
                    void act(
                      c,
                      () => humanSession.planConversationDelete(project, c),
                      () => props.onDeleted?.(c),
                    )
                  }
                />
              );
            })}
          </ul>
        )}
      </div>
      {list?.truncated && (
        <p className="rv-muted rv-conv-note">{t("conv.truncated")}</p>
      )}
    </aside>
  );
}

function Item(props: {
  c: PlanConversation;
  selected: boolean;
  busy: boolean;
  confirming: boolean;
  onSelect: () => void;
  onArchive: () => void;
  onAskDelete: () => void;
  onCancelDelete: () => void;
  onDelete: () => void;
}) {
  const t = useT();
  const f = useFormat();
  const { c } = props;
  const goal = c.goal ?? t("conv.noGoal");
  const state =
    c.state === "active" ? "active" : c.head ? "head" : ("draft" as const);
  return (
    <li className="rv-conv-item" data-selected={props.selected}>
      <button
        className="rv-conv-open"
        aria-current={props.selected ? "true" : undefined}
        onClick={props.onSelect}
      >
        <span className="rv-conv-goal" data-missing={c.goal === null}>
          {goal}
        </span>
        <span className="rv-conv-meta">
          <span className="rv-conv-state" data-state={state}>
            {t("conv.meta", {
              v: c.version,
              state: t(`conv.state.${state}` as MessageKey),
            })}
          </span>
          {c.createdAt && (
            <time dateTime={c.createdAt}>{f.date(c.createdAt)}</time>
          )}
        </span>
      </button>
      {props.confirming ? (
        <div
          className="rv-conv-confirm"
          role="group"
          aria-label={t("conv.delete")}
        >
          <p>{t("conv.delete.confirm")}</p>
          <div>
            <Button
              variant="danger"
              loading={props.busy}
              onClick={props.onDelete}
            >
              {t("conv.delete")}
            </Button>
            <Button onClick={props.onCancelDelete}>{t("conv.cancel")}</Button>
          </div>
        </div>
      ) : (
        <div
          className="rv-conv-actions"
          role="group"
          aria-label={t("conv.actions", { goal })}
        >
          <button
            className="rv-icon-button"
            aria-label={t(c.archived ? "conv.unarchive" : "conv.archive")}
            title={t(c.archived ? "conv.unarchive" : "conv.archive")}
            disabled={props.busy}
            onClick={props.onArchive}
          >
            <Icon name={c.archived ? "archive-restore" : "archive"} />
          </button>
          {c.state === "draft" && (
            <button
              className="rv-icon-button"
              aria-label={t("conv.delete")}
              title={t("conv.delete")}
              disabled={props.busy}
              onClick={props.onAskDelete}
            >
              <Icon name="trash-2" />
            </button>
          )}
        </div>
      )}
    </li>
  );
}
