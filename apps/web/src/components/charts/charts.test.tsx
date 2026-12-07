import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { HatchedBars } from "./hatched-bars";
import { Waterfall } from "./waterfall";
import { DotStrip, type DotStripPoint } from "./dot-strip";
import { StepLine } from "./step-line";

const fmt = (n: number) => `$${n.toFixed(2)}`;
const bars = [
  { key: "a", label: "Mon", value: 10, tone: "primary" as const },
  { key: "b", label: "Tue", value: 20, tone: "primary" as const },
  { key: "c", label: "Wed", value: 30, tone: "primary" as const },
];

describe("chart kit", () => {
  it("every chart exposes a table equivalent with the same values", () => {
    render(<HatchedBars data={bars} format={fmt} label="Daily spend" />);
    const table = screen.getByRole("table", { name: "Daily spend" });
    const rows = within(table).getAllByRole("row").slice(1);
    expect(rows).toHaveLength(3);
    expect(rows.map((r) => r.textContent)).toEqual([
      "Mon$10.00",
      "Tue$20.00",
      "Wed$30.00",
    ]);
  });

  it("last bar uses solid fill when highlightLast", () => {
    const { container } = render(
      <HatchedBars
        data={bars}
        format={fmt}
        label="Daily spend"
        highlightLast
      />,
    );
    const rects = [...container.querySelectorAll("rect[data-bar]")];
    expect(rects).toHaveLength(3);
    expect(rects.at(-1)).toHaveAttribute("fill", "var(--color-tone-primary)");
    for (const r of rects.slice(0, -1))
      expect(r).toHaveAttribute("fill", "url(#hatch-primary)");
  });

  it("waterfall steps descend from start to end", () => {
    const { container } = render(
      <Waterfall
        label="Budget"
        format={String}
        steps={[
          { key: "s", label: "Ceiling", value: 100, kind: "start" },
          { key: "r", label: "Reserved", value: -30, kind: "delta" },
          { key: "c", label: "Committed", value: -20, kind: "delta" },
          { key: "e", label: "Headroom", value: 0, kind: "end" },
        ]}
      />,
    );
    const end = container.querySelector('rect[data-step="e"]');
    expect(end).toHaveAttribute("data-value", "50");
    const table = screen.getByRole("table", { name: "Budget" });
    expect(within(table).getAllByRole("row").at(-1)).toHaveTextContent(
      "Headroom50",
    );
  });

  const points: DotStripPoint[] = [
    { id: "t1", value: 1, tone: "critical", label: "Failed" },
    { id: "t2", value: 1, tone: "critical", label: "Failed" },
    { id: "t3", value: 2, tone: "ok", label: "Done" },
    { id: "t4", value: 3, tone: "ok", label: "Done" },
    { id: "t5", value: 3, tone: "ok", label: "Done", to: "/p/x/execution" },
  ];
  const legend = [
    { tone: "critical" as const, label: "Critical" },
    { tone: "ok" as const, label: "On target" },
  ];

  it("dot strip legend counts points per tone", () => {
    render(
      <DotStrip
        points={points}
        domain={[0, 4]}
        format={String}
        legend={legend}
        label="Task durations"
      />,
    );
    const items = screen.getAllByRole("listitem").map((li) => li.textContent);
    expect(items).toContain("Critical 2");
    expect(items).toContain("On target 3");
  });

  it("dot strip point with a target is keyboard focusable and links", async () => {
    render(
      <DotStrip
        points={points}
        domain={[0, 4]}
        format={String}
        legend={legend}
        label="Task durations"
      />,
    );
    const link = screen.getByRole("link", { name: /t5/ });
    expect(link).toHaveAttribute("href", "/p/x/execution");
    await userEvent.tab();
    expect(link).toHaveFocus();
  });

  it("step line renders nothing but an empty state for fewer than 2 points", () => {
    const { container } = render(
      <StepLine
        points={[{ x: new Date(0), y: 1 }]}
        format={String}
        label="Reserved over time"
        emptyLabel="Not enough history yet"
      />,
    );
    expect(container.querySelector("svg")).toBeNull();
    expect(screen.getByText("Not enough history yet")).toBeInTheDocument();
  });
});
