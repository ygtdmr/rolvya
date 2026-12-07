import type { ComponentProps } from "react";
import { Command as C } from "cmdk";
import { Search } from "lucide-react";
import { cn } from "../../lib/cn";

export function Command({ className, ...props }: ComponentProps<typeof C>) {
  return <C className={cn("flex flex-col text-ink", className)} {...props} />;
}
export function CommandInput({
  className,
  ...props
}: ComponentProps<typeof C.Input>) {
  return (
    <div className="flex items-center gap-2 border-b border-line px-3">
      <Search aria-hidden className="size-4 text-muted" />
      <C.Input
        className={cn(
          "h-12 w-full bg-transparent text-sm outline-none placeholder:text-subtle focus-visible:shadow-none",
          className,
        )}
        {...props}
      />
    </div>
  );
}
export function CommandList({
  className,
  ...props
}: ComponentProps<typeof C.List>) {
  return (
    <C.List
      className={cn("max-h-80 overflow-y-auto p-2", className)}
      {...props}
    />
  );
}
export const CommandEmpty = ({
  className,
  ...props
}: ComponentProps<typeof C.Empty>) => (
  <C.Empty
    className={cn("px-3 py-6 text-center text-sm text-muted", className)}
    {...props}
  />
);
export function CommandGroup({
  className,
  ...props
}: ComponentProps<typeof C.Group>) {
  return (
    <C.Group
      className={cn(
        "[&_[cmdk-group-heading]]:px-2.5 [&_[cmdk-group-heading]]:py-1.5 [&_[cmdk-group-heading]]:text-xs [&_[cmdk-group-heading]]:text-muted",
        className,
      )}
      {...props}
    />
  );
}
export function CommandItem({
  className,
  ...props
}: ComponentProps<typeof C.Item>) {
  return (
    <C.Item
      className={cn(
        "flex cursor-pointer items-center gap-2 rounded-[8px] px-2.5 py-2 text-sm select-none data-[selected=true]:bg-ink/5 [&_svg]:size-4 [&_svg]:text-muted",
        className,
      )}
      {...props}
    />
  );
}
