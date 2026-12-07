import type { Finance } from "../../api/model";
import type { WaterfallStep } from "../../components/charts/waterfall";
import { big, exponent } from "./money";

/**
 * Headroom the controller can stand behind, in minor units, or null. Open
 * cost items make any figure unproven, so it reads as unknown, never as a
 * number that may be too high.
 */
export function provenHeadroom(f: Finance | null): string | null {
  if (!f || f.unknownLiabilities > 0 || big(f.available) === null) return null;
  return f.available;
}

/**
 * The budget from the ceiling down to the headroom. Returns null when the
 * headroom is not proven (unknown or with unreconciled cost items): the
 * chart must never draw an end value the controller cannot stand behind.
 */
export function budgetSteps(f: Finance): WaterfallStep[] | null {
  const available = big(provenHeadroom(f));
  if (available === null) return null;
  const scale = 10 ** exponent(f.currency);
  const major = (minor: bigint) => Number(minor) / scale;
  const part = (v: string) => big(v) ?? 0n;
  return [
    {
      key: "ceiling",
      label: "ceiling",
      value: major(part(f.ceiling)),
      kind: "start",
    },
    {
      key: "settled",
      label: "settled",
      value: -major(part(f.settled)),
      kind: "delta",
    },
    {
      key: "reserved",
      label: "reserved",
      value: -major(part(f.reserved)),
      kind: "delta",
    },
    {
      key: "provisional",
      label: "provisional",
      value: -major(part(f.provisional)),
      kind: "delta",
    },
    {
      key: "available",
      label: "available",
      value: major(available),
      kind: "end",
    },
  ];
}
