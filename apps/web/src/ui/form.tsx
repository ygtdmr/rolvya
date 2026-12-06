import {
  useId,
  useState,
  type InputHTMLAttributes,
  type ReactNode,
} from "react";
import { Icon } from "./kit";
import { useT } from "../i18n/locale";

/** One labelled text field, shared by sign-in and account screens. */
export function Field(
  props: {
    label: string;
    hint?: ReactNode;
    error?: string | null | undefined;
    /** Adds a show/hide toggle for passwords. */
    reveal?: boolean;
  } & InputHTMLAttributes<HTMLInputElement>,
) {
  const { label, hint, error, reveal, type, ...input } = props;
  const t = useT();
  const id = useId();
  const [shown, setShown] = useState(false);
  return (
    <div className="rv-form-field" data-invalid={Boolean(error)}>
      {/* Floating label: it sits inside the empty field and moves up on
          focus or once there is a value. The blank placeholder lets CSS see
          whether the field is empty. */}
      <div className="rv-input rv-float" data-reveal={reveal ?? false}>
        <input
          id={id}
          type={reveal ? (shown ? "text" : "password") : type}
          aria-invalid={Boolean(error) || undefined}
          aria-describedby={error || hint ? `${id}-note` : undefined}
          placeholder=" "
          {...input}
        />
        <label htmlFor={id}>{label}</label>
        {reveal && (
          <button
            type="button"
            className="rv-icon-button"
            aria-pressed={shown}
            aria-label={t(shown ? "form.hide" : "form.show")}
            title={t(shown ? "form.hide" : "form.show")}
            onClick={() => setShown((s) => !s)}
          >
            <Icon name={shown ? "eye-off" : "eye"} />
          </button>
        )}
      </div>
      {(error || hint) && (
        <p
          id={`${id}-note`}
          className="rv-form-note"
          role={error ? "alert" : undefined}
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
      className="rv-code-input"
      inputMode="numeric"
      autoComplete="one-time-code"
      pattern="[0-9]{6}"
      maxLength={6}
      required
      onChange={(e) => props.onChange(e.target.value.replace(/\D/g, ""))}
    />
  );
}
