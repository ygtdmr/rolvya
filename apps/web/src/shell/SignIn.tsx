import {
  useEffect,
  useState,
  useSyncExternalStore,
  type FormEvent,
  type ReactNode,
} from "react";
import { humanSession } from "../auth/session";
import { useT } from "../i18n/locale";
import { Button, EmptyState, Icon, Notice, Segmented } from "../ui/kit";
import { Field } from "../ui/form";
import { SettingsMenu } from "./Settings";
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
  const [emailKind, setEmailKind] = useState<"magic_link" | "otp">(
    "magic_link",
  );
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
    else if (pending) await humanSession.confirmEmail(emailKind, text("code"));
    else if (useEmail) await humanSession.email(text("email"), emailKind);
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
      <p role="status" className="rv-signin-status">
        <span className="rv-spinner" aria-hidden="true" />
        {t(
          state.phase === "signing_out"
            ? "signin.signingOut"
            : "signin.renewing",
        )}
      </p>
    );
  else if (state.phase === "checking")
    body = (
      <p role="status" className="rv-signin-status">
        <span className="rv-spinner" aria-hidden="true" />
        {t("signin.checking")}
      </p>
    );
  else if (state.phase === "unavailable")
    body = (
      <EmptyState
        icon="shield-alert"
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
        icon="shield-alert"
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
      <div className="rv-signin-form">
        <StepHead icon="mail-check" body={t("signin.confirm.d")} />
        <Button
          variant="primary"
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
        className="rv-signin-form"
        aria-busy={busy}
        onSubmit={(e) => void submit(e)}
      >
        {factor && (
          <StepHead
            icon="shield-check"
            body={t(recovery ? "signin.factor.recovery" : "signin.factor.d")}
          />
        )}
        {pending && (
          <StepHead
            icon="mail-check"
            body={t(
              emailKind === "otp" ? "signin.inbox.code" : "signin.inbox.link",
            )}
          />
        )}
        {!factor && !pending && state.password && state.email && (
          <Segmented
            label={t("signin.method")}
            value={method}
            onChange={setMethod}
            disabled={busy}
            options={[
              {
                value: "password",
                label: t("signin.method.password"),
                icon: "key-round",
              },
              {
                value: "email",
                label: t("signin.method.email"),
                icon: "mail",
              },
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
          />
        )}
        {factor || pending ? (
          <Field
            key={recovery ? "recovery" : emailKind}
            label={
              factor
                ? t(recovery ? "signin.recoveryCode" : "signin.code")
                : t(
                    emailKind === "otp"
                      ? "signin.emailCode"
                      : "signin.emailToken",
                  )
            }
            name="code"
            autoComplete="one-time-code"
            inputMode={
              recovery || (pending && emailKind === "magic_link")
                ? "text"
                : "numeric"
            }
            className={
              (factor && !recovery) || (pending && emailKind === "otp")
                ? "rv-code-input"
                : undefined
            }
            minLength={
              factor ? (recovery ? 32 : 6) : emailKind === "otp" ? 8 : 64
            }
            maxLength={
              factor ? (recovery ? 32 : 6) : emailKind === "otp" ? 8 : 64
            }
            required
            autoFocus
            disabled={busy}
          />
        ) : useEmail ? (
          <fieldset className="rv-signin-kind" disabled={busy}>
            <legend>{t("signin.emailKind")}</legend>
            {(["magic_link", "otp"] as const).map((k) => (
              <label key={k}>
                <input
                  type="radio"
                  name="kind"
                  checked={emailKind === k}
                  onChange={() => setEmailKind(k)}
                />
                <span>
                  <strong>
                    {t(k === "otp" ? "signin.kind.code" : "signin.kind.link")}
                  </strong>
                  <small>
                    {t(
                      k === "otp" ? "signin.kind.code.d" : "signin.kind.link.d",
                    )}
                  </small>
                </span>
              </label>
            ))}
          </fieldset>
        ) : (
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
                className="rv-results-link"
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
          loading={busy}
          disabled={!factor && !pending && !useEmail && !state.password}
        >
          {factor || pending
            ? t("signin.verify")
            : useEmail
              ? t("signin.send")
              : t("signin.submit")}
          {!factor && !pending && <Icon name="arrow-right" />}
        </Button>
        {factor && (
          <button
            type="button"
            className="rv-results-link rv-signin-alt"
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
    <div className="rv-signin" data-ui="human-auth">
      <div className="rv-signin-tools">
        <SettingsMenu
          preferences={props.preferences}
          setPreferences={props.setPreferences}
        />
      </div>
      <main className="rv-signin-card" aria-labelledby="rv-signin-title">
        <div className="rv-signin-logo">
          <img
            className="rv-mark-light"
            src={lockupUrl}
            alt="Rolvya"
            width={147}
            height={44}
          />
          <img
            className="rv-mark-dark"
            src={lockupReversedUrl}
            alt="Rolvya"
            width={147}
            height={44}
          />
        </div>
        <h1 id="rv-signin-title" className="rv-signin-title">
          {title}
        </h1>
        {state.message && state.phase !== "unavailable" && (
          <Notice tone="fail" role="alert">
            {state.message}
          </Notice>
        )}
        {body}
        {help && (
          <Notice tone="info" icon="key-round" title={t("signin.reset")}>
            <p>{t("signin.reset.admin")}</p>
            {state.supportUrl ? (
              <a href={state.supportUrl} rel="noreferrer">
                {t("signin.support")}
              </a>
            ) : (
              <p>{t("signin.noSupport")}</p>
            )}
          </Notice>
        )}
        <p className="rv-signin-invite">
          <Icon name="lock-keyhole" /> {t("signin.invite")}
        </p>
      </main>
    </div>
  );
}

function StepHead(props: { icon: string; body: string }) {
  return (
    <div className="rv-signin-step">
      <span className="rv-signin-stepIcon">
        <Icon name={props.icon} />
      </span>
      <p className="rv-muted">{props.body}</p>
    </div>
  );
}

function BackLink(props: { onClick: () => void; label: string }) {
  return (
    <button
      type="button"
      className="rv-results-link rv-signin-alt"
      onClick={props.onClick}
    >
      <Icon name="arrow-left" /> {props.label}
    </button>
  );
}
