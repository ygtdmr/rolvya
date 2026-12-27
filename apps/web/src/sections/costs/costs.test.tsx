import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { Finance, Snapshot } from "../../api/model";
import { demoSnapshot } from "../../testing/demo";
import { budgetSteps } from "./budget-steps";
import { ApprovalDialog } from "./ApprovalDialog";
import { CostsPage } from "./CostsPage";

const base = demoSnapshot();
const known: Finance = {
  ...base.finance!,
  available: "7960",
  unknownLiabilities: 0,
  paused: false,
};
function controller(patch: Partial<Snapshot>): Snapshot {
  return {
    ...structuredClone(base),
    provenance: "controller",
    finance: known,
    capabilities: { ...base.capabilities, budgetIncrease: true },
    ...patch,
  };
}
const page = (snapshot: Snapshot) => (
  <CostsPage
    snapshot={snapshot}
    active
    onRefresh={() => {}}
    paging={false}
    onLoadOlder={() => {}}
  />
);

describe("budgetSteps", () => {
  it("budgetSteps returns null with unknown liabilities", () => {
    expect(budgetSteps({ ...known, unknownLiabilities: 1 })).toBeNull();
    expect(budgetSteps({ ...known, available: null })).toBeNull();
  });

  it("waterfall end equals available", () => {
    const steps = budgetSteps(known)!;
    expect(steps.map((s) => [s.key, s.kind])).toEqual([
      ["ceiling", "start"],
      ["settled", "delta"],
      ["reserved", "delta"],
      ["provisional", "delta"],
      ["available", "end"],
    ]);
    // USD minor units: 7960 cents is 79.60 dollars.
    expect(steps.at(-1)!.value).toBe(79.6);
    expect(steps[1]!.value).toBe(-22.4);
  });
});

describe("Costs page", () => {
  it("unknown headroom shows known rows and says it cannot be computed", () => {
    render(page(controller({ finance: { ...known, unknownLiabilities: 1 } })));
    const card = screen.getByRole("region", { name: "Where the budget went" });
    expect(card).toHaveTextContent(
      "Remaining headroom cannot be computed while cost items are unreconciled.",
    );
    expect(within(card).getByRole("table")).toBeInTheDocument();
    expect(
      screen.getByRole("region", { name: "Budget headroom" }),
    ).toHaveTextContent("Unknown");
  });

  it("forecast shows three labelled values, never one merged number", () => {
    render(page(controller({})));
    const card = screen.getByRole("region", { name: "Forecast to finish" });
    const terms = within(card)
      .getAllByRole("term")
      .map((d) => d.textContent);
    expect(terms).toEqual(["Optimistic", "Expected", "Pessimistic"]);
    expect(within(card).getAllByRole("definition")).toHaveLength(3);
  });

  it("approve disabled for editor with reason", () => {
    render(page(controller({ role: "editor" })));
    const button = screen.getByRole("button", { name: /Raise the ceiling/ });
    expect(button).toHaveAttribute("aria-disabled", "true");
    expect(button).toHaveAccessibleDescription(
      "Only a project Owner can raise the ceiling.",
    );
  });
});

describe("Approval dialog", () => {
  it("dismiss never approves", async () => {
    const send = vi.fn();
    const onOpenChange = vi.fn();
    render(
      <ApprovalDialog
        snapshot={controller({})}
        finance={known}
        active
        demo={false}
        send={send}
        onRefresh={() => {}}
        open
        onOpenChange={onOpenChange}
      />,
    );
    const dialog = screen.getByRole("dialog", {
      name: "Raise the budget ceiling",
    });
    await userEvent.type(
      within(dialog).getByLabelText("New total ceiling"),
      "300",
    );
    await userEvent.click(within(dialog).getByRole("checkbox"));
    await userEvent.click(
      within(dialog).getByRole("button", { name: "Cancel" }),
    );
    expect(onOpenChange).toHaveBeenCalledWith(false);
    expect(send).not.toHaveBeenCalled();
  });

  it("a press while commands are paused is answered, never sent or dropped", async () => {
    const now = Math.floor(Date.now() / 1000);
    const receipt = {
      state: "pending",
      action: "action-1",
      serverNow: now,
      password: true,
      email: false,
      totp: false,
    };
    const send = vi
      .fn()
      .mockResolvedValueOnce({ ...receipt, proofExpiresAt: null })
      .mockResolvedValueOnce({ ...receipt, proofExpiresAt: now + 300 })
      .mockReturnValue(new Promise<never>(() => {}));
    const view = (active: boolean) => (
      <ApprovalDialog
        snapshot={controller({})}
        finance={known}
        active={active}
        demo={false}
        send={send}
        onRefresh={() => {}}
        open
        onOpenChange={() => {}}
      />
    );
    const { rerender } = render(view(true));
    const dialog = within(screen.getByRole("dialog"));
    const press = (name: string) =>
      userEvent.click(dialog.getByRole("button", { name }));
    const refusal = () => dialog.queryByText(/^Not submitted:/);

    await userEvent.type(dialog.getByLabelText("New total ceiling"), "300");
    await userEvent.click(dialog.getByRole("checkbox"));
    rerender(view(false));
    await press("Prepare exact approval");
    expect(refusal()).toBeInTheDocument();
    expect(send).not.toHaveBeenCalled();
    rerender(view(true));
    await press("Prepare exact approval");
    expect(refusal()).not.toBeInTheDocument();

    const password = await dialog.findByLabelText(/^Current password/);
    await userEvent.type(password, "fixture");
    rerender(view(false));
    await press("Verify this action");
    expect(refusal()).toBeInTheDocument();
    expect(password).toHaveValue("fixture");
    expect(send).toHaveBeenCalledTimes(1);
    rerender(view(true));
    await press("Verify this action");

    const name = "Commit exact ceiling increase";
    await dialog.findByRole("button", { name });
    rerender(view(false));
    expect(dialog.getByRole("button", { name })).toHaveAttribute(
      "aria-disabled",
      "true",
    );
    await press(name);
    expect(refusal()).toBeInTheDocument();
    expect(send).toHaveBeenCalledTimes(2);
    // The press is not queued: only a new one commits.
    rerender(view(true));
    expect(send).toHaveBeenCalledTimes(2);
    await press(name);
    expect(send).toHaveBeenCalledTimes(3);
    expect(send).toHaveBeenLastCalledWith(
      expect.objectContaining({ stage: "execute", action: "action-1" }),
    );
    expect(refusal()).not.toBeInTheDocument();
  });

  it("the exact proposal is sent only from the approve button", async () => {
    const send = vi.fn(() => new Promise<never>(() => {}));
    render(
      <ApprovalDialog
        snapshot={controller({})}
        finance={known}
        active
        demo={false}
        send={send}
        onRefresh={() => {}}
        open
        onOpenChange={() => {}}
      />,
    );
    const dialog = screen.getByRole("dialog");
    await userEvent.type(
      within(dialog).getByLabelText("New total ceiling"),
      "300",
    );
    await userEvent.click(within(dialog).getByRole("checkbox"));
    await userEvent.click(
      within(dialog).getByRole("button", { name: /Prepare exact approval/ }),
    );
    expect(send).toHaveBeenCalledWith({
      stage: "prepare",
      proposal: {
        expectedVersion: known.version,
        currency: "USD",
        previous: known.ceiling,
        total: "30000",
        confirm: true,
      },
    });
  });
});
