import { useEffect, useId, useRef, useState } from "react";
import { cn } from "../../lib/cn";

/**
 * A one-time code entry drawn as one box per digit. It is a single real
 * input under the boxes, so paste, autofill (`one-time-code`), screen readers
 * and form submission work as for any field. The display clears when the
 * form is submitted.
 */
export function OtpField({
  length,
  label,
  name = "code",
  disabled,
  autoFocus,
}: {
  length: 6 | 8;
  label: string;
  name?: string;
  disabled?: boolean;
  autoFocus?: boolean;
}) {
  const id = useId();
  const input = useRef<HTMLInputElement>(null);
  const [value, setValue] = useState("");
  const [focused, setFocused] = useState(false);

  useEffect(() => {
    const form = input.current?.form;
    if (!form) return;
    const clear = () => setValue("");
    form.addEventListener("submit", clear);
    return () => form.removeEventListener("submit", clear);
  }, []);

  const half = length === 8 ? 4 : 3;
  const active = Math.min(value.length, length - 1);
  return (
    <div className="grid gap-2">
      <label htmlFor={id} className="text-sm text-muted">
        {label}
      </label>
      <div className="relative">
        <div aria-hidden className="flex items-center gap-2">
          {Array.from({ length }, (_, i) => (
            <div key={i} className="contents">
              {i === half && (
                <span className="h-0.5 w-2.5 shrink-0 rounded-full bg-line-strong" />
              )}
              <div
                data-filled={i < value.length}
                data-active={focused && i === active}
                className={cn(
                  "grid h-14 min-w-0 flex-1 place-items-center rounded-control border border-line bg-raised font-mono text-2xl text-ink tabular transition-[border-color,box-shadow,transform] duration-(--duration-fast)",
                  "data-[active=true]:border-focus data-[active=true]:shadow-[0_0_0_3px_color-mix(in_srgb,var(--color-focus)_16%,transparent)]",
                  "data-[filled=true]:motion-pop",
                  disabled && "opacity-60",
                )}
              >
                {value[i] ??
                  (focused && i === active ? (
                    <span className="motion-breathe h-6 w-px bg-ink" />
                  ) : null)}
              </div>
            </div>
          ))}
        </div>
        <input
          ref={input}
          id={id}
          name={name}
          inputMode="numeric"
          autoComplete="one-time-code"
          pattern={`\\d{${length}}`}
          minLength={length}
          maxLength={length}
          required
          disabled={disabled}
          autoFocus={autoFocus}
          spellCheck={false}
          className="absolute inset-0 h-full w-full cursor-text rounded-control bg-transparent text-transparent caret-transparent opacity-0 outline-none selection:bg-transparent focus-visible:shadow-none"
          onFocus={() => setFocused(true)}
          onBlur={() => setFocused(false)}
          onInput={(e) => {
            const el = e.currentTarget;
            const digits = el.value.replace(/\D/g, "").slice(0, length);
            if (digits !== el.value) el.value = digits;
            setValue(digits);
          }}
        />
      </div>
    </div>
  );
}
