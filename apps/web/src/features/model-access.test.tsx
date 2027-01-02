import { afterEach, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { BudgetFailure } from "../api/budget";
import {
  cents,
  parseDone,
  parseModelSetup,
  type ModelSetup,
} from "../api/model-access";
import { humanSession } from "../auth/session";
import { ModelAccess } from "./model-access";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});
const line = (model: string, input: number, inputLimit = 1_000_000) => ({
  provider: "anthropic",
  model,
  input,
  output: input * 5,
  inputLimit,
});
const setup = (change: Partial<ModelSetup> = {}): ModelSetup => ({
  provider: "anthropic",
  account: "main",
  models: ["small", "large"],
  step: "permit",
  credentialVersion: 1,
  connection: { id: "mcn-1", checkedUntil: 1_767_000_000 },
  prices: {
    checked: "2027-01-02",
    digest: "d".repeat(64),
    lines: [line("small", 10, 100_000), line("small", 50), line("large", 200)],
  },
  limits: { amount: 100_000, days: 7 },
  permit: null,
  ...change,
});
const permit = {
  id: "c".repeat(32),
  status: "active" as const,
  models: ["small"],
  amount: 250,
  used: 3,
  calls: 3,
  expiresAt: 1_767_000_000,
};
const action = "b".repeat(32);
const pending = {
  state: "pending" as const,
  action,
  password: true,
  email: false,
  totp: false,
  serverNow: 1000,
};
const committed = {
  state: "committed" as const,
  action,
  financialSequence: null,
};

it("shows the prices and permits exactly the chosen terms after a fresh password", async () => {
  const read = vi
    .spyOn(humanSession, "modelSetup")
    .mockResolvedValueOnce(setup())
    .mockResolvedValue(setup({ permit }));
  const send = vi
    .spyOn(humanSession, "modelPermit")
    .mockResolvedValueOnce({ ...pending, proofExpiresAt: null })
    .mockResolvedValueOnce({ ...pending, proofExpiresAt: 1300 })
    .mockResolvedValueOnce(committed);
  render(<ModelAccess project="project-a" />);
  const user = userEvent.setup();
  expect(await screen.findByText(/cannot call a model/)).toBeTruthy();
  expect(screen.getByText("100,000 tokens")).toBeTruthy();
  expect(screen.getByText("$10.00")).toBeTruthy();
  const prepare = screen.getByRole("button", { name: "Prepare permit" });
  await user.click(screen.getByRole("checkbox", { name: "small" }));
  expect(prepare).toHaveProperty("disabled", true);
  await user.click(screen.getByRole("checkbox", { name: /read the prices/ }));
  const amount = screen.getByLabelText(/Highest total/);
  await user.type(amount, "1000.01");
  await user.click(prepare);
  expect(screen.getByRole("alert").textContent).toMatch(/between 0.01/);
  expect(send).not.toHaveBeenCalled();
  await user.clear(amount);
  await user.type(amount, "2.50");
  await user.click(prepare);
  await user.type(await screen.findByLabelText(/Current password/), "secret");
  await user.click(screen.getByRole("button", { name: "Verify this action" }));
  await user.click(await screen.findByRole("button", { name: "Give permit" }));
  expect(await screen.findByText("$0.03 of $2.50 in 3 calls")).toBeTruthy();
  expect(read).toHaveBeenCalledTimes(2);
  expect(send).toHaveBeenCalledTimes(3);
  for (const [project, command] of send.mock.calls) {
    expect(project).toBe("project-a");
    expect(command).toMatchObject({
      proposal: {
        confirm: true,
        terms: {
          connection: "mcn-1",
          credentialVersion: 1,
          models: ["small"],
          prices: "d".repeat(64),
          amount: 250,
          days: 1,
        },
      },
    });
  }
});

it("cancels an active permit with one press and says when that failed", async () => {
  vi.spyOn(humanSession, "modelSetup")
    .mockResolvedValueOnce(setup({ permit }))
    .mockResolvedValue(setup({ permit: { ...permit, status: "cancelled" } }));
  const cancel = vi
    .spyOn(humanSession, "modelCancel")
    .mockRejectedValueOnce(new BudgetFailure(503))
    .mockResolvedValueOnce(undefined);
  render(<ModelAccess project="project-a" />);
  const user = userEvent.setup();
  const button = await screen.findByRole("button", { name: "Cancel permit" });
  await user.click(button);
  expect((await screen.findByRole("alert")).textContent).toMatch(
    /could not be cancelled/,
  );
  await user.click(button);
  expect(await screen.findByText(/was cancelled/)).toBeTruthy();
  expect(cancel).toHaveBeenLastCalledWith("project-a", permit.id);
  expect(screen.queryByRole("button", { name: "Cancel permit" })).toBeNull();
});

it("approves the configured account with a password before it can be checked", async () => {
  vi.spyOn(humanSession, "modelSetup")
    .mockResolvedValueOnce(setup({ step: "connect", connection: null }))
    .mockResolvedValue(
      setup({ step: "check", connection: { id: "mcn-1", checkedUntil: null } }),
    );
  const staged = {
    proposal: "a".repeat(32),
    digest: "e".repeat(64),
    confirm: true as const,
  };
  vi.spyOn(humanSession, "modelPrepare").mockResolvedValue(staged);
  const send = vi
    .spyOn(humanSession, "modelConnect")
    .mockResolvedValueOnce({ ...pending, proofExpiresAt: 1300 })
    .mockResolvedValueOnce(committed);
  const check = vi
    .spyOn(humanSession, "modelCheck")
    .mockRejectedValueOnce(new BudgetFailure(403))
    .mockRejectedValueOnce(new BudgetFailure(503));
  render(<ModelAccess project="project-a" />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("checkbox"));
  await user.click(screen.getByRole("button", { name: "Prepare approval" }));
  await user.click(
    await screen.findByRole("button", { name: "Approve account" }),
  );
  expect(send.mock.calls[0]).toEqual([
    "project-a",
    { stage: "prepare", proposal: staged },
  ]);
  const button = await screen.findByRole("button", { name: "Check account" });
  expect(screen.queryByRole("button", { name: "Prepare permit" })).toBeNull();
  await user.click(button);
  expect(await screen.findByText(/refused the key/)).toBeTruthy();
  await user.click(button);
  expect(await screen.findByText(/usable answer/)).toBeTruthy();
  expect(check).toHaveBeenCalledTimes(2);
});

it("shows nothing without an account or for another role, and says when it cannot read", async () => {
  const read = vi
    .spyOn(humanSession, "modelSetup")
    .mockResolvedValueOnce(null)
    .mockRejectedValueOnce(new BudgetFailure(403))
    .mockRejectedValueOnce(new BudgetFailure(503));
  for (const times of [1, 2]) {
    const { container, unmount } = render(<ModelAccess project="project-a" />);
    await vi.waitFor(() => expect(read).toHaveBeenCalledTimes(times));
    expect(container.textContent).toBe("");
    unmount();
  }
  render(<ModelAccess project="project-a" />);
  expect(await screen.findByText(/could not be read/)).toBeTruthy();
});

it("rejects an account without a visible price or with impossible totals", () => {
  const value = (s: unknown) => ({ schema: 1, setup: s });
  expect(parseModelSetup(value(null))).toBeNull();
  expect(parseModelSetup(value(setup({ permit })))).toEqual(setup({ permit }));
  const { prices } = setup();
  for (const bad of [
    undefined,
    setup({ models: ["small", "hidden"] }),
    setup({ step: "other" as never }),
    setup({ connection: null }),
    setup({ credentialVersion: null }),
    setup({ permit: { ...permit, used: 251 } }),
    setup({ permit: { ...permit, id: "short" } }),
    setup({ prices: { ...prices, digest: "short" } }),
    setup({ prices: { ...prices, lines: [line("small", 0)] } }),
  ])
    expect(() => parseModelSetup(value(bad))).toThrow();
  expect(() =>
    parseDone({ schema: 1, state: "cancelled" }, "checked"),
  ).toThrow();
});

it("reads an amount as exact cents", () => {
  expect(["2", "2.5", "2,50", " 0.07 ", "1000"].map(cents)).toEqual([
    200, 250, 250, 7, 100_000,
  ]);
  for (const bad of ["", "-1", "1.005", "1e3", "1.000,50", "$2", "123456"])
    expect(cents(bad)).toBeNull();
});
