import { cn } from "../../lib/cn";
export function Separator({ className }: { className?: string }) {
  return <hr className={cn("my-2 border-0 border-t border-line", className)} />;
}
