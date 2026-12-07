import {
  useId,
  useState,
  type InputHTMLAttributes,
  type ReactNode,
} from "react";
import { Eye, EyeOff } from "lucide-react";
import { useT } from "../../i18n/locale";
import { cn } from "../../lib/cn";

/** Floating-label text field: the label sits inside the empty field and moves up on focus or value. */
export function Field(
  props: {
    label: string;
    hint?: ReactNode;
    error?: string | null | undefined;
    /** Adds a show/hide toggle for passwords. */
    reveal?: boolean;
  } & InputHTMLAttributes<HTMLInputElement>,
) {
  const { label, hint, error, reveal, type, className, ...input } = props;
  const t = useT();
  const id = useId();
  const [shown, setShown] = useState(false);
  return (
    <div className="grid gap-1.5" data-invalid={Boolean(error)}>
      <div className="relative">
        <input
          id={id}
          type={reveal ? (shown ? "text" : "password") : type}
          aria-invalid={Boolean(error) || undefined}
          aria-describedby={error || hint ? `${id}-note` : undefined}
          placeholder=" "
          className={cn(
            "peer h-14 w-full rounded-control border border-line bg-raised px-4 pt-5 pb-1.5 text-base text-ink transition-colors duration-(--duration-fast) outline-none focus:border-focus aria-invalid:border-tone-critical",
            reveal && "pr-12",
            className,
          )}
          {...input}
        />
        <label
          htmlFor={id}
          className="pointer-events-none absolute top-1.5 left-4 origin-left text-xs text-muted transition-all duration-(--duration-fast) peer-placeholder-shown:top-4 peer-placeholder-shown:text-base peer-focus:top-1.5 peer-focus:text-xs"
        >
          {label}
        </label>
        {reveal && (
          <button
            type="button"
            aria-pressed={shown}
            aria-label={t(shown ? "form.hide" : "form.show")}
            title={t(shown ? "form.hide" : "form.show")}
            onClick={() => setShown((s) => !s)}
            className="absolute top-1/2 right-2 grid size-9 -translate-y-1/2 place-items-center rounded-pill text-muted hover:bg-ink/5 hover:text-ink [&_svg]:size-4"
          >
            {shown ? <EyeOff aria-hidden /> : <Eye aria-hidden />}
          </button>
        )}
      </div>
      {(error || hint) && (
        <p
          id={`${id}-note`}
          role={error ? "alert" : undefined}
          className={cn(
            "text-sm",
            error ? "text-tone-critical-text" : "text-muted",
          )}
        >
          {error ?? hint}
        </p>
      )}
    </div>
  );
}

/** A six-digit one-time code field. */
export function CodeField(props: {
  label: string;
  value: string;
  onChange: (v: string) => void;
  error?: string | null | undefined;
  autoFocus?: boolean | undefined;
}) {
  return (
    <Field
      label={props.label}
      value={props.value}
      error={props.error}
      autoFocus={props.autoFocus}
      className="tracking-[0.3em] tabular"
      inputMode="numeric"
      autoComplete="one-time-code"
      pattern="[0-9]{6}"
      maxLength={6}
      required
      onChange={(e) => props.onChange(e.target.value.replace(/\D/g, ""))}
    />
  );
}
