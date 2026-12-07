import { subscribe as simSubscribe, world as simWorld } from "../sim/store";
import { liveSnapshot, projectList } from "../sim/source";
import { useCallback, useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import type {
  Availability,
  PageResource,
  ReadSource,
  Snapshot,
} from "../api/model";
import { parseSnapshot, ReadError } from "../api/client";
import { humanSession } from "../auth/session";
import { projectsKey, snapshotKey, useSnapshotStream } from "../data/query";

/** Messages the shell shows; keys are resolved by the caller's catalog. */
export type Toast = "paging" | "demoAdvanced" | "demoReset" | "";

type Denial = "unauthorized" | "forbidden";

const availabilityOf = (error: unknown): Availability =>
  error instanceof ReadError
    ? error.kind === "invalid"
      ? "unavailable"
      : error.kind === "network"
        ? "offline"
        : error.kind
    : "unavailable";

const denialOf = (error: unknown): Denial | null =>
  error instanceof ReadError &&
  (error.kind === "unauthorized" || error.kind === "forbidden")
    ? error.kind
    : null;

/**
 * Authoritative project data for the panel: the authorized project list, one
 * immutable snapshot, live invalidation over SSE, older pages and network
 * state. Both reads live in the TanStack Query cache, so moving between
 * sections reuses a fresh snapshot. The browser never substitutes its own
 * authority: every failure clears or marks the view rather than guessing.
 */
export function useProjectData(
  source: ReadSource,
  requested: string | null,
  /** Called once the authorized default project is known. */
  onDefault: (project: string) => void,
) {
  const client = useQueryClient();
  const [online, setOnline] = useState(() => navigator.onLine);
  // A denial reported by the stream or by paging, until the next refresh.
  const [denied, setDenied] = useState<Denial | null>(null);
  // "stale" or "offline" reported by the stream or paging until new data.
  const [marked, setMarked] = useState<Availability | null>(null);
  const [toast, setToast] = useState<Toast>("");
  const [paging, setPaging] = useState(false);
  const pageAbort = useRef<AbortController | null>(null);

  const projectsQuery = useQuery({
    queryKey: projectsKey,
    queryFn: ({ signal }) => source.projects(signal),
  });
  const list = projectsQuery.data;
  const project = requested ?? list?.[0]?.id ?? null;
  const allowed =
    project !== null && Boolean(list?.some((p) => p.id === project));
  const snapshotQuery = useQuery({
    queryKey: snapshotKey(project ?? ""),
    queryFn: ({ signal }) => source.snapshot(project!, signal),
    enabled: allowed && denied === null,
  });

  // An authorized project whose snapshot is unavailable may simply have no
  // active plan yet (RC-03); only the Owner plan review can tell.
  const planScope =
    allowed &&
    snapshotQuery.error instanceof ReadError &&
    snapshotQuery.error.kind === "unavailable"
      ? project
      : null;
  const queryDenial =
    denialOf(projectsQuery.error) ??
    denialOf(snapshotQuery.error) ??
    (list && list.length > 0 && requested && !allowed ? "forbidden" : null);
  const denial = denied ?? queryDenial;
  const failed = Boolean(projectsQuery.error) || denial !== null;

  const projects = failed ? [] : (list ?? []);
  const snapshot =
    failed || !allowed || snapshotQuery.error
      ? null
      : (snapshotQuery.data ?? null);
  const noProjects = !failed && projectsQuery.isSuccess && list?.length === 0;
  const loading = projectsQuery.isLoading || snapshotQuery.isLoading;

  let availability: Availability;
  if (denial) availability = denial;
  else if (!online) availability = "offline";
  else if (projectsQuery.isFetching || snapshotQuery.isFetching)
    availability = "connecting";
  else if (marked) availability = marked;
  else if (projectsQuery.error)
    availability = availabilityOf(projectsQuery.error);
  else if (!list) availability = "connecting";
  else if (list.length === 0) availability = "unavailable";
  else if (planScope) availability = "live";
  else if (snapshotQuery.error)
    availability = availabilityOf(snapshotQuery.error);
  else availability = snapshot ? "live" : "connecting";

  // New data supersedes a stale or offline mark from the stream.
  const updatedAt = snapshotQuery.dataUpdatedAt;
  useEffect(() => {
    setMarked(null);
  }, [updatedAt]);

  useEffect(() => {
    if (denial === "unauthorized") void humanSession.invalidate();
  }, [denial]);

  const defaultRef = useRef(onDefault);
  useEffect(() => {
    defaultRef.current = onDefault;
  });
  const defaultReady =
    !requested && allowed && (snapshotQuery.isSuccess || planScope !== null);
  useEffect(() => {
    if (defaultReady && project) defaultRef.current(project);
  }, [defaultReady, project]);

  const refresh = useCallback(() => {
    setDenied(null);
    void client.invalidateQueries({ queryKey: projectsKey });
    void client.invalidateQueries({ queryKey: ["snapshot"] });
  }, [client]);

  const setSnapshot = useCallback(
    (next: Snapshot) => client.setQueryData(snapshotKey(next.project.id), next),
    [client],
  );

  useEffect(() => {
    setPaging(false);
    setDenied(null);
    return () => pageAbort.current?.abort();
  }, [requested]);

  const loadPage = async (resource: PageResource, cursor: string) => {
    if (!snapshot || !source.page || paging) return;
    const initial = snapshot;
    const c = new AbortController();
    pageAbort.current?.abort();
    pageAbort.current = c;
    setPaging(true);
    try {
      const page = await source.page(
        initial.project.id,
        resource,
        cursor,
        initial,
        c.signal,
      );
      if (c.signal.aborted) return;
      const current = initial;
      const candidate = {
        ...current,
        pages: { ...current.pages, [resource]: page.next },
      };
      if (resource === "approvals") {
        if (!candidate.finance) throw new ReadError("forbidden");
        candidate.finance = {
          ...candidate.finance,
          approvals: page.items as NonNullable<
            Snapshot["finance"]
          >["approvals"],
        };
      } else if (resource.startsWith("activity/")) {
        candidate.activity = [
          ...current.activity.filter((e) => e.source !== resource.slice(9)),
          ...(page.items as Snapshot["activity"]),
        ];
      } else if (resource.startsWith("connections/")) {
        const mode =
          resource === "connections/aws"
            ? "infrastructure"
            : resource === "connections/github"
              ? "repository"
              : "model";
        candidate.connections = [
          ...current.connections.filter((x) =>
            mode === "model"
              ? !["api", "cli"].includes(x.mode)
              : x.mode !== mode,
          ),
          ...(page.items as Snapshot["connections"]),
        ];
      } else Object.assign(candidate, { [resource]: page.items });
      const verified = parseSnapshot(candidate, initial.project.id);
      client.setQueryData<Snapshot>(
        snapshotKey(initial.project.id),
        (latest) => (latest === initial ? verified : latest),
      );
    } catch (error) {
      if (c.signal.aborted) return;
      const kind = denialOf(error);
      if (kind) setDenied(kind);
      else {
        setToast("paging");
        setMarked("stale");
      }
    } finally {
      if (!c.signal.aborted) setPaging(false);
    }
  };

  // Demo: the simulated controller pushes every change, like the event stream.
  useEffect(() => {
    if (!__DEMO__) return;
    let queued = false;
    return simSubscribe(() => {
      if (queued) return;
      queued = true;
      setTimeout(() => {
        queued = false;
        const w = simWorld();
        if (!w.signedIn) return;
        client.setQueryData(projectsKey, projectList(w));
        for (const q of client
          .getQueryCache()
          .findAll({ queryKey: ["snapshot"] })) {
          const id = String(q.queryKey[1] ?? "");
          const next = id ? liveSnapshot(id) : null;
          if (next) client.setQueryData(q.queryKey, next);
          else if (q.state.data)
            void client.invalidateQueries({ queryKey: q.queryKey });
        }
      }, 200);
    });
  }, [client]);

  useSnapshotStream(__DEMO__ ? null : requested, snapshot, {
    stale: () => setMarked("stale"),
    offline: () => setMarked("offline"),
    denied: (kind) => setDenied(kind),
  });

  useEffect(() => {
    const offline = () => setOnline(false);
    const back = () => {
      setOnline(true);
      refresh();
    };
    window.addEventListener("offline", offline);
    window.addEventListener("online", back);
    return () => {
      window.removeEventListener("offline", offline);
      window.removeEventListener("online", back);
    };
  }, [refresh]);

  useEffect(() => {
    if (!toast) return;
    const timer = setTimeout(() => setToast(""), 6500);
    return () => clearTimeout(timer);
  }, [toast]);

  return {
    projects,
    noProjects,
    snapshot,
    setSnapshot,
    availability,
    loading,
    refresh,
    planScope,
    paging,
    loadPage,
    toast,
    setToast,
  };
}
