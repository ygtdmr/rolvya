import type { ReactNode } from "react";
import { RadioGroup } from "radix-ui";
import {
  Check,
  Languages,
  Monitor,
  Moon,
  Palette,
  Settings as SettingsIcon,
  Sun,
  type LucideIcon,
} from "lucide-react";
import {
  availableLocales,
  NATIVE,
  useT,
  type MessageKey,
} from "../i18n/locale";
import type { Preferences } from "../app/preferences";
import { cn } from "../lib/cn";
import {
  Popover,
  PopoverContent,
  PopoverTrigger,
} from "../components/ui/popover";
import { sideItem, sideLabel } from "./side-item";

type ThemePref = Preferences["theme"];
const THEMES: { id: ThemePref; icon: LucideIcon }[] = [
  { id: "system", icon: Monitor },
  { id: "light", icon: Sun },
  { id: "dark", icon: Moon },
];

interface PrefsProps {
  preferences: Preferences;
  setPreferences: (next: Preferences) => void;
}

/**
 * Display preferences in one popover: language and theme. The sign-in
 * screen uses the icon trigger; the sidebar passes `collapsed` for its row.
 */
export function SettingsMenu(
  props: PrefsProps & { extra?: ReactNode; collapsed?: boolean },
) {
  const t = useT();
  const row = props.collapsed !== undefined;
  return (
    <Popover>
      <PopoverTrigger
        aria-label={t("settings.open")}
        title={t("settings.open")}
        className={
          row
            ? sideItem(props.collapsed ?? false)
            : "grid size-9 place-items-center rounded-pill text-ink hover:bg-ink/5 [&_svg]:size-4.5"
        }
      >
        <SettingsIcon aria-hidden />
        {row && (
          <span aria-hidden className={sideLabel(props.collapsed ?? false)}>
            {t("settings.open")}
          </span>
        )}
      </PopoverTrigger>
      <PopoverContent
        side={row ? "right" : "bottom"}
        align="end"
        aria-label={t("settings.title")}
        data-ui="display-settings"
        className="w-80"
      >
        <DisplayPrefs
          preferences={props.preferences}
          setPreferences={props.setPreferences}
        />
        <p className="mt-3 text-xs text-muted">{t("settings.note")}</p>
        {props.extra}
      </PopoverContent>
    </Popover>
  );
}

/** Language and theme, shared by the popover and the account page. */
export function DisplayPrefs({ preferences, setPreferences }: PrefsProps) {
  const t = useT();
  const set = (patch: Partial<Preferences>) =>
    setPreferences({ ...preferences, ...patch });
  return (
    <div className="grid gap-4">
      <Group
        label={t("settings.language")}
        icon={Languages}
        value={preferences.locale}
        onChange={(locale) => set({ locale: locale as Preferences["locale"] })}
      >
        {availableLocales().map((l) => (
          <Option key={l} value={l} lang={l}>
            <span className="flex-1">{NATIVE[l]}</span>
            <code className="font-mono text-xs text-muted">
              {l.toUpperCase()}
            </code>
          </Option>
        ))}
      </Group>
      <Group
        label={t("settings.theme")}
        icon={Palette}
        value={preferences.theme}
        onChange={(theme) => set({ theme: theme as ThemePref })}
        row
      >
        {THEMES.map(({ id, icon: Icon }) => (
          <Option key={id} value={id}>
            <Icon aria-hidden className="size-4" />
            <span className="flex-1">
              {t(`settings.theme.${id}` as MessageKey)}
            </span>
          </Option>
        ))}
      </Group>
    </div>
  );
}

/** A labelled radio group with arrow-key movement (Radix). */
function Group(props: {
  label: string;
  icon: LucideIcon;
  value: string;
  onChange: (value: string) => void;
  row?: boolean;
  children: ReactNode;
}) {
  const Icon = props.icon;
  return (
    <section>
      <h3 className="mb-1.5 flex items-center gap-2 text-xs font-medium text-muted">
        <Icon aria-hidden className="size-3.5" /> {props.label}
      </h3>
      <RadioGroup.Root
        aria-label={props.label}
        value={props.value}
        onValueChange={props.onChange}
        orientation={props.row ? "horizontal" : "vertical"}
        className={cn("grid gap-0.5", props.row && "grid-cols-3 gap-1")}
      >
        {props.children}
      </RadioGroup.Root>
    </section>
  );
}

function Option(props: { value: string; lang?: string; children: ReactNode }) {
  return (
    <RadioGroup.Item
      value={props.value}
      lang={props.lang}
      className="group flex items-center gap-2 rounded-[8px] px-2.5 py-1.5 text-left text-sm text-ink hover:bg-ink/5 data-[state=checked]:bg-ink/5"
    >
      {props.children}
      <Check
        aria-hidden
        className="size-4 text-ink opacity-0 group-data-[state=checked]:opacity-100"
      />
    </RadioGroup.Item>
  );
}
