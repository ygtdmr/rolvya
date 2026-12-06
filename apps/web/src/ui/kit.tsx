import {
  useId,
  type ButtonHTMLAttributes,
  type InputHTMLAttributes,
  type KeyboardEvent as ReactKeyboardEvent,
  type ReactNode,
} from "react";

/**
 * Shared UI Elements of the panel. Every section composes these instead of
 * styling its own controls, so look, focus and motion stay consistent.
 */

/** Lucide glyph loaded as an external mask image (see `.i-*` in app.css). */
export function Icon({ name }: { name: string }) {
  return <span className={`i i-${name}`} aria-hidden="true" />;
}

export function Button(
  props: {
    variant?: "primary" | "secondary" | "ghost" | "danger";
    icon?: string;
    loading?: boolean;
  } & ButtonHTMLAttributes<HTMLButtonElement>,
) {
  const {
    variant = "secondary",
    icon,
    loading,
    children,
    disabled,
    type = "button",
    className,
    ...rest
  } = props;
  return (
    <button
      type={type}
      className={`rv-btn${className ? " " + className : ""}`}
      data-variant={variant}
      data-loading={loading || undefined}
      aria-busy={loading || undefined}
      disabled={disabled || loading}
      {...rest}
    >
      {loading ? (
        <span className="rv-spinner" aria-hidden="true" />
      ) : (
        icon && <Icon name={icon} />
      )}
      {children}
    </button>
  );
}

export function Checkbox(
  props: { label: ReactNode } & InputHTMLAttributes<HTMLInputElement>,
) {
  const { label, ...input } = props;
  return (
    <label className="rv-check">
      <input type="checkbox" {...input} />
      <span>{label}</span>
    </label>
  );
}

export function Switch(props: {
  label: string;
  checked: boolean;
  onChange: (next: boolean) => void;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      role="switch"
      className="rv-switch"
      aria-checked={props.checked}
      aria-label={props.label}
      disabled={props.disabled}
      onClick={() => props.onChange(!props.checked)}
    >
      <i />
    </button>
  );
}

/** Segmented single choice with roving arrow keys (role radiogroup). */
export function Segmented<T extends string>(props: {
  label: string;
  value: T;
  options: { value: T; label: string; icon?: string }[];
  onChange: (next: T) => void;
  disabled?: boolean;
}) {
  const onKey = (e: ReactKeyboardEvent<HTMLDivElement>) => {
    if (!["ArrowRight", "ArrowLeft", "ArrowDown", "ArrowUp"].includes(e.key))
      return;
    e.preventDefault();
    const at = props.options.findIndex((o) => o.value === props.value);
    const step = e.key === "ArrowRight" || e.key === "ArrowDown" ? 1 : -1;
    const next =
      props.options[(at + step + props.options.length) % props.options.length]!;
    props.onChange(next.value);
    requestAnimationFrame(() =>
      e.currentTarget
        ?.querySelector<HTMLElement>("[aria-checked='true']")
        ?.focus(),
    );
  };
  return (
    <div
      role="radiogroup"
      aria-label={props.label}
      className="rv-settings-options"
      data-row="true"
      onKeyDown={onKey}
    >
      {props.options.map((o) => (
        <button
          key={o.value}
          type="button"
          role="radio"
          aria-checked={props.value === o.value}
          tabIndex={props.value === o.value ? 0 : -1}
          disabled={props.disabled}
          className="rv-settings-option"
          onClick={() => props.onChange(o.value)}
        >
          {o.icon && <Icon name={o.icon} />}
          <span>{o.label}</span>
        </button>
      ))}
    </div>
  );
}

/** Tabs with a labelled panel; arrow keys move between tabs. */
export function Tabs<T extends string>(props: {
  label: string;
  value: T;
  options: { value: T; label: string }[];
  onChange: (next: T) => void;
  panelId: string;
}) {
  const onKey = (e: ReactKeyboardEvent<HTMLDivElement>) => {
    if (e.key !== "ArrowRight" && e.key !== "ArrowLeft") return;
    const at = props.options.findIndex((o) => o.value === props.value);
    const step = e.key === "ArrowRight" ? 1 : -1;
    const next =
      props.options[(at + step + props.options.length) % props.options.length]!;
    props.onChange(next.value);
    requestAnimationFrame(() =>
      document.getElementById(`${props.panelId}-tab-${next.value}`)?.focus(),
    );
  };
  return (
    <div
      role="tablist"
      aria-label={props.label}
      className="rv-tabs"
      onKeyDown={onKey}
    >
      {props.options.map((o) => (
        <button
          key={o.value}
          id={`${props.panelId}-tab-${o.value}`}
          type="button"
          role="tab"
          aria-selected={props.value === o.value}
          aria-controls={props.panelId}
          tabIndex={props.value === o.value ? 0 : -1}
          onClick={() => props.onChange(o.value)}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

/** A labelled native select, styled like the other fields. */
export function SelectField<T extends string>(props: {
  label: string;
  value: T;
  options: { value: T; label: string }[];
  onChange: (next: T) => void;
  disabled?: boolean;
}) {
  const id = useId();
  return (
    <div className="rv-form-field">
      <label htmlFor={id} className="rv-form-label">
        {props.label}
      </label>
      <div className="rv-input rv-select">
        <select
          id={id}
          value={props.value}
          disabled={props.disabled}
          onChange={(e) => props.onChange(e.target.value as T)}
        >
          {props.options.map((o) => (
            <option key={o.value} value={o.value}>
              {o.label}
            </option>
          ))}
        </select>
        <Icon name="chevron-down" />
      </div>
    </div>
  );
}

/** Inline message. `tone` picks the status colour; text carries the meaning. */
export function Notice(props: {
  tone?: "info" | "wait" | "fail" | "ok";
  icon?: string;
  title?: string;
  children?: ReactNode;
  role?: "status" | "alert";
  action?: ReactNode;
}) {
  const tone = props.tone ?? "info";
  const icon =
    props.icon ??
    {
      info: "info",
      wait: "hourglass",
      fail: "triangle-alert",
      ok: "circle-check",
    }[tone];
  return (
    <div className="rv-notice" data-tone={tone} role={props.role}>
      <Icon name={icon} />
      <div>
        {props.title && <strong>{props.title}</strong>}
        {props.children && <div>{props.children}</div>}
      </div>
      {props.action}
    </div>
  );
}

/** Centered empty or unavailable state for a whole view. */
export function EmptyState(props: {
  icon?: string;
  title: string;
  children?: ReactNode;
  action?: ReactNode;
}) {
  return (
    <div className="rv-empty">
      <span className="rv-empty-icon">
        <Icon name={props.icon ?? "circle-dashed"} />
      </span>
      <h2>{props.title}</h2>
      {props.children && <div className="rv-muted">{props.children}</div>}
      {props.action}
    </div>
  );
}

/** Content placeholder while the first snapshot loads. */
export function Skeleton({ label }: { label: string }) {
  return (
    <div className="rv-skeleton" role="status" aria-label={label}>
      <span />
      <span />
      <span />
    </div>
  );
}

/** Card with a heading row, shared by every section. */
export function Card(props: {
  icon?: string;
  title?: ReactNode;
  lead?: ReactNode;
  actions?: ReactNode;
  children?: ReactNode;
  className?: string;
  labelledBy?: string;
}) {
  return (
    <section
      className={`rv-exec-card rv-card${props.className ? " " + props.className : ""}`}
      aria-labelledby={props.labelledBy}
    >
      {(props.title || props.actions) && (
        <header className="rv-card-head">
          {props.title && (
            <h2 id={props.labelledBy}>
              {props.icon && <Icon name={props.icon} />} {props.title}
            </h2>
          )}
          {props.actions}
        </header>
      )}
      {props.lead && <p className="rv-muted rv-card-lead">{props.lead}</p>}
      {props.children}
    </section>
  );
}
