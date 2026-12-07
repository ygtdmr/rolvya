import type { ReactNode } from "react";
import { act, render, renderHook, waitFor } from "@testing-library/react";
import { QueryClientProvider, useQuery } from "@tanstack/react-query";
import { describe, expect, it, vi } from "vitest";
import type { ReadSource, Snapshot } from "../api/model";
import { ReadError } from "../api/client";
import { demoSnapshot, DEMO_PROJECT } from "../testing/demo";
import { createQueryClient, snapshotKey, useSnapshotStream } from "./query";
import { useProjectData } from "../app/useProjectData";

vi.mock("../api/events", async (original) => ({
  ...(await original<typeof import("../api/events")>()),
  streamProject: vi.fn(),
}));
const events = await import("../api/events");

const list = [{ id: DEMO_PROJECT, name: "Atlas", detail: "" }];
function fakeSource(overrides: Partial<ReadSource> = {}): ReadSource {
  return {
    projects: vi.fn(async () => list),
    snapshot: vi.fn(async (project: string) => demoSnapshot(project)),
    ...overrides,
  };
}
function wrapperFor(client = createQueryClient()) {
  return {
    client,
    wrapper: ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    ),
  };
}

describe("project data on TanStack Query", () => {
  it("switching sections does not refetch a fresh snapshot", async () => {
    const source = fakeSource();
    const { wrapper } = wrapperFor();
    const first = renderHook(
      () => useProjectData(source, DEMO_PROJECT, () => {}),
      { wrapper },
    );
    await waitFor(() => expect(first.result.current.snapshot).not.toBeNull());
    first.unmount();
    const second = renderHook(
      () => useProjectData(source, DEMO_PROJECT, () => {}),
      { wrapper },
    );
    expect(second.result.current.snapshot).not.toBeNull();
    expect(source.snapshot).toHaveBeenCalledTimes(1);
  });

  it("an SSE invalidation refetches the snapshot", async () => {
    const live: Snapshot = {
      ...demoSnapshot(),
      capabilities: { ...demoSnapshot().capabilities, events: true },
    };
    const source = fakeSource({ snapshot: vi.fn(async () => live) });
    vi.mocked(events.streamProject).mockImplementation(
      async (project, _cursor, signal, onEvent) => {
        const cursor = live.cursor + 1;
        onEvent(
          JSON.stringify({
            schema: 1,
            project,
            cursor,
            revision: live.revision,
          }),
          String(cursor),
        );
        await new Promise((resolve) =>
          signal.addEventListener("abort", resolve),
        );
      },
    );
    const { wrapper } = wrapperFor();
    function Probe() {
      const query = useQuery({
        queryKey: snapshotKey(DEMO_PROJECT),
        queryFn: ({ signal }) => source.snapshot(DEMO_PROJECT, signal),
      });
      useSnapshotStream(DEMO_PROJECT, query.data ?? null, {
        stale: () => {},
        offline: () => {},
        denied: () => {},
      });
      return null;
    }
    const view = render(<Probe />, { wrapper });
    await waitFor(() => expect(source.snapshot).toHaveBeenCalledTimes(2), {
      timeout: 2000,
    });
    view.unmount();
  });

  it("a denial clears the snapshot and the project list", async () => {
    const source = fakeSource({
      snapshot: vi.fn(async () => {
        throw new ReadError("forbidden");
      }),
    });
    const { wrapper } = wrapperFor();
    const { result } = renderHook(
      () => useProjectData(source, DEMO_PROJECT, () => {}),
      { wrapper },
    );
    await waitFor(() => expect(result.current.availability).toBe("forbidden"));
    expect(result.current.snapshot).toBeNull();
    expect(result.current.projects).toEqual([]);
    expect(source.snapshot).toHaveBeenCalledTimes(1);
  });

  it("noProjects is true only for an empty successful list", async () => {
    const empty = fakeSource({ projects: vi.fn(async () => []) });
    const a = wrapperFor();
    const one = renderHook(() => useProjectData(empty, null, () => {}), {
      wrapper: a.wrapper,
    });
    await waitFor(() => expect(one.result.current.loading).toBe(false));
    expect(one.result.current.noProjects).toBe(true);

    const denied = fakeSource({
      projects: vi.fn(async () => {
        throw new ReadError("unauthorized");
      }),
    });
    const b = wrapperFor();
    const two = renderHook(() => useProjectData(denied, null, () => {}), {
      wrapper: b.wrapper,
    });
    await waitFor(() =>
      expect(two.result.current.availability).toBe("unauthorized"),
    );
    expect(two.result.current.noProjects).toBe(false);
  });

  it("refresh refetches and a default project is reported once", async () => {
    const source = fakeSource();
    const onDefault = vi.fn();
    const { wrapper } = wrapperFor();
    const { result } = renderHook(
      () => useProjectData(source, null, onDefault),
      { wrapper },
    );
    await waitFor(() => expect(result.current.availability).toBe("live"));
    expect(onDefault).toHaveBeenCalledWith(DEMO_PROJECT);
    act(() => result.current.refresh());
    await waitFor(() => expect(source.snapshot).toHaveBeenCalledTimes(2));
  });
});
