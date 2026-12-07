import { RadioGroup } from "radix-ui";
import { cn } from "../../lib/cn";

/** Mutually exclusive view switch (Monthly | Quarterly), a radio group. */
export function Segmented<T extends string>({
  value,
  options,
  onChange,
  label,
  className,
  disabled,
}: {
  value: T;
  options: readonly { value: T; label: string }[];
  onChange: (value: T) => void;
  label: string;
  className?: string;
  disabled?: boolean | undefined;
}) {
  return (
    <RadioGroup.Root
      aria-label={label}
      value={value}
      onValueChange={(v) => onChange(v as T)}
      orientation="horizontal"
      disabled={disabled}
      className={cn(
        "inline-flex items-center gap-0.5 rounded-pill bg-ink/5 p-1",
        className,
      )}
    >
      {options.map((o) => (
        <RadioGroup.Item
          key={o.value}
          value={o.value}
          className="h-8 rounded-pill px-3 text-sm text-muted transition-colors duration-(--duration-fast) data-[state=checked]:bg-raised data-[state=checked]:text-ink data-[state=checked]:shadow-raised disabled:opacity-50"
        >
          {o.label}
        </RadioGroup.Item>
      ))}
    </RadioGroup.Root>
  );
}
