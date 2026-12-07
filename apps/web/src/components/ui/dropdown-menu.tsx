import type { ComponentProps } from "react";
import { DropdownMenu as M } from "radix-ui";
import { cn } from "../../lib/cn";
import { floatingClass } from "./popover";

export const DropdownMenu = M.Root;
export const DropdownMenuTrigger = M.Trigger;
export const DropdownMenuGroup = M.Group;
export function DropdownMenuContent({
  className,
  sideOffset = 6,
  ...props
}: ComponentProps<typeof M.Content>) {
  return (
    <M.Portal>
      <M.Content
        sideOffset={sideOffset}
        className={cn(floatingClass, "min-w-52", className)}
        {...props}
      />
    </M.Portal>
  );
}
export function DropdownMenuItem({
  className,
  ...props
}: ComponentProps<typeof M.Item>) {
  return (
    <M.Item
      className={cn(
        "flex cursor-pointer items-center gap-2 rounded-[8px] px-2.5 py-2 outline-none select-none data-[disabled]:opacity-50 data-[highlighted]:bg-ink/5 [&_svg]:size-4 [&_svg]:text-muted",
        className,
      )}
      {...props}
    />
  );
}
export function DropdownMenuLabel({
  className,
  ...props
}: ComponentProps<typeof M.Label>) {
  return (
    <M.Label
      className={cn("px-2.5 py-1.5 text-xs text-muted", className)}
      {...props}
    />
  );
}
export function DropdownMenuSeparator({
  className,
  ...props
}: ComponentProps<typeof M.Separator>) {
  return (
    <M.Separator className={cn("my-1 h-px bg-line", className)} {...props} />
  );
}
