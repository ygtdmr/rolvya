import { afterEach, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClientProvider } from "@tanstack/react-query";
import { BudgetFailure } from "../api/budget";
import { humanSession } from "../auth/session";
import { createQueryClient } from "../data/query";
import { CreateProjectDialog } from "./create-project";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

it("repeats a lost request with the same key, and a new name with a new one", async () => {
  const create = vi
    .spyOn(humanSession, "createProject")
    .mockRejectedValueOnce(new TypeError("offline"))
    .mockRejectedValueOnce(new BudgetFailure(409))
    .mockResolvedValueOnce("prj-new");
  const onCreated = vi.fn();
  const onOpenChange = vi.fn();
  render(
    <QueryClientProvider client={createQueryClient()}>
      <CreateProjectDialog
        open
        onOpenChange={onOpenChange}
        onCreated={onCreated}
      />
    </QueryClientProvider>,
  );
  const user = userEvent.setup();
  const submit = screen.getByRole("button", { name: "Create project" });
  expect(submit).toHaveProperty("disabled", true);
  await user.type(screen.getByLabelText("Project name"), "First ");
  await user.click(submit);
  expect((await screen.findByRole("alert")).textContent).toContain(
    "did not confirm",
  );
  await user.click(submit);
  await vi.waitFor(() =>
    expect(screen.getByRole("alert").textContent).toContain("limit"),
  );
  await user.type(screen.getByLabelText("Project name"), "again");
  await user.click(submit);
  await vi.waitFor(() => expect(onCreated).toHaveBeenCalledWith("prj-new"));
  const keys = create.mock.calls.map(([, key]) => key);
  expect(create.mock.calls[0]?.[0]).toBe("First");
  expect(keys[0]).toMatch(/^[a-f0-9]{32}$/);
  expect(keys[1]).toBe(keys[0]);
  expect(keys[2]).not.toBe(keys[1]);
  expect(onOpenChange).toHaveBeenLastCalledWith(false);
});
