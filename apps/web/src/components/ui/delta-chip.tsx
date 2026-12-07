import type { ReactNode } from "react";
import { cn } from "../../lib/cn";
import { useT } from "../../i18n/locale";

/** Change versus a previous value; colour says good or bad, text says which way. */
export function DeltaChip({
  direction,
  good,
  children,
}: {
  direction: "up" | "down";
  good: boolean;
  children: ReactNode;
}) {
  const t = useT();
  return (
    <span className="inline-flex items-center gap-1 rounded-pill border border-line bg-raised px-2 py-0.5 text-xs font-medium tabular text-ink">
      <span
        aria-hidden
        className={cn(
          "text-[0.6rem]",
          good ? "text-tone-ok-text" : "text-tone-critical-text",
        )}
      >
        {direction === "up" ? "▲" : "▼"}
      </span>
      <span className="sr-only">{t(`ui.delta.${direction}`)} </span>
      <span>{children}</span>
    </span>
  );
}
