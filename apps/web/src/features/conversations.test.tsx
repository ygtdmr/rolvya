import { afterEach, expect, it, vi } from "vitest";
import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { parsePlanConversations, type PlanConversations } from "../api/plan";
import { humanSession } from "../auth/session";
import { conversations } from "../testing/plan-review";
import { Conversations } from "./conversations";

afterEach(() => vi.restoreAllMocks());

const list = (project: string) => (
  <Conversations
    project={project}
    selected={null}
    onSelect={vi.fn()}
    onNew={vi.fn()}
  />
);

const named = (goal: string) => {
  const value = conversations();
  (value.conversations as Record<string, unknown>[])[0]!.goal = goal;
  return parsePlanConversations(value);
};

it("a late answer never replaces the list of the project shown now", async () => {
  const answers = new Map<string, (v: PlanConversations) => void>();
  vi.spyOn(humanSession, "planConversations").mockImplementation(
    (project) => new Promise((resolve) => answers.set(project, resolve)),
  );
  const { rerender } = render(list("project-a"));
  rerender(list("project-b"));
  await act(async () => answers.get("project-b")!(named("Goal of B")));
  expect(await screen.findByText("Goal of B")).toBeVisible();
  await act(async () => answers.get("project-a")!(named("Goal of A")));
  expect(screen.queryByText("Goal of A")).toBeNull();
  expect(screen.getByText("Goal of B")).toBeVisible();
});

it("a change that ends after a project switch does not bring the old list back", async () => {
  vi.spyOn(humanSession, "planConversations").mockImplementation(
    async (project) => named(`Goal of ${project}`),
  );
  let finish = () => {};
  vi.spyOn(humanSession, "planConversationArchive").mockImplementation(
    () => new Promise<void>((resolve) => (finish = resolve)),
  );
  const { rerender } = render(list("project-a"));
  expect(await screen.findByText("Goal of project-a")).toBeVisible();
  await userEvent.click(screen.getByRole("button", { name: "Archive" }));
  rerender(list("project-b"));
  expect(await screen.findByText("Goal of project-b")).toBeVisible();
  await act(async () => finish());
  expect(screen.queryByText("Goal of project-a")).toBeNull();
  expect(screen.getByText("Goal of project-b")).toBeVisible();
});
