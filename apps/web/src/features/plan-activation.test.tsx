import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { BudgetFailure } from "../api/budget";
import { parsePlanReview } from "../api/plan";
import { review } from "../testing/plan-review";
import { humanSession } from "../auth/session";
import { PlanActivation } from "./plan-activation";

// Every media query matches, so reduced motion applies and nothing animates.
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

it("shows the exact frozen revision and activates only after explicit confirmation", async () => {
  vi.spyOn(humanSession, "planReview").mockResolvedValue(
    parsePlanReview(review()),
  );
  const activate = vi.spyOn(humanSession, "planActivation");
  render(
    <PlanActivation
      project="project-a"
      name="Project A"
      onActivated={vi.fn()}
    />,
  );
  expect(
    await screen.findByRole("region", { name: "Frozen plan under review" }),
  ).toBeVisible();
  expect(screen.getAllByText("a".repeat(64)).length).toBeGreaterThan(0);
  // React Flow renders its node labels after it initializes, so wait for them.
  expect(
    (await screen.findAllByText("Deliver the goal")).length,
  ).toBeGreaterThan(0);
  expect(
    screen.getByRole("table", {
      name: "Estimated cost scenarios",
    }),
  ).toBeVisible();
  const confirm = screen.getByRole("checkbox", {
    name: /I reviewed this exact project/,
  });
  const prepare = screen.getByRole("button", {
    name: "Prepare exact activation",
  });
  expect(confirm).toBeEnabled();
  expect(prepare).toBeDisabled();
  await userEvent.click(confirm);
  expect(prepare).toBeEnabled();
  expect(activate).not.toHaveBeenCalled();
});

it("non-Owner members see no draft details", async () => {
  vi.spyOn(humanSession, "planReview").mockRejectedValue(
    new BudgetFailure(403),
  );
  render(
    <PlanActivation
      project="project-a"
      name="Project A"
      onActivated={vi.fn()}
    />,
  );
  expect(
    await screen.findByRole("heading", {
      name: "Awaiting Owner plan activation",
    }),
  ).toBeVisible();
  expect(screen.queryByText("a".repeat(64))).toBeNull();
});

it("no head offers a bounded draft request after explicit confirmation", async () => {
  vi.spyOn(humanSession, "planReview").mockResolvedValue(null);
  const draft = vi.spyOn(humanSession, "planDraft");
  render(
    <PlanActivation
      project="project-a"
      name="Project A"
      onActivated={vi.fn()}
    />,
  );
  const goal = await screen.findByLabelText("Planning goal");
  await userEvent.type(goal, "Deliver the goal");
  await userEvent.click(
    screen.getByRole("checkbox", { name: /Request a new frozen draft/ }),
  );
  expect(
    screen.getByRole("button", { name: "Request frozen plan" }),
  ).toBeEnabled();
  expect(draft).not.toHaveBeenCalled();
});

it("an unreadable head (503) is reported, never shown as an empty project", async () => {
  vi.spyOn(humanSession, "planReview").mockRejectedValue(
    new BudgetFailure(503),
  );
  render(
    <PlanActivation
      project="project-a"
      name="Project A"
      onActivated={vi.fn()}
    />,
  );
  expect(
    await screen.findByRole("heading", { name: "Plan review unavailable" }),
  ).toBeVisible();
  expect(screen.getByRole("button", { name: "Retry" })).toBeEnabled();
});

it("an active head never offers a draft request", async () => {
  vi.spyOn(humanSession, "planReview").mockResolvedValue(
    parsePlanReview({ ...review(), state: "active" }),
  );
  const reload = vi.fn();
  render(
    <PlanActivation
      project="project-a"
      name="Project A"
      onActivated={reload}
    />,
  );
  expect(
    await screen.findByRole("heading", { name: "Plan is active" }),
  ).toBeVisible();
  expect(screen.queryByLabelText("Planning goal")).toBeNull();
  await userEvent.click(
    screen.getByRole("button", { name: "Reload project snapshot" }),
  );
  expect(reload).toHaveBeenCalledOnce();
});
