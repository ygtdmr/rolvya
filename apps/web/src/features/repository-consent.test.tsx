import { afterEach, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { BudgetFailure } from "../api/budget";
import {
  folders,
  parseRepositorySetup,
  type RepositorySetup,
} from "../api/repository";
import { humanSession } from "../auth/session";
import { RepositoryConsent } from "./repository-consent";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});
const reference = (record: string) => ({
  connection: "github-app",
  account: "app-123",
  record,
  version: 2,
});
const setup = (over: Partial<RepositorySetup> = {}): RepositorySetup => ({
  app: 123,
  installation: 7,
  repository: 99,
  mode: "read_only",
  now: 1_800_000_000,
  keys: {
    signing_key: reference("signing"),
    webhook_secret: reference("webhook"),
  },
  version: 3,
  consent: null,
  ...over,
});
const consent = {
  matches: true,
  status: "registered" as const,
  location: "owner/name",
  branch: "main",
  prefixes: ["src/"],
  until: 1_800_100_000,
};

it("consents to exactly the configured repository after a fresh password", async () => {
  vi.spyOn(humanSession, "repositorySetup")
    .mockResolvedValueOnce(setup())
    .mockResolvedValue(setup({ version: 4, consent }));
  const staged = {
    proposal: "c".repeat(32),
    digest: "d".repeat(64),
    confirm: true as const,
  };
  const prepare = vi
    .spyOn(humanSession, "repositoryPrepare")
    .mockResolvedValue(staged);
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
    .spyOn(humanSession, "repositoryConsent")
    .mockResolvedValueOnce({ ...pending, proofExpiresAt: null })
    .mockResolvedValueOnce({ ...pending, proofExpiresAt: 1300 })
    .mockResolvedValueOnce({
      state: "committed",
      action,
      financialSequence: null,
    });
  const onCommitted = vi.fn();
  render(<RepositoryConsent project="project-a" onCommitted={onCommitted} />);
  const user = userEvent.setup();
  await user.type(
    await screen.findByLabelText("Repository name"),
    "owner/name",
  );
  await user.type(
    screen.getByLabelText("Folders that may change"),
    "src, docs/",
  );
  const submit = screen.getByRole("button", { name: "Prepare consent" });
  expect(submit).toHaveProperty("disabled", true);
  await user.click(screen.getByRole("checkbox"));
  await user.click(submit);
  await user.type(await screen.findByLabelText(/Current password/), "secret");
  await user.click(screen.getByRole("button", { name: "Verify this action" }));
  await user.click(await screen.findByRole("button", { name: "Give consent" }));
  expect(await screen.findByText(/may use the repository/)).toBeTruthy();
  expect(onCommitted).toHaveBeenCalledOnce();
  expect(prepare).toHaveBeenCalledExactlyOnceWith("project-a", {
    project: "project-a",
    app: 123,
    installation: 7,
    repository: 99,
    location: "owner/name",
    source_branch: "main",
    permissions: {
      contents: "write",
      metadata: "read",
      pull_requests: "write",
    },
    namespace: "RolvyaAttemptsV1",
    allowed_prefixes: ["src/", "docs/"],
    signing_key: reference("signing"),
    webhook_secret: reference("webhook"),
    expected_version: 3,
    valid_until: 1_800_000_000 + 90 * 86400,
    enabled: true,
  });
  for (const [, command] of send.mock.calls)
    expect(command).toMatchObject({ proposal: staged });
});

it("offers no consent before the host stored the keys and explains a lost one", async () => {
  const read = vi
    .spyOn(humanSession, "repositorySetup")
    .mockResolvedValueOnce(setup({ keys: null }))
    .mockResolvedValueOnce(
      setup({ consent: { ...consent, status: "revoked" } }),
    );
  render(<RepositoryConsent project="project-a" onCommitted={vi.fn()} />);
  expect(
    await screen.findByText(/not stored on the controller yet/),
  ).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Prepare consent" })).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Check again" }));
  expect(await screen.findByText(/no longer applies/)).toBeTruthy();
  expect(screen.getByLabelText("Repository name")).toHaveProperty(
    "value",
    "owner/name",
  );
  expect(read).toHaveBeenCalledTimes(2);
});

it("shows nothing without a configuration or for another role", async () => {
  const read = vi
    .spyOn(humanSession, "repositorySetup")
    .mockResolvedValueOnce(null)
    .mockRejectedValueOnce(new BudgetFailure(403));
  for (const calls of [1, 2]) {
    const { container, unmount } = render(
      <RepositoryConsent project="project-a" onCommitted={vi.fn()} />,
    );
    await vi.waitFor(() => expect(read).toHaveBeenCalledTimes(calls));
    expect(container.textContent).toBe("");
    unmount();
  }
});

it("rejects an incomplete setup and normalizes folders", () => {
  const value = (s: unknown) => ({ schema: 1, setup: s });
  expect(parseRepositorySetup(value(null))).toBeNull();
  expect(parseRepositorySetup(value(setup({ consent })))).toEqual(
    setup({ consent }),
  );
  for (const bad of [
    undefined,
    { ...setup(), mode: "admin" },
    { ...setup(), keys: undefined },
    { ...setup(), keys: { signing_key: reference("signing") } },
    { ...setup(), consent: { ...consent, status: "unknown" } },
  ])
    expect(() => parseRepositorySetup(value(bad))).toThrow();
  expect(folders(" src , docs//,src/, ")).toEqual(["src/", "docs/"]);
});
