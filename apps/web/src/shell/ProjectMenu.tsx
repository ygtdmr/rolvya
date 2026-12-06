import { useCallback, useId, useRef, useState } from "react";
import type { Snapshot } from "../api/model";
import { useFormat, useT, type MessageKey } from "../i18n/locale";
import { Icon } from "../ui/kit";
import { useDismiss } from "../ui/popover";

/**
 * The project title opens this summary: repository, your role, the active
 * plan and the budget headroom. Every value comes from the snapshot.
 */
export function ProjectMenu(props: {
  snapshot: Snapshot;
  onCosts: () => void;
}) {
  const t = useT();
  const f = useFormat();
  const { snapshot } = props;
  const { project, plan, finance } = snapshot;
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const id = useId();
  const close = useCallback(() => setOpen(false), []);
  useDismiss(open, close, trigger, panel, "button");
  const fp = plan.fingerprint;
  return (
    <div className="rv-pm">
      <h1 data-page-heading tabIndex={-1}>
        <button
          ref={trigger}
          className="rv-pm-trigger"
          aria-expanded={open}
          aria-controls={id}
          aria-haspopup="dialog"
          onClick={() => setOpen((o) => !o)}
        >
          {project.name}
          <Icon name="chevron-down" />
        </button>
      </h1>
      {open && (
        <div
          ref={panel}
          id={id}
          className="rv-pm-panel"
          role="dialog"
          aria-label={project.name}
        >
          <div className="rv-pm-head">
            <strong>{project.name}</strong>
            <span>
              <Icon name="git-branch" />{" "}
              <code>{project.repository ?? t("pm.noRepository")}</code>
              <span className="rv-ws-role" data-role={snapshot.role}>
                {t(`ws.role.${snapshot.role}` as MessageKey)}
              </span>
            </span>
          </div>

          <section className="rv-pm-block">
            <h3>{t("pm.plan")}</h3>
            <div className="rv-pm-plan">
              <span className="rv-pm-version" data-active="true">
                v{plan.version}
              </span>
              <span>
                <strong>
                  {t(plan.complete ? "pm.active" : "pm.incomplete")}
                </strong>
                <small>
                  <code>{plan.id}</code> ·{" "}
                  <code title={fp}>
                    {fp.slice(0, 8)}…{fp.slice(-4)}
                  </code>
                </small>
              </span>
            </div>
            <p className="rv-pm-note">
              <Icon name="lock" /> {t("pm.immutable")}
            </p>
          </section>

          <section className="rv-pm-block">
            <h3>{t("pm.budget")}</h3>
            {finance && snapshot.capabilities.finance ? (
              <button
                className="rv-pm-row"
                onClick={() => {
                  close();
                  props.onCosts();
                }}
              >
                <span>
                  <strong>
                    {finance.available === null
                      ? t("pm.headroomUnknown")
                      : `${f.money(finance.available, finance.currency)} ${t("pm.headroom")}`}
                  </strong>
                  <small>
                    {t("pm.ceiling", {
                      v: f.money(finance.ceiling, finance.currency),
                    })}
                  </small>
                </span>
                <Icon name="arrow-right" />
              </button>
            ) : (
              <p className="rv-pm-note">
                <Icon name="eye-off" /> {t("pm.budgetHidden")}
              </p>
            )}
          </section>

          <section className="rv-pm-block">
            <h3>{t("pm.members")}</h3>
            <p className="rv-pm-note">
              <Icon name="users" /> {t("pm.membersUnavailable")}
            </p>
          </section>

          <button
            className="rv-pm-row rv-pm-switch"
            onClick={() => {
              close();
              // Hand over to the top-bar switcher, the one place to change project.
              document
                .querySelector<HTMLButtonElement>(".rv-ws-trigger")
                ?.click();
            }}
          >
            <Icon name="chevrons-up-down" /> {t("pm.switch")}
          </button>
        </div>
      )}
    </div>
  );
}
