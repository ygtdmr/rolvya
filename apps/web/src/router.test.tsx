import { render, screen, waitFor } from "@testing-library/react";
import { QueryClientProvider } from "@tanstack/react-query";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { ReadError } from "./api/client";
import { humanSession } from "./auth/session";
import { createQueryClient } from "./data/query";
import { demoSource, DEMO_PROJECT } from "./testing/demo";
import { createAppRouter, type SectionLoaders } from "./router";

function mount(
  path: string,
  sections?: Partial<SectionLoaders>,
  source = demoSource,
) {
  const router = createAppRouter(source, {
    history: createMemoryHistory({ initialEntries: [path] }),
    sections,
  });
  render(
    <QueryClientProvider client={createQueryClient()}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
  return router;
}

afterEach(() => {
  sessionStorage.clear();
  vi.restoreAllMocks();
});

describe("router", () => {
  it("invalid task id in search is dropped", async () => {
    const router = mount(`/p/${DEMO_PROJECT}/execution?task=%3Cscript%3E`);
    await waitFor(() =>
      expect(router.state.matches.at(-1)?.routeId).toBe(
        "/p/$project/execution",
      ),
    );
    expect(router.state.matches.at(-1)?.search).toEqual({});
  });

  it("a valid task id survives search validation", async () => {
    const router = mount(`/p/${DEMO_PROJECT}/execution?task=A`);
    await waitFor(() =>
      expect(router.state.matches.at(-1)?.search).toEqual({ task: "A" }),
    );
  });

  it("unknown section path renders not-found within the shell", async () => {
    mount(`/p/${DEMO_PROJECT}/bogus`);
    expect(
      await screen.findByRole("heading", { name: "Page not found" }),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("navigation", { name: "Sections" }),
    ).toBeInTheDocument();
  });

  it("the start page redirects to the default project", async () => {
    const router = mount("/");
    await waitFor(() =>
      expect(router.state.location.pathname).toBe(
        `/p/${DEMO_PROJECT}/projects`,
      ),
    );
  });

  it("chunk load failure shows reload banner", async () => {
    const message = "Failed to fetch dynamically imported module";
    // TanStack reloads the page once on a missing chunk; this marks that
    // reload as done so the second failure reaches the error boundary.
    sessionStorage.setItem(`tanstack_router_reload:${message}`, "1");
    mount(`/p/${DEMO_PROJECT}/connections`, {
      connections: () => Promise.reject(new TypeError(message)),
    });
    expect(
      await screen.findByRole("button", { name: "Reload" }),
    ).toBeInTheDocument();
  });

  it("the first account creates the first project from the empty start page", async () => {
    const list: { id: string; name: string; detail: string }[] = [];
    const id = `prj-${"a".repeat(32)}`;
    const state = {
      ...humanSession.getSnapshot(),
      session: {
        user: "a".repeat(32),
        session: "b".repeat(32),
        generation: 1,
        assurance: "primary" as const,
        absoluteExpires: 9000000,
        lastHumanAt: 1000000,
        createsProjects: true,
      },
    };
    vi.spyOn(humanSession, "getSnapshot").mockReturnValue(state);
    vi.spyOn(humanSession, "createProject").mockImplementation((name) => {
      list.push({ id, name, detail: "" });
      return Promise.resolve(id);
    });
    const router = mount("/", undefined, {
      ...demoSource,
      projects: () => Promise.resolve([...list]),
      snapshot: () => Promise.reject(new ReadError("unavailable")),
    });
    const user = userEvent.setup();
    await user.click(
      await screen.findByRole("button", { name: "New project" }),
    );
    await user.type(screen.getByLabelText("Project name"), "First");
    await user.click(screen.getByRole("button", { name: "Create project" }));
    await waitFor(() =>
      expect(router.state.location.pathname).toBe(`/p/${id}/projects`),
    );
    expect(screen.queryByText("Project access denied")).toBeNull();
  });

  it("an account that may not create projects is not offered it", async () => {
    mount("/", undefined, {
      ...demoSource,
      projects: () => Promise.resolve([]),
    });
    expect(await screen.findByText("No project yet")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "New project" })).toBeNull();
  });
});
