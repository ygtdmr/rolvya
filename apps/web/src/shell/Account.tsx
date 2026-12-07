import { useState, useSyncExternalStore, type ReactNode } from "react";
import {
  Construction,
  KeyRound,
  Laptop,
  LogOut,
  MonitorSmartphone,
  Palette,
  RefreshCw,
  ShieldCheck,
  Smartphone,
  UserRound,
  type LucideIcon,
} from "lucide-react";
import { humanSession, type HumanSession } from "../auth/session";
import { useFormat, useT, type MessageKey } from "../i18n/locale";
import { cn } from "../lib/cn";
import { Button } from "../components/ui/button";
import {
  Card as UiCard,
  CardDescription,
  CardHeader,
  CardTitle,
} from "../components/ui/card";
import { Notice } from "../components/ui/notice";
import { PageHeader } from "../components/ui/page-header";
import { AppLink } from "../components/ui/link";
import { DisplayPrefs } from "./Settings";
import { Field as TextField } from "../components/ui/field";
import { extras, useExtras } from "../app/extras";
import { useAction } from "../app/use-action";
import type { Preferences } from "../app/preferences";

export type AccountTab = "profile" | "security" | "sessions" | "display";
export const ACCOUNT_TABS: { id: AccountTab; icon: LucideIcon }[] = [
  { id: "profile", icon: UserRound },
  { id: "security", icon: ShieldCheck },
  { id: "sessions", icon: Laptop },
  { id: "display", icon: Palette },
];

function useSession(): HumanSession | null {
  return useSyncExternalStore(
    humanSession.subscribe,
    () => humanSession.getSnapshot().session,
  );
}

/** Short, stable label for an opaque account id; never a secret. */
const short = (id: string) => `${id.slice(0, 4)}…${id.slice(-4)}`;

/** The personal account pages; each tab is its own `/account/<tab>` route. */
export function AccountPage(props: {
  tab: AccountTab;
  preferences: Preferences;
  setPreferences: (next: Preferences) => void;
}) {
  const t = useT();
  return (
    <main>
      <PageHeader title={t("account.title")} meta={t("account.lead")} />
      <div className="grid gap-6 md:grid-cols-[14rem_1fr]">
        <nav aria-label={t("account.title")}>
          <ul className="grid gap-0.5">
            {ACCOUNT_TABS.map(({ id, icon: Icon }) => (
              <li key={id}>
                <AppLink
                  to={`/account/${id}`}
                  aria-current={props.tab === id ? "page" : undefined}
                  className={cn(
                    "flex h-10 items-center gap-3 rounded-pill px-3 text-sm [&_svg]:size-4",
                    props.tab === id
                      ? "bg-active text-active-ink"
                      : "text-ink hover:bg-ink/5",
                  )}
                >
                  <Icon aria-hidden />
                  {t(`account.tab.${id}` as MessageKey)}
                </AppLink>
              </li>
            ))}
          </ul>
        </nav>
        <div className="grid content-start gap-4" key={props.tab}>
          {props.tab === "profile" && <Profile />}
          {props.tab === "security" && <Security />}
          {props.tab === "sessions" && <Sessions />}
          {props.tab === "display" && (
            <Card icon={Palette} title={t("account.tab.display")}>
              <div className="max-w-sm">
                <DisplayPrefs
                  preferences={props.preferences}
                  setPreferences={props.setPreferences}
                />
              </div>
              <p className="mt-4 text-xs text-muted">{t("settings.note")}</p>
            </Card>
          )}
        </div>
      </div>
    </main>
  );
}

function Card(props: {
  icon: LucideIcon;
  title: string;
  lead?: string;
  children: ReactNode;
}) {
  const Icon = props.icon;
  return (
    <UiCard>
      <CardHeader>
        <div>
          <CardTitle className="flex items-center gap-2">
            <Icon aria-hidden className="size-4.5 text-muted" /> {props.title}
          </CardTitle>
          {props.lead && <CardDescription>{props.lead}</CardDescription>}
        </div>
      </CardHeader>
      {props.children}
    </UiCard>
  );
}

function Rows({ rows }: { rows: [string, ReactNode][] }) {
  return (
    <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-2 text-sm">
      {rows.map(([label, value]) => (
        <div key={label} className="contents">
          <dt className="text-muted">{label}</dt>
          <dd className="min-w-0 text-ink tabular">{value}</dd>
        </div>
      ))}
    </dl>
  );
}

/** A feature the design includes but this controller does not provide yet. */
function NotYet({ what }: { what: MessageKey }) {
  const t = useT();
  return (
    <Notice tone="info" title={t(what)}>
      <span className="inline-flex items-center gap-1.5">
        <Construction aria-hidden className="size-3.5" />
        {t("account.notYet")}
      </span>
    </Notice>
  );
}

function Profile() {
  const t = useT();
  const session = useSession();
  return (
    <>
      <Card icon={UserRound} title={t("account.tab.profile")}>
        <Rows
          rows={[
            [
              t("account.user"),
              <code key="id" className="font-mono text-xs break-all">
                {session ? session.user : t("account.demoUser")}
              </code>,
            ],
          ]}
        />
        <p className="mt-4 text-xs text-muted">{t("account.idNote")}</p>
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
        icon={ShieldCheck}
        title={t("account.assurance")}
        lead={t("account.assurance.d")}
      >
        <Rows
          rows={[
            [
              t("account.signInWith"),
              session
                ? t(`account.assurance.${session.assurance}` as MessageKey)
                : "—",
            ],
          ]}
        />
      </Card>
      {extras ? (
        <>
          <PasswordCard />
          <TotpCard />
        </>
      ) : (
        <>
          <NotYet what="account.password" />
          <NotYet what="account.totp" />
        </>
      )}
      <p className="text-xs text-muted">{t("account.stepUp")}</p>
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
      <Card icon={Laptop} title={t("account.thisSession")}>
        {session ? (
          <Rows
            rows={[
              [
                t("account.session"),
                <code key="s" className="font-mono text-xs">
                  {short(session.session)}
                </code>,
              ],
              [t("account.generation"), session.generation],
              [
                t("account.lastActive"),
                `${f.date(session.lastHumanAt * 1000)} UTC`,
              ],
              [
                t("account.expires"),
                `${f.date(session.absoluteExpires * 1000)} UTC`,
              ],
            ]}
          />
        ) : (
          <p className="text-sm text-muted">{t("account.demoNote")}</p>
        )}
        {
          <div className="mt-4 flex flex-wrap gap-2">
            <Button
              loading={busy}
              onClick={() => {
                setBusy(true);
                void humanSession.renew().finally(() => setBusy(false));
              }}
            >
              {!busy && <RefreshCw aria-hidden />}
              {t("account.renew")}
            </Button>
            <Button onClick={() => void humanSession.logout()}>
              <LogOut aria-hidden />
              {t("account.signOut")}
            </Button>
          </div>
        }
      </Card>
      <Card
        icon={MonitorSmartphone}
        title={t("account.everywhere")}
        lead={t("account.everywhere.d")}
      >
        {
          <Button
            variant="danger"
            onClick={() => void humanSession.logout(true)}
          >
            <LogOut aria-hidden />
            {t("account.signOutAll")}
          </Button>
        }
      </Card>
      {extras ? <SessionList /> : <NotYet what="account.sessionList" />}
    </>
  );
}

function PasswordCard() {
  const t = useT();
  const action = useAction();
  const [current, setCurrent] = useState("");
  const [next, setNext] = useState("");
  const [done, setDone] = useState(false);
  if (!extras) return null;
  const x = extras;
  return (
    <Card
      icon={KeyRound}
      title={t("account.password")}
      lead={t("x.acc.passwordD")}
    >
      <form
        className="grid gap-3"
        onSubmit={async (e) => {
          e.preventDefault();
          setDone(false);
          const ok = await action.run(async () => {
            await x.changePassword(current, next);
            return true;
          });
          if (ok) {
            setCurrent("");
            setNext("");
            setDone(true);
          }
        }}
      >
        <TextField
          label={t("x.acc.current")}
          reveal
          autoComplete="current-password"
          value={current}
          onChange={(e) => setCurrent(e.target.value)}
        />
        <TextField
          label={t("x.acc.new")}
          reveal
          autoComplete="new-password"
          hint={t("x.acc.newHint")}
          value={next}
          onChange={(e) => setNext(e.target.value)}
        />
        {action.error && (
          <Notice tone="fail" role="alert">
            {t(action.error as MessageKey)}
          </Notice>
        )}
        {done && (
          <Notice tone="ok" role="status">
            {t("x.acc.changed")}
          </Notice>
        )}
        <Button
          type="submit"
          variant="primary"
          className="w-fit"
          loading={action.busy}
        >
          {t("x.acc.change")}
        </Button>
      </form>
    </Card>
  );
}

function TotpCard() {
  const t = useT();
  const x = useExtras();
  const action = useAction();
  const [code, setCode] = useState("");
  if (!x) return null;
  const enabled = x.me().totp;
  return (
    <Card
      icon={Smartphone}
      title={t("account.totp")}
      lead={t(enabled ? "x.acc.totpOn" : "x.acc.totpOff")}
    >
      <form
        className="grid gap-3"
        onSubmit={async (e) => {
          e.preventDefault();
          const ok = await action.run(async () => {
            await x.setTotp(!enabled, code);
            return true;
          });
          if (ok) setCode("");
        }}
      >
        {!enabled && (
          <div className="grid gap-3 sm:grid-cols-[auto_1fr] sm:items-center">
            <QrPattern />
            <p className="text-sm text-muted">
              {t("x.acc.scan", { code: x.credentials.totp })}
            </p>
          </div>
        )}
        <TextField
          label={t("x.acc.code")}
          inputMode="numeric"
          autoComplete="one-time-code"
          value={code}
          onChange={(e) => setCode(e.target.value)}
        />
        {action.error && (
          <Notice tone="fail" role="alert">
            {t(action.error as MessageKey)}
          </Notice>
        )}
        <Button
          type="submit"
          variant={enabled ? "danger" : "primary"}
          className="w-fit"
          loading={action.busy}
        >
          {t(enabled ? "x.acc.totpRemove" : "x.acc.totpEnable")}
        </Button>
      </form>
    </Card>
  );
}

/** A decorative stand-in for an enrolment QR code (demo only). */
function QrPattern() {
  const cells = Array.from(
    { length: 121 },
    (_, i) => ((i * 7919) ^ (i * 31)) % 3 === 0,
  );
  return (
    <svg
      viewBox="0 0 11 11"
      aria-hidden
      className="size-24 rounded-control border border-line bg-white p-1.5"
    >
      {cells.map((on, i) =>
        on ? (
          <rect
            key={i}
            x={i % 11}
            y={Math.floor(i / 11)}
            width="1"
            height="1"
            fill="#141414"
          />
        ) : null,
      )}
      {[
        [0, 0],
        [8, 0],
        [0, 8],
      ].map(([cx, cy]) => (
        <g key={`${cx}${cy}`}>
          <rect x={cx} y={cy} width="3" height="3" fill="#141414" />
          <rect
            x={cx! + 0.6}
            y={cy! + 0.6}
            width="1.8"
            height="1.8"
            fill="#fff"
          />
          <rect x={cx! + 1} y={cy! + 1} width="1" height="1" fill="#141414" />
        </g>
      ))}
    </svg>
  );
}

function SessionList() {
  const t = useT();
  const f = useFormat();
  const x = useExtras();
  const action = useAction();
  if (!x) return null;
  return (
    <Card
      icon={MonitorSmartphone}
      title={t("account.sessionList")}
      lead={t("x.acc.sessionsD")}
    >
      <ul className="divide-y divide-line">
        {x.sessions().map((s) => (
          <li
            key={s.id}
            className="flex items-center justify-between gap-3 py-2.5 text-sm"
          >
            <span className="min-w-0">
              <span className="block font-medium">
                {s.device}
                {s.current && (
                  <span className="ms-2 text-xs text-tone-ok-text">
                    · {t("x.acc.thisOne")}
                  </span>
                )}
              </span>
              <span className="block text-xs text-muted">
                {s.location} · {f.date(s.at)}
              </span>
            </span>
            {!s.current && (
              <Button
                size="sm"
                variant="ghost"
                onClick={() => void action.run(() => x.revokeSession(s.id))}
              >
                {t("x.acc.revoke")}
              </Button>
            )}
          </li>
        ))}
      </ul>
    </Card>
  );
}
