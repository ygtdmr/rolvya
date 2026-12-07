import { render, screen, within } from "@testing-library/react";
import { expect, it } from "vitest";
import { WorkspaceSettings } from "./WorkspaceSettings";

it("workspace settings manage the simulated workspace", () => {
  render(<WorkspaceSettings />);
  expect(
    screen.getByRole("heading", { level: 1, name: "Rolvya Labs" }),
  ).toBeInTheDocument();
  for (const name of ["General", "Members", "Invitations", "Audit log"])
    expect(screen.getAllByRole("region", { name })[0]).toBeInTheDocument();
  const members = screen.getAllByRole("region", { name: "Members" })[0]!;
  expect(within(members).getByText(/Ada/)).toBeInTheDocument();
  expect(
    screen.getByText(/Each workspace has exactly one admin/),
  ).toBeInTheDocument();
});
