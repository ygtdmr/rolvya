import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { expect, it, vi } from "vitest";
import { Button, Segmented, Switch, Tabs } from "./kit";
import { LoadOlder } from "./load-older";
import { Field } from "./form";

it("segmented choice moves with arrow keys and exposes the checked radio", async () => {
  function Demo() {
    const [v, setV] = useState<"a" | "b" | "c">("a");
    return (
      <Segmented
        label="Mode"
        value={v}
        onChange={setV}
        options={[
          { value: "a", label: "A" },
          { value: "b", label: "B" },
          { value: "c", label: "C" },
        ]}
      />
    );
  }
  render(<Demo />);
  screen.getByRole("radio", { name: "A" }).focus();
  await userEvent.keyboard("{ArrowRight}");
  expect(screen.getByRole("radio", { name: "B" })).toHaveAttribute(
    "aria-checked",
    "true",
  );
  await userEvent.keyboard("{ArrowLeft}{ArrowLeft}");
  expect(screen.getByRole("radio", { name: "C" })).toHaveAttribute(
    "aria-checked",
    "true",
  );
});

it("tabs link their panel and wrap at the ends", async () => {
  function Demo() {
    const [v, setV] = useState<"x" | "y">("x");
    return (
      <Tabs
        label="View"
        panelId="p"
        value={v}
        onChange={setV}
        options={[
          { value: "x", label: "X" },
          { value: "y", label: "Y" },
        ]}
      />
    );
  }
  render(<Demo />);
  const x = screen.getByRole("tab", { name: "X" });
  expect(x).toHaveAttribute("aria-controls", "p");
  x.focus();
  await userEvent.keyboard("{ArrowLeft}");
  expect(screen.getByRole("tab", { name: "Y" })).toHaveAttribute(
    "aria-selected",
    "true",
  );
});

it("switch and loading button announce their state", async () => {
  const change = vi.fn();
  render(
    <>
      <Switch label="Reduce motion" checked={false} onChange={change} />
      <Button loading>Save</Button>
    </>,
  );
  await userEvent.click(screen.getByRole("switch", { name: "Reduce motion" }));
  expect(change).toHaveBeenCalledWith(true);
  expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Save" })).toHaveAttribute(
    "aria-busy",
    "true",
  );
});

it("older records load only with a controller cursor", async () => {
  const load = vi.fn();
  const view = render(<LoadOlder next={null} busy={false} onLoad={load} />);
  expect(screen.queryByRole("button")).toBeNull();
  view.rerender(<LoadOlder next="c_2" busy={false} onLoad={load} />);
  await userEvent.click(
    screen.getByRole("button", { name: "Load older records" }),
  );
  expect(load).toHaveBeenCalledWith("c_2");
});

it("a floating-label field keeps its accessible name and error", () => {
  render(<Field label="Email" error="Enter an address" />);
  const input = screen.getByLabelText("Email");
  expect(input).toHaveAttribute("aria-invalid", "true");
  expect(input).toHaveAccessibleDescription(/Enter an address/);
});
