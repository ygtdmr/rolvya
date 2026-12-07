import type { ComponentProps, ReactNode } from "react";
import { Dialog as D } from "radix-ui";
import { X } from "lucide-react";
import { cn } from "../../lib/cn";
import { useT } from "../../i18n/locale";
import { overlayClass } from "./dialog";

export const Sheet = D.Root;
export const SheetTrigger = D.Trigger;
export const SheetClose = D.Close;

/** Side panel (mobile navigation, task and provenance details). */
export function SheetContent({
  title,
  description,
  side = "right",
  children,
  className,
  ...props
}: Omit<ComponentProps<typeof D.Content>, "title"> & {
  title: string;
  description?: ReactNode;
  side?: "left" | "right";
}) {
  const t = useT();
  return (
    <D.Portal>
      <D.Overlay className={overlayClass} />
      <D.Content
        className={cn(
          "fixed inset-y-0 z-50 flex w-[min(28rem,100vw)] flex-col overflow-y-auto border-line bg-card p-6 text-ink shadow-raised",
          side === "left"
            ? "left-0 border-r data-[state=open]:animate-[panel-slide-from-left_var(--duration-slow)_var(--ease-standard)] data-[state=closed]:animate-[panel-slide-to-left_var(--duration-slow)_var(--ease-standard)]"
            : "right-0 border-l data-[state=open]:animate-[panel-slide-from-right_var(--duration-slow)_var(--ease-standard)] data-[state=closed]:animate-[panel-slide-to-right_var(--duration-slow)_var(--ease-standard)]",
          className,
        )}
        {...(description ? {} : { "aria-describedby": undefined })}
        {...props}
      >
        <div className="mb-4 flex items-start justify-between gap-4">
          <div className="min-w-0">
            <D.Title className="truncate text-card-title font-medium">
              {title}
            </D.Title>
            {description && (
              <D.Description className="mt-1 text-sm text-muted">
                {description}
              </D.Description>
            )}
          </div>
          <D.Close
            aria-label={t("ui.close")}
            className="grid size-8 shrink-0 place-items-center rounded-pill text-muted hover:bg-ink/5 hover:text-ink"
          >
            <X aria-hidden className="size-4" />
          </D.Close>
        </div>
        {children}
      </D.Content>
    </D.Portal>
  );
}
