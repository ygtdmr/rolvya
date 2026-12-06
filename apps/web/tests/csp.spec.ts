import { test, expect } from "@playwright/test";
import { ready } from "./support";
// Both initial rendering and navigation must preserve the strict browser policy.
test("five sections preserve task identity and exact financial boundaries", async ({
  page,
}) => {
  const violations: string[] = [];
  await page.addInitScript(() => {
    document.addEventListener("securitypolicyviolation", (e) => {
      (window as unknown as { csp: unknown[] }).csp ??= [];
      (window as unknown as { csp: unknown[] }).csp.push({
        directive: e.violatedDirective,
        blocked: e.blockedURI,
        source: e.sourceFile,
        line: e.lineNumber,
        column: e.columnNumber,
        sample: e.sample,
      });
    });
  });
  page.on("pageerror", (e) => violations.push(e.message));
  const csp = () =>
    page.evaluate(() => (window as unknown as { csp?: unknown[] }).csp ?? []);
  await ready(page);
  expect(await csp()).toEqual([]);
  const nav = page.getByRole("navigation", { name: "Sections" });
  await expect(nav.getByRole("link")).toHaveCount(5);
  await expect(page.getByText("Demo workspace", { exact: true })).toBeVisible();
  // Brand images, icons and fonts load as separate files under the policy.
  await expect
    .poll(() =>
      page.evaluate(() =>
        [...document.querySelectorAll<HTMLImageElement>("img.rv-mark")].some(
          (img) => img.complete && img.naturalWidth > 0,
        ),
      ),
    )
    .toBe(true);
  await page.locator('.react-flow__node[data-id="A"]').click();
  const inspector = page.getByRole("complementary", {
    name: "Harden request validation",
  });
  await expect(inspector).toBeVisible();
  await inspector.getByRole("button", { name: "Open in Execution" }).click();
  await expect(page).toHaveURL(/execution.*task=A/);
  await expect(
    page.getByText("worker-7c2a", { exact: false }).first(),
  ).toBeVisible();
  await nav.getByRole("link", { name: "Costs & Approvals" }).click();
  await expect(
    page.getByText("Unknown", { exact: true }).first(),
  ).toBeVisible();
  await page.getByRole("textbox", { name: "New total ceiling" }).fill("9999");
  await expect(
    page.getByRole("button", { name: "Prepare exact approval" }),
  ).toBeDisabled();
  await expect(
    page.getByRole("checkbox", { name: /I confirm this exact project/ }),
  ).toBeDisabled();
  await expect(
    page.getByText("$240.00", { exact: true }).first(),
  ).toBeVisible();
  await nav.getByRole("link", { name: "Connections" }).click();
  await expect(
    page.getByRole("button", { name: /^Codex CLI/ }).first(),
  ).toBeVisible();
  await expect(
    page.getByRole("button", { name: /^Claude Code CLI/ }).first(),
  ).toBeVisible();
  await nav.getByRole("link", { name: "Results & Activity" }).click();
  await expect(
    page
      .getByRole("article", { name: "Harden request validation" })
      .getByText("Accepted")
      .first(),
  ).toBeVisible();
  await page.goBack();
  await expect(page).toHaveURL(/connections/);
  expect(violations).toEqual([]);
  expect(await csp()).toEqual([]);
});
