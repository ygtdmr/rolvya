import { describe, expect, it } from "vitest";
import { legacyHashTarget } from "./route";

describe("legacyHashTarget", () => {
  it("maps old section URLs with a project and task", () => {
    expect(legacyHashTarget("#/execution/prj_atlas?task=A")).toBe(
      "/p/prj_atlas/execution?task=A",
    );
    expect(legacyHashTarget("#/costs-approvals/prj_atlas")).toBe(
      "/p/prj_atlas/costs-approvals",
    );
  });

  it("maps account pages", () => {
    expect(legacyHashTarget("#/account/security")).toBe("/account/security");
  });

  it("maps unknown or project-less routes to the start page", () => {
    expect(legacyHashTarget("#/bogus")).toBe("/");
    expect(legacyHashTarget("#/execution")).toBe("/");
  });

  it("ignores empty and in-page anchors", () => {
    expect(legacyHashTarget("")).toBeNull();
    expect(legacyHashTarget("#")).toBeNull();
    expect(legacyHashTarget("#main")).toBeNull();
  });

  it("drops an invalid task id", () => {
    expect(legacyHashTarget("#/execution/prj_atlas?task=%3Cx%3E")).toBe(
      "/p/prj_atlas/execution",
    );
  });
});
