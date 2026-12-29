import { afterEach, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { BudgetFailure } from "../api/budget";
import { parseRestoreHold, type RestoreHold } from "../api/restore";
import { humanSession } from "../auth/session";
import { RestoreRelease } from "./restore-release";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});
const hold = (open: number, evidence = "e"): RestoreHold => ({
  restore: "a".repeat(64),
  evidence: evidence.repeat(64),
  restores: [{ backupAt: 1_766_990_000, restoredAt: 1_766_990_900 }],
  checks: [
    { name: "work", total: 2, open: 0 },
    { name: "cloud", total: 0, open: 0 },
    { name: "spending", total: 3, open },
    { name: "github", total: 1, open: 0 },
  ],
  blocked: open > 0,
});

it("shows the reason and offers no release while an item is open", async () => {
  const read = vi
    .spyOn(humanSession, "restoreHold")
    .mockResolvedValueOnce(hold(1))
    .mockResolvedValueOnce(hold(0));
  const send = vi.spyOn(humanSession, "restoreRelease");
  render(<RestoreRelease project="project-a" onReleased={vi.fn()} />);
  expect(await screen.findByText("1 open of 3")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Prepare release" })).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Check again" }));
  expect(
    await screen.findByRole("button", { name: "Prepare release" }),
  ).toHaveProperty("disabled", true);
  expect(read).toHaveBeenCalledTimes(2);
  expect(send).not.toHaveBeenCalled();
});

it("releases only the confirmed state after a fresh password", async () => {
  vi.spyOn(humanSession, "restoreHold").mockResolvedValue(hold(0));
  const action = "b".repeat(32);
  const pending = {
    state: "pending" as const,
    action,
    password: true,
    email: false,
    totp: false,
    serverNow: 1000,
  };
  const send = vi
    .spyOn(humanSession, "restoreRelease")
    .mockResolvedValueOnce({ ...pending, proofExpiresAt: null })
    .mockResolvedValueOnce({ ...pending, proofExpiresAt: 1300 })
    .mockResolvedValueOnce({
      state: "committed",
      action,
      financialSequence: null,
    });
  const onReleased = vi.fn();
  render(<RestoreRelease project="project-a" onReleased={onReleased} />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("checkbox"));
  await user.click(screen.getByRole("button", { name: "Prepare release" }));
  await user.type(await screen.findByLabelText(/Current password/), "secret");
  await user.click(screen.getByRole("button", { name: "Verify this action" }));
  await user.click(
    await screen.findByRole("button", { name: "Release this project" }),
  );
  expect(await screen.findByText(/This project is released/)).toBeTruthy();
  expect(onReleased).toHaveBeenCalledOnce();
  for (const [project, command] of send.mock.calls) {
    expect(project).toBe("project-a");
    expect(command).toMatchObject({
      proposal: { restore: "a".repeat(64), evidence: "e".repeat(64) },
    });
  }
});

it("shows nothing to another role and says so when the state is unreadable", async () => {
  const read = vi
    .spyOn(humanSession, "restoreHold")
    .mockRejectedValueOnce(new BudgetFailure(403));
  const { container, unmount } = render(
    <RestoreRelease project="project-a" onReleased={vi.fn()} />,
  );
  await vi.waitFor(() => expect(read).toHaveBeenCalledOnce());
  expect(container.textContent).toBe("");
  unmount();
  read.mockRejectedValueOnce(new BudgetFailure(503));
  render(<RestoreRelease project="project-a" onReleased={vi.fn()} />);
  expect(await screen.findByText(/could not be read/)).toBeTruthy();
});

it("rejects a hold with a missing check or a hidden blocker", () => {
  const { checks, ...rest } = hold(0);
  const value = (h: unknown) => ({ schema: 1, hold: h });
  expect(parseRestoreHold(value(null))).toBeNull();
  expect(parseRestoreHold(value(hold(1)))).toEqual(hold(1));
  for (const bad of [
    undefined,
    { ...rest, checks: checks.slice(1) },
    { ...hold(1), blocked: false },
    { ...hold(0), evidence: "short" },
  ])
    expect(() => parseRestoreHold(value(bad))).toThrow();
});
