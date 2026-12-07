import type { ReactNode } from "react";

/** The large headline number of a card, with an optional delta and caption. */
export function Kpi({
  value,
  unit,
  delta,
  caption,
}: {
  value: string;
  unit?: string;
  delta?: ReactNode;
  caption?: string;
}) {
  return (
    <div>
      <p className="flex items-baseline gap-2 text-kpi font-light tabular text-ink max-sm:text-4xl">
        <span className="min-w-0 [overflow-wrap:anywhere]">{value}</span>
        {unit && (
          <span className="text-base font-normal text-muted">{unit}</span>
        )}
      </p>
      {(delta || caption) && (
        <p className="mt-3 flex items-center gap-2 text-sm text-muted">
          {delta}
          {caption && <span>{caption}</span>}
        </p>
      )}
    </div>
  );
}
