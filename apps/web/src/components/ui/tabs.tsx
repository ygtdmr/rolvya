import type { ComponentProps } from "react";
import { Tabs as T } from "radix-ui";
import { cn } from "../../lib/cn";

export const Tabs = T.Root;
export function TabsList({
  className,
  ...props
}: ComponentProps<typeof T.List>) {
  return (
    <T.List
      className={cn(
        "inline-flex items-center gap-0.5 rounded-pill bg-ink/5 p-1",
        className,
      )}
      {...props}
    />
  );
}
export function TabsTrigger({
  className,
  ...props
}: ComponentProps<typeof T.Trigger>) {
  return (
    <T.Trigger
      className={cn(
        "h-8 rounded-pill px-3 text-sm text-muted transition-colors duration-(--duration-fast) data-[state=active]:bg-raised data-[state=active]:text-ink data-[state=active]:shadow-raised",
        className,
      )}
      {...props}
    />
  );
}
export function TabsContent({
  className,
  ...props
}: ComponentProps<typeof T.Content>) {
  return <T.Content className={cn("mt-4", className)} {...props} />;
}
