import { useCallback, useEffect, useRef, useState } from "react";
import type {
  Availability,
  PageResource,
  ProjectSummary,
  ReadSource,
  Snapshot,
} from "../api/model";
import { parseSnapshot, ReadError } from "../api/client";
import {
  coalesceInvalidations,
  EventOrder,
  reconnectDelay,
  streamProject,
} from "../api/events";
import { humanSession } from "../auth/session";

/** Messages the shell shows; keys are resolved by the caller's catalog. */
export type Toast = "paging" | "demoAdvanced" | "demoReset" | "";

/**
 * Authoritative project data for the panel: the authorized project list, one
 * immutable snapshot, live invalidation over SSE, older pages and network
 * state. The browser never substitutes its own authority: every failure
 * clears or marks the view rather than guessing.
 */
export function useProjectData(
  source: ReadSource,
  requested: string | null,
  /** Called once the authorized default project is known. */
  onDefault: (project: string) => void,
) {
  const [projects, setProjects] = useState<ProjectSummary[]>([]);
  // True only when the server returned an empty project list for this account,
  // never when a denial cleared the list.
  const [noProjects, setNoProjects] = useState(false);
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null);
  const [availability, setAvailability] = useState<Availability>("connecting");
  const [loading, setLoading] = useState(true);
  const [refreshCount, setRefresh] = useState(0);
  const [toast, setToast] = useState<Toast>("");
  // An authorized project whose snapshot is unavailable may simply have no
  // active plan yet (RC-03); only the Owner plan review can tell.
  const [planScope, setPlanScope] = useState<string | null>(null);
  const [paging, setPaging] = useState(false);
  const pageAbort = useRef<AbortController | null>(null);
  const refresh = useCallback(() => setRefresh((n) => n + 1), []);
  const defaultRef = useRef(onDefault);
  defaultRef.current = onDefault;

  useEffect(() => {
    setPaging(false);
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
      setSnapshot((latest) => (latest === initial ? verified : latest));
    } catch (error) {
      if (c.signal.aborted) return;
      if (
        error instanceof ReadError &&
        ["unauthorized", "forbidden"].includes(error.kind)
      ) {
        setSnapshot(null);
        setProjects([]);
        setAvailability(
          error.kind === "unauthorized" ? "unauthorized" : "forbidden",
        );
        if (error.kind === "unauthorized") void humanSession.invalidate();
      } else {
        setToast("paging");
        setAvailability("stale");
      }
    } finally {
      if (!c.signal.aborted) setPaging(false);
    }
  };

  const requestedScope = useRef<string | null | undefined>(undefined);
  useEffect(() => {
    const c = new AbortController();
    const sameScope = requestedScope.current === requested;
    requestedScope.current = requested;
    if (!sameScope) {
      setLoading(true);
      setSnapshot(null);
    }
    setPlanScope(null);
    setAvailability(navigator.onLine ? "connecting" : "offline");
    let scoped: string | undefined;
    let authorized: ProjectSummary[] = [];
    void source
      .projects(c.signal)
      .then(async (list) => {
        if (c.signal.aborted) return;
        setProjects(list);
        setNoProjects(list.length === 0);
        if (list.length === 0) {
          setAvailability("unavailable");
          return;
        }
        if (requested && !list.some((p) => p.id === requested))
          throw new ReadError("forbidden");
        const project = requested ?? list[0]?.id;
        if (!project) {
          setAvailability("unavailable");
          return;
        }
        scoped = project;
        authorized = list;
        const next = await source.snapshot(project, c.signal);
        if (c.signal.aborted) return;
        setSnapshot(next);
        setAvailability(navigator.onLine ? "live" : "offline");
        if (!requested) defaultRef.current(project);
      })
      .catch((e) => {
        if (c.signal.aborted) return;
        setNoProjects(false);
        if (!__DEMO__ && e instanceof ReadError && e.kind === "unauthorized")
          void humanSession.invalidate();
        setSnapshot(null);
        if (
          !__DEMO__ &&
          scoped &&
          e instanceof ReadError &&
          e.kind === "unavailable"
        ) {
          setProjects(authorized);
          setPlanScope(scoped);
          setAvailability(navigator.onLine ? "live" : "offline");
          if (!requested) defaultRef.current(scoped);
          return;
        }
        setProjects([]);
        setAvailability(
          e instanceof ReadError
            ? e.kind === "invalid"
              ? "unavailable"
              : e.kind === "network"
                ? "offline"
                : e.kind
            : "unavailable",
        );
      })
      .finally(() => {
        if (!c.signal.aborted) setLoading(false);
      });
    return () => c.abort();
  }, [requested, refreshCount, source]);

  useEffect(() => {
    if (!requested || !snapshot?.capabilities.events || __DEMO__) return;
    const c = new AbortController();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const order = new EventOrder(requested, snapshot.cursor, snapshot.revision);
    const invalidations = coalesceInvalidations(refresh);
    let retries = 0;
    const renew = async () => {
      if (c.signal.aborted) return;
      try {
        await streamProject(
          requested,
          snapshot.eventCursor ?? snapshot.cursor,
          c.signal,
          (data, id) => {
            if (order.accept(data, id) !== "duplicate") {
              setAvailability("stale");
              invalidations.request();
            }
          },
        );
        if (!c.signal.aborted) {
          setAvailability("stale");
          // A normal bounded stream rollover is not evidence of a state change.
          // Revalidate REST before reporting the unchanged snapshot as current.
          invalidations.request();
        }
      } catch (e) {
        if (c.signal.aborted) return;
        if (e instanceof ReadError && e.kind === "invalid") {
          setAvailability("stale");
          invalidations.request();
          return;
        }
        if (
          e instanceof ReadError &&
          (e.kind === "unauthorized" || e.kind === "forbidden")
        ) {
          invalidations.cancel();
          setSnapshot(null);
          setProjects([]);
          setAvailability(e.kind);
          if (!__DEMO__ && e.kind === "unauthorized")
            void humanSession.invalidate();
          return;
        }
        setAvailability(navigator.onLine ? "stale" : "offline");
      }
      if (!c.signal.aborted)
        timer = setTimeout(() => {
          void renew();
        }, reconnectDelay(retries++));
    };
    void renew();
    return () => {
      c.abort();
      clearTimeout(timer);
      invalidations.cancel();
    };
    // One stream belongs to one immutable snapshot/cursor; refreshing tears it down.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [
    requested,
    snapshot?.cursor,
    snapshot?.revision,
    snapshot?.capabilities.events,
    snapshot?.eventCursor,
  ]);

  useEffect(() => {
    const offline = () => setAvailability("offline");
    const online = () => {
      setAvailability("connecting");
      refresh();
    };
    window.addEventListener("offline", offline);
    window.addEventListener("online", online);
    return () => {
      window.removeEventListener("offline", offline);
      window.removeEventListener("online", online);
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
