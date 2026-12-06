import { expect, test, type Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";
import { ready, openSettings } from "./support";

const SECTIONS = [
  "projects",
  "execution",
  "costs-approvals",
  "connections",
  "results-activity",
] as const;
const noOverflow = (page: Page) =>
  page.evaluate(() => document.documentElement.scrollWidth <= innerWidth);
async function axe(page: Page) {
  // The Projects replay keeps adding fading lines; measure after it ends.
  await expect(
    page.locator('.rv-run-state[data-state="building"]'),
  ).toHaveCount(0, {
    timeout: 20000,
  });
  // Measure settled colours: the plan replay keeps adding animated lines,
  // so wait until no finite entrance animation is left.
  await expect
    .poll(
      () =>
        page.evaluate(
          () =>
            document
              .getAnimations()
              .filter(
                (a) =>
                  a.playState === "running" &&
                  a.effect?.getTiming().iterations !== Infinity,
              ).length,
        ),
      { timeout: 20000, intervals: [250] },
    )
    .toBe(0);
  const results = await new AxeBuilder({ page })
    .withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"])
    .analyze();
  return results.violations.map((x) => ({
    id: x.id,
    nodes: x.nodes.map((n) => n.target),
  }));
}

test("independent synthetic verification unblocks existing dependencies without changing ceiling", async ({
  page,
}) => {
  await ready(page);
  const advance = page.getByRole("button", { name: "Advance scenario" });
  await advance.click();
  await expect(
    page.getByRole("status").getByText(/Synthetic evidence advanced/),
  ).toBeVisible();
  await advance.click();
  await expect(advance).toBeDisabled();
  await page.getByRole("tab", { name: "Task hierarchy" }).click();
  await expect(
    page
      .locator('[data-ui="task-row"]')
      .filter({ hasText: "Verify the integrated contract" })
      .getByText("Ready", { exact: true }),
  ).toBeVisible();
  // The ceiling is untouched by synthetic evidence.
  await page.getByRole("link", { name: "Costs & Approvals" }).click();
  await expect(
    page.getByRole("region", { name: "Budget" }).getByText("$240.00").first(),
  ).toBeVisible();
});

test("HTTP production entry refuses credentials and has no demo fallback", async ({
  page,
}) => {
  await page.goto("http://127.0.0.1:4173/");
  await expect(
    page.getByRole("heading", { name: "Secure sign-in unavailable" }),
  ).toBeVisible();
  await expect(page.getByText("Demo workspace", { exact: true })).toHaveCount(
    0,
  );
  await expect(
    page.getByRole("button", { name: "Advance scenario" }),
  ).toHaveCount(0);
  await expect(page.getByLabel("Password", { exact: true })).toHaveCount(0);
  // The approved horizontal lockup is the only brand element on sign-in.
  await expect(
    page.locator('img[src*="rolvya-lockup"]').first(),
  ).toBeAttached();
});

for (const width of [320, 390, 768, 1024, 1440, 2560])
  test(`responsive ${width}px without page overflow`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 });
    await ready(page);
    expect(await noOverflow(page)).toBe(true);
    await page.screenshot({
      path: `.artifacts/screenshots/projects-${width}.png`,
      fullPage: true,
    });
    await page
      .getByRole("navigation", { name: "Sections" })
      .getByRole("link", { name: "Connections" })
      .click();
    await expect(
      page.getByRole("heading", { name: "Connections", level: 1 }),
    ).toBeVisible();
    expect(await noOverflow(page)).toBe(true);
  });

test("keyboard, themes, RTL, long labels and reduced motion", async ({
  page,
}) => {
  await ready(page);
  const settings = await openSettings(page);
  await settings.getByRole("radio", { name: /Light/ }).click();
  await settings.getByRole("radio", { name: /QA · RTL labels/ }).click();
  await settings.getByRole("switch").click();
  await page.keyboard.press("Escape");
  await expect(settings).toHaveCount(0);
  await expect(page.locator("html")).toHaveAttribute("dir", "rtl");
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  await expect(page.locator("html")).toHaveAttribute("data-motion", "reduce");
  expect(await noOverflow(page)).toBe(true);
  await page.screenshot({
    path: ".artifacts/screenshots/rtl-light.png",
    fullPage: true,
  });
  // Preferences survive a reload.
  await page.reload();
  await expect(page.locator("html")).toHaveAttribute("dir", "rtl");
  // Labels are pseudo-localized here, so address the second view tab by role.
  await page.getByRole("tablist").first().getByRole("tab").nth(1).click();
  const row = page.locator('[data-ui="task-row"]').nth(2).getByRole("button");
  const id = (await row.textContent())!.trim();
  await row.focus();
  await page.keyboard.press("Enter");
  // The table opens the task in the graph with its inspector focused.
  const inspector = page.locator(".rv-inspector");
  await expect(inspector).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(inspector).toHaveCount(0);
  await expect(
    page.locator(`.react-flow__node[data-id="${id}"]`),
  ).toBeFocused();
});

test("languages load on demand and keep the panel in that language", async ({
  page,
}) => {
  await ready(page);
  const settings = await openSettings(page);
  for (const [name, nav, lang] of [
    ["Türkçe", "Projeler", "tr"],
    ["Deutsch", "Projekte", "de"],
    ["Español", "Proyectos", "es"],
    ["日本語", "プロジェクト", "ja"],
  ] as const) {
    await settings.getByRole("radio", { name: new RegExp(name) }).click();
    await expect(page.locator("html")).toHaveAttribute("lang", lang);
    await expect(
      page
        .getByRole("navigation")
        .getByRole("link", { name: nav, exact: true }),
    ).toBeVisible();
  }
  await settings.getByRole("radio", { name: /English/ }).click();
  await expect(
    page.getByRole("link", { name: "Projects", exact: true }),
  ).toBeVisible();
});

test("all sections pass automated WCAG AA checks in dark and light", async ({
  page,
}) => {
  for (const theme of ["Dark", "Light"]) {
    await ready(page);
    const settings = await openSettings(page);
    await settings.getByRole("radio", { name: new RegExp(theme) }).click();
    await page.keyboard.press("Escape");
    for (const section of SECTIONS) {
      await page.goto(`/#/${section}/prj_atlas`);
      await expect(page.locator("h1")).toBeVisible();
      await page.waitForTimeout(400);
      expect(await axe(page)).toEqual([]);
    }
    await page.goto("/#/account/sessions");
    await expect(page.locator("h1")).toBeVisible();
    expect(await axe(page)).toEqual([]);
  }
});

test("touch landscape, forced contrast, motion and 200/400-percent reflow equivalents", async ({
  browser,
}) => {
  const context = await browser.newContext({
    viewport: { width: 390, height: 844 },
    hasTouch: true,
    reducedMotion: "reduce",
    forcedColors: "active",
  });
  const page = await context.newPage();
  await page.goto("http://127.0.0.1:4174/");
  await expect(page.locator("h1")).toBeVisible();
  await page.getByRole("button", { name: /^Switch project:/ }).tap();
  const picker = page.getByRole("dialog", { name: "Switch project" });
  await picker.getByRole("searchbox", { name: "Find a project" }).fill("relay");
  await picker.getByRole("button", { name: /Relay \/ event gateway/ }).tap();
  await expect(
    page.getByRole("heading", { name: "Relay / event gateway", level: 1 }),
  ).toBeVisible();
  await page.setViewportSize({ width: 844, height: 390 });
  await expect.poll(() => noOverflow(page)).toBe(true);
  for (const width of [640, 320]) {
    await page.setViewportSize({ width, height: 700 });
    await expect.poll(() => noOverflow(page)).toBe(true);
  }
  await context.close();
});

for (const section of SECTIONS)
  test(`all-section phone reflow: ${section}`, async ({ page }) => {
    await page.setViewportSize({ width: 320, height: 700 });
    await page.goto(`/#/${section}/prj_atlas`);
    await expect(page.locator("h1")).toBeVisible();
    expect(await noOverflow(page)).toBe(true);
  });

test("display settings popover is keyboard operable and returns focus", async ({
  page,
}) => {
  await ready(page);
  const trigger = page.getByRole("button", { name: "Display settings" });
  const settings = await openSettings(page);
  expect(await axe(page)).toEqual([]);
  const checked = settings
    .getByRole("radiogroup", { name: "Theme" })
    .getByRole("radio", {
      checked: true,
    });
  await checked.focus();
  await page.keyboard.press("ArrowRight");
  await expect(
    settings
      .getByRole("radiogroup", { name: "Theme" })
      .getByRole("radio", { checked: true }),
  ).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(settings).toHaveCount(0);
  await expect(trigger).toBeFocused();
});

test("account page is honest about features the controller does not provide", async ({
  page,
}) => {
  await ready(page);
  await page.getByRole("button", { name: "Your account" }).click();
  await expect(
    page.getByText(/Demo workspace: there is no real account/),
  ).toBeVisible();
  await page.goto("/#/account/security");
  await expect(
    page.getByRole("heading", { name: "Account", level: 1 }),
  ).toBeVisible();
  await expect(page.getByText("Change password")).toBeVisible();
  await expect(
    page.getByText(/Not provided by this controller yet/).first(),
  ).toBeVisible();
  // Leaving the account page returns to the same project.
  await page.getByRole("link", { name: "Execution" }).click();
  await expect(page).toHaveURL(/#\/execution\/prj_atlas/);
});

test("denied project can return to an authorized scope without retaining private task state", async ({
  page,
}) => {
  await page.goto("/#/projects/not-authorized");
  await expect(
    page.getByRole("heading", { name: "Project access denied" }),
  ).toBeVisible();
  await expect(
    page.getByText("Harden request validation", { exact: true }),
  ).toHaveCount(0);
  await page
    .getByRole("button", { name: "Choose an authorized project" })
    .click();
  await expect(
    page.getByRole("heading", { name: "Atlas / developer platform", level: 1 }),
  ).toBeVisible();
});

test("skip link moves focus to the main content", async ({ page }) => {
  await ready(page);
  await page.keyboard.press("Tab");
  const skip = page.getByRole("link", { name: "Skip to main content" });
  await expect(skip).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.locator("#main")).toBeFocused();
});
