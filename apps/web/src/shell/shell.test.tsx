import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClientProvider } from "@tanstack/react-query";
import { createMemoryHistory, RouterProvider } from "@tanstack/react-router";
import { afterEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../data/query";
import { demoSource, DEMO_PROJECT } from "../testing/demo";
import { createAppRouter } from "../router";
import appIconUrl from "../../../../assets/brand/rolvya-app-icon.svg?url";

function mount(path = `/p/${DEMO_PROJECT}/projects`) {
  const router = createAppRouter(demoSource, {
    history: createMemoryHistory({ initialEntries: [path] }),
  });
  render(
    <QueryClientProvider client={createQueryClient()}>
      <RouterProvider router={router} />
    </QueryClientProvider>,
  );
  return router;
}
const original = window.matchMedia;
afterEach(() => {
  localStorage.clear();
  window.matchMedia = original;
});

describe("app shell", () => {
  it("sidebar lists exactly five section links with aria-current on the active one", async () => {
    mount(`/p/${DEMO_PROJECT}/execution`);
    const nav = await screen.findByRole("navigation", { name: "Sections" });
    const links = within(nav).getAllByRole("link");
    expect(links.map((l) => l.textContent)).toEqual([
      "Projects",
      "Execution",
      "Costs & Approvals",
      "Connections",
      "Results & Activity",
    ]);
    expect(
      within(nav).getByRole("link", { name: "Execution" }),
    ).toHaveAttribute("aria-current", "page");
    expect(
      links.filter((l) => l.getAttribute("aria-current") === "page"),
    ).toHaveLength(1);
  });

  it("collapsed sidebar shows the app-icon tile and keeps link names accessible", async () => {
    mount();
    await userEvent.click(
      await screen.findByRole("button", { name: "Collapse sidebar" }),
    );
    const brand = screen.getAllByRole("img", { name: "Rolvya" });
    expect(brand).toHaveLength(1);
    expect(brand[0]).toHaveAttribute("src", appIconUrl);
    const nav = screen.getByRole("navigation", { name: "Sections" });
    expect(
      within(nav).getByRole("link", { name: "Costs & Approvals" }),
    ).toBeInTheDocument();
    expect(localStorage.getItem("rolvya.v3.sidebar")).toBe("collapsed");
    expect(
      screen.getByRole("button", { name: "Expand sidebar" }),
    ).toBeInTheDocument();
  });

  it("⌘K opens the palette and Enter on Execution navigates", async () => {
    const router = mount();
    await screen.findByRole("navigation", { name: "Sections" });
    await userEvent.keyboard("{Meta>}k{/Meta}");
    // The palette is a lazy chunk: on a busy machine its first render can take
    // longer than the default second.
    const dialog = await screen.findByRole(
      "dialog",
      { name: "Command palette" },
      { timeout: 10_000 },
    );
    await userEvent.type(within(dialog).getByRole("combobox"), "Execution");
    await userEvent.keyboard("{Enter}");
    await waitFor(() =>
      expect(router.state.location.pathname).toBe(
        `/p/${DEMO_PROJECT}/execution`,
      ),
    );
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  }, 20_000);

  it("workspace switcher lists the simulated workspaces with roles", async () => {
    mount();
    await userEvent.click(
      await screen.findByRole("button", { name: /Workspace/ }),
    );
    expect((await screen.findAllByText("Rolvya Labs")).length).toBe(2);
    expect(screen.getByText("Northwind client")).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: /New workspace/ }),
    ).toBeInTheDocument();
  });

  it("notifications open the simulated feed, never the production notice", async () => {
    mount();
    const button = await screen.findByRole("button", {
      name: /Notifications/,
    });
    await userEvent.click(button);
    expect(
      screen.queryByText(/Notifications are not available yet/),
    ).not.toBeInTheDocument();
  });

  it("demo banner speed control changes the simulation speed", async () => {
    mount();
    const speed = await screen.findByRole("radiogroup", {
      name: "Simulation speed",
    });
    await userEvent.click(within(speed).getByRole("radio", { name: "4×" }));
    await waitFor(() =>
      expect(within(speed).getByRole("radio", { name: "4×" })).toBeChecked(),
    );
  });

  it("user card shows the role for the current project", async () => {
    mount();
    const card = await screen.findByRole("button", { name: /Account menu/ });
    await waitFor(() => expect(card).toHaveTextContent("Owner"));
  });

  it("below 768px a menu button opens the sidebar sheet and Escape closes it, returning focus", async () => {
    window.matchMedia = vi.fn((query: string) => ({
      matches: query.includes("max-width"),
      media: query,
      addEventListener() {},
      removeEventListener() {},
    })) as unknown as typeof window.matchMedia;
    mount();
    expect(
      screen.queryByRole("navigation", { name: "Sections" }),
    ).not.toBeInTheDocument();
    const menu = await screen.findByRole("button", { name: "Open navigation" });
    await userEvent.click(menu);
    const sheet = await screen.findByRole("dialog", { name: "Navigation" });
    expect(
      within(sheet).getByRole("navigation", { name: "Sections" }),
    ).toBeInTheDocument();
    await userEvent.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(menu).toHaveFocus();
  });
});
