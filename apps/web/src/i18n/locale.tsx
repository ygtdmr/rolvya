import {
  createContext,
  useContext,
  useEffect,
  useMemo,
  useState,
  type ReactNode,
} from "react";
import { en, type MessageKey, type Messages } from "./en";

export type { MessageKey, Messages };

/** Shipped languages. QA pseudo-locales exist only in the demo build. */
export const SHIPPED = ["en", "tr", "de", "es", "ja"] as const;
export type Shipped = (typeof SHIPPED)[number];
export type Locale = Shipped | "qps-ploc" | "qps-rtl";

/** Each language names itself in its own language. */
export const NATIVE: Record<Locale, string> = {
  en: "English",
  tr: "Türkçe",
  de: "Deutsch",
  es: "Español",
  ja: "日本語",
  "qps-ploc": "QA · expanded labels",
  "qps-rtl": "QA · RTL labels",
};

export const availableLocales = (): Locale[] =>
  __DEMO__ ? [...SHIPPED, "qps-ploc", "qps-rtl"] : [...SHIPPED];

export const isLocale = (value: unknown): value is Locale =>
  typeof value === "string" && (availableLocales() as string[]).includes(value);

/** BCP 47 tag for numbers, dates and currency. */
export function numberLocale(locale: Locale): string {
  return {
    en: "en-US",
    tr: "tr-TR",
    de: "de-DE",
    es: "es-ES",
    ja: "ja-JP",
    "qps-ploc": "en-US",
    "qps-rtl": "en-US",
  }[locale];
}
export const htmlLang = (locale: Locale): string =>
  locale.startsWith("qps-") ? "en" : locale;
export const direction = (locale: Locale): "ltr" | "rtl" =>
  locale === "qps-rtl" ? "rtl" : "ltr";

/** First shipped language the browser prefers, else English. */
export function browserLocale(): Shipped {
  for (const tag of navigator.languages ?? [navigator.language]) {
    const base = tag.toLowerCase().split("-")[0] as Shipped;
    if ((SHIPPED as readonly string[]).includes(base)) return base;
  }
  return "en";
}

const pseudo = (value: string) =>
  `[${value.replace(/[aeiou]/g, (c) => ({ a: "á", e: "ë", i: "ï", o: "ø", u: "ü" })[c] ?? c)} ·····]`;

/**
 * Validate a downloaded catalog: only known keys with string values. Missing
 * keys fall back to English so a partial catalog never blanks the panel.
 */
export function parseCatalog(value: unknown): Messages {
  if (!value || typeof value !== "object" || Array.isArray(value))
    throw Error("Invalid catalog");
  const out = { ...en };
  for (const [key, text] of Object.entries(value))
    if (key in en && typeof text === "string" && text.length <= 2000)
      out[key as MessageKey] = text;
  return out;
}

const loaded = new Map<Locale, Messages>([["en", en]]);
export async function loadCatalog(locale: Locale): Promise<Messages> {
  const cached = loaded.get(locale);
  if (cached) return cached;
  if (locale.startsWith("qps-")) {
    const out = Object.fromEntries(
      Object.entries(en).map(([k, v]) => [k, pseudo(v)]),
    ) as Messages;
    loaded.set(locale, out);
    return out;
  }
  const url = __LOCALE_FILES__[locale as Exclude<Shipped, "en">];
  if (!url) return en;
  const response = await fetch(url, {
    credentials: "same-origin",
    headers: { Accept: "application/json" },
  });
  if (!response.ok) throw Error("Catalog unavailable");
  const out = parseCatalog(await response.json());
  loaded.set(locale, out);
  return out;
}

interface LocaleValue {
  locale: Locale;
  messages: Messages;
}
const LocaleContext = createContext<LocaleValue>({
  locale: "en",
  messages: en,
});

/** Shows English until the chosen catalog arrives; a failed load keeps it. */
export function LocaleProvider({
  locale,
  children,
}: {
  locale: Locale;
  children: ReactNode;
}) {
  const [messages, setMessages] = useState<Messages>(
    () => loaded.get(locale) ?? en,
  );
  useEffect(() => {
    let live = true;
    loadCatalog(locale).then(
      (next) => live && setMessages(next),
      () => live && setMessages(en),
    );
    return () => {
      live = false;
    };
  }, [locale]);
  const value = useMemo(() => ({ locale, messages }), [locale, messages]);
  return <LocaleContext value={value}>{children}</LocaleContext>;
}

export function useLang(): Locale {
  return useContext(LocaleContext).locale;
}

/** `t(key)` or `t(key, { n: 3 })` for `{n}` placeholders. */
export function useT() {
  const { messages } = useContext(LocaleContext);
  return useMemo(() => {
    const t = (key: MessageKey, vars?: Record<string, string | number>) => {
      let text = messages[key] ?? en[key];
      if (vars)
        for (const [name, value] of Object.entries(vars))
          text = text.replaceAll(`{${name}}`, String(value));
      return text;
    };
    return t;
  }, [messages]);
}

/** Date, number and money helpers in the current locale. */
export function useFormat() {
  const locale = useLang();
  return useMemo(() => {
    const tag = numberLocale(locale);
    return {
      date: (at: string | number) =>
        new Intl.DateTimeFormat(tag, {
          dateStyle: "medium",
          timeStyle: "short",
          timeZone: "UTC",
        }).format(new Date(at)),
      time: (at: string | number) =>
        new Intl.DateTimeFormat(tag, {
          timeStyle: "medium",
          timeZone: "UTC",
        }).format(new Date(at)),
      number: (n: number) => new Intl.NumberFormat(tag).format(n),
      money: (minor: string | bigint | null, currency: string) =>
        formatMoney(minor === null ? null : String(minor), currency, locale),
    };
  }, [locale]);
}

/** Exact integer minor units, never a financial authorization calculation. */
export function formatMoney(
  minor: string | null,
  currency: string,
  locale: Locale,
): string {
  if (minor === null) return "—";
  if (!/^-?(0|[1-9][0-9]{0,18})$/.test(minor) || !/^[A-Z]{3}$/.test(currency))
    return "—";
  const value = BigInt(minor);
  const abs = value < 0n ? -value : value;
  const formatter = new Intl.NumberFormat(numberLocale(locale), {
    style: "currency",
    currency,
  });
  const digits = formatter.resolvedOptions().maximumFractionDigits ?? 2;
  const scale = 10n ** BigInt(digits);
  const whole = value < 0n ? -(abs / scale) : abs / scale;
  const parts = formatter.formatToParts(whole);
  if (value < 0n && whole === 0n)
    parts.unshift({ type: "minusSign", value: "−" });
  return parts
    .map((p) =>
      p.type === "fraction"
        ? (abs % scale).toString().padStart(digits, "0")
        : p.value,
    )
    .join("");
}
