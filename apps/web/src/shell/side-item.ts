import { cn } from "../lib/cn";

/** One row of the sidebar: link, switcher or bottom-group button. */
export const sideItem = (collapsed: boolean, active = false) =>
  cn(
    "flex h-10 w-full min-w-0 items-center gap-3 rounded-pill text-sm transition-colors duration-(--duration-fast) [&_svg]:size-4.5 [&_svg]:shrink-0",
    collapsed ? "justify-center px-0" : "px-3",
    active
      ? "bg-active text-active-ink shadow-raised"
      : "text-ink hover:bg-ink/5",
  );
/** Text of a sidebar row: hidden visually, never from assistive technology. */
export const sideLabel = (collapsed: boolean) =>
  collapsed ? "sr-only" : "min-w-0 flex-1 truncate text-left";
