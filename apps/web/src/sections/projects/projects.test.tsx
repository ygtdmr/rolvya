import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { Snapshot } from "../../api/model";
import { demoSnapshot } from "../../testing/demo";
import { needsYou } from "./needs-you";
import { Overview } from "./Overview";
import { TaskTree } from "./TaskTree";
import { planView } from "../plan";

const base = demoSnapshot();
const leaf = base.tasks.find((t) => t.kind === "leaf")!;
function withState(patch: (s: Snapshot) => void): Snapshot {
  const s = structuredClone(base);
  // A calm project: nothing blocked, budget open, no unknown attempts.
  s.tasks = s.tasks.map((t) =>
    t.kind === "leaf" && t.status === "blocked"
      ? { ...t, status: "planned" }
      : t,
  );
  s.attempts = s.attempts.filter((a) => a.state !== "unknown");
  if (s.finance)
    s.finance = {
      ...s.finance,
      paused: false,
      overCeiling: false,
      unknownLiabilities: 0,
    };
  patch(s);
  return s;
}

describe("Projects overview", () => {
  it("needsYou orders budget items before blocked tasks before lost attempts", () => {
    const s = withState((s) => {
      s.finance = { ...s.finance!, paused: true };
      s.tasks = s.tasks.map((t) =>
        t.id === leaf.id ? { ...t, status: "blocked" } : t,
      );
      s.attempts = [
        { ...s.attempts[0]!, id: "att_lost", task: leaf.id, state: "unknown" },
      ];
    });
    const items = needsYou(s, "prj_atlas", (k) => k);
    expect(items.map((i) => i.tone)).toEqual(["risk", "critical", "critical"]);
    expect(items[0]!.to).toBe("/p/prj_atlas/costs-approvals");
    expect(items[1]!.to).toBe(`/p/prj_atlas/execution?task=${leaf.id}`);
    expect(items[2]!.to).toBe(`/p/prj_atlas/execution?task=${leaf.id}`);
  });

  it("past budget approvals are history, never items that wait", () => {
    const s = withState(() => {});
    expect(s.finance?.approvals.length ?? 0).toBeGreaterThan(0);
    expect(needsYou(s, "prj_atlas", (k) => k)).toEqual([]);
  });

  it("headroom shows Unknown when finance is null, never 0", () => {
    render(<Overview snapshot={withState((s) => (s.finance = null))} />);
    const card = screen.getByRole("region", { name: "Budget headroom" });
    expect(card).toHaveTextContent("Unknown");
    expect(card.textContent).not.toMatch(/\$0|0\.00/);
  });

  it("headroom reads Unknown while cost items are unreconciled", () => {
    render(
      <Overview
        snapshot={withState((s) => {
          s.finance = {
            ...s.finance!,
            available: "5000",
            unknownLiabilities: 2,
          };
        })}
      />,
    );
    const card = screen.getByRole("region", { name: "Budget headroom" });
    expect(card).toHaveTextContent("Unknown");
    expect(card).not.toHaveTextContent("$50.00");
  });

  it("highlight card absent when nothing waits", () => {
    render(<Overview snapshot={withState(() => {})} />);
    expect(screen.queryByText("Waiting for you")).not.toBeInTheDocument();
    expect(
      screen.getByText("Nothing waits for you in this project."),
    ).toBeInTheDocument();
  });

  it("highlight card names the waiting budget item", () => {
    render(
      <Overview
        snapshot={withState(
          (s) => (s.finance = { ...s.finance!, paused: true }),
        )}
      />,
    );
    expect(screen.getByText("Waiting for you")).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Review" })).toHaveAttribute(
      "href",
      `/p/${base.project.id}/costs-approvals`,
    );
  });
});

describe("Plan tab hierarchy", () => {
  it("plan tab keeps the accessible task hierarchy", async () => {
    const view = planView(base);
    let chosen = "";
    render(
      <TaskTree view={view} selected={null} onSelect={(id) => (chosen = id)} />,
    );
    const tree = screen.getByRole("tree");
    const items = within(tree).getAllByRole("treeitem");
    expect(items.length).toBe(view.tasks.length);
    expect(items[0]).toHaveAttribute("aria-level", "1");
    await userEvent.tab();
    expect(items[0]).toHaveFocus();
    await userEvent.keyboard("{ArrowDown}");
    expect(items[1]).toHaveFocus();
    await userEvent.keyboard("{Enter}");
    expect(chosen).toBe(items[1]!.dataset.id);
  });
});
