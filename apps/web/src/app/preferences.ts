import { browserLocale, isLocale, type Locale } from "../i18n/locale";
export interface Preferences {
  theme: "dark" | "light" | "system";
  locale: Locale;
}
const KEY = "rolvya-display-v2";
const defaults = (): Preferences => ({
  theme: "system",
  locale: browserLocale(),
});
/** Display preferences only. Nothing here affects authority or data. */
export function loadPreferences(): Preferences {
  try {
    const v = JSON.parse(
      localStorage.getItem(KEY) ?? "null",
    ) as Partial<Preferences> | null;
    const d = defaults();
    return {
      theme:
        v && ["dark", "light", "system"].includes(v.theme ?? "")
          ? v.theme!
          : d.theme,
      locale: v && isLocale(v.locale) ? v.locale : d.locale,
    };
  } catch {
    return defaults();
  }
}
export function savePreferences(v: Preferences): void {
  try {
    localStorage.setItem(KEY, JSON.stringify(v));
  } catch {
    /* Display preferences are optional. */
  }
}
