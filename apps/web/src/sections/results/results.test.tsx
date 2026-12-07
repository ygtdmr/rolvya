import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClientProvider } from "@tanstack/react-query";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { describe, expect, it } from "vitest";
import type { Result } from "../../api/model";
import { createQueryClient } from "../../data/query";
import { demoSnapshot, demoSource, DEMO_PROJECT } from "../../testing/demo";
import { createAppRouter } from "../../router";
import { verifiedSeries } from "./verified-series";
import { ResultsTable } from "./ResultsTable";

const base = demoSnapshot();
const result = (patch: Partial<Result>): Result => ({
  ...base.results[0]!,
  ...patch,
});

describe("verifiedSeries", () => {
  it("verifiedSeries counts only passed results cumulatively", () => {
    const series = verifiedSeries([
      result({ id: "c", verification: "passed", at: "2026-03-02T23:10:00Z" }),
      result({ id: "a", verification: "passed", at: "2026-03-01T08:00:00Z" }),
      result({ id: "x", verification: "failed", at: "2026-03-01T09:00:00Z" }),
      result({ id: "b", verification: "passed", at: "2026-03-01T20:00:00Z" }),
      result({ id: "p", verification: "pending", at: "2026-03-03T01:00:00Z" }),
    ]);
    expect(series.map((p) => [p.x.toISOString(), p.y])).toEqual([
      ["2026-03-01T00:00:00.000Z", 2],
      ["2026-03-02T00:00:00.000Z", 3],
    ]);
  });
});

describe("Results table", () => {
  it("failed result is labelled unverified and has no published ref link", () => {
    const failed = result({
      id: "r_fail",
      verification: "failed",
      accepted: false,
      ref: "refs/heads/rolvya/prj_atlas/A/attempt_A2",
      published: false,
      publicationState: "blocked",
    });
    render(
      <ResultsTable
        results={[failed]}
        tasks={new Map(base.tasks.map((t) => [t.id, t]))}
        onSelect={() => {}}
      />,
    );
    const row = screen.getAllByRole("row")[1]!;
    expect(within(row).getByText("Unverified")).toBeInTheDocument();
    expect(within(row).getByText("Publication blocked")).toBeInTheDocument();
    expect(within(row).queryByRole("link")).not.toBeInTheDocument();
    expect(row).not.toHaveTextContent("Published to the remote repository");
  });
});

describe("Results route", () => {
  it("kind filter persists in URL", async () => {
    const router = createAppRouter(demoSource, {
      history: createMemoryHistory({
        initialEntries: [`/p/${DEMO_PROJECT}/results-activity`],
      }),
    });
    render(
      <QueryClientProvider client={createQueryClient()}>
        <RouterProvider router={router} />
      </QueryClientProvider>,
    );
    const kinds = await screen.findByRole("radiogroup", {
      name: "Event kinds",
    });
    await userEvent.click(
      within(kinds).getByRole("radio", { name: "Financial" }),
    );
    await waitFor(() =>
      expect(router.state.location.search).toMatchObject({ kind: "financial" }),
    );
    const feed = screen.getByRole("list", { name: "Activity" });
    const items = within(feed).getAllByRole("listitem");
    expect(items).toHaveLength(2);
    expect(feed).toHaveTextContent("New billable admission paused");
    expect(feed).not.toHaveTextContent("Response pipeline is running");
  });
});
