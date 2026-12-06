import {
  useCallback,
  useId,
  useRef,
  useState,
  useSyncExternalStore,
  type ReactNode,
} from "react";
import { humanSession, type HumanSession } from "../auth/session";
import { useFormat, useT, type MessageKey } from "../i18n/locale";
import { Button, Icon, Notice } from "../ui/kit";
import { useDismiss } from "../ui/popover";
import { DisplayPrefs } from "./Settings";
import type { Preferences } from "../app/preferences";

export type AccountTab = "profile" | "security" | "sessions" | "display";
export const ACCOUNT_TABS: { id: AccountTab; icon: string }[] = [
  { id: "profile", icon: "user-round" },
  { id: "security", icon: "shield-check" },
  { id: "sessions", icon: "laptop" },
  { id: "display", icon: "palette" },
];

function useSession(): HumanSession | null {
  return useSyncExternalStore(
    humanSession.subscribe,
    () => humanSession.getSnapshot().session,
  );
}

/** Short, stable label for an opaque account id; never a secret. */
const short = (id: string) => `${id.slice(0, 4)}…${id.slice(-4)}`;

/* ---------- Top-bar menu ---------- */

export function AccountMenu(props: { onNavigate: (tab: AccountTab) => void }) {
  const t = useT();
  const session = useSession();
  const [open, setOpen] = useState(false);
  const [busy, setBusy] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const id = useId();
  const close = useCallback(() => setOpen(false), []);
  useDismiss(open, close, trigger, panel, "button");
  const who = session ? short(session.user) : t("account.demoUser");
  return (
    <div className="rv-settings">
      <button
        ref={trigger}
        className="rv-account-trigger"
        aria-label={t("account.menu")}
        title={t("account.menu")}
        aria-expanded={open}
        aria-controls={id}
        aria-haspopup="dialog"
        onClick={() => setOpen((o) => !o)}
      >
        <Icon name="user-round" />
      </button>
      {open && (
        <div
          ref={panel}
          id={id}
          className="rv-settings-panel rv-account-panel"
          role="dialog"
          aria-label={t("account.menu")}
        >
          <div className="rv-account-who">
            <span className="rv-account-trigger" aria-hidden="true">
              <Icon name="user-round" />
            </span>
            <div>
              <strong>{t("account.signedIn")}</strong>
              <small>
                <code>{who}</code>
              </small>
            </div>
          </div>
          <nav className="rv-account-links">
            {ACCOUNT_TABS.map((tab) => (
              <button
                key={tab.id}
                onClick={() => {
                  close();
                  props.onNavigate(tab.id);
                }}
              >
                <Icon name={tab.icon} />
                {t(`account.tab.${tab.id}` as MessageKey)}
              </button>
            ))}
          </nav>
          {__DEMO__ ? (
            <p className="rv-settings-note">{t("account.demoNote")}</p>
          ) : (
            <>
              <button
                className="rv-account-signout"
                disabled={busy}
                onClick={() => {
                  setBusy(true);
                  void humanSession.renew().finally(() => setBusy(false));
                }}
              >
                <Icon name="refresh-cw" /> {t("account.renew")}
              </button>
              <button
                className="rv-account-signout"
                onClick={() => {
                  close();
                  void humanSession.logout();
                }}
              >
                <Icon name="log-out" /> {t("account.signOut")}
              </button>
            </>
          )}
        </div>
      )}
    </div>
  );
}

/* ---------- Account page ---------- */

export function AccountPage(props: {
  tab: AccountTab;
  onTab: (tab: AccountTab) => void;
  preferences: Preferences;
  setPreferences: (next: Preferences) => void;
}) {
  const t = useT();
  return (
    <main className="rv-account">
      <header className="rv-costs-head">
        <div>
          <h1 data-page-heading tabIndex={-1}>
            {t("account.title")}
          </h1>
          <p className="rv-muted">{t("account.lead")}</p>
        </div>
      </header>
      <div className="rv-account-grid">
        <nav className="rv-account-nav" aria-label={t("account.title")}>
          {ACCOUNT_TABS.map((tab) => (
            <a
              key={tab.id}
              href={`#/account/${tab.id}`}
              aria-current={props.tab === tab.id ? "page" : undefined}
              onClick={(e) => {
                e.preventDefault();
                props.onTab(tab.id);
              }}
            >
              <Icon name={tab.icon} />
              {t(`account.tab.${tab.id}` as MessageKey)}
            </a>
          ))}
        </nav>
        <div className="rv-account-body" key={props.tab}>
          {props.tab === "profile" && <Profile />}
          {props.tab === "security" && <Security />}
          {props.tab === "sessions" && <Sessions />}
          {props.tab === "display" && (
            <Card icon="palette" title={t("account.tab.display")}>
              <div className="rv-account-display">
                <DisplayPrefs
                  preferences={props.preferences}
                  setPreferences={props.setPreferences}
                />
              </div>
              <p className="rv-muted rv-account-small">{t("settings.note")}</p>
            </Card>
          )}
        </div>
      </div>
    </main>
  );
}

function Card(props: {
  icon: string;
  title: string;
  lead?: string;
  children: ReactNode;
}) {
  return (
    <section className="rv-exec-card rv-account-card">
      <h2>
        <Icon name={props.icon} /> {props.title}
      </h2>
      {props.lead && <p className="rv-muted rv-account-lead">{props.lead}</p>}
      {props.children}
    </section>
  );
}

/** A feature the design includes but this controller does not provide yet. */
function NotYet({ what }: { what: MessageKey }) {
  const t = useT();
  return (
    <Notice tone="info" icon="construction" title={t(what)}>
      {t("account.notYet")}
    </Notice>
  );
}

function Profile() {
  const t = useT();
  const session = useSession();
  return (
    <>
      <Card icon="user-round" title={t("account.tab.profile")}>
        <dl className="rv-exec-kv">
          <dt>{t("account.user")}</dt>
          <dd>
            <code>{session ? session.user : t("account.demoUser")}</code>
          </dd>
        </dl>
        <p className="rv-muted rv-account-small">{t("account.idNote")}</p>
      </Card>
      <NotYet what="account.profileEdit" />
      <NotYet what="account.notifications" />
    </>
  );
}

function Security() {
  const t = useT();
  const session = useSession();
  return (
    <>
      <Card
        icon="shield-check"
        title={t("account.assurance")}
        lead={t("account.assurance.d")}
      >
        <dl className="rv-exec-kv">
          <dt>{t("account.signInWith")}</dt>
          <dd>
            {session
              ? t(`account.assurance.${session.assurance}` as MessageKey)
              : "—"}
          </dd>
        </dl>
      </Card>
      <NotYet what="account.password" />
      <NotYet what="account.totp" />
      <p className="rv-muted rv-account-small">{t("account.stepUp")}</p>
    </>
  );
}

function Sessions() {
  const t = useT();
  const f = useFormat();
  const session = useSession();
  const [busy, setBusy] = useState(false);
  return (
    <>
      <Card icon="laptop" title={t("account.thisSession")}>
        {session ? (
          <dl className="rv-exec-kv">
            <dt>{t("account.session")}</dt>
            <dd>
              <code>{short(session.session)}</code>
            </dd>
            <dt>{t("account.generation")}</dt>
            <dd>{session.generation}</dd>
            <dt>{t("account.lastActive")}</dt>
            <dd>{f.date(session.lastHumanAt * 1000)} UTC</dd>
            <dt>{t("account.expires")}</dt>
            <dd>{f.date(session.absoluteExpires * 1000)} UTC</dd>
          </dl>
        ) : (
          <p className="rv-muted">{t("account.demoNote")}</p>
        )}
        {!__DEMO__ && (
          <div className="rv-account-actions">
            <Button
              icon="refresh-cw"
              loading={busy}
              onClick={() => {
                setBusy(true);
                void humanSession.renew().finally(() => setBusy(false));
              }}
            >
              {t("account.renew")}
            </Button>
            <Button icon="log-out" onClick={() => void humanSession.logout()}>
              {t("account.signOut")}
            </Button>
          </div>
        )}
      </Card>
      <Card
        icon="monitor-smartphone"
        title={t("account.everywhere")}
        lead={t("account.everywhere.d")}
      >
        {!__DEMO__ && (
          <div className="rv-account-actions">
            <Button
              variant="danger"
              icon="log-out"
              onClick={() => void humanSession.logout(true)}
            >
              {t("account.signOutAll")}
            </Button>
          </div>
        )}
      </Card>
      <NotYet what="account.sessionList" />
    </>
  );
}
