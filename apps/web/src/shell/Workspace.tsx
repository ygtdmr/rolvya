import {
  useCallback,
  useId,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
} from "react";
import type { ProjectSummary } from "../api/model";
import { useT } from "../i18n/locale";
import { Icon } from "../ui/kit";
import { useDismiss } from "../ui/popover";

/** Arrow keys move between the buttons of one list. */
function moveFocus(e: ReactKeyboardEvent<HTMLElement>) {
  if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
  e.preventDefault();
  const items = [...e.currentTarget.querySelectorAll<HTMLElement>("button")];
  const at = items.indexOf(document.activeElement as HTMLElement);
  const step = e.key === "ArrowDown" ? 1 : -1;
  items[(at + step + items.length) % items.length]?.focus();
}

function initials(name: string) {
  return (
    name
      .split(/[\s/]+/)
      .filter(Boolean)
      .map((w) => w[0]!.toUpperCase())
      .slice(0, 2)
      .join("") || "?"
  );
}

/**
 * Project switcher in the top bar. It lists only the projects the controller
 * says you are a member of; access is granted per project. Organizations are
 * a proposed grouping and are not provided by this controller yet.
 */
export function WorkspaceSwitcher(props: {
  projects: ProjectSummary[];
  current: string | null;
  onProject: (id: string) => void;
}) {
  const t = useT();
  const current = props.projects.find((p) => p.id === props.current);
  const [open, setOpen] = useState(false);
  const [query, setQuery] = useState("");
  const trigger = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const id = useId();
  const close = useCallback(() => setOpen(false), []);
  useDismiss(open, close, trigger, panel, "input");
  const q = query.trim().toLowerCase();
  const rows = useMemo(
    () =>
      props.projects.filter(
        (p) =>
          !q ||
          p.name.toLowerCase().includes(q) ||
          p.detail.toLowerCase().includes(q) ||
          p.id.toLowerCase().includes(q),
      ),
    [q, props.projects],
  );
  const label = current?.name ?? t("ws.choose");
  return (
    <div className="rv-ws">
      <button
        ref={trigger}
        className="rv-ws-trigger"
        aria-expanded={open}
        aria-controls={id}
        aria-haspopup="dialog"
        aria-label={`${t("ws.switch")}: ${label}`}
        disabled={props.projects.length === 0}
        onClick={() => {
          if (!open) setQuery("");
          setOpen(!open);
        }}
      >
        <span className="rv-ws-avatar" data-kind="goal" aria-hidden="true">
          {current ? initials(current.name) : <Icon name="folder" />}
        </span>
        <span className="rv-ws-names">
          <small>{t("ws.project")}</small>
          <strong>{label}</strong>
        </span>
        <Icon name="chevrons-up-down" />
      </button>
      {open && (
        <div
          ref={panel}
          id={id}
          className="rv-ws-panel"
          role="dialog"
          aria-label={t("ws.switch")}
        >
          <div className="rv-ws-search">
            <Icon name="search" />
            <input
              type="search"
              value={query}
              placeholder={t("ws.find")}
              aria-label={t("ws.find")}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "ArrowDown") {
                  e.preventDefault();
                  panel.current
                    ?.querySelector<HTMLElement>(".rv-ws-projects button")
                    ?.focus();
                }
              }}
            />
          </div>
          <div className="rv-ws-cols" data-searching="true">
            <section
              className="rv-ws-projects"
              aria-labelledby={`${id}-projects`}
            >
              <h3 id={`${id}-projects`}>
                {q ? t("ws.results") : t("ws.yours")}{" "}
                <small>{rows.length}</small>
              </h3>
              {rows.length === 0 ? (
                <p className="rv-muted rv-ws-empty">{t("ws.none")}</p>
              ) : (
                <ul onKeyDown={moveFocus}>
                  {rows.map((p) => (
                    <li key={p.id}>
                      <button
                        className="rv-ws-project"
                        aria-current={
                          p.id === props.current ? "true" : undefined
                        }
                        onClick={() => {
                          props.onProject(p.id);
                          setOpen(false);
                          trigger.current?.focus();
                        }}
                      >
                        <span
                          className="rv-ws-avatar"
                          data-kind="goal"
                          aria-hidden="true"
                        >
                          {initials(p.name)}
                        </span>
                        <span className="rv-ws-project-text">
                          <strong>{p.name}</strong>
                          <small>{p.detail || <code>{p.id}</code>}</small>
                        </span>
                        {p.id === props.current && <Icon name="check" />}
                      </button>
                    </li>
                  ))}
                </ul>
              )}
            </section>
          </div>
          <p className="rv-settings-note">
            <Icon name="lock-keyhole" /> {t("ws.note")}
          </p>
        </div>
      )}
    </div>
  );
}
