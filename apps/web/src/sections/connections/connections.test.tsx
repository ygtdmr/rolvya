import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import type { Snapshot } from "../../api/model";
import { demoSnapshot } from "../../testing/demo";
import { ConnectionsPage } from "./ConnectionsPage";

const base = demoSnapshot();
const page = (snapshot: Snapshot = base) => (
  <ConnectionsPage
    snapshot={snapshot}
    onOpenTask={() => {}}
    paging={false}
    onLoadOlder={() => {}}
  />
);

describe("Connections page", () => {
  it("groups connections by mode", () => {
    render(page());
    const repo = screen.getByRole("region", { name: "Remote repositories" });
    const model = screen.getByRole("region", { name: "Model access" });
    const worker = screen.getByRole("region", { name: "Worker pools" });
    expect(
      within(repo).getAllByRole("button", { name: /GitHub App/ }),
    ).toHaveLength(1);
    expect(
      within(model)
        .getAllByRole("button")
        .map((b) => b.dataset.id),
    ).toEqual(["openai_A", "anthropic_B", "codex_C", "claude_D"]);
    expect(
      within(worker).getByRole("button", { name: /AWS Fargate/ }),
    ).toBeInTheDocument();
  });

  it("revoked connection shows critical chip", () => {
    const s = structuredClone(base);
    s.connections = s.connections.map((c) =>
      c.id === "openai_A" ? { ...c, status: "revoked" } : c,
    );
    render(page(s));
    const card = screen.getByRole("button", { name: /OpenAI API/ });
    const chip = within(card).getByText("Revoked");
    expect(chip.closest("[data-tone]")).toHaveAttribute(
      "data-tone",
      "critical",
    );
  });

  it("change actions run against the simulated controller", async () => {
    render(page());
    const add = screen.getByRole("button", { name: /Add connection/ });
    expect(add).not.toHaveAttribute("aria-disabled");
    await userEvent.click(screen.getByRole("button", { name: /AWS Fargate/ }));
    const sheet = await screen.findByRole("dialog", { name: "AWS Fargate" });
    for (const name of [/Verify again/, /Revoke/])
      expect(within(sheet).getByRole("button", { name })).not.toHaveAttribute(
        "aria-disabled",
      );
    expect(sheet).toHaveTextContent("Infrastructure account E");
    expect(sheet).toHaveTextContent("Guarantees by design");
  });
});
