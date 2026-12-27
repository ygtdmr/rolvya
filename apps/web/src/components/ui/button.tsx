import { useId, type ButtonHTMLAttributes, type MouseEvent } from "react";
import { Slot } from "radix-ui";
import { cva, type VariantProps } from "class-variance-authority";
import { Loader2 } from "lucide-react";
import { cn } from "../../lib/cn";

export const buttonVariants = cva(
  "inline-flex items-center justify-center gap-2 whitespace-nowrap font-medium select-none transition-colors duration-(--duration-fast) ease-(--ease-standard) aria-disabled:cursor-not-allowed aria-disabled:opacity-50 disabled:cursor-not-allowed disabled:opacity-50 [&_svg]:size-4 [&_svg]:shrink-0",
  {
    variants: {
      variant: {
        primary:
          "bg-active text-active-ink hover:bg-active/90 shadow-raised rounded-pill",
        secondary:
          "bg-raised text-ink border border-line hover:border-line-strong rounded-pill",
        ghost: "text-ink hover:bg-ink/5 rounded-control",
        danger:
          "bg-tone-critical text-on-critical hover:bg-tone-critical/90 rounded-pill",
      },
      size: {
        sm: "h-8 px-3 text-sm",
        md: "h-10 px-4 text-sm",
        icon: "size-9 rounded-pill",
      },
    },
    defaultVariants: { variant: "secondary", size: "md" },
  },
);

export type ButtonProps = ButtonHTMLAttributes<HTMLButtonElement> &
  VariantProps<typeof buttonVariants> & {
    asChild?: boolean;
    /** Disables the button and tells everyone why. */
    disabledReason?: string | null | undefined;
    /** Work in progress: busy, disabled and a spinner before the label. */
    loading?: boolean | undefined;
  };

export function Button({
  className,
  variant,
  size,
  asChild,
  disabledReason,
  loading,
  disabled,
  children,
  onClick,
  type,
  title,
  "aria-describedby": describedBy,
  "aria-disabled": ariaDisabled,
  ...props
}: ButtonProps) {
  const id = useId();
  const Comp = asChild ? Slot.Root : "button";
  const blocked = Boolean(disabledReason);
  return (
    <>
      <Comp
        type={asChild ? undefined : (type ?? "button")}
        className={cn(buttonVariants({ variant, size }), className)}
        {...props}
        disabled={disabled || loading}
        aria-busy={loading || undefined}
        aria-disabled={blocked || ariaDisabled || undefined}
        aria-describedby={
          blocked ? cn(describedBy, `${id}-reason`) : describedBy
        }
        title={disabledReason ?? title}
        onClick={(e: MouseEvent<HTMLButtonElement>) => {
          if (blocked) {
            e.preventDefault();
            return;
          }
          onClick?.(e);
        }}
      >
        {asChild ? (
          children
        ) : (
          <>
            {loading && (
              <Loader2
                aria-hidden
                className="animate-spin motion-reduce:animate-none"
              />
            )}
            {children}
          </>
        )}
      </Comp>
      {blocked && (
        <span id={`${id}-reason`} hidden>
          {disabledReason}
        </span>
      )}
    </>
  );
}
