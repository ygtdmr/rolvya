import type { ReactNode } from "react";
import { CircleDashed, type LucideIcon } from "lucide-react";

/** Centered empty or unavailable state for a whole view or card. */
export function EmptyState(props: {
  icon?: LucideIcon;
  title: string;
  children?: ReactNode;
  action?: ReactNode;
}) {
  const Icon = props.icon ?? CircleDashed;
  return (
    <div className="grid justify-items-center gap-3 py-12 text-center">
      <span className="grid size-12 place-items-center rounded-full bg-ink/5 text-muted">
        <Icon aria-hidden className="size-5" />
      </span>
      <h2 className="text-card-title font-medium text-ink">{props.title}</h2>
      {props.children && (
        <div className="max-w-md text-sm text-muted">{props.children}</div>
      )}
      {props.action}
    </div>
  );
}
