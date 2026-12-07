import type { ComponentProps, ReactNode } from "react";
import { Dialog as D } from "radix-ui";
import { X } from "lucide-react";
import { cn } from "../../lib/cn";
import { useT } from "../../i18n/locale";

export const Dialog = D.Root;
export const DialogTrigger = D.Trigger;
export const DialogClose = D.Close;

export const overlayClass =
  "fixed inset-0 z-40 bg-black/30 data-[state=open]:animate-[panel-fade-in_var(--duration-base)_var(--ease-standard)] data-[state=closed]:animate-[panel-fade-out_var(--duration-base)_var(--ease-standard)]";

/** Modal dialog; title and description are required for screen readers. */
export function DialogContent({
  title,
  description,
  children,
  className,
  ...props
}: Omit<ComponentProps<typeof D.Content>, "title"> & {
  title: string;
  description?: ReactNode;
}) {
  const t = useT();
  return (
    <D.Portal>
      <D.Overlay className={overlayClass} />
      <D.Content
        className={cn(
          "fixed top-1/2 left-1/2 z-50 max-h-[90dvh] w-[min(32rem,calc(100vw-2rem))] -translate-x-1/2 -translate-y-1/2 overflow-y-auto rounded-card border border-line bg-card p-6 text-ink shadow-raised data-[state=open]:animate-[panel-pop-in_var(--duration-base)_var(--ease-standard)] data-[state=closed]:animate-[panel-pop-out_var(--duration-base)_var(--ease-standard)]",
          className,
        )}
        {...(description ? {} : { "aria-describedby": undefined })}
        {...props}
      >
        <div className="mb-4 flex items-start justify-between gap-4">
          <div>
            <D.Title className="text-card-title font-medium">{title}</D.Title>
            {description && (
              <D.Description className="mt-1 text-sm text-muted">
                {description}
              </D.Description>
            )}
          </div>
          <D.Close
            aria-label={t("ui.close")}
            className="grid size-8 place-items-center rounded-pill text-muted hover:bg-ink/5 hover:text-ink"
          >
            <X aria-hidden className="size-4" />
          </D.Close>
        </div>
        {children}
      </D.Content>
    </D.Portal>
  );
}
