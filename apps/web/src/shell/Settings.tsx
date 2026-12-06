import {
  useCallback,
  useId,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
} from "react";
import { Icon, Switch } from "../ui/kit";
import { useDismiss } from "../ui/popover";
import {
  availableLocales,
  NATIVE,
  useT,
  type MessageKey,
} from "../i18n/locale";
import type { Preferences } from "../app/preferences";

type ThemePref = Preferences["theme"];
const THEMES: { id: ThemePref; icon: string }[] = [
  { id: "system", icon: "monitor" },
  { id: "light", icon: "sun" },
  { id: "dark", icon: "moon" },
];

interface PrefsProps {
  preferences: Preferences;
  setPreferences: (next: Preferences) => void;
}

/** Display preferences in one popover: language, theme and motion. */
export function SettingsMenu(props: PrefsProps & { extra?: ReactNode }) {
  const t = useT();
  const [open, setOpen] = useState(false);
  const button = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const id = useId();

  const close = useCallback(() => setOpen(false), []);
  useDismiss(open, close, button, panel, "[aria-checked='true']");

  return (
    <div className="rv-settings">
      <button
        ref={button}
        className="rv-icon-button"
        aria-label={t("settings.open")}
        title={t("settings.open")}
        aria-expanded={open}
        aria-controls={id}
        aria-haspopup="dialog"
        data-open={open}
        onClick={() => setOpen((o) => !o)}
      >
        <Icon name="settings" />
      </button>
      {open && (
        <div
          ref={panel}
          id={id}
          className="rv-settings-panel"
          role="dialog"
          aria-label={t("settings.title")}
        >
          <DisplayPrefs
            preferences={props.preferences}
            setPreferences={props.setPreferences}
          />
          <p className="rv-settings-note">{t("settings.note")}</p>
          {props.extra}
        </div>
      )}
    </div>
  );
}

/** Language, theme and motion, shared by the popover and the account page. */
export function DisplayPrefs({ preferences, setPreferences }: PrefsProps) {
  const t = useT();
  const set = (patch: Partial<Preferences>) =>
    setPreferences({ ...preferences, ...patch });
  return (
    <>
      <Group label={t("settings.language")} icon="languages">
        {availableLocales().map((l) => (
          <Option
            key={l}
            checked={preferences.locale === l}
            onSelect={() => set({ locale: l })}
            lang={l.startsWith("qps-") ? "en" : l}
          >
            <span>{NATIVE[l]}</span>
            <code>{l.startsWith("qps-") ? "QA" : l.toUpperCase()}</code>
          </Option>
        ))}
      </Group>
      <Group label={t("settings.theme")} icon="palette" row>
        {THEMES.map((th) => (
          <Option
            key={th.id}
            checked={preferences.theme === th.id}
            onSelect={() => set({ theme: th.id })}
          >
            <Icon name={th.icon} />
            <span>{t(`settings.theme.${th.id}` as MessageKey)}</span>
          </Option>
        ))}
      </Group>
      <div className="rv-settings-row">
        <span id="rv-motion-label">
          <Icon name="wind" /> {t("settings.motion")}
        </span>
        <Switch
          label={t("settings.motion")}
          checked={preferences.motion === "reduce"}
          onChange={(on) => set({ motion: on ? "reduce" : "system" })}
        />
      </div>
    </>
  );
}

/** A radio group with roving arrow-key focus. */
function Group(props: {
  label: string;
  icon: string;
  row?: boolean;
  children: ReactNode;
}) {
  const onKey = (e: ReactKeyboardEvent<HTMLDivElement>) => {
    const keys = ["ArrowDown", "ArrowRight", "ArrowUp", "ArrowLeft"];
    if (!keys.includes(e.key)) return;
    e.preventDefault();
    const items = [
      ...e.currentTarget.querySelectorAll<HTMLButtonElement>("[role=radio]"),
    ];
    const at = items.indexOf(document.activeElement as HTMLButtonElement);
    const step = e.key === "ArrowDown" || e.key === "ArrowRight" ? 1 : -1;
    const next = items[(at + step + items.length) % items.length]!;
    next.focus();
    next.click();
  };
  return (
    <section className="rv-settings-group">
      <h3>
        <Icon name={props.icon} /> {props.label}
      </h3>
      <div
        role="radiogroup"
        aria-label={props.label}
        className="rv-settings-options"
        data-row={props.row ?? false}
        onKeyDown={onKey}
      >
        {props.children}
      </div>
    </section>
  );
}

function Option(props: {
  checked: boolean;
  onSelect: () => void;
  lang?: string;
  children: ReactNode;
}) {
  return (
    <button
      role="radio"
      aria-checked={props.checked}
      tabIndex={props.checked ? 0 : -1}
      lang={props.lang}
      className="rv-settings-option"
      onClick={props.onSelect}
    >
      {props.children}
      <span className="rv-settings-check" aria-hidden="true">
        <Icon name="check" />
      </span>
    </button>
  );
}
