import { useEffect, useRef } from "react";
import { QueryClient, useQueryClient } from "@tanstack/react-query";
import type { Snapshot } from "../api/model";
import { ReadError } from "../api/client";
import {
  coalesceInvalidations,
  EventOrder,
  reconnectDelay,
  streamProject,
} from "../api/events";

export const projectsKey = ["projects"] as const;
export const snapshotKey = (project: string) => ["snapshot", project] as const;

/**
 * Only transport failures are retried. Denials, invalid data and "no active
 * plan" are answers from the controller, so retrying them would only delay
 * what the person sees.
 */
export function shouldRetry(failures: number, error: unknown): boolean {
  if (error instanceof ReadError)
    return error.kind === "network" && failures < 2;
  return failures < 2;
}

export function createQueryClient(): QueryClient {
  return new QueryClient({
    defaultOptions: {
      queries: {
        staleTime: 15_000,
        retry: shouldRetry,
        refetchOnWindowFocus: true,
      },
    },
  });
}

/** The panel's one cache; tests create their own with `createQueryClient`. */
export const queryClient = createQueryClient();

export interface StreamHandlers {
  /** The view may be out of date until the next snapshot arrives. */
  stale(): void;
  offline(): void;
  /** The stream was refused: clear authorized data. */
  denied(kind: "unauthorized" | "forbidden"): void;
}

/**
 * Live invalidation over SSE for one immutable snapshot. Every accepted event
 * marks the cached snapshot stale and refetches it; the browser never applies
 * event contents itself.
 */
export function useSnapshotStream(
  project: string | null,
  snapshot: Snapshot | null,
  handlers: StreamHandlers,
) {
  const client = useQueryClient();
  const on = useRef(handlers);
  useEffect(() => {
    on.current = handlers;
  });
  const events = snapshot?.capabilities.events ?? false;
  const cursor = snapshot?.cursor;
  const revision = snapshot?.revision;
  const eventCursor = snapshot?.eventCursor;
  useEffect(() => {
    if (!project || !events || cursor === undefined || revision === undefined)
      return;
    const c = new AbortController();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const order = new EventOrder(project, cursor, revision);
    const invalidations = coalesceInvalidations(() => {
      void client.invalidateQueries({ queryKey: snapshotKey(project) });
    });
    let retries = 0;
    const renew = async () => {
      if (c.signal.aborted) return;
      try {
        await streamProject(
          project,
          eventCursor ?? cursor,
          c.signal,
          (data, id) => {
            if (order.accept(data, id) !== "duplicate") {
              on.current.stale();
              invalidations.request();
            }
          },
        );
        if (!c.signal.aborted) {
          // A normal bounded stream rollover is not evidence of a state
          // change; revalidate REST before calling the snapshot current.
          on.current.stale();
          invalidations.request();
        }
      } catch (e) {
        if (c.signal.aborted) return;
        if (e instanceof ReadError && e.kind === "invalid") {
          on.current.stale();
          invalidations.request();
          return;
        }
        if (
          e instanceof ReadError &&
          (e.kind === "unauthorized" || e.kind === "forbidden")
        ) {
          invalidations.cancel();
          on.current.denied(e.kind);
          return;
        }
        if (navigator.onLine) on.current.stale();
        else on.current.offline();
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
    // One stream belongs to one immutable snapshot and cursor.
  }, [project, events, cursor, revision, eventCursor, client]);
}
