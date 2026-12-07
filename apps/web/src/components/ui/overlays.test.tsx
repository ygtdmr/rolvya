import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { Dialog, DialogContent, DialogTrigger } from "./dialog";
import { Sheet, SheetContent, SheetTrigger } from "./sheet";
import { Field } from "./field";
import { Notice } from "./notice";
import { EmptyState } from "./empty-state";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "./tabs";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuTrigger,
} from "./dropdown-menu";

describe("overlay and form Elements", () => {
  it("dialog is modal, titled, closes on Escape and returns focus", async () => {
    render(
      <Dialog>
        <DialogTrigger>Open</DialogTrigger>
        <DialogContent title="Approve budget" description="Exact new total">
          <p>Body</p>
        </DialogContent>
      </Dialog>,
    );
    const trigger = screen.getByRole("button", { name: "Open" });
    await userEvent.click(trigger);
    const dialog = screen.getByRole("dialog", { name: "Approve budget" });
    expect(dialog).toHaveAccessibleDescription("Exact new total");
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(trigger).toHaveFocus();
  });

  it("sheet has a close button with an accessible name", async () => {
    render(
      <Sheet>
        <SheetTrigger>Menu</SheetTrigger>
        <SheetContent title="Navigation" side="left">
          <p>Links</p>
        </SheetContent>
      </Sheet>,
    );
    await userEvent.click(screen.getByRole("button", { name: "Menu" }));
    expect(screen.getByRole("dialog", { name: "Navigation" })).toBeVisible();
    await userEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("floating-label field keeps its accessible name and error", () => {
    render(<Field label="Email" error="Enter an email address" />);
    const input = screen.getByRole("textbox", { name: "Email" });
    expect(input).toHaveAttribute("aria-invalid", "true");
    expect(input).toHaveAccessibleDescription("Enter an email address");
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Enter an email address",
    );
  });

  it("password field toggles visibility with a named button", async () => {
    render(<Field label="Password" reveal />);
    const toggle = screen.getByRole("button", { name: "Show password" });
    await userEvent.click(toggle);
    expect(toggle).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByLabelText("Password")).toHaveAttribute("type", "text");
  });

  it("notice uses the given live role", () => {
    render(
      <Notice tone="fail" role="alert" title="Unavailable">
        Try again later
      </Notice>,
    );
    expect(screen.getByRole("alert")).toHaveTextContent("Unavailable");
  });

  it("empty state renders a heading", () => {
    render(<EmptyState title="No projects yet" />);
    expect(
      screen.getByRole("heading", { name: "No projects yet" }),
    ).toBeInTheDocument();
  });

  it("tabs switch panels with the keyboard", async () => {
    render(
      <Tabs defaultValue="overview">
        <TabsList aria-label="Project views">
          <TabsTrigger value="overview">Overview</TabsTrigger>
          <TabsTrigger value="plan">Plan</TabsTrigger>
        </TabsList>
        <TabsContent value="overview">Overview body</TabsContent>
        <TabsContent value="plan">Plan body</TabsContent>
      </Tabs>,
    );
    await userEvent.tab();
    await userEvent.keyboard("{ArrowRight}");
    expect(screen.getByRole("tab", { name: "Plan" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    expect(screen.getByRole("tabpanel")).toHaveTextContent("Plan body");
  });

  it("dropdown menu exposes menu items", async () => {
    render(
      <DropdownMenu>
        <DropdownMenuTrigger>Account</DropdownMenuTrigger>
        <DropdownMenuContent>
          <DropdownMenuItem>Sign out</DropdownMenuItem>
        </DropdownMenuContent>
      </DropdownMenu>,
    );
    await userEvent.click(screen.getByRole("button", { name: "Account" }));
    expect(screen.getByRole("menuitem", { name: "Sign out" })).toBeVisible();
  });
});
