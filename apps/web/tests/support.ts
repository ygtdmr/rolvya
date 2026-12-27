import { expect, type Page } from "@playwright/test";

export const PROJECT = "prj_atlas";
export const SECTIONS = [
  "projects",
  "execution",
  "costs-approvals",
  "connections",
  "results-activity",
] as const;

/** Demo account of the simulated controller (demo build only). */
export const DEMO = { email: "owner@rolvya.demo", password: "demo-password" };

/** Signs in to the simulated controller of the demo build. */
export async function signIn(page: Page) {
  await page.getByLabel("Email address").fill(DEMO.email);
  await page.getByLabel("Password", { exact: true }).fill(DEMO.password);
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
}

/** First leaf of every simulated plan, with a stable id and title. */
export const TASK = {
  id: "G1-1",
  title: "Map the current modules and their owners",
};

/**
 * Opens a path of the demo build from the freshly seeded simulation, signs in
 * and pauses the simulation clock; the path is kept, so deep links open after
 * sign-in.
 */
export async function openAt(page: Page, path: string) {
  await page.addInitScript(() => {
    if (!sessionStorage.getItem("rolvya.test.seeded")) {
      sessionStorage.setItem("rolvya.test.seeded", "1");
      localStorage.removeItem("rolvya.sim.v2");
    }
  });
  await page.goto(path);
  // A test that opens a second page keeps the simulated sign-in.
  const email = page.getByLabel("Email address");
  await email.or(page.locator("#main")).first().waitFor();
  if (await email.isVisible()) {
    await signIn(page);
    // The sign-in page has an h1 of its own: wait until it is gone.
    await email.waitFor({ state: "detached" });
  }
  // An access-denied page has no h1, only its card heading.
  await page.getByRole("heading").first().waitFor();
  // Pause the live simulation so pages under test hold still; the speed
  // control shows on project pages only.
  const pause = page.getByRole("radio", { name: "Pause" });
  if (await pause.isVisible()) await pause.click();
}

/** Opens the demo panel on the Atlas project overview, signed in. */
export const ready = async (page: Page) => {
  await openAt(page, "/");
  await expect(
    page.getByRole("heading", {
      name: "Atlas / developer platform",
      level: 1,
    }),
  ).toBeVisible();
};

/**
 * Waits for the content of an opened page, not only its heading: the heading
 * belongs to the shell and shows first. Leaving while the section's script still
 * loads cancels it, and the router answers a failed script with a reload of the
 * old page, which interrupts the test's next navigation.
 */
export async function sectionLoaded(page: Page) {
  // Inside the shell only: the session check shows a page with its own h1 and main.
  await expect(
    page.locator("#main main:not(:has(.motion-shimmer))"),
  ).toBeVisible();
  await expect(page.locator("h1")).toBeVisible();
}

/** Opens the shared display-settings popover and returns it. */
export async function openSettings(page: Page) {
  const trigger = page
    .getByRole("button", { name: "Display settings" })
    .filter({ visible: true });
  // On a phone the settings live in the navigation sheet.
  if ((await trigger.count()) === 0)
    await page.getByRole("button", { name: "Open navigation" }).click();
  await trigger.first().click();
  // Its accessible name follows the chosen language, so find it by hook.
  const panel = page.locator('[data-ui="display-settings"]');
  await expect(panel).toBeVisible();
  return panel;
}

export const noOverflow = (page: Page) =>
  page.evaluate(() => document.documentElement.scrollWidth <= innerWidth);

/** Records CSP violations from the first script on; read them with `csp()`. */
export async function watchCsp(page: Page) {
  await page.addInitScript(() => {
    document.addEventListener("securitypolicyviolation", (e) => {
      const w = window as unknown as { csp?: unknown[] };
      (w.csp ??= []).push({
        directive: e.violatedDirective,
        blocked: e.blockedURI,
        source: e.sourceFile,
        line: e.lineNumber,
        sample: e.sample,
      });
    });
  });
  return () =>
    page.evaluate(() => (window as unknown as { csp?: unknown[] }).csp ?? []);
}
