import type { ComponentType } from "react";
import {
  createBrowserHistory,
  createRootRouteWithContext,
  createRoute,
  createRouter,
  lazyRouteComponent,
  notFound,
  redirect,
  type ErrorComponentProps,
  type RouterHistory,
} from "@tanstack/react-router";
import * as z from "zod/mini";
import { isId, type Activity, type ReadSource } from "./api/model";
import { legacyHashTarget } from "./app/route";
import { Shell } from "./app/Shell";
import { useT } from "./i18n/locale";
import { Button } from "./components/ui/button";
import { EmptyState } from "./components/ui/empty-state";
import { Notice } from "./components/ui/notice";
import { AppLink } from "./components/ui/link";

type Loader = () => Promise<{ default: ComponentType }>;
export interface SectionLoaders {
  projects: Loader;
  execution: Loader;
  costs: Loader;
  connections: Loader;
  results: Loader;
  account: Loader;
  workspace: Loader;
}
const defaultLoaders: SectionLoaders = {
  projects: () => import("./sections/routes/projects"),
  execution: () => import("./sections/routes/execution"),
  costs: () => import("./sections/routes/costs"),
  connections: () => import("./sections/routes/connections"),
  results: () => import("./sections/routes/results"),
  account: () => import("./sections/routes/account"),
  workspace: () => import("./sections/routes/workspace"),
};

const ACCOUNT_TABS = ["profile", "security", "sessions", "display"] as const;
const ACTIVITY_KINDS = [
  "execution",
  "verification",
  "financial",
  "security",
  "publication",
] as const satisfies readonly Activity["kind"][];

/** A task id, or nothing: anything else in the URL is dropped. */
const optional = <T extends z.ZodMiniType>(schema: T) =>
  z.catch(z.optional(schema), undefined);
const taskId = optional(z.string().check(z.refine(isId)));
const projectsSearch = z.object({
  tab: optional(z.enum(["overview", "plan"])),
  task: taskId,
});
const taskSearch = z.object({ task: taskId });
const resultsSearch = z.object({
  task: taskId,
  kind: optional(z.enum(ACTIVITY_KINDS)),
});
/**
 * Validated search. A rejected value becomes `undefined`, which also hides the
 * raw value TanStack would otherwise pass through from the URL.
 */
const clean =
  <T extends z.ZodMiniType>(schema: T) =>
  (raw: Record<string, unknown>): z.infer<T> =>
    schema.parse(raw);

/** Plain `?a=b` search strings; values are always strings, never JSON. */
const parseSearch = (search: string) =>
  Object.fromEntries(new URLSearchParams(search));
const stringifySearch = (search: Record<string, unknown>) => {
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(search))
    if (value !== undefined && value !== null) params.set(key, String(value));
  const text = params.toString();
  return text ? `?${text}` : "";
};

/** A dynamic import that failed because its chunk is gone or unreachable. */
export function isChunkError(error: unknown): boolean {
  return (
    error instanceof Error &&
    /dynamically imported module|Importing a module script failed|module script/i.test(
      error.message,
    )
  );
}

function RouteError({ error, reset }: ErrorComponentProps) {
  const t = useT();
  if (isChunkError(error))
    return (
      <Notice
        tone="wait"
        role="alert"
        title={t("chunk.title")}
        action={
          <Button variant="primary" onClick={() => location.reload()}>
            {t("chunk.reload")}
          </Button>
        }
      >
        {t("chunk.body")}
      </Notice>
    );
  return (
    <Notice
      tone="fail"
      role="alert"
      title={t("err.title")}
      action={<Button onClick={reset}>{t("shell.retry")}</Button>}
    >
      {t("err.body")}
    </Notice>
  );
}

function NotFound() {
  const t = useT();
  return (
    <EmptyState
      title={t("nf.title")}
      action={
        <AppLink to="/" className="text-sm font-medium underline">
          {t("nf.home")}
        </AppLink>
      }
    >
      {t("nf.body")}
    </EmptyState>
  );
}

export interface RouterContext {
  source: ReadSource;
}

export function createAppRouter(
  source: ReadSource,
  options: {
    history?: RouterHistory;
    sections?: Partial<SectionLoaders> | undefined;
  } = {},
) {
  const load = { ...defaultLoaders, ...options.sections };
  const rootRoute = createRootRouteWithContext<RouterContext>()({
    component: Shell,
    notFoundComponent: NotFound,
    errorComponent: RouteError,
  });
  const indexRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/",
    component: () => null,
  });
  const projectRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "p/$project",
    beforeLoad: ({ params }) => {
      if (!isId(params.project)) throw notFound();
    },
  });
  const projectIndex = createRoute({
    getParentRoute: () => projectRoute,
    path: "/",
    beforeLoad: ({ params }) => {
      throw redirect({
        to: "/p/$project/projects",
        params,
        replace: true,
      });
    },
  });
  const projectsRoute = createRoute({
    getParentRoute: () => projectRoute,
    path: "projects",
    validateSearch: clean(projectsSearch),
    component: lazyRouteComponent(load.projects),
  });
  const executionRoute = createRoute({
    getParentRoute: () => projectRoute,
    path: "execution",
    validateSearch: clean(taskSearch),
    component: lazyRouteComponent(load.execution),
  });
  const costsRoute = createRoute({
    getParentRoute: () => projectRoute,
    path: "costs-approvals",
    component: lazyRouteComponent(load.costs),
  });
  const connectionsRoute = createRoute({
    getParentRoute: () => projectRoute,
    path: "connections",
    component: lazyRouteComponent(load.connections),
  });
  const resultsRoute = createRoute({
    getParentRoute: () => projectRoute,
    path: "results-activity",
    validateSearch: clean(resultsSearch),
    component: lazyRouteComponent(load.results),
  });
  const accountRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "account/$tab",
    beforeLoad: ({ params }) => {
      if (!(ACCOUNT_TABS as readonly string[]).includes(params.tab))
        throw notFound();
    },
    component: lazyRouteComponent(load.account),
  });
  const workspaceRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "settings/workspace",
    component: lazyRouteComponent(load.workspace),
  });
  const routeTree = rootRoute.addChildren([
    indexRoute,
    projectRoute.addChildren([
      projectIndex,
      projectsRoute,
      executionRoute,
      costsRoute,
      connectionsRoute,
      resultsRoute,
    ]),
    accountRoute,
    workspaceRoute,
  ]);
  let history = options.history;
  if (!history) {
    // Old `#/section/project` links land on their path route.
    const target = legacyHashTarget(location.hash);
    if (target) window.history.replaceState(null, "", target);
    history = createBrowserHistory();
  }
  return createRouter({
    routeTree,
    history,
    context: { source },
    parseSearch,
    stringifySearch,
    defaultPreload: "intent",
    defaultErrorComponent: RouteError,
    defaultNotFoundComponent: NotFound,
    scrollRestoration: true,
  });
}

export type AppRouter = ReturnType<typeof createAppRouter>;
declare module "@tanstack/react-router" {
  interface Register {
    router: AppRouter;
  }
}
