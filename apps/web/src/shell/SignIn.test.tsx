import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import { SessionGate } from "./SignIn";
import { loadPreferences } from "../app/preferences";
import type { AuthState } from "../auth/session";

const state: { current: AuthState } = {
  current: {
    phase: "unauthenticated",
    stage: "primary",
    password: true,
    email: false,
    message: "",
    session: null,
    challenge: null,
  },
};
const calls = vi.hoisted(() => ({
  password: vi.fn(async () => undefined),
  email: vi.fn(async () => undefined),
  factor: vi.fn(async () => undefined),
}));
vi.mock("../auth/session", () => ({
  humanSession: {
    getSnapshot: () => state.current,
    subscribe: () => () => undefined,
    start: async () => undefined,
    dispose: () => undefined,
    beginAgain: async () => undefined,
    ...calls,
  },
}));
const gate = () =>
  render(
    <SessionGate
      preferences={loadPreferences()}
      setPreferences={() => undefined}
    >
      <p>Private panel</p>
    </SessionGate>,
  );
beforeEach(() => {
  state.current = {
    phase: "unauthenticated",
    stage: "primary",
    password: true,
    email: false,
    message: "",
    session: null,
    challenge: null,
  };
  Object.values(calls).forEach((f) => f.mockClear());
});

it("native form fallback cannot place authentication input in a GET URL", () => {
  gate();
  const password = screen.getByLabelText("Password", { exact: true });
  const form = password.closest("form");
  expect(form?.method).toBe("post");
  expect(form?.getAttribute("action")).toBe("/api/control/v1/auth/password");
  expect(screen.queryByText("Private panel")).not.toBeInTheDocument();
});

it("clears the password from the DOM after submitting", async () => {
  gate();
  await userEvent.type(screen.getByLabelText("Email address"), "a@example.com");
  const password = screen.getByLabelText("Password", { exact: true });
  await userEvent.type(password, "correct horse battery");
  await userEvent.click(screen.getByRole("button", { name: /^Sign in/ }));
  expect(calls.password).toHaveBeenCalledWith(
    "a@example.com",
    "correct horse battery",
  );
  expect(password).toHaveValue("");
});

it("offers one email step when password sign-in is not configured", async () => {
  state.current = { ...state.current, password: false, email: true };
  gate();
  expect(screen.queryByLabelText("Password", { exact: true })).toBeNull();
  // No choice between link and code: one email carries both.
  expect(screen.queryByRole("radio")).toBeNull();
  await userEvent.type(screen.getByLabelText("Email address"), "a@example.com");
  await userEvent.click(screen.getByRole("button", { name: /Email me/ }));
  expect(calls.email).toHaveBeenCalledWith("a@example.com", "magic_link");
});

it("takes the 8-digit email code in one box per digit", () => {
  state.current = { ...state.current, stage: "email", phase: "email_pending" };
  gate();
  const code = screen.getByLabelText("Code from the email");
  expect(code).toHaveAttribute("maxlength", "8");
  expect(code).toHaveAttribute("minlength", "8");
  expect(code).toHaveAttribute("autocomplete", "one-time-code");
});

it("asks for an authenticator or recovery code at the factor step", async () => {
  state.current = { ...state.current, stage: "factor" };
  gate();
  expect(
    screen.getByRole("heading", { name: "Two-step verification" }),
  ).toBeVisible();
  await userEvent.click(
    screen.getByRole("button", { name: "Use a recovery code instead" }),
  );
  expect(screen.getByLabelText("Recovery code")).toBeVisible();
});

it("shows the private panel only for an authenticated session", () => {
  state.current = { ...state.current, phase: "authenticated" };
  gate();
  expect(screen.getByText("Private panel")).toBeVisible();
});

it("never claims sign-in works when the secure service is unavailable", () => {
  state.current = {
    ...state.current,
    phase: "unavailable",
    message: "A trusted HTTPS connection is required to sign in.",
  };
  gate();
  expect(
    screen.getByRole("heading", { name: "Secure sign-in unavailable" }),
  ).toBeVisible();
  expect(screen.queryByLabelText("Password", { exact: true })).toBeNull();
});

it("account tabs are links to /account/<tab>", async () => {
  const { AccountPage } = await import("./Account");
  render(
    <AccountPage
      tab="security"
      preferences={loadPreferences()}
      setPreferences={() => undefined}
    />,
  );
  const nav = screen.getByRole("navigation", { name: "Account" });
  const links = within(nav).getAllByRole("link");
  expect(links.map((l) => l.getAttribute("href"))).toEqual([
    "/account/profile",
    "/account/security",
    "/account/sessions",
    "/account/display",
  ]);
  expect(
    within(nav).getByRole("link", { name: "Sign-in & security" }),
  ).toHaveAttribute("aria-current", "page");
  expect(
    screen.getByRole("heading", { level: 1, name: "Account" }),
  ).toBeInTheDocument();
});
