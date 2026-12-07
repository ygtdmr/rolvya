import type { ReactNode } from "react";
import { CircleCheck, Hourglass, Info, TriangleAlert } from "lucide-react";
import { cn } from "../../lib/cn";

const tones = {
  info: {
    icon: Info,
    className: "bg-tone-primary-soft text-tone-primary-text",
  },
  wait: { icon: Hourglass, className: "bg-tone-risk-soft text-tone-risk-text" },
  fail: {
    icon: TriangleAlert,
    className: "bg-tone-critical-soft text-tone-critical-text",
  },
  ok: { icon: CircleCheck, className: "bg-tone-ok-soft text-tone-ok-text" },
} as const;

/** Inline message box, like the reference "Margin noticed" note. */
export function Notice(props: {
  tone?: keyof typeof tones;
  title?: string;
  children?: ReactNode;
  role?: "status" | "alert";
  action?: ReactNode;
  className?: string;
}) {
  const { icon: Icon, className } = tones[props.tone ?? "info"];
  return (
    <div
      role={props.role}
      data-tone={props.tone ?? "info"}
      className={cn(
        "flex items-start gap-3 rounded-control px-4 py-3 text-sm",
        className,
        props.className,
      )}
    >
      <Icon aria-hidden className="mt-0.5 size-4 shrink-0" />
      <div className="min-w-0 flex-1 text-ink">
        {props.title && (
          <strong className="block font-medium">{props.title}</strong>
        )}
        {props.children && <div className="text-ink/80">{props.children}</div>}
      </div>
      {props.action}
    </div>
  );
}
