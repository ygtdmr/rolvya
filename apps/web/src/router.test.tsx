import { render, screen, waitFor } from "@testing-library/react";
import { QueryClientProvider } from "@tanstack/react-query";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { afterEach, describe, expect, it } from "vitest";
import { createQueryClient } from "./data/query";
import { demoSource, DEMO_PROJECT } from "./testing/demo";
import { createAppRouter, type SectionLoaders } from "./router";

function mount(path: string, sections?: Partial<SectionLoaders>) {
  const router = createAppRouter(demoSource, {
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

afterEach(() => sessionStorage.clear());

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
});
