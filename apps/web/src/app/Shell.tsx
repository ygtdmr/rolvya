import {
  lazy,
  Suspense,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type MouseEvent,
} from "react";
import {
  Outlet,
  useLocation,
  useNavigate,
  useParams,
  useRouteContext,
  useRouter,
} from "@tanstack/react-router";
import { SECTIONS, isId, type Availability, type Section } from "../api/model";
import { useExtras } from "./extras";
import { Segmented } from "../components/ui/segmented";
import { useFormat, useT, type MessageKey } from "../i18n/locale";
import { useProjectData } from "./useProjectData";
import { PanelProvider, type PanelValue } from "./panel";
import { sectionPath } from "./route";
import { AppShell } from "../shell/AppShell";
import { CircleDashed, Lock, RotateCcw, X } from "lucide-react";
import { Button } from "../components/ui/button";
import { EmptyState } from "../components/ui/empty-state";
import { Skeleton } from "../components/ui/skeleton";
import { cn } from "../lib/cn";
import {
  CreateProjectDialog,
  useCreatesProjects,
} from "../features/create-project";
import { LinkProvider, type AppLinkProps } from "../components/ui/link";
// Only a project without an active plan needs this screen. Loading it on demand
// keeps the plan graph (React Flow) out of the first download.
const PlanActivation = lazy(() =>
  import("../features/plan-activation").then((m) => ({
    default: m.PlanActivation,
  })),
);
// Only a project restored from a backup needs this decision.
const RepositoryConsent = lazy(() =>
  import("../features/repository-consent").then((m) => ({
    default: m.RepositoryConsent,
  })),
);

// Only a controller with a model account shows this decision.
const ModelAccess = lazy(() =>
  import("../features/model-access").then((m) => ({
    default: m.ModelAccess,
  })),
);

const RestoreRelease = lazy(() =>
  import("../features/restore-release").then((m) => ({
    default: m.RestoreRelease,
  })),
);
const plainClick = (e: MouseEvent<HTMLAnchorElement>) =>
  !e.defaultPrevented &&
  e.button === 0 &&
  !e.ctrlKey &&
  !e.metaKey &&
  !e.shiftKey &&
  !e.altKey;

/** Client-side navigation for shared Elements (`AppLink`). */
function RouterLink({ to, onClick, target, ...rest }: AppLinkProps) {
  const router = useRouter();
  return (
    <a
      href={to}
      target={target}
      {...rest}
      onClick={(e) => {
        onClick?.(e);
        if (!plainClick(e) || target) return;
        e.preventDefault();
        void router.navigate({ href: to });
      }}
    />
  );
}

/**
 * Transitional panel shell on the router (Task 6). Task 7 replaces the chrome
 * with the v3 sidebar; the data flow and route handling stay.
 */
export function Shell() {
  const t = useT();
  const router = useRouter();
  const navigate = useNavigate();
  const { source } = useRouteContext({ from: "__root__" });
  const pathname = useLocation({ select: (l) => l.pathname });
  const params = useParams({ strict: false });
  const standalone =
    pathname.startsWith("/account/") || pathname === "/settings/workspace";
  const segment = pathname.split("/")[3] as Section | undefined;
  const section: Section | null =
    segment && SECTIONS.includes(segment) ? segment : null;

  // Account and settings pages keep the last project in scope, so returning
  // is instant.
  const lastProject = useRef<string | null>(null);
  const routeProject =
    params.project && isId(params.project) ? params.project : null;
  if (routeProject) lastProject.current = routeProject;
  const requested = standalone ? lastProject.current : routeProject;

  const data = useProjectData(source, requested, (project) => {
    if (router.state.location.pathname === "/")
      void router.navigate({
        href: sectionPath("projects", project),
        replace: true,
      });
  });
  const { snapshot, availability, loading, projects } = data;
  const project = requested ?? snapshot?.project.id ?? null;

  // Stays after the release, so its confirmation outlives the refreshed snapshot.
  const heldProject = useRef<string | null>(null);
  if (snapshot?.recoveryRequired || snapshot?.finance?.recoveryRequired)
    heldProject.current = snapshot.project.id;
  const restoreScope =
    data.planScope ??
    (snapshot && heldProject.current === snapshot.project.id
      ? snapshot.project.id
      : null);

  const repositoryScope =
    data.planScope ??
    (snapshot && section === "connections" ? snapshot.project.id : null);

  const go = useCallback(
    (to: Section, task: string | null = null) => {
      if (!project) return void navigate({ to: "/" });
      void navigate({ href: sectionPath(to, project, task) });
    },
    [navigate, project],
  );
  const selectTask = useCallback(
    (task: string | null) =>
      void navigate({
        to: ".",
        search: ((prev: Record<string, unknown>) => ({
          ...prev,
          task: task ?? undefined,
        })) as never,
        replace: true,
        // Selecting a task must keep the reader's place on the page.
        resetScroll: false,
      }),
    [navigate],
  );
  const panel = useMemo<PanelValue>(
    () => ({ data, project, go, selectTask }),
    [data, project, go, selectTask],
  );

  useEffect(() => {
    document
      .querySelector<HTMLElement>("[data-page-heading]")
      ?.focus({ preventScroll: true });
  }, [section, standalone]);

  return (
    <LinkProvider value={RouterLink}>
      <PanelProvider value={panel}>
        <AppShell
          section={section}
          standalone={standalone}
          onProject={(id) =>
            void navigate({ href: sectionPath(section ?? "projects", id) })
          }
          onAccount={() =>
            void navigate({ to: "/account/$tab", params: { tab: "profile" } })
          }
        >
          {__DEMO__ && !standalone && <DemoBanner data={data} />}
          <StatusBar
            state={availability}
            asOf={snapshot?.asOf ?? null}
            recovery={
              !!(
                snapshot?.recoveryRequired ||
                snapshot?.finance?.recoveryRequired
              )
            }
            onRefresh={data.refresh}
          />
          {/* A project without an active plan has no snapshot that could say it. */}
          {!standalone && restoreScope && (
            <Suspense fallback={null}>
              <RestoreRelease
                key={restoreScope}
                project={restoreScope}
                onReleased={data.refresh}
              />
            </Suspense>
          )}
          {/* A project without an active plan has no Connections section yet. */}
          {!standalone && repositoryScope && (
            <Suspense fallback={null}>
              <RepositoryConsent
                key={repositoryScope}
                project={repositoryScope}
                onCommitted={data.refresh}
              />
            </Suspense>
          )}
          {!standalone && repositoryScope && (
            <Suspense fallback={null}>
              <ModelAccess key={repositoryScope} project={repositoryScope} />
            </Suspense>
          )}
          <div className="min-w-0">
            {standalone ? (
              <Outlet />
            ) : loading ? (
              <main>
                <Skeleton label={t("shell.loading")} />
              </main>
            ) : !snapshot && data.planScope ? (
              <Suspense
                fallback={
                  <main>
                    <Skeleton label={t("shell.loading")} />
                  </main>
                }
              >
                <PlanActivation
                  key={data.planScope}
                  project={data.planScope}
                  name={
                    projects.find((p) => p.id === data.planScope)?.name ??
                    data.planScope
                  }
                  onActivated={data.refresh}
                />
              </Suspense>
            ) : !snapshot ? (
              <main>
                <NoSnapshot
                  availability={availability}
                  noProjects={data.noProjects}
                  onChoose={() => void navigate({ to: "/", replace: true })}
                  onRetry={data.refresh}
                  onCreated={(id) =>
                    void navigate({ href: sectionPath("projects", id) })
                  }
                />
              </main>
            ) : (
              <Outlet />
            )}
          </div>
          {data.toast && (
            <div
              data-ui="toast"
              className="fixed right-4 bottom-4 z-50 flex items-center gap-3 rounded-pill bg-ink py-2 ps-5 pe-2 text-sm text-page shadow-raised animate-[panel-toast-in_var(--duration-slow)_var(--ease-standard)]"
            >
              <span role="status">
                {t(`toast.${data.toast}` as MessageKey)}
              </span>
              <button
                type="button"
                aria-label={t("toast.dismiss")}
                onClick={() => data.setToast("")}
                className="grid size-8 place-items-center rounded-pill hover:bg-page/15"
              >
                <X aria-hidden className="size-4" />
              </button>
            </div>
          )}
        </AppShell>
      </PanelProvider>
    </LinkProvider>
  );
}

function DemoBanner({ data }: { data: PanelValue["data"] }) {
  const t = useT();
  const x = useExtras();
  if (!x) return null;
  const speed = x.speed();
  return (
    <div
      data-ui="demo-banner"
      className="motion-rise mb-4 flex flex-wrap items-center justify-between gap-3 rounded-card border border-line bg-card px-5 py-3 text-sm"
    >
      <span className="flex min-w-0 items-center gap-2.5">
        <span
          aria-hidden
          className={cn(
            "size-2 shrink-0 rounded-full",
            speed === 0
              ? "bg-tone-neutral"
              : "motion-pulse bg-tone-ok text-tone-ok",
          )}
        />
        <span>
          <strong className="font-medium">{t("demo.title")}</strong>{" "}
          <span className="text-muted">{t("demo.live")}</span>
        </span>
      </span>
      <div className="flex flex-wrap items-center gap-2">
        <Segmented
          label={t("demo.speed")}
          value={String(speed)}
          onChange={(v) => x.setSpeed(Number(v) as 0 | 1 | 4 | 16)}
          options={[
            { value: "0", label: t("demo.pause") },
            { value: "1", label: "1×" },
            { value: "4", label: "4×" },
            { value: "16", label: "16×" },
          ]}
        />
        <Button
          variant="ghost"
          size="sm"
          onClick={() => {
            x.reset();
            data.refresh();
            data.setToast("demoReset");
          }}
        >
          <RotateCcw aria-hidden className="size-4" />
          {t("demo.reset")}
        </Button>
      </div>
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
  onCreated: (project: string) => void;
}) {
  const t = useT();
  const creates = useCreatesProjects();
  const [creating, setCreating] = useState(false);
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
  if (kind === "noProjects" && creates)
    return (
      <>
        <EmptyState
          icon={CircleDashed}
          title={t("shell.empty.noProjects")}
          action={
            <Button variant="primary" onClick={() => setCreating(true)}>
              {t("x.np.open")}
            </Button>
          }
        >
          {t("np.first")}
        </EmptyState>
        <CreateProjectDialog
          open={creating}
          onOpenChange={setCreating}
          onCreated={props.onCreated}
        />
      </>
    );
  return (
    <EmptyState
      icon={kind === "forbidden" ? Lock : CircleDashed}
      title={t(`shell.empty.${kind}` as MessageKey)}
      action={
        kind === "forbidden" ? (
          <Button variant="secondary" onClick={props.onChoose}>
            {t("shell.chooseProject")}
          </Button>
        ) : (
          <Button variant="secondary" onClick={props.onRetry}>
            <RotateCcw aria-hidden className="size-4" />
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
      className={cn(
        quiet
          ? "sr-only"
          : "mb-4 flex flex-wrap items-center gap-3 rounded-card border border-line bg-surface px-5 py-2.5 text-sm",
      )}
      data-state={props.state}
      data-ui="connectivity-banner"
    >
      <span role="status">
        <span
          aria-hidden
          className={cn(
            "me-2 inline-block size-2 rounded-full",
            props.state === "live" ? "bg-tone-ok" : "bg-tone-risk",
          )}
        />
        {/* A restored database is never "current": say only what blocks. */}
        {props.recovery && props.state === "live"
          ? t("status.bar.recovery")
          : t(`status.bar.${props.state}` as MessageKey)}
        {props.recovery &&
          props.state !== "live" &&
          ` ${t("status.bar.recovery")}`}
      </span>
      {!quiet && props.asOf && (
        <small className="text-muted">
          {t("status.bar.asOf", { at: f.time(props.asOf) })}
        </small>
      )}
      {!quiet && (
        <Button variant="ghost" size="sm" onClick={props.onRefresh}>
          <RotateCcw aria-hidden className="size-4" />
          {t("status.bar.refresh")}
        </Button>
      )}
    </div>
  );
}
