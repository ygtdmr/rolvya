import type { ReactNode } from "react";
import { cn } from "../../lib/cn";
import { toneFill, type Tone } from "./tone";

/** Dot and text in a white pill, like the reference status column. */
export function StatusChip({
  tone,
  children,
  className,
  live,
}: {
  tone: Tone;
  children: ReactNode;
  className?: string;
  /** Work in progress: the dot pulses (stopped by reduce motion). */
  live?: boolean;
}) {
  return (
    <span
      data-tone={tone}
      className={cn(
        "inline-flex items-center gap-1.5 rounded-pill border border-line bg-raised px-2.5 py-0.5 text-xs font-medium whitespace-nowrap text-ink",
        className,
      )}
    >
      <span
        aria-hidden
        className={cn(
          "size-1.5 rounded-full",
          toneFill[tone],
          live && "motion-pulse text-tone-primary",
        )}
      />
      {children}
    </span>
  );
}
