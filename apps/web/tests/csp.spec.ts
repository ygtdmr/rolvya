import { test, expect } from "@playwright/test";
import {
  PROJECT,
  SECTIONS,
  TASK,
  openAt,
  openSettings,
  ready,
  watchCsp,
} from "./support";

// Every screen, overlay and route change must keep the strict policy: no
// inline script, no markup style attribute, no third-party origin.
test("no CSP violations across all sections and dialogs", async ({ page }) => {
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(e.message));
  const csp = await watchCsp(page);
  await ready(page);
  const nav = page.getByRole("navigation", { name: "Sections" });
  await expect(nav.getByRole("link")).toHaveCount(5);
  // Brand images load as separate files under the policy.
  await expect
    .poll(() =>
      page.evaluate(() =>
        [
          ...document.querySelectorAll<HTMLImageElement>("img[src*='rolvya-']"),
        ].some((img) => img.complete && img.naturalWidth > 0),
      ),
    )
    .toBe(true);
  for (const section of SECTIONS) {
    await page.goto(`/p/${PROJECT}/${section}`);
    await expect(page.locator("h1")).toBeVisible();
  }
  // Plan tab: React Flow graph and the accessible tree.
  await page.goto(`/p/${PROJECT}/projects?tab=plan`);
  await expect(
    page.getByRole("tree", { name: "Task hierarchy" }),
  ).toBeVisible();
  // Sheets: task detail, connection and result provenance.
  await page.goto(`/p/${PROJECT}/execution?task=${TASK.id}`);
  await expect(page.getByRole("dialog", { name: TASK.title })).toBeVisible();
  await page.keyboard.press("Escape");
  await page.goto(`/p/${PROJECT}/connections`);
  await page
    .getByRole("button", { name: /AWS ECS Fargate/ })
    .first()
    .click();
  await expect(
    page.getByRole("dialog", { name: "AWS ECS Fargate" }),
  ).toBeVisible();
  await page.keyboard.press("Escape");
  await page.goto(`/p/${PROJECT}/results-activity`);
  await page.getByRole("table").getByRole("button").first().click();
  await expect(page.getByRole("list", { name: "Provenance" })).toBeVisible();
  await page.keyboard.press("Escape");
  // Command palette, help and display settings.
  await page.keyboard.press("ControlOrMeta+k");
  await expect(
    page.getByRole("dialog", { name: "Command palette" }),
  ).toBeVisible();
  await page.keyboard.press("Escape");
  await page.keyboard.press("?");
  await expect(
    page.getByRole("dialog", { name: /Keyboard shortcuts/ }),
  ).toBeVisible();
  await page.keyboard.press("Escape");
  await openSettings(page);
  await page.keyboard.press("Escape");
  // Account and workspace pages.
  for (const tab of ["profile", "security", "sessions"]) {
    await page.goto(`/account/${tab}`);
    await expect(page.locator("h1")).toBeVisible();
  }
  await page.goto("/settings/workspace");
  await expect(
    page.getByRole("heading", { name: "Rolvya Labs", level: 1 }),
  ).toBeVisible();
  // Simulated dialogs: new project and add connection.
  await page.goto(`/p/${PROJECT}/connections`);
  await page.getByRole("button", { name: "Add connection" }).click();
  await expect(
    page.getByRole("dialog", { name: "Add connection" }),
  ).toBeVisible();
  await page.keyboard.press("Escape");
  // Inline styles come only from the CSSOM (React style props), which the
  // policy allows; a markup style attribute would have been reported.
  expect(await csp()).toEqual([]);
  expect(errors).toEqual([]);
});

test("demo Owner reaches the step-up approval for a ceiling increase", async ({
  page,
}) => {
  await openAt(page, `/p/${PROJECT}/costs-approvals`);
  const raise = page.getByRole("button", { name: /Raise the ceiling/ });
  await expect(raise).not.toHaveAttribute("aria-disabled", "true");
  await raise.click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toBeVisible();
});
