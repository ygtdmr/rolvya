import {
  useCallback,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { flushSync } from "react-dom";
import { transitionView } from "../platform/motion";
import type { Availability, Section } from "../api/model";
import { controllerSource } from "../api/client";
import { advanceDemo, demoSource } from "../testing/demo";
import { registerShell, type ShellUpdate } from "../platform/pwa";
import {
  direction,
  htmlLang,
  LocaleProvider,
  useFormat,
  useT,
  type MessageKey,
} from "../i18n/locale";
import {
  loadPreferences,
  savePreferences,
  type Preferences,
} from "./preferences";
import { parseRoute, routeHash, type Route } from "./route";
import { useProjectData } from "./useProjectData";
import { SessionGate } from "../shell/SignIn";
import { SettingsMenu } from "../shell/Settings";
import { WorkspaceSwitcher } from "../shell/Workspace";
import { AccountMenu, AccountPage } from "../shell/Account";
import { ProjectsSection } from "../sections/Projects";
import { ExecutionSection } from "../sections/Execution";
import { CostsSection } from "../sections/Costs";
import { ConnectionsSection } from "../sections/Connections";
import { ResultsSection } from "../sections/Results";
import { PlanActivation } from "../features/plan-activation";
import { Button, EmptyState, Icon, Skeleton } from "../ui/kit";
// The approved mark, hand-converted to SVG (assets/brand), served as separate
// files. Light theme: original colours; dark theme: the reversed mark.
import lockupUrl from "../../../../assets/brand/rolvya-lockup.svg?url";
import lockupReversedUrl from "../../../../assets/brand/rolvya-lockup-reversed.svg?url";

const source = __DEMO__ ? demoSource : controllerSource;
const NAV: { id: Section; key: MessageKey; icon: string }[] = [
  { id: "projects", key: "nav.projects", icon: "workflow" },
  { id: "execution", key: "nav.execution", icon: "network" },
  { id: "costs-approvals", key: "nav.costs", icon: "lock" },
  { id: "connections", key: "nav.connections", icon: "git-fork" },
  { id: "results-activity", key: "nav.results", icon: "list-tree" },
];
const subscribeRoute = (callback: () => void) => {
  window.addEventListener("hashchange", callback);
  return () => window.removeEventListener("hashchange", callback);
};

export function App() {
  const [prefs, setPrefs] = useState(loadPreferences);
  const [update, setUpdate] = useState<ShellUpdate | null>(null);
  useEffect(() => registerShell(setUpdate), []);
  useEffect(() => {
    savePreferences(prefs);
    const root = document.documentElement;
    const dark = matchMedia("(prefers-color-scheme: dark)");
    const theme = () =>
      (root.dataset.theme =
        prefs.theme === "system"
          ? dark.matches
            ? "dark"
            : "light"
          : prefs.theme);
    theme();
    dark.addEventListener("change", theme);
    root.dataset.motion = prefs.motion;
    root.lang = htmlLang(prefs.locale);
    root.dir = direction(prefs.locale);
    return () => dark.removeEventListener("change", theme);
  }, [prefs]);
  return (
    <LocaleProvider locale={prefs.locale}>
      {update?.available && <UpdateBanner apply={update.apply} />}
      {__DEMO__ ? (
        <Panel preferences={prefs} setPreferences={setPrefs} />
      ) : (
        <SessionGate preferences={prefs} setPreferences={setPrefs}>
          <Panel preferences={prefs} setPreferences={setPrefs} />
        </SessionGate>
      )}
    </LocaleProvider>
  );
}

function UpdateBanner({ apply }: { apply: () => void }) {
  const t = useT();
  return (
    <div className="rv-update" role="status">
      {t("shell.update")}{" "}
      <Button variant="primary" onClick={apply}>
        {t("shell.reload")}
      </Button>
    </div>
  );
}

function Panel({
  preferences,
  setPreferences,
}: {
  preferences: Preferences;
  setPreferences: (p: Preferences) => void;
}) {
  const t = useT();
  const hash = useSyncExternalStore(subscribeRoute, () => location.hash);
  const route = parseRoute(hash);
  // The account page keeps the last project in scope, so returning is instant.
  const lastProject = useRef<string | null>(null);
  if (route.project) lastProject.current = route.project;
  const requested = route.account ? lastProject.current : route.project;

  const navigate = useCallback((next: Route, replace = false) => {
    const target = routeHash(next);
    if (replace) {
      history.replaceState(null, "", target);
      window.dispatchEvent(new HashChangeEvent("hashchange"));
      return;
    }
    const apply = () =>
      flushSync(() => {
        history.pushState(null, "", target);
        window.dispatchEvent(new HashChangeEvent("hashchange"));
      });
    const now = parseRoute(location.hash);
    if (now.section !== next.section || !!now.account !== !!next.account)
      transitionView(apply);
    else apply();
  }, []);

  const data = useProjectData(source, requested, (project) => {
    const now = parseRoute(location.hash);
    if (!now.account && !now.project) navigate({ ...now, project }, true);
  });
  const { snapshot, availability, loading, projects } = data;
  const project = requested ?? snapshot?.project.id ?? null;

  useEffect(() => {
    document
      .querySelector<HTMLElement>("[data-page-heading]")
      ?.focus({ preventScroll: true });
  }, [route.section, route.account]);

  const go = (section: Section, task: string | null = null) =>
    navigate({ section, project, task, account: null });
  const selectTask = (id: string | null) =>
    navigate({ ...route, project, task: id }, true);

  return (
    <div className="rv-app">
      <a
        className="rv-skip"
        href="#main"
        onClick={(e) => {
          e.preventDefault();
          document.getElementById("main")?.focus();
        }}
      >
        {t("shell.skip")}
      </a>
      <header className="rv-top">
        <a
          className="rv-wordmark"
          href={routeHash({ section: "projects", project, task: null })}
          onClick={(e) => {
            e.preventDefault();
            go("projects");
          }}
        >
          {/* The same horizontal lockup as sign-in (Owner decision 2026-12-07). */}
          <img
            className="rv-mark rv-mark-light"
            src={lockupUrl}
            alt="Rolvya"
            width={94}
            height={28}
          />
          <img
            className="rv-mark rv-mark-dark"
            src={lockupReversedUrl}
            alt="Rolvya"
            width={94}
            height={28}
          />
        </a>
        <WorkspaceSwitcher
          projects={projects}
          current={project}
          onProject={(id) =>
            navigate({
              section: route.section,
              project: id,
              task: null,
              account: null,
            })
          }
        />
        <nav aria-label={t("nav.sections")}>
          {NAV.map((s) => (
            <a
              key={s.id}
              href={routeHash({ section: s.id, project, task: null })}
              aria-current={
                !route.account && route.section === s.id ? "page" : undefined
              }
              onClick={(e) => {
                if (
                  !e.ctrlKey &&
                  !e.metaKey &&
                  !e.shiftKey &&
                  !e.altKey &&
                  e.button === 0
                ) {
                  e.preventDefault();
                  go(s.id);
                }
              }}
            >
              <Icon name={s.icon} />
              <span>{t(s.key)}</span>
            </a>
          ))}
        </nav>
        <div className="rv-top-tools">
          {__DEMO__ && <span className="rv-demo">{t("demo.badge")}</span>}
          <SettingsMenu
            preferences={preferences}
            setPreferences={setPreferences}
          />
          <AccountMenu
            onNavigate={(tab) =>
              navigate({
                section: route.section,
                project,
                task: null,
                account: tab,
              })
            }
          />
        </div>
      </header>
      {__DEMO__ && !route.account && (
        <div className="rv-demo-banner" data-ui="demo-banner">
          <span>
            <strong>{t("demo.title")}</strong> {t("demo.body")}
          </span>
          <div>
            <Button
              variant="ghost"
              icon="rotate-ccw"
              onClick={() => {
                data.refresh();
                data.setToast("demoReset");
              }}
            >
              {t("demo.reset")}
            </Button>
            <Button
              icon="arrow-right"
              disabled={
                !snapshot ||
                snapshot.tasks.find((x) => x.id === "B")?.status === "verified"
              }
              onClick={() => {
                if (snapshot) {
                  data.setSnapshot(advanceDemo(snapshot));
                  data.setToast("demoAdvanced");
                }
              }}
            >
              {t("demo.advance")}
            </Button>
          </div>
        </div>
      )}
      <StatusBar
        state={availability}
        asOf={snapshot?.asOf ?? null}
        recovery={
          !!(snapshot?.recoveryRequired || snapshot?.finance?.recoveryRequired)
        }
        onRefresh={data.refresh}
      />
      <div id="main" className="rv-content" tabIndex={-1}>
        {route.account ? (
          <AccountPage
            tab={route.account}
            onTab={(tab) => navigate({ ...route, account: tab }, true)}
            preferences={preferences}
            setPreferences={setPreferences}
          />
        ) : loading ? (
          <main className="rv-costs">
            <Skeleton label={t("shell.loading")} />
          </main>
        ) : !snapshot && data.planScope ? (
          <PlanActivation
            key={data.planScope}
            project={data.planScope}
            name={
              projects.find((p) => p.id === data.planScope)?.name ??
              data.planScope
            }
            onActivated={data.refresh}
          />
        ) : !snapshot ? (
          <main className="rv-costs">
            <NoSnapshot
              availability={availability}
              noProjects={data.noProjects}
              onChoose={() =>
                navigate(
                  { section: "projects", project: null, task: null },
                  true,
                )
              }
              onRetry={data.refresh}
            />
          </main>
        ) : route.section === "projects" ? (
          <ProjectsSection
            key={snapshot.project.id}
            snapshot={snapshot}
            selected={route.task}
            onSelect={selectTask}
            onOpenExecution={(id) => go("execution", id)}
            onCosts={() => go("costs-approvals")}
          />
        ) : route.section === "execution" ? (
          <ExecutionSection
            snapshot={snapshot}
            task={route.task}
            onTask={(id) => selectTask(id)}
            onNavigate={(s) =>
              go(s === "costs" ? "costs-approvals" : "projects")
            }
          />
        ) : route.section === "costs-approvals" ? (
          <CostsSection
            key={snapshot.project.id}
            snapshot={snapshot}
            active={availability === "live"}
            onRefresh={data.refresh}
            onNavigate={(_, task) => go("execution", task ?? null)}
            paging={data.paging}
            onLoadOlder={(cursor) => void data.loadPage("approvals", cursor)}
          />
        ) : route.section === "connections" ? (
          <ConnectionsSection
            key={snapshot.project.id}
            snapshot={snapshot}
            onNavigate={(_, task) => go("execution", task ?? null)}
            paging={data.paging}
            onLoadOlder={(resource, cursor) =>
              void data.loadPage(resource, cursor)
            }
          />
        ) : (
          <ResultsSection
            key={snapshot.project.id}
            snapshot={snapshot}
            task={route.task}
            onTask={selectTask}
            onNavigate={(_, task) => go("execution", task ?? null)}
            paging={{
              busy: data.paging,
              load: (resource, cursor) => void data.loadPage(resource, cursor),
            }}
          />
        )}
      </div>
      {data.toast && (
        <div className="rv-toast" data-ui="toast">
          <span role="status">{t(`toast.${data.toast}` as MessageKey)}</span>
          <button
            className="rv-icon-button"
            aria-label={t("toast.dismiss")}
            onClick={() => data.setToast("")}
          >
            <Icon name="x" />
          </button>
        </div>
      )}
    </div>
  );
}

/**
 * Why no project is shown. An account whose project list is empty gets the
 * "no project yet" guidance instead of a generic unavailable notice.
 */
function NoSnapshot(props: {
  availability: Availability;
  noProjects: boolean;
  onChoose: () => void;
  onRetry: () => void;
}) {
  const t = useT();
  const kind =
    props.availability === "unauthorized"
      ? "unauthorized"
      : props.availability === "offline"
        ? "offline"
        : props.availability === "forbidden"
          ? "forbidden"
          : props.noProjects
            ? "noProjects"
            : "unavailable";
  return (
    <EmptyState
      icon={kind === "forbidden" ? "lock" : "circle-dashed"}
      title={t(`shell.empty.${kind}` as MessageKey)}
      action={
        kind === "forbidden" ? (
          <Button onClick={props.onChoose}>{t("shell.chooseProject")}</Button>
        ) : (
          <Button icon="rotate-ccw" onClick={props.onRetry}>
            {t("shell.retry")}
          </Button>
        )
      }
    >
      {t(
        `shell.empty.${kind === "offline" ? "unavailable" : kind}.d` as MessageKey,
      )}
    </EmptyState>
  );
}

/**
 * One quiet line under the top bar. While the snapshot is live it stays in the
 * document for assistive technology (and state observers) but takes no space.
 */
function StatusBar(props: {
  state: Availability;
  asOf: string | null;
  recovery: boolean;
  onRefresh: () => void;
}) {
  const t = useT();
  const f = useFormat();
  const quiet = props.state === "live" && !props.recovery;
  return (
    <div
      className={quiet ? "rv-statusbar rv-sr" : "rv-statusbar"}
      data-state={props.state}
      data-ui="connectivity-banner"
    >
      <span role="status">
        <span className="rv-sm-dot" aria-hidden="true" />
        {/* A restored database is never "current": say only what blocks. */}
        {props.recovery && props.state === "live"
          ? t("status.bar.recovery")
          : t(`status.bar.${props.state}` as MessageKey)}
        {props.recovery &&
          props.state !== "live" &&
          ` ${t("status.bar.recovery")}`}
      </span>
      {!quiet && props.asOf && (
        <small className="rv-muted">
          {t("status.bar.asOf", { at: f.time(props.asOf) })}
        </small>
      )}
      {!quiet && (
        <Button variant="ghost" icon="rotate-ccw" onClick={props.onRefresh}>
          {t("status.bar.refresh")}
        </Button>
      )}
    </div>
  );
}
