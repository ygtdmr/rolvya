import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { BudgetFailure } from "../api/budget";
import { parsePlanReview } from "../api/plan";
import { review } from "../testing/plan-review";
import { humanSession } from "../auth/session";
import { PlanActivation } from "./plan-activation";

// Phone-width: the accessible hierarchy renders without the React Flow canvas.
beforeEach(() =>
  vi.stubGlobal("matchMedia", () => ({
    matches: true,
    addEventListener() {},
    removeEventListener() {},
  })),
);
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

it("shows the exact frozen revision and never activates from a demo build", async () => {
  vi.spyOn(humanSession, "planReview").mockResolvedValue(
    parsePlanReview(review()),
  );
  const activate = vi.spyOn(humanSession, "planActivation");
  render(<PlanActivation project="project-a" onActivated={vi.fn()} />);
  expect(
    await screen.findByRole("heading", { name: "Frozen plan under review" }),
  ).toBeVisible();
  expect(screen.getByText("a".repeat(64))).toBeVisible();
  expect(screen.getByText("main · version 1")).toBeVisible();
  // Hierarchy alternative is always present; groups and dependencies distinct.
  expect(screen.getAllByText("Deliver the goal").length).toBeGreaterThan(0);
  expect(
    screen.getByRole("table", {
      name: "Planner cost estimates by scenario and category",
    }),
  ).toBeVisible();
  const confirm = screen.getByRole("checkbox", {
    name: /I reviewed this exact project/,
  });
  expect(confirm).toBeDisabled();
  expect(
    screen.getByRole("button", { name: "Prepare exact activation" }),
  ).toBeDisabled();
  expect(activate).not.toHaveBeenCalled();
});

it("non-Owner members see no draft details", async () => {
  vi.spyOn(humanSession, "planReview").mockRejectedValue(
    new BudgetFailure(403),
  );
  render(<PlanActivation project="project-a" onActivated={vi.fn()} />);
  expect(
    await screen.findByRole("heading", {
      name: "Awaiting Owner plan activation",
    }),
  ).toBeVisible();
  expect(screen.queryByText("a".repeat(64))).toBeNull();
});

it("no head offers a bounded draft request that demo builds cannot send", async () => {
  vi.spyOn(humanSession, "planReview").mockResolvedValue(null);
  const draft = vi.spyOn(humanSession, "planDraft");
  render(<PlanActivation project="project-a" onActivated={vi.fn()} />);
  const goal = await screen.findByLabelText("Planning goal");
  await userEvent.type(goal, "Deliver the goal");
  await userEvent.click(
    screen.getByRole("checkbox", { name: /Request a new frozen draft/ }),
  );
  expect(
    screen.getByRole("button", { name: "Request frozen plan" }),
  ).toBeDisabled();
  expect(draft).not.toHaveBeenCalled();
});

it("an unconfirmed review read is reported without inferring plan state", async () => {
  vi.spyOn(humanSession, "planReview").mockRejectedValue(
    new BudgetFailure(500),
  );
  render(<PlanActivation project="project-a" onActivated={vi.fn()} />);
  expect(
    await screen.findByRole("heading", { name: "Plan review unavailable" }),
  ).toBeVisible();
  expect(screen.getByRole("button", { name: "Retry" })).toBeEnabled();
});
