import { DropdownMenu as M } from "radix-ui";
import { Check, ChevronDown } from "lucide-react";
import { cn } from "../../lib/cn";
import { floatingClass } from "./popover";

export interface SelectOption<T extends string> {
  value: T;
  label: string;
  /** Second line under the label, such as a role's meaning. */
  hint?: string;
}

/**
 * Pick one value from a short list, drawn in the panel's own style. Built on
 * the Radix menu radio group (keyboard, typeahead, focus return): the Radix
 * Select and the native popup are avoided because the former injects a
 * <style> element the strict CSP refuses and the latter cannot be styled.
 */
export function Select<T extends string>({
  value,
  options,
  onChange,
  label,
  disabled,
  className,
}: {
  value: T;
  options: readonly SelectOption<T>[];
  onChange: (value: T) => void;
  /** Accessible name of the control; the chosen option is announced after it. */
  label: string;
  disabled?: boolean;
  className?: string;
}) {
  const chosen = options.find((o) => o.value === value);
  return (
    <M.Root modal={false}>
      <M.Trigger
        disabled={disabled}
        aria-label={`${label}: ${chosen?.label ?? ""}`}
        className={cn(
          "group inline-flex h-10 min-w-0 cursor-pointer items-center justify-between gap-2 rounded-control border border-line bg-raised px-3.5 text-sm text-ink transition-colors duration-(--duration-fast) hover:border-line-strong disabled:cursor-not-allowed disabled:opacity-60 data-[state=open]:border-focus data-[state=open]:shadow-[0_0_0_3px_color-mix(in_srgb,var(--color-focus)_16%,transparent)]",
          className,
        )}
      >
        <span className="truncate">{chosen?.label}</span>
        <ChevronDown
          aria-hidden
          className="size-4 shrink-0 text-muted transition-transform duration-(--duration-fast) group-data-[state=open]:rotate-180"
        />
      </M.Trigger>
      <M.Portal>
        <M.Content
          align="start"
          sideOffset={6}
          className={cn(
            floatingClass,
            "max-h-[min(22rem,var(--radix-dropdown-menu-content-available-height))] min-w-[max(12rem,var(--radix-dropdown-menu-trigger-width))] overflow-y-auto p-1",
          )}
        >
          <M.RadioGroup value={value} onValueChange={(v) => onChange(v as T)}>
            {options.map((o) => (
              <M.RadioItem
                key={o.value}
                value={o.value}
                className="relative flex cursor-pointer items-start gap-2 rounded-[8px] py-2 ps-8 pe-3 text-sm text-ink outline-none select-none data-[disabled]:cursor-not-allowed data-[disabled]:opacity-50 data-[highlighted]:bg-ink/5 data-[state=checked]:font-medium"
              >
                <M.ItemIndicator className="absolute start-2.5 top-2.5">
                  <Check
                    aria-hidden
                    className="size-4 text-tone-primary-text"
                  />
                </M.ItemIndicator>
                <span className="grid gap-0.5">
                  <span>{o.label}</span>
                  {o.hint && (
                    <span className="text-xs font-normal text-muted">
                      {o.hint}
                    </span>
                  )}
                </span>
              </M.RadioItem>
            ))}
          </M.RadioGroup>
        </M.Content>
      </M.Portal>
    </M.Root>
  );
}
