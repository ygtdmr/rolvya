import { cn } from "../../lib/cn";

/** Initials in a circle; no remote images. */
export function Avatar({
  name,
  className,
}: {
  name: string;
  className?: string;
}) {
  const initials =
    name
      .split(/[\s@._-]+/)
      .filter(Boolean)
      .slice(0, 2)
      .map((p) => p[0]?.toUpperCase())
      .join("") || "?";
  return (
    <span
      aria-hidden
      className={cn(
        "grid size-9 shrink-0 place-items-center rounded-full bg-tone-primary-soft text-xs font-medium text-tone-primary-text",
        className,
      )}
    >
      {initials}
    </span>
  );
}
