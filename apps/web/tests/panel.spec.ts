import { expect, test, type Page } from "@playwright/test";
import AxeBuilder from "@axe-core/playwright";
import {
  PROJECT,
  SECTIONS,
  TASK,
  noOverflow,
  openAt,
  openSettings,
  ready,
  sectionLoaded,
} from "./support";

async function axe(page: Page) {
  // Content arrives after the heading: wait for loading placeholders to
  // go, then for the plan replay (steps, streamed answer, graph build), whose
  // chips and nodes fade in as they arrive.
  for (const replaying of [
    ".motion-shimmer",
    '.wg-step[data-state="active"]',
    '.wg-answer[data-streaming="true"]',
    '[data-state="building"]',
  ])
    await expect(page.locator(replaying)).toHaveCount(0, { timeout: 30000 });
  // Measure settled colours: wait until no finite entrance animation is left,
  // twice, since a list can mount new rows just after the first quiet sample.
  for (const pass of [0, 1]) {
    if (pass) await page.waitForTimeout(700);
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
  }
  const results = await new AxeBuilder({ page })
    .withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"])
    .analyze();
  return results.violations
    .filter((x) => x.impact === "serious" || x.impact === "critical")
    .map((x) => ({ id: x.id, nodes: x.nodes.map((n) => n.target) }));
}

test("the live simulation offers speed and reset controls", async ({
  page,
}) => {
  await ready(page);
  const speed = page.getByRole("radiogroup", { name: "Simulation speed" });
  await speed.getByRole("radio", { name: "Pause" }).click();
  await expect(speed.getByRole("radio", { name: "Pause" })).toBeChecked();
  await page.getByRole("button", { name: "Reset", exact: true }).click();
  await expect(
    page
      .getByRole("status")
      .getByText("Simulation reset to its starting state."),
  ).toBeVisible();
  await page
    .getByRole("navigation", { name: "Sections" })
    .getByRole("link", { name: "Costs & Approvals" })
    .click();
  await expect(
    page.getByRole("heading", { name: "Costs & Approvals", level: 1 }),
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
    await page.goto(`/p/${PROJECT}/connections`);
    await expect(
      page.getByRole("heading", { name: "Connections", level: 1 }),
    ).toBeVisible();
    expect(await noOverflow(page)).toBe(true);
  });

test("deep link reload opens the task sheet", async ({ page }) => {
  await openAt(page, `/p/${PROJECT}/execution?task=${TASK.id}`);
  const sheet = page.getByRole("dialog", { name: TASK.title });
  await expect(sheet).toBeVisible();
  await page.reload();
  await expect(sheet).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(page).not.toHaveURL(/task=/);
});

test("the lifecycle diagram zooms, pans and keeps its cards apart", async ({
  page,
}) => {
  await openAt(page, `/p/${PROJECT}/execution?task=${TASK.id}`);
  const sheet = page.getByRole("dialog", { name: TASK.title });
  await expect(sheet).toBeVisible();
  const frame = sheet.locator(".wg-sm");
  const level = sheet.locator(".wg-sm-zoom output");
  await expect(level).toHaveText("100%");
  await sheet.getByRole("button", { name: "Zoom in" }).click();
  await expect(level).toHaveText("125%");
  await expect(frame).toHaveAttribute("data-zoomed", "true");
  // The zoomed diagram scrolls inside its frame; dragging the background pans.
  const box = (await frame.boundingBox())!;
  const before = await frame.evaluate((el) => el.scrollLeft);
  await page.mouse.move(box.x + 8, box.y + 8);
  await page.mouse.down();
  await page.mouse.move(box.x - 120, box.y + 8, { steps: 4 });
  await page.mouse.up();
  expect(await frame.evaluate((el) => el.scrollLeft)).toBeGreaterThan(before);
  await sheet.getByRole("button", { name: "Reset zoom to 100%" }).click();
  await expect(level).toHaveText("100%");
  // The lifecycle card and the cards below it are separated.
  const gap = await sheet.locator(".wg-exec-stack").evaluate((el) => {
    const [a, b] = [...el.children].map((c) => c.getBoundingClientRect());
    return b!.top - a!.bottom;
  });
  expect(gap).toBeGreaterThanOrEqual(8);
});

test("the command palette search field has no focus ring of its own", async ({
  page,
}) => {
  await ready(page);
  await page.keyboard.press("ControlOrMeta+k");
  const input = page
    .getByRole("dialog", { name: "Command palette" })
    .getByRole("combobox");
  await expect(input).toBeFocused();
  // Tailwind composes transparent shadows; no layer may have a colour.
  const shadow = await input.evaluate((el) => getComputedStyle(el).boxShadow);
  expect(
    shadow === "none" ||
      shadow
        .split(/,(?![^(]*\))/)
        .every((layer) => layer.includes("rgba(0, 0, 0, 0)")),
    shadow,
  ).toBe(true);
  await expect(input).toHaveCSS("outline-style", "none");
});

test("legacy hash links land on the same section and task", async ({
  page,
}) => {
  await openAt(page, `/#/execution/${PROJECT}?task=${TASK.id}`);
  await expect(page).toHaveURL(
    new RegExp(`/p/${PROJECT}/execution\\?task=${TASK.id}`),
  );
  await expect(page.getByRole("dialog", { name: TASK.title })).toBeVisible();
});

test("themes, Arabic right-to-left layout and preferences survive a reload", async ({
  page,
}) => {
  await ready(page);
  const settings = await openSettings(page);
  await settings.getByRole("radio", { name: /Light/ }).click();
  await settings.getByRole("radio", { name: /العربية/ }).click();
  await page.keyboard.press("Escape");
  await expect(settings).toHaveCount(0);
  await expect(page.locator("html")).toHaveAttribute("dir", "rtl");
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  expect(await noOverflow(page)).toBe(true);
  await page.screenshot({
    path: ".artifacts/screenshots/rtl-light.png",
    fullPage: true,
  });
  await page.reload();
  await expect(page.locator("html")).toHaveAttribute("dir", "rtl");
});

test("the task tree is keyboard operable and selects a task", async ({
  page,
}) => {
  await openAt(page, `/p/${PROJECT}/projects?tab=plan`);
  const tree = page.getByRole("tree", { name: "Task hierarchy" });
  const items = tree.getByRole("treeitem");
  await items.first().focus();
  await page.keyboard.press("ArrowDown");
  await expect(items.nth(1)).toBeFocused();
  const id = await items.nth(1).getAttribute("data-id");
  await page.keyboard.press("Enter");
  await expect(page).toHaveURL(new RegExp(`task=${id}`));
  await expect(items.nth(1)).toHaveAttribute("aria-selected", "true");
});

test("selecting a graph node keeps the page scroll position", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 700 });
  await ready(page);
  const node = page.locator(".react-flow__node:has(.wg-node)").first();
  await expect(node).toBeVisible();
  // The page scrolls in the window or in the shell's main column.
  const scrolled = () =>
    page.evaluate(() => {
      const main = document.getElementById("main");
      let el: HTMLElement | null = main;
      while (el && el.scrollHeight <= el.clientHeight + 1)
        el = el.parentElement;
      return Math.round((el ?? document.documentElement).scrollTop || scrollY);
    });
  // Opening a page ends with the router's own reset to the top, which can come
  // after the first node is drawn. Scroll until the position holds, so that
  // only the selection below can move the page.
  let before = 0;
  await expect(async () => {
    await page.evaluate(() => {
      const main = document.getElementById("main");
      let el: HTMLElement | null = main;
      while (el && el.scrollHeight <= el.clientHeight + 1)
        el = el.parentElement;
      (el ?? document.documentElement).scrollTop = 160;
      scrollTo(0, 160);
    });
    await page.waitForTimeout(500);
    before = await scrolled();
    expect(before).toBeGreaterThan(0);
  }).toPass({ timeout: 10000 });
  await node.click();
  await expect(page).toHaveURL(/task=/);
  await page.waitForTimeout(400);
  expect(Math.abs((await scrolled()) - before)).toBeLessThan(4);
});

test("picking a task in the tree aligns the plan workspace with the screen", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 760 });
  await ready(page);
  const item = page.getByRole("treeitem", { name: /Add input validation/ });
  await item.scrollIntoViewIfNeeded();
  const workspace = page.locator(".wg-main");
  expect((await workspace.boundingBox())!.y).toBeLessThan(0);
  await item.click();
  await expect(page).toHaveURL(/task=/);
  // The whole workspace ends on screen, its top at the scroll margin.
  await expect
    .poll(async () => {
      const box = (await workspace.boundingBox())!;
      return [Math.round(box.y), box.y + box.height <= 760];
    })
    .toEqual([16, true]);
  await expect(
    page.getByRole("complementary", { name: /Add input validation/ }),
  ).toBeVisible();
});

test("the system reduced-motion setting disables transitions", async ({
  page,
}) => {
  await ready(page);
  // Milliseconds of the base motion token, whatever unit the browser uses.
  const duration = () =>
    page.evaluate(() => {
      const v = getComputedStyle(document.documentElement)
        .getPropertyValue("--duration-base")
        .trim();
      return v.endsWith("ms") ? parseFloat(v) : parseFloat(v) * 1000;
    });
  expect(await duration()).toBe(200);
  // The panel has no motion switch of its own: it follows the system.
  const settings = await openSettings(page);
  await expect(settings.getByRole("switch")).toHaveCount(0);
  await page.keyboard.press("Escape");
  await page.emulateMedia({ reducedMotion: "reduce" });
  expect(await duration()).toBe(0);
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

for (const [name, lang] of [
  ["Deutsch", "de"],
  ["日本語", "ja"],
] as const)
  for (const width of [1280, 375])
    test(`${lang} layout does not overflow the sidebar or header at ${width}px`, async ({
      page,
    }) => {
      await page.setViewportSize({ width, height: 900 });
      await ready(page);
      const settings = await openSettings(page);
      await settings.getByRole("radio", { name: new RegExp(name) }).click();
      await expect(page.locator("html")).toHaveAttribute("lang", lang);
      await page.keyboard.press("Escape");
      for (const section of SECTIONS) {
        await page.goto(`/p/${PROJECT}/${section}`);
        await sectionLoaded(page);
        // The heading shows before the charts, whose hidden tables once widened
        // the page: measure this section only after they are in place.
        if (section === "costs-approvals")
          await expect(page.locator("main caption").first()).toBeAttached();
        await expect.poll(() => noOverflow(page)).toBe(true);
        const clipped = await page.evaluate(() =>
          [
            ...document.querySelectorAll<HTMLElement>(
              "aside, header, h1, nav a",
            ),
          ]
            .filter((el) => el.offsetParent !== null)
            // Below 1440px the plan panel starts collapsed: zero width and
            // fully transparent. Its header is not on screen, so not clipped.
            .filter((el) => el.checkVisibility({ opacityProperty: true }))
            .filter((el) => el.scrollWidth > el.clientWidth + 1)
            .filter((el) => getComputedStyle(el).textOverflow !== "ellipsis")
            .map((el) => el.outerHTML.slice(0, 80)),
        );
        expect(clipped).toEqual([]);
      }
    });

for (const width of [1280, 375])
  test(`axe has no serious or critical violations at ${width}px`, async ({
    page,
  }) => {
    test.setTimeout(180000);
    await page.setViewportSize({ width, height: 900 });
    for (const name of ["Light", "Dark"] as const) {
      // The default theme follows the system, so emulate it instead of
      // reaching the settings through the phone navigation sheet each time.
      await page.emulateMedia({
        colorScheme: name === "Light" ? "light" : "dark",
      });
      await ready(page);
      // The live simulation keeps changing rows, and changed rows fade in.
      // Pause it so every section is measured in a settled state.
      await page
        .getByRole("radiogroup", { name: "Simulation speed" })
        .getByRole("radio", { name: "Pause" })
        .click();
      await expect(page.locator("html")).toHaveAttribute(
        "data-theme",
        name.toLowerCase(),
      );
      for (const section of SECTIONS) {
        await page.goto(`/p/${PROJECT}/${section}`);
        await sectionLoaded(page);
        // The projects section opens on the plan, which mounts after its data.
        if (section === "projects")
          await expect(page.getByRole("tree")).toBeVisible();
        expect({ name, section, v: await axe(page) }).toEqual({
          name,
          section,
          v: [],
        });
      }
      await page.goto(`/p/${PROJECT}/projects?tab=plan`);
      await expect(page.getByRole("tree")).toBeVisible();
      expect({ name, section: "plan", v: await axe(page) }).toEqual({
        name,
        section: "plan",
        v: [],
      });
      for (const path of [
        `/p/${PROJECT}/projects?tab=overview`,
        "/account/sessions",
        "/settings/workspace",
      ]) {
        await page.goto(path);
        await sectionLoaded(page);
        expect({ name, path, v: await axe(page) }).toEqual({
          name,
          path,
          v: [],
        });
      }
    }
  });

test("touch, forced colours and reduced motion: switching project reflows", async ({
  browser,
}) => {
  const context = await browser.newContext({
    viewport: { width: 390, height: 844 },
    hasTouch: true,
    reducedMotion: "reduce",
    forcedColors: "active",
  });
  const page = await context.newPage();
  await openAt(page, "http://127.0.0.1:4174/");
  await expect(page.locator("h1")).toBeVisible();
  await page.getByRole("button", { name: "Open navigation" }).tap();
  await page.getByRole("button", { name: /^Switch project:/ }).tap();
  await page.getByPlaceholder("Find a project").fill("relay");
  await page.getByRole("option", { name: /Relay \/ event gateway/ }).tap();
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
  test(`phone reflow at 320px: ${section}`, async ({ page }) => {
    await page.setViewportSize({ width: 320, height: 700 });
    await openAt(page, `/p/${PROJECT}/${section}`);
    await expect(page.locator("h1")).toBeVisible();
    expect(await noOverflow(page)).toBe(true);
  });

test("display settings popover is keyboard operable and returns focus", async ({
  page,
}) => {
  await ready(page);
  const trigger = page
    .getByRole("button", { name: "Display settings" })
    .filter({ visible: true });
  const settings = await openSettings(page);
  const theme = settings.getByRole("radiogroup", { name: "Theme" });
  await theme.getByRole("radio", { checked: true }).focus();
  // Radix moves focus on the next task; hold the key like a person does.
  await page.keyboard.press("ArrowRight", { delay: 100 });
  await expect(theme.getByRole("radio", { checked: true })).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(settings).toHaveCount(0);
  await expect(trigger).toBeFocused();
});

test("account page offers simulated password, authenticator and sessions", async ({
  page,
}) => {
  await ready(page);
  await page.getByRole("button", { name: "Account menu" }).click();
  await expect(
    page.getByRole("menuitem", { name: "Sign out", exact: true }),
  ).toBeVisible();
  await page.keyboard.press("Escape");
  await page.goto("/account/security");
  await expect(
    page.getByRole("heading", { name: "Account", level: 1 }),
  ).toBeVisible();
  await expect(
    page.getByRole("button", { name: "Change password" }),
  ).toBeVisible();
  await expect(
    page.getByRole("button", { name: "Enable authenticator" }),
  ).toBeVisible();
  // Leaving the account page returns to a project once the list is loaded.
  const execution = page
    .getByRole("navigation", { name: "Sections" })
    .getByRole("link", { name: "Execution" });
  await expect(execution).toHaveAttribute(
    "href",
    new RegExp(`/p/${PROJECT}/execution`),
  );
  await execution.click();
  await expect(page).toHaveURL(new RegExp(`/p/${PROJECT}/execution`));
});

test("denied project can return to an authorized scope without retaining private task state", async ({
  page,
}) => {
  await openAt(page, "/p/not-authorized/projects");
  await expect(
    page.getByRole("heading", { name: "Project access denied" }),
  ).toBeVisible();
  await expect(page.getByText(TASK.title, { exact: true })).toHaveCount(0);
  await page
    .getByRole("button", { name: "Choose an authorized project" })
    .click();
  await expect(
    page.getByRole("heading", { name: "Atlas / developer platform", level: 1 }),
  ).toBeVisible();
});

test("skip link moves focus to the main content", async ({ page }) => {
  await ready(page);
  // Start from a fresh page load, not from the control the harness clicked.
  await page.reload();
  await expect(
    page.getByRole("heading", { name: "Atlas / developer platform", level: 1 }),
  ).toBeVisible();
  await page.keyboard.press("Tab");
  const skip = page.getByRole("link", { name: "Skip to main content" });
  await expect(skip).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.locator("#main")).toBeFocused();
});
