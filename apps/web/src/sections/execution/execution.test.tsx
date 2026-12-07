import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClientProvider } from "@tanstack/react-query";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { describe, expect, it } from "vitest";
import type { Snapshot } from "../../api/model";
import { createQueryClient } from "../../data/query";
import { demoSnapshot, demoSource, DEMO_PROJECT } from "../../testing/demo";
import { createAppRouter } from "../../router";
import { attemptPoints, taskRows } from "./attempt-points";
import { TaskTable } from "./TaskTable";

const base = demoSnapshot();
const minute = 60_000;

describe("Execution model", () => {
  it("attemptPoints excludes unstarted attempts and maps tones", () => {
    const s: Snapshot = structuredClone(base);
    const start = Date.parse("2026-01-01T00:00:00Z");
    const a = s.attempts[0]!;
    s.attempts = [
      {
        ...a,
        id: "run",
        state: "running",
        started: new Date(start).toISOString(),
        ended: null,
      },
      {
        ...a,
        id: "lost",
        state: "unknown",
        started: new Date(start).toISOString(),
        ended: new Date(start + 5 * minute).toISOString(),
      },
      {
        ...a,
        id: "verify",
        state: "awaiting_verification",
        started: new Date(start).toISOString(),
        ended: null,
      },
      {
        ...a,
        id: "ok",
        state: "accepted",
        started: new Date(start).toISOString(),
        ended: null,
      },
      { ...a, id: "queued", state: "admitted", started: null, ended: null },
    ];
    const points = attemptPoints(s, start + 30 * minute);
    expect(points.map((p) => [p.id, p.tone, p.value])).toEqual([
      ["run", "primary", 30],
      ["lost", "critical", 5],
      ["verify", "risk", 30],
      ["ok", "ok", 30],
    ]);
    expect(points[0]!.to).toBe(`/p/${s.project.id}/execution?task=${a.task}`);
  });

  it("taskRows puts blocked first and verified last", () => {
    const rows = taskRows(base);
    expect(rows.map((r) => r.id)).toEqual(["C", "B", "A"]);
    expect(rows.every((r) => r.kind === "leaf")).toBe(true);
  });
});

describe("Execution table", () => {
  it("table search filters by title and id", async () => {
    render(
      <TaskTable rows={taskRows(base)} selected={null} onSelect={() => {}} />,
    );
    const table = screen.getByRole("table");
    expect(within(table).getAllByRole("row")).toHaveLength(4);
    const search = screen.getByRole("searchbox", { name: "Search tasks" });
    await userEvent.type(search, "pipeline");
    expect(within(table).getAllByRole("row")).toHaveLength(2);
    await userEvent.clear(search);
    await userEvent.type(search, "C");
    expect(
      within(table).getByRole("button", {
        name: /Verify the integrated contract/,
      }),
    ).toBeInTheDocument();
    expect(screen.getByText(/Showing 1 of 3/)).toBeInTheDocument();
  });
});

describe("Execution route", () => {
  it("?task=B opens the sheet on task B; closing removes the param", async () => {
    const router = createAppRouter(demoSource, {
      history: createMemoryHistory({
        initialEntries: [`/p/${DEMO_PROJECT}/execution?task=B`],
      }),
    });
    render(
      <QueryClientProvider client={createQueryClient()}>
        <RouterProvider router={router} />
      </QueryClientProvider>,
    );
    const sheet = await screen.findByRole("dialog", {
      name: "Build the response pipeline",
    });
    expect(sheet).toBeVisible();
    await userEvent.keyboard("{Escape}");
    await waitFor(() =>
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument(),
    );
    await waitFor(() =>
      expect(router.state.location.search).not.toHaveProperty("task"),
    );
  });
});
