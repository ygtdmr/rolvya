import { formatMoney, useLang } from "../../i18n/locale";

export const MAX = 9223372036854775807n;

export const big = (v: string | null | undefined): bigint | null =>
  v !== null && v !== undefined && /^-?(0|[1-9][0-9]{0,18})$/.test(v)
    ? BigInt(v)
    : null;

/** Exact minor-unit formatting in the panel language. */
export function useMoney(currency: string) {
  const lang = useLang();
  return (minor: bigint | string | null) =>
    formatMoney(minor === null ? null : String(minor), currency, lang);
}

/** Decimal digits of a currency's minor unit (USD 2, JPY 0, KWD 3). */
export function exponent(currency: string): number {
  try {
    return (
      new Intl.NumberFormat("en", {
        style: "currency",
        currency,
      }).resolvedOptions().maximumFractionDigits ?? 2
    );
  } catch {
    return 2;
  }
}

/** "450", "450.5" or "450,50" into exact minor units; no binary floats. */
export function parseMajor(text: string, digits: number): bigint | null {
  const m = new RegExp(
    `^\\s*(\\d{1,16})(?:[.,](\\d{1,${Math.max(digits, 1)}}))?\\s*$`,
  ).exec(text);
  if (!m || (digits === 0 && m[2])) return null;
  const scale = 10n ** BigInt(digits);
  return (
    BigInt(m[1]!) * scale + BigInt((m[2] ?? "").padEnd(digits, "0") || "0")
  );
}

export function toMajorText(minor: bigint, digits: number): string {
  if (digits === 0) return minor.toString();
  const scale = 10n ** BigInt(digits);
  return `${minor / scale}.${String(minor % scale).padStart(digits, "0")}`;
}
