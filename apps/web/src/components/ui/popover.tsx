import type { ComponentProps } from "react";
import { Popover as P } from "radix-ui";
import { cn } from "../../lib/cn";

export const Popover = P.Root;
export const PopoverTrigger = P.Trigger;
export const PopoverClose = P.Close;
export const PopoverAnchor = P.Anchor;
export const floatingClass =
  "z-50 rounded-control border border-line bg-raised p-2 text-sm text-ink shadow-raised data-[state=open]:animate-[panel-pop-in_var(--duration-fast)_var(--ease-standard)] data-[state=closed]:animate-[panel-pop-out_var(--duration-fast)_var(--ease-standard)]";
export function PopoverContent({
  className,
  sideOffset = 8,
  ...props
}: ComponentProps<typeof P.Content>) {
  return (
    <P.Portal>
      <P.Content
        sideOffset={sideOffset}
        className={cn(floatingClass, "w-72 p-3", className)}
        {...props}
      />
    </P.Portal>
  );
}
