import type { InputHTMLAttributes, ReactNode } from "react";
import { cn } from "../../lib/cn";

/** Native checkbox with its label; the whole row is the hit target. */
export function Checkbox({
  label,
  className,
  ...input
}: { label: ReactNode } & InputHTMLAttributes<HTMLInputElement>) {
  return (
    <label
      className={cn(
        "flex items-start gap-3 text-sm has-disabled:text-muted",
        className,
      )}
    >
      <input
        type="checkbox"
        className="mt-0.5 size-4 shrink-0 accent-ink"
        {...input}
      />
      <span>{label}</span>
    </label>
  );
}
