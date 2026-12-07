import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { AlertTriangle } from "lucide-react";
import { describe, expect, it, vi } from "vitest";
import { Button } from "./button";
import { StatusChip } from "./status-chip";
import { DeltaChip } from "./delta-chip";
import { Segmented } from "./segmented";
import { NeedsYouList } from "./needs-you";
import { PageHeader } from "./page-header";
import { HighlightCard } from "./highlight-card";
import { Pagination } from "./pagination";
import { Kpi } from "./kpi";

describe("shared Elements", () => {
  it("disabled button announces its reason", async () => {
    const onClick = vi.fn();
    render(
      <Button disabledReason="Needs the project Owner" onClick={onClick}>
        Approve
      </Button>,
    );
    const button = screen.getByRole("button", { name: "Approve" });
    expect(button).toHaveAccessibleDescription("Needs the project Owner");
    expect(button).toHaveAttribute("aria-disabled", "true");
    await userEvent.click(button);
    expect(onClick).not.toHaveBeenCalled();
  });

  it("loading button is busy and ignores clicks", async () => {
    const onClick = vi.fn();
    render(
      <Button loading onClick={onClick}>
        Save
      </Button>,
    );
    const button = screen.getByRole("button", { name: /Save/ });
    expect(button).toHaveAttribute("aria-busy", "true");
    expect(button).toBeDisabled();
    await userEvent.click(button);
    expect(onClick).not.toHaveBeenCalled();
  });

  it("status chip renders tone dot and text", () => {
    render(<StatusChip tone="critical">Critical</StatusChip>);
    const chip = screen.getByText("Critical").closest("[data-tone]");
    expect(chip).toHaveAttribute("data-tone", "critical");
  });

  it("delta chip names direction for screen readers", () => {
    render(
      <DeltaChip direction="down" good={false}>
        1.2 pts
      </DeltaChip>,
    );
    expect(screen.getByText("1.2 pts").parentElement).toHaveTextContent(
      /down/i,
    );
  });

  it("segmented is a radiogroup with arrow-key movement", async () => {
    const onChange = vi.fn();
    render(
      <Segmented
        label="Period"
        value="monthly"
        options={[
          { value: "monthly", label: "Monthly" },
          { value: "quarterly", label: "Quarterly" },
        ]}
        onChange={onChange}
      />,
    );
    const group = screen.getByRole("radiogroup", { name: "Period" });
    await userEvent.tab();
    expect(within(group).getByRole("radio", { name: "Monthly" })).toHaveFocus();
    await userEvent.keyboard("{ArrowRight}");
    const quarterly = within(group).getByRole("radio", { name: "Quarterly" });
    expect(quarterly).toHaveFocus();
    await userEvent.keyboard(" ");
    expect(onChange).toHaveBeenCalledWith("quarterly");
  });

  it("needs-you item is a link to its target", () => {
    render(
      <NeedsYouList
        emptyLabel="Nothing waits"
        items={[
          {
            id: "a",
            tone: "risk",
            icon: AlertTriangle,
            title: "Budget increase waits",
            detail: "Up to $20.00",
            to: "/p/prj_atlas/costs-approvals",
          },
        ]}
      />,
    );
    expect(
      screen.getByRole("link", { name: /Budget increase waits/ }),
    ).toHaveAttribute("href", "/p/prj_atlas/costs-approvals");
  });

  it("needs-you shows its empty label without items", () => {
    render(<NeedsYouList emptyLabel="Nothing waits" items={[]} />);
    expect(screen.getByText("Nothing waits")).toBeInTheDocument();
  });

  it("page header renders breadcrumb as navigation named Breadcrumb", () => {
    render(
      <PageHeader
        title="Dallas"
        breadcrumb={[
          { label: "Branches", to: "/branches" },
          { label: "Dallas" },
        ]}
      />,
    );
    const nav = screen.getByRole("navigation", { name: "Breadcrumb" });
    expect(within(nav).getByRole("link", { name: "Branches" })).toHaveAttribute(
      "href",
      "/branches",
    );
    expect(
      screen.getByRole("heading", { level: 1, name: "Dallas" }),
    ).toBeInTheDocument();
  });

  it("highlight card renders exactly one action link", () => {
    render(
      <HighlightCard
        chip="Waiting for you"
        counter="1 of 2"
        value="$20.00"
        title="Budget increase requested"
        body="Approve or dismiss in Costs & Approvals."
        action={{ label: "Review", to: "/p/x/costs-approvals" }}
      />,
    );
    expect(screen.getAllByRole("link")).toHaveLength(1);
    expect(screen.getByRole("link", { name: "Review" })).toHaveAttribute(
      "href",
      "/p/x/costs-approvals",
    );
  });

  it("pagination marks the current page and moves", async () => {
    const onPage = vi.fn();
    render(<Pagination page={1} pages={3} onPage={onPage} />);
    expect(screen.getByRole("button", { name: "Page 1" })).toHaveAttribute(
      "aria-current",
      "page",
    );
    await userEvent.click(screen.getByRole("button", { name: "Next page" }));
    expect(onPage).toHaveBeenCalledWith(2);
    expect(
      screen.getByRole("button", { name: "Previous page" }),
    ).toHaveAttribute("aria-disabled", "true");
  });

  it("kpi shows the value with its caption", () => {
    render(<Kpi value="34.0%" caption="vs last week" />);
    expect(screen.getByText("34.0%")).toBeInTheDocument();
    expect(screen.getByText("vs last week")).toBeInTheDocument();
  });
});
