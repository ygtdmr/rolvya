import {
  useEffect,
  useState,
  useSyncExternalStore,
  type FormEvent,
  type ReactNode,
} from "react";
import { humanSession } from "../auth/session";
import { useT } from "../i18n/locale";
import {
  ArrowLeft,
  ArrowRight,
  Loader2,
  LockKeyhole,
  MailCheck,
  ShieldAlert,
  ShieldCheck,
  Sparkles,
  type LucideIcon,
} from "lucide-react";
import { Button } from "../components/ui/button";
import { EmptyState } from "../components/ui/empty-state";
import { Notice } from "../components/ui/notice";
import { Segmented } from "../components/ui/segmented";
import { Field } from "../components/ui/field";
import { OtpField } from "../components/ui/otp-field";
import { SettingsMenu } from "./Settings";
import { SignInArt } from "./SignInArt";
import { extras } from "../app/extras";
import type { Preferences } from "../app/preferences";
// The approved horizontal lockup, hand-converted SVG (assets/brand).
import lockupUrl from "../../../../assets/brand/rolvya-lockup.svg?url";
import lockupReversedUrl from "../../../../assets/brand/rolvya-lockup-reversed.svg?url";

/**
 * Human sign-in (ADR 0033): password or email link/code, then an optional
 * authenticator or recovery code. Presentation only: the trusted Rust
 * controller decides every step and the session stays in HttpOnly cookies.
 */
export function SessionGate(props: {
  children: ReactNode;
  preferences: Preferences;
  setPreferences: (next: Preferences) => void;
}) {
  const t = useT();
  const state = useSyncExternalStore(
    humanSession.subscribe,
    humanSession.getSnapshot,
  );
  const [method, setMethod] = useState<"password" | "email">("password");
  // One email step: the email holds a sign-in link and an 8-digit code.
  const [recovery, setRecovery] = useState(false);
  const [help, setHelp] = useState(false);

  useEffect(() => {
    void humanSession.start();
    const confirmLink = () => {
      if (location.hash.startsWith("#email-confirm="))
        void humanSession.start();
    };
    window.addEventListener("hashchange", confirmLink);
    return () => {
      window.removeEventListener("hashchange", confirmLink);
      humanSession.dispose();
    };
  }, []);
  useEffect(() => {
    document.title =
      state.phase === "authenticated"
        ? "Rolvya"
        : `${t("signin.title")} · Rolvya`;
  }, [state.phase, t]);

  if (state.phase === "authenticated") return props.children;

  const busy = state.phase === "authenticating" || state.phase === "checking";
  const factor = state.stage === "factor";
  const pending = state.stage === "email";
  const link = state.stage === "link";
  const emailOnly = !state.password && state.email;
  const useEmail = emailOnly || (state.email && method === "email");
  const restartable =
    factor || pending || state.phase === "expired" || state.phase === "revoked";

  const submit = async (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const form = event.currentTarget;
    const values = new FormData(form);
    const text = (name: string) => String(values.get(name) ?? "");
    // Secrets never stay in the DOM after submission.
    for (const name of ["password", "code"]) {
      const field = form.elements.namedItem(name);
      if (field instanceof HTMLInputElement) field.value = "";
    }
    if (factor)
      await humanSession.factor(recovery ? "recovery" : "totp", text("code"));
    else if (pending) await humanSession.confirmEmail("otp", text("code"));
    else if (useEmail) await humanSession.email(text("email"), "magic_link");
    else await humanSession.password(text("email"), text("password"));
  };

  const title = factor
    ? t("signin.factor")
    : link
      ? t("signin.confirmTitle")
      : pending
        ? t("signin.inbox")
        : t("signin.title");

  let body: ReactNode;
  if (state.phase === "signing_out" || state.phase === "renewing")
    body = (
      <p role="status" className={statusClass}>
        <Loader2 aria-hidden className={spinClass} />
        {t(
          state.phase === "signing_out"
            ? "signin.signingOut"
            : "signin.renewing",
        )}
      </p>
    );
  else if (state.phase === "checking")
    body = (
      <p role="status" className={statusClass}>
        <Loader2 aria-hidden className={spinClass} />
        {t("signin.checking")}
      </p>
    );
  else if (state.phase === "unavailable")
    body = (
      <EmptyState
        icon={ShieldAlert}
        title={t("signin.unavailable")}
        action={
          <Button onClick={() => void humanSession.start()}>
            {t("signin.checkConnection")}
          </Button>
        }
      >
        {state.message}
      </EmptyState>
    );
  else if (!state.password && !state.email && !factor && !pending && !link)
    body = (
      <EmptyState
        icon={ShieldAlert}
        title={t("signin.noMethods")}
        action={
          <Button onClick={() => void humanSession.beginAgain()}>
            {t("signin.checkMethods")}
          </Button>
        }
      >
        {t("signin.noMethods.d")}
      </EmptyState>
    );
  else if (link)
    body = (
      <div className={formClass}>
        <StepHead icon={MailCheck} body={t("signin.confirm.d")} />
        <Button
          variant="primary"
          className="h-11 w-full"
          disabled={!state.email}
          loading={busy}
          onClick={() => void humanSession.confirmLink()}
        >
          {t("signin.confirm")}
        </Button>
        <BackLink
          label={t("signin.again")}
          onClick={() => void humanSession.beginAgain()}
        />
      </div>
    );
  else
    body = (
      <form
        method="post"
        action="/api/control/v1/auth/password"
        className={formClass}
        aria-busy={busy}
        onSubmit={(e) => void submit(e)}
      >
        {factor && (
          <StepHead
            icon={ShieldCheck}
            body={t(recovery ? "signin.factor.recovery" : "signin.factor.d")}
          />
        )}
        {pending && <StepHead icon={MailCheck} body={t("signin.inbox.code")} />}
        {!factor && !pending && state.password && state.email && (
          <Segmented
            label={t("signin.method")}
            value={method}
            onChange={setMethod}
            disabled={busy}
            className="w-full [&>*]:flex-1"
            options={[
              { value: "password", label: t("signin.method.password") },
              { value: "email", label: t("signin.method.email") },
            ]}
          />
        )}
        {!factor && !pending && (
          <Field
            label={t("signin.email")}
            name="email"
            type="email"
            autoComplete="username"
            required
            maxLength={254}
            disabled={busy}
            hint={useEmail ? t("signin.emailHint") : undefined}
          />
        )}
        {factor && recovery ? (
          <Field
            key="recovery"
            label={t("signin.recoveryCode")}
            name="code"
            autoComplete="one-time-code"
            minLength={32}
            maxLength={32}
            required
            autoFocus
            disabled={busy}
          />
        ) : factor || pending ? (
          <OtpField
            key={factor ? "totp" : "email"}
            length={factor ? 6 : 8}
            label={t(factor ? "signin.code" : "signin.emailCode")}
            autoFocus
            disabled={busy}
          />
        ) : useEmail ? null : (
          <Field
            label={t("signin.password")}
            name="password"
            reveal
            autoComplete="current-password"
            required
            minLength={12}
            maxLength={1024}
            disabled={busy}
            hint={
              <button
                type="button"
                className={linkClass}
                aria-expanded={help}
                onClick={() => setHelp(!help)}
              >
                {t("signin.forgot")}
              </button>
            }
          />
        )}
        <Button
          type="submit"
          variant="primary"
          className="h-11 w-full"
          loading={busy}
          disabled={!factor && !pending && !useEmail && !state.password}
        >
          {factor || pending
            ? t("signin.verify")
            : useEmail
              ? t("signin.send")
              : t("signin.submit")}
          {!factor && !pending && <ArrowRight aria-hidden />}
        </Button>
        {factor && (
          <button
            type="button"
            className={linkClass}
            disabled={busy}
            onClick={() => setRecovery(!recovery)}
          >
            {t(recovery ? "signin.useApp" : "signin.useRecovery")}
          </button>
        )}
        {restartable && (
          <BackLink
            label={t("signin.again")}
            onClick={() => void humanSession.beginAgain()}
          />
        )}
      </form>
    );

  return (
    <div
      className="grid min-h-dvh bg-white dark:bg-page lg:grid-cols-[minmax(0,1.15fr)_minmax(0,1fr)]"
      data-ui="human-auth"
    >
      <SignInArt />
      <div className="relative grid place-items-center px-4 py-16 sm:px-8">
        <div className="absolute top-4 right-4">
          <SettingsMenu
            preferences={props.preferences}
            setPreferences={props.setPreferences}
          />
        </div>
        <main
          className="motion-rise w-full max-w-[26rem]"
          aria-labelledby="signin-title"
        >
          {/* The approved horizontal lockup above the card (ADR 0049). */}
          <div className="mb-8 flex justify-center lg:justify-start">
            <img
              className="h-11 w-auto dark:hidden"
              src={lockupUrl}
              alt="Rolvya"
              width={147}
              height={44}
            />
            <img
              className="hidden h-11 w-auto dark:block"
              src={lockupReversedUrl}
              alt="Rolvya"
              width={147}
              height={44}
            />
          </div>
          <div className="grid gap-5 rounded-card border border-line bg-card p-6 shadow-raised sm:p-8 lg:border-0 lg:bg-transparent lg:p-0 lg:shadow-none">
            <h1
              id="signin-title"
              className="text-3xl font-light tracking-tight text-ink"
            >
              {title}
            </h1>
            {state.message &&
              state.phase !== "unavailable" &&
              (state.phase === "email_pending" ||
              state.phase === "factor_required" ? (
                <Notice tone="info" role="status">
                  {state.message}
                </Notice>
              ) : (
                <Notice tone="fail" role="alert">
                  {state.message}
                </Notice>
              ))}
            {body}
            {help && (
              <Notice tone="info" title={t("signin.reset")}>
                <p>{t("signin.reset.admin")}</p>
                {state.supportUrl ? (
                  <a
                    href={state.supportUrl}
                    rel="noreferrer"
                    className={linkClass}
                  >
                    {t("signin.support")}
                  </a>
                ) : (
                  <p>{t("signin.noSupport")}</p>
                )}
              </Notice>
            )}
          </div>
          <p className="mt-6 flex items-center justify-center gap-2 text-center text-sm text-muted lg:justify-start lg:text-left">
            <LockKeyhole aria-hidden className="size-4 shrink-0" />{" "}
            {t("signin.invite")}
          </p>
          {extras && <DemoHint stage={state.stage} />}
        </main>
      </div>
    </div>
  );
}

const formClass = "grid gap-4";
const statusClass = "flex items-center gap-2 text-sm text-muted";
const spinClass = "size-4 animate-spin motion-reduce:animate-none";
const linkClass =
  "inline-flex w-fit items-center gap-1.5 text-sm font-medium text-tone-primary-text underline-offset-4 hover:underline disabled:opacity-50";

function StepHead(props: { icon: LucideIcon; body: string }) {
  const Icon = props.icon;
  return (
    <div className="flex items-start gap-3">
      <span className="grid size-10 shrink-0 place-items-center rounded-full bg-tone-primary-soft text-tone-primary-text">
        <Icon aria-hidden className="size-4.5" />
      </span>
      <p className="text-sm text-muted">{props.body}</p>
    </div>
  );
}

function BackLink(props: { onClick: () => void; label: string }) {
  return (
    <button type="button" className={linkClass} onClick={props.onClick}>
      <ArrowLeft aria-hidden className="size-4" /> {props.label}
    </button>
  );
}

/** Demo build only: the simulated account, with a one-click fill. */
function DemoHint({ stage }: { stage: string }) {
  const t = useT();
  if (!extras) return null;
  const c = extras.credentials;
  const fill = () => {
    const root = document.querySelector('[data-ui="human-auth"]');
    const set = (name: string, value: string) => {
      const input = root?.querySelector<HTMLInputElement>(
        `input[name="${name}"]`,
      );
      if (!input) return;
      input.value = value;
      // The code boxes read the field through its input event.
      input.dispatchEvent(new Event("input", { bubbles: true }));
    };
    set("email", c.email);
    set("password", c.password);
    set("code", stage === "email" ? c.emailCode : c.totp);
    root?.querySelector<HTMLButtonElement>('button[type="submit"]')?.focus();
  };
  return (
    <div className="mt-6 grid gap-2 rounded-card border border-dashed border-tone-primary/40 bg-tone-primary-soft/50 p-4 text-sm">
      <p className="flex items-center gap-2 font-medium text-tone-primary-text">
        <Sparkles aria-hidden className="size-4" />
        {t("demo.signin.title")}
      </p>
      <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-muted">
        <dt>{t("demo.signin.email")}</dt>
        <dd className="font-mono text-ink">{c.email}</dd>
        <dt>{t("demo.signin.password")}</dt>
        <dd className="font-mono text-ink">{c.password}</dd>
        <dt>{t("demo.signin.emailCode")}</dt>
        <dd className="font-mono text-ink">{c.emailCode}</dd>
        <dt>{t("demo.signin.code")}</dt>
        <dd className="font-mono text-ink">{c.totp}</dd>
      </dl>
      <div className="flex flex-wrap gap-2">
        <Button variant="secondary" size="sm" onClick={fill}>
          {t("demo.signin.fill")}
        </Button>
        {stage === "email" && (
          <Button
            variant="ghost"
            size="sm"
            onClick={() => void humanSession.confirmLink()}
          >
            {t("demo.signin.openLink")}
          </Button>
        )}
      </div>
    </div>
  );
}
