import type { ReactNode } from "react";
import { Tooltip as T } from "radix-ui";
import { floatingClass } from "./popover";
import { cn } from "../../lib/cn";

export const TooltipProvider = T.Provider;
/** Supplementary hover/focus text; never the only place information lives. */
export function Tooltip({
  content,
  children,
}: {
  content: ReactNode;
  children: ReactNode;
}) {
  return (
    <T.Root>
      <T.Trigger asChild>{children}</T.Trigger>
      <T.Portal>
        <T.Content
          sideOffset={6}
          className={cn(floatingClass, "max-w-64 px-2.5 py-1.5 text-xs")}
        >
          {content}
        </T.Content>
      </T.Portal>
    </T.Root>
  );
}
