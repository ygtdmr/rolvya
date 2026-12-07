import type { LucideIcon } from "lucide-react";
import { ChevronRight } from "lucide-react";
import { cn } from "../../lib/cn";
import { AppLink } from "./link";
import { toneSoft, type Tone } from "./tone";

export interface NeedsYouItem {
  id: string;
  tone: Tone;
  icon: LucideIcon;
  title: string;
  detail: string;
  to: string;
}

/** Things waiting for a person, each a link to where it is handled. */
export function NeedsYouList({
  items,
  emptyLabel,
}: {
  items: NeedsYouItem[];
  emptyLabel: string;
}) {
  if (!items.length) return <p className="text-sm text-muted">{emptyLabel}</p>;
  return (
    <ul data-stagger className="divide-y divide-line">
      {items.map(({ id, tone, icon: Icon, title, detail, to }) => (
        <li key={id}>
          <AppLink
            to={to}
            className="group flex items-center gap-3 py-3 text-ink"
          >
            <span
              aria-hidden
              className={cn(
                "grid size-10 shrink-0 place-items-center rounded-full [&_svg]:size-4.5",
                toneSoft[tone],
              )}
            >
              <Icon />
            </span>
            <span className="min-w-0 flex-1">
              <span className="block truncate text-sm font-medium">
                {title}
              </span>
              <span className="block truncate text-sm text-muted">
                {detail}
              </span>
            </span>
            <ChevronRight
              aria-hidden
              className="size-4 text-subtle transition-transform duration-(--duration-fast) group-hover:translate-x-0.5"
            />
          </AppLink>
        </li>
      ))}
    </ul>
  );
}
