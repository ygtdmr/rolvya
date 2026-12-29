import { test, expect, privateInput } from "./human-fixture";
import AxeBuilder from "@axe-core/playwright";
import { openAt, PROJECT, TASK } from "./support";
import type { Page, Request, Response } from "@playwright/test";
/** Section links live in the top bar (a bottom bar on phones). */
const section = (page: Page, name: string) =>
  page
    .getByRole("navigation", { name: "Sections" })
    .getByRole("link", { name, exact: true })
    .click();
/** Sign out from the account menu; renew on the account page, then return. */
async function accountAction(page: Page, name: "Sign out" | "Renew session") {
  await page.getByRole("button", { name: "Account menu", exact: true }).click();
  if (name === "Sign out") {
    await page.getByRole("menuitem", { name: "Sign out", exact: true }).click();
    return;
  }
  await page.getByRole("menuitem", { name: "Account", exact: true }).click();
  await page
    .getByRole("navigation", { name: "Account" })
    .getByRole("link", { name: "Sessions", exact: true })
    .click();
  const renew = page.getByRole("button", { name, exact: true });
  await renew.click();
  await expect(renew).not.toHaveAttribute("aria-busy", "true");
  await section(page, "Projects");
}
/** The budget ceiling form opens in a dialog from the Costs section. */
async function ceilingDialog(page: Page) {
  await page
    .getByRole("button", { name: "Raise the ceiling", exact: true })
    .click();
  return page.getByRole("dialog", { name: "Raise the budget ceiling" });
}
/** Below 1440 px the plan narrative opens on demand beside the diagram. */
async function openPlanPanel(page: Page) {
  const open = page.getByRole("button", { name: "Open plan", exact: true });
  if (await open.isVisible()) await open.click();
}
/** Task status text is shown in the accessible task hierarchy. */
async function showHierarchy(page: Page) {
  await page.getByRole("tab", { name: "Task hierarchy", exact: true }).click();
}
/**
 * Axe on settled colours: wait until no finite animation has run for several
 * frames, then audit WCAG 2.2 AA. A single look is not enough, because a
 * transition can start a frame after the action that causes it.
 */
async function axeViolations(page: Page) {
  await expect
    .poll(
      () =>
        page.evaluate(async () => {
          for (let frame = 0; frame < 6; frame++) {
            await new Promise(requestAnimationFrame);
            const moving = document
              .getAnimations()
              .some(
                (a) =>
                  a.playState === "running" &&
                  a.effect?.getTiming().iterations !== Infinity,
              );
            if (moving) return false;
          }
          return true;
        }),
      { timeout: 10_000, intervals: [100] },
    )
    .toBe(true);
  return (
    await new AxeBuilder({ page })
      .withTags(["wcag2a", "wcag2aa", "wcag21aa", "wcag22aa"])
      .analyze()
  ).violations;
}
/** The ceiling field takes major units in the snapshot's currency. */
function major(minor: bigint, currency: string) {
  const digits = new Intl.NumberFormat("en", {
    style: "currency",
    currency,
  }).resolvedOptions().maximumFractionDigits!;
  if (digits === 0) return minor.toString();
  const scale = 10n ** BigInt(digits);
  return `${minor / scale}.${(minor % scale).toString().padStart(digits, "0")}`;
}
// No auth traces/automatic screenshots: they retain passwords/cookies/CSRF.
// Genuine CSP and accessibility assertions remain active.
test.use({ ignoreHTTPSErrors: true, trace: "off", screenshot: "off" });

/**
 * An approval step records server events. The panel then revalidates its
 * snapshot and pauses approval commands for at least the 500 ms coalescing
 * window, so the next button turns unavailable again shortly after it first
 * becomes available (#92). Watch the connectivity banner from before the step,
 * and continue only after it has left and regained `live`; otherwise the panel
 * can refuse the press. Expect polling backs off to
 * one-second intervals and can miss the pause, so the page records it.
 */
async function watchRevalidation(page: Page) {
  await page.evaluate(() => {
    const banner = document.querySelector('[data-ui="connectivity-banner"]');
    if (!banner) throw new Error("connectivity banner missing");
    let left = false;
    Reflect.set(window, "revalidated", false);
    new MutationObserver(() => {
      const live = banner.getAttribute("data-state") === "live";
      if (!live) left = true;
      else if (left) Reflect.set(window, "revalidated", true);
    }).observe(banner, { attributes: true, attributeFilter: ["data-state"] });
  });
}
async function afterRevalidation(page: Page) {
  await page.waitForFunction(
    () => Reflect.get(window, "revalidated") === true,
    undefined,
    { timeout: 8000 },
  );
}
function observeEmailAcceptance(page: Page, project: string) {
  const stages = [
    {
      name: "confirm",
      method: "POST",
      path: "/api/control/v1/auth/email/confirm",
    },
    { name: "session", method: "GET", path: "/api/control/v1/auth/session" },
    { name: "projects", method: "GET", path: "/api/control/v1/projects" },
    {
      name: "snapshot",
      method: "GET",
      path: `/api/control/v1/projects/${encodeURIComponent(project)}/snapshot`,
    },
  ];
  const started = Date.now();
  const seen = new Map<
    string,
    { stage: string; status: number; elapsedMs: number }
  >();
  const requests = new Map<string, Request>();
  const requested = (request: Request) => {
    const path = new URL(request.url()).pathname;
    const stage = stages.find(
      (s) => s.path === path && s.method === request.method(),
    );
    if (stage && !requests.has(stage.name)) requests.set(stage.name, request);
  };
  const listener = (response: Response) => {
    const path = new URL(response.url()).pathname;
    const stage = stages.find(
      (s) => s.path === path && s.method === response.request().method(),
    );
    if (
      stage &&
      requests.get(stage.name) === response.request() &&
      !seen.has(stage.name)
    )
      seen.set(stage.name, {
        stage: stage.name,
        status: response.status(),
        elapsedMs: Date.now() - started,
      });
  };
  page.on("request", requested);
  page.on("response", listener);
  return {
    async complete() {
      for (const stage of stages) {
        // Each actual client request is bounded at10s. Await real protocol
        // progress rather than racing that deadline with an8s text assertion.
        // Diagnostics retain statuses/timing only, never bodies or cookies.
        await expect
          .poll(
            () => ({
              status: seen.get(stage.name)?.status ?? null,
              observed: [...seen.values()],
            }),
            {
              timeout: 12_000,
              message: `Email ${stage.name} must complete through real Rust authority`,
            },
          )
          .toMatchObject({ status: 200 });
      }
    },
    stop: () => {
      page.off("request", requested);
      page.off("response", listener);
    },
  };
}
test("installation bootstrap uses independently evidenced enrollment and exact host-approved binding", async ({
  page,
  controller,
}) => {
  await controller.signIn(page, false, false);
  await expect(
    page.getByRole("button", { name: "Account menu", exact: true }),
  ).toBeVisible();
  await expect(
    page.getByRole("heading", { name: "No project yet" }),
  ).toBeVisible();
  await expect(
    page.getByText("Create your first project. You become its Owner."),
  ).toBeVisible();
  await expect(
    page.getByRole("button", { name: "New project", exact: true }),
  ).toBeVisible();
  const status = await page.evaluate(async (approval) => {
    const session = await (
      await fetch("/api/control/v1/auth/session", { cache: "no-store" })
    ).json();
    return (
      await fetch("/api/control/v1/auth/project-binding", {
        method: "POST",
        headers: {
          "Content-Type": "application/json",
          "X-Rolvya-CSRF": session.csrf,
        },
        body: JSON.stringify({ approval, confirm: true }),
        redirect: "error",
        cache: "no-store",
      })
    ).status;
  }, controller.info.bindingApproval);
  expect(status).toBe(200);
  await page.reload();
  await expect(
    page.getByRole("heading", { name: controller.info.project, exact: true }),
  ).toBeVisible();
  await expect(
    page.getByText("Synthetic bounded task", { exact: true }).first(),
  ).toBeVisible();
  await controller.command("emit");
  await showHierarchy(page);
  await expect(
    page.getByText("Awaiting verification", { exact: true }).first(),
  ).toBeVisible();
  // The first human creates an empty project and lands in it (ADR 0054).
  await page.getByRole("button", { name: /^Switch project/ }).click();
  await page.getByRole("button", { name: "New project", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "New project" });
  await dialog.getByLabel("Project name").fill("İlk proje");
  expect(await axeViolations(page)).toEqual([]);
  await dialog.getByRole("button", { name: "Create project" }).click();
  await expect(page).toHaveURL(/\/p\/prj-[a-f0-9]{32}\/projects$/);
  await expect(
    page.getByRole("button", { name: "Switch project: İlk proje" }),
  ).toBeVisible();
  await expect(page.getByText("Project access denied")).toHaveCount(0);
  await expect(
    page.getByRole("button", { name: "Request frozen plan" }),
  ).toBeVisible();
  await accountAction(page, "Sign out");
  await expect(
    page.getByRole("heading", { name: "Sign in to Rolvya" }),
  ).toBeVisible();
});
test("real Rust password, scoped plan, durable SSE and committed logout", async ({
  page,
  context,
  controller,
}) => {
  await page.addInitScript(() =>
    document.addEventListener("securitypolicyviolation", () =>
      Reflect.set(window, "cspViolation", true),
    ),
  );
  await controller.signIn(page);
  await expect(
    page.getByText("Bounded panel task", { exact: true }).first(),
  ).toBeVisible();
  await expect(
    page.getByRole("navigation", { name: "Sections" }).getByRole("link"),
  ).toHaveCount(5);
  await expect(page.getByText("Demo workspace", { exact: true })).toHaveCount(
    0,
  );
  expect(
    (await context.cookies())
      .filter((c) => c.name === "__Host-rolvya")
      .map((c) => ({
        secure: c.secure,
        httpOnly: c.httpOnly,
        sameSite: c.sameSite,
        path: c.path,
      })),
  ).toEqual([{ secure: true, httpOnly: true, sameSite: "Strict", path: "/" }]);
  expect(await page.evaluate(() => document.cookie.includes("rolvya"))).toBe(
    false,
  );
  await controller.command("emit");
  await showHierarchy(page);
  await expect(
    page.getByText("Awaiting verification", { exact: true }).first(),
  ).toBeVisible();
  await accountAction(page, "Sign out");
  await expect(
    page.getByRole("heading", { name: "Sign in to Rolvya" }),
  ).toBeVisible();
  expect(
    await page.evaluate(
      async () =>
        (await fetch("/api/control/v1/projects", { cache: "no-store" })).status,
    ),
  ).toBe(401);
  await expect(
    page.getByText("Bounded panel task", { exact: true }),
  ).toHaveCount(0);
  expect(
    await page.evaluate(() => Reflect.get(window, "cspViolation")),
  ).toBeUndefined();
});
test("TOTP primary proof cannot read projects before enrolled factor verification", async ({
  page,
  controller,
}) => {
  await page.goto(controller.info.url);
  await page.getByLabel("Email address").fill(controller.info.email);
  await privateInput(
    page.getByLabel("Password", { exact: true }),
    controller.info.password,
  );
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
  await expect(page.getByLabel("Authenticator code")).toBeVisible();
  expect(
    await page.evaluate(
      async () => (await fetch("/api/control/v1/projects")).status,
    ),
  ).toBe(401);
  await privateInput(
    page.getByLabel("Authenticator code"),
    controller.info.totp!,
  );
  await page.getByRole("button", { name: "Verify and sign in" }).click();
  await expect(
    page.getByText("Bounded panel task", { exact: true }).first(),
  ).toBeVisible();
});
test("real Viewer cannot read another project or authorize money", async ({
  page,
  controller,
}) => {
  await controller.signIn(page, true);
  expect(
    await page.evaluate(
      async () =>
        (await fetch("/api/control/v1/projects/project-b/snapshot")).status,
    ),
  ).toBe(403);
  await section(page, "Costs & Approvals");
  await expect(
    page.getByText("Financial view unavailable", { exact: true }),
  ).toBeVisible();
  expect(
    await page.evaluate(
      async () =>
        (
          await fetch("/api/control/v1/projects/project-a/approve", {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: "{}",
          })
        ).status,
    ),
  ).not.toBe(200);
  await page.goto(controller.info.url + "/#/projects/project-b");
  await expect(
    page.getByRole("heading", { name: "Project access denied" }),
  ).toBeVisible();
  await expect(
    page.getByText("Bounded panel task", { exact: true }),
  ).toHaveCount(0);
  await page
    .getByRole("button", { name: "Choose an authorized project" })
    .click();
  await expect(
    page.getByRole("heading", { name: "project-a", exact: true }),
  ).toBeVisible();
});
test("an Owner releases a restored project with a fresh password and only that project", async ({
  page,
  controller,
}) => {
  await controller.signIn(page);
  await controller.command("restore");
  await page.reload();
  const card = page.locator("[data-ui=restore-release]");
  await expect(
    card.getByRole("heading", { name: "Restored from a backup" }),
  ).toBeVisible();
  await expect(page.locator("[data-ui=connectivity-banner]")).toContainText(
    "external state needs reconciliation",
  );
  await page.setViewportSize({ width: 320, height: 700 });
  expect(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth,
    ),
  ).toBe(true);
  const prepare = card.getByRole("button", { name: "Prepare release" });
  await expect(prepare).toBeDisabled();
  await card.getByRole("checkbox").check();
  await prepare.click();
  await privateInput(
    card.getByLabel("Current password · fresh Owner verification"),
    controller.info.password,
  );
  await card.getByRole("button", { name: "Verify this action" }).click();
  await card.getByRole("button", { name: "Release this project" }).click();
  await expect(page.getByText(/^This project is released/)).toBeVisible();
  await expect(page.locator("[data-ui=connectivity-banner]")).toContainText(
    "Snapshot current",
  );
  await page.reload();
  await expect(page.getByText("Bounded panel task").first()).toBeVisible();
  await expect(card).toHaveCount(0);
  // The other project has no plan, so no snapshot could say that it is held.
  await page.goto(controller.info.url + "/#/projects/project-b");
  await expect(card).toBeVisible();
});
test("an Owner consents to the configured GitHub repository with a fresh password", async ({
  page,
  controller,
}) => {
  await controller.signIn(page);
  await page.goto(controller.info.url + "/#/projects/project-b");
  const card = page.locator("[data-ui=repository-consent]");
  await expect(
    card.getByRole("heading", { name: "GitHub repository" }),
  ).toBeVisible();
  await page.setViewportSize({ width: 320, height: 700 });
  expect(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth,
    ),
  ).toBe(true);
  await card.getByLabel("Repository name").fill("synthetic/repository");
  await card.getByLabel("Folders that may change").fill("src, docs/");
  await card.getByRole("checkbox").check();
  await card.getByRole("button", { name: "Prepare consent" }).click();
  await privateInput(
    card.getByLabel("Current password · fresh Owner verification"),
    controller.info.password,
  );
  await card.getByRole("button", { name: "Verify this action" }).click();
  await card.getByRole("button", { name: "Give consent" }).click();
  await expect(card.getByText(/^This project may use/)).toBeVisible();
  await page.reload();
  await expect(card.getByText(/^This project may use/)).toBeVisible();
  await expect(card.getByText("src/, docs/")).toBeVisible();
});
test("planning Owner drafts, reviews and activates the exact frozen plan", async ({
  page,
  controller,
}) => {
  await controller.signIn(page);
  // project-b is bound to this Owner but has no plan: no snapshot exists yet.
  await page.goto(controller.info.url + "/#/projects/project-b");
  await page.getByLabel("Planning goal").fill("Deliver the reviewed goal");
  await page
    .getByRole("checkbox", { name: /Request a new frozen draft/ })
    .check();
  await page.getByRole("button", { name: "Request frozen plan" }).click();
  await expect(
    page.getByRole("region", { name: "Frozen plan under review" }),
  ).toBeVisible();
  // RC-10 plan conversations: the request and its goal are listed.
  const conversations = page.getByRole("complementary", {
    name: "Plan conversations",
  });
  const row = (goal: string) =>
    conversations.getByRole("listitem").filter({ hasText: goal });
  await expect(row("Deliver the reviewed goal")).toContainText(
    "v1 · Current draft",
  );
  // A new plan request becomes the current draft; the first stays listed.
  await conversations.getByRole("button", { name: "New plan" }).click();
  await page.getByLabel("Planning goal").fill("Second reviewed goal");
  await page
    .getByRole("checkbox", { name: /Request a new frozen draft/ })
    .check();
  await page.getByRole("button", { name: "Request frozen plan" }).click();
  await expect(
    page.getByText("Plan v2 · draft", { exact: true }),
  ).toBeVisible();
  await expect(row("Second reviewed goal")).toContainText("v2 · Current draft");
  await expect(row("Deliver the reviewed goal")).toContainText(
    "v1 · Earlier draft",
  );
  // An earlier draft opens read-only: only the current draft can be activated.
  await row("Deliver the reviewed goal").getByRole("button").first().click();
  await expect(
    page.getByText(/Only the current draft can be activated/),
  ).toBeVisible();
  await expect(
    page.getByRole("checkbox", { name: /I reviewed this exact project/ }),
  ).toBeDisabled();
  // Archive is reversible.
  await row("Deliver the reviewed goal")
    .getByRole("button", { name: "Archive" })
    .click();
  await expect(row("Deliver the reviewed goal")).toHaveCount(0);
  await conversations.getByRole("tab", { name: "Archived" }).click();
  await row("Deliver the reviewed goal")
    .getByRole("button", { name: "Restore from archive" })
    .click();
  await expect(row("Deliver the reviewed goal")).toHaveCount(0);
  await conversations.getByRole("tab", { name: "Conversations" }).click();
  // Deleting the current draft needs a confirmation; the first becomes current.
  await row("Second reviewed goal")
    .getByRole("button", { name: "Delete draft" })
    .click();
  await expect(row("Second reviewed goal")).toContainText(
    "Delete this draft permanently?",
  );
  await row("Second reviewed goal")
    .getByRole("button", { name: "Delete draft" })
    .click();
  await expect(row("Second reviewed goal")).toHaveCount(0);
  await expect(row("Deliver the reviewed goal")).toContainText(
    "v1 · Current draft",
  );
  await expect(
    page.getByText("Plan v1 · draft", { exact: true }),
  ).toBeVisible();
  const review = await page.evaluate(async () =>
    (await fetch("/api/control/v1/projects/project-b/plan/review")).json(),
  );
  expect(review.state).toBe("draft");
  await expect(
    page.getByText(review.fingerprint, { exact: true }).first(),
  ).toBeVisible();
  await expect(
    page.getByText("Plan v1 · draft", { exact: true }),
  ).toBeVisible();
  // The accessible hierarchy and the dependency graph are both available.
  await page.getByRole("tab", { name: "Task hierarchy" }).click();
  await expect(
    page.getByText("Deliver the reviewed goal").first(),
  ).toBeVisible();
  // Drafting granted nothing: still no activation and no snapshot.
  expect(
    await page.evaluate(
      async () =>
        (await fetch("/api/control/v1/projects/project-b/snapshot")).status,
    ),
  ).not.toBe(200);
  await page
    .getByRole("checkbox", { name: /I reviewed this exact project/ })
    .check();
  await page.getByRole("button", { name: "Prepare exact activation" }).click();
  await privateInput(
    page.getByLabel("Current password · fresh Owner verification"),
    controller.info.password,
  );
  await page.getByRole("button", { name: "Verify this action" }).click();
  await expect(page.getByText(/Fresh action proof/)).toBeVisible();
  await page
    .getByRole("button", { name: "Activate exact frozen plan" })
    .click();
  // The authoritative snapshot of the activated plan replaces the review. The review
  // shows the same heading and plan name, so wait until it is gone.
  await expect(
    page.getByRole("region", { name: "Frozen plan under review" }),
  ).toHaveCount(0);
  await expect(
    page.getByRole("heading", { name: "project-b", exact: true }),
  ).toBeVisible();
  await expect(page.getByText(/^PLAN \S+\(v1\)/).first()).toBeVisible();
  const snapshot = await page.evaluate(async () =>
    (await fetch("/api/control/v1/projects/project-b/snapshot")).json(),
  );
  expect(JSON.stringify(snapshot)).toContain(review.fingerprint);
  // The panel shows the recorded goal and lists the active plan's conversation;
  // a new plan cannot be requested beside an active plan.
  // The plan narrative lives on the Plan tab of the Projects section.
  await page.getByRole("tab", { name: "Plan", exact: true }).click();
  await openPlanPanel(page);
  await expect(
    page.locator(".wg-bubble", { hasText: "Deliver the reviewed goal" }),
  ).toBeVisible();
  await page
    .getByRole("button", { name: "Show plan conversations", exact: true })
    .click();
  await expect(row("Deliver the reviewed goal")).toContainText(
    "v1 · Active plan",
  );
  await expect(
    row("Deliver the reviewed goal").getByRole("button", {
      name: "Delete draft",
    }),
  ).toHaveCount(0);
  await expect(
    conversations.getByRole("button", { name: "New plan" }),
  ).toBeDisabled();
  await expect(
    conversations.getByText(/Replacing an active plan is not available yet/),
  ).toBeVisible();
  // A second draft after activation is refused.
  expect(
    await page.evaluate(
      async (csrf) => {
        const r = await fetch("/api/control/v1/projects/project-b/plan/draft", {
          method: "POST",
          headers: {
            "Content-Type": "application/json",
            "X-Rolvya-CSRF": csrf,
          },
          body: JSON.stringify({ goal: "replace", confirm: true }),
        });
        return r.status;
      },
      await page.evaluate(
        async () =>
          (await (await fetch("/api/control/v1/auth/session")).json()).csrf,
      ),
    ),
  ).toBe(409);
});
test("open SSE revocation clears protected browser state", async ({
  page,
  controller,
}) => {
  await controller.signIn(page);
  await controller.command("revoke");
  await expect(
    page.getByRole("heading", { name: "Sign in to Rolvya" }),
  ).toBeVisible();
  await expect(
    page.getByText("Bounded panel task", { exact: true }),
  ).toHaveCount(0);
  expect(
    await page.evaluate(
      async () => (await fetch("/api/control/v1/projects")).status,
    ),
  ).toBe(401);
});

test("login accessibility and mobile composition", async ({
  page,
  controller,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto(controller.info.url);
  await expect(
    page.getByRole("heading", { name: "Sign in to Rolvya" }),
  ).toBeVisible();
  await page.getByLabel("Email address").focus();
  await page.keyboard.press("Tab");
  await expect(page.getByLabel("Password", { exact: true })).toBeFocused();
  expect(await axeViolations(page)).toEqual([]);
  expect(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth,
    ),
  ).toBe(true);
  for (const theme of ["Light", "Dark"]) {
    await page.getByRole("button", { name: "Display settings" }).click();
    await page
      .getByRole("dialog", { name: "Display settings" })
      .getByRole("radio", { name: theme })
      .click();
    await page.keyboard.press("Escape");
    // Text and its surface must retain AA contrast throughout a theme change,
    // including frames before an optional animation has finished.
    const contrast = await page.evaluate(async () => {
      const luminance = (color: string) => {
        const channels = color
          .match(/[\d.]+/g)!
          .slice(0, 3)
          .map(Number);
        const linear = channels.map((value) => {
          const channel = value / 255;
          return channel <= 0.04045
            ? channel / 12.92
            : ((channel + 0.055) / 1.055) ** 2.4;
        });
        return linear[0]! * 0.2126 + linear[1]! * 0.7152 + linear[2]! * 0.0722;
      };
      const samples: number[] = [];
      for (let frame = 0; frame < 12; frame++) {
        const button = document.querySelector<HTMLButtonElement>(
          'main form button[type="submit"]',
        )!;
        const style = getComputedStyle(button);
        const a = luminance(style.color),
          b = luminance(style.backgroundColor);
        samples.push((Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05));
        await new Promise(requestAnimationFrame);
      }
      return Math.min(...samples);
    });
    expect(contrast).toBeGreaterThanOrEqual(4.5);
    expect(await axeViolations(page)).toEqual([]);
    await page.screenshot({
      path: `.artifacts/login-mobile-${theme.toLowerCase()}.png`,
    });
  }
  await page.setViewportSize({ width: 320, height: 640 });
  expect(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth,
    ),
  ).toBe(true);
});
test("HTTP cannot establish trust or fall back to demo", async ({ page }) => {
  await page.goto("http://127.0.0.1:4173/");
  await expect(
    page
      .getByText("A trusted HTTPS connection is required to sign in.", {
        exact: true,
      })
      .first(),
  ).toBeVisible();
  await expect(page.getByText("Demo workspace", { exact: true })).toHaveCount(
    0,
  );
});
test("keyboard skip link preserves route and task scope", async ({ page }) => {
  // The demo panel, signed in: a legacy hash link lands on the section route
  // with the task selected (the plan inspector is not modal).
  await openAt(page, `/#/projects/${PROJECT}?task=${TASK.id}`);
  await expect(page.locator("h1")).toBeVisible();
  await page.getByRole("link", { name: "Skip to main content" }).focus();
  await page.keyboard.press("Enter");
  await expect(page.locator("#main")).toBeFocused();
  await expect(page).toHaveURL(
    new RegExp(`/p/${PROJECT}/projects\\?(.+&)?task=${TASK.id}`),
  );
});
test("real renewal and cross-tab logout share authority without sharing credentials", async ({
  page,
  context,
  controller,
}) => {
  await controller.signIn(page);
  const sibling = await context.newPage();
  await sibling.goto(controller.info.url + "/#/projects/project-a");
  await expect(
    sibling.getByText("Bounded panel task", { exact: true }).first(),
  ).toBeVisible();
  await accountAction(page, "Renew session");
  await expect(
    page.getByText("Bounded panel task", { exact: true }).first(),
  ).toBeVisible();
  expect(
    await page.evaluate(async () =>
      Number(
        (await (await fetch("/api/control/v1/auth/session")).json()).generation,
      ),
    ),
  ).toBe(2);
  // Keep the sibling alive across at least two real server SSE revocation polls;
  // an immediate DOM assertion misses a stale-generation stream disconnect.
  await sibling.waitForTimeout(2500);
  await expect(
    sibling.getByText("Bounded panel task", { exact: true }).first(),
  ).toBeVisible();
  await accountAction(page, "Sign out");
  await expect(
    sibling.getByRole("heading", { name: "Sign in to Rolvya" }),
  ).toBeVisible();
  await sibling.close();
});
test("verified private email OTP uses the actual challenge and browser confirmation UI", async ({
  page,
  controller,
}) => {
  await page.goto(controller.info.url);
  await page.getByRole("radio", { name: "Email", exact: true }).click();
  await page.getByLabel("Email address").fill(controller.info.email);
  // Keep only the status and timing of the real request as evidence: an
  // intermittent "not confirmed" failure was seen in full local runs.
  const started = Date.now();
  const sent = page.waitForResponse(
    (r) =>
      new URL(r.url()).pathname === "/api/control/v1/auth/email" &&
      r.request().method() === "POST",
    { timeout: 12_000 },
  );
  await page.getByRole("button", { name: "Email me", exact: true }).click();
  const response = await sent;
  expect(
    { status: response.status(), elapsedMs: Date.now() - started },
    "Email OTP request must be accepted by the real Rust authority",
  ).toMatchObject({ status: 200 });
  await expect(page.getByLabel("Code from the email")).toBeVisible();
  const delivered = await controller.deliveredMessage("otp");
  await privateInput(page.getByLabel("Code from the email"), delivered.token);
  const acceptance = observeEmailAcceptance(page, controller.info.project);
  try {
    await page.getByRole("button", { name: "Verify and sign in" }).click();
    await acceptance.complete();
  } finally {
    acceptance.stop();
  }
  await expect(
    page.getByText("Bounded panel task", { exact: true }).first(),
  ).toBeVisible();
});
test("Magic Link opening cannot authenticate until explicit same-browser confirmation", async ({
  page,
  controller,
}) => {
  await page.goto(controller.info.url);
  await page.getByRole("radio", { name: "Email", exact: true }).click();
  await page.getByLabel("Email address").fill(controller.info.email);
  await page.getByRole("button", { name: "Email me", exact: true }).click();
  await expect(
    page.getByRole("heading", { name: "Check your inbox" }),
  ).toBeVisible();
  const { reference, token } = await controller.deliveredMessage("magic_link");
  // No trace or URL-bearing diagnostics are retained for this private fixture.
  try {
    await page.goto(
      controller.info.url + "/#email-confirm=" + reference + "." + token,
      { timeout: 5000 },
    );
  } catch {
    throw new Error("Private confirmation page unavailable.");
  }
  await expect(
    page.getByRole("heading", { name: "Confirm your sign-in" }),
  ).toBeVisible();
  expect(await page.evaluate(() => location.hash)).toBe("");
  expect(
    await page.evaluate(
      async () => (await fetch("/api/control/v1/projects")).status,
    ),
  ).toBe(401);
  const acceptance = observeEmailAcceptance(page, controller.info.project);
  try {
    await page
      .getByRole("button", { name: "Confirm sign-in", exact: true })
      .click();
    await acceptance.complete();
  } finally {
    acceptance.stop();
  }
  await expect(
    page.getByText("Bounded panel task", { exact: true }).first(),
  ).toBeVisible();
});

// Page routing must own these adversarial responses. Service Worker fetches
// bypass Playwright routes in WebKit; real authentication and PWA tests above
// retain the production worker and exercise its actual cache restrictions.
test.describe("controlled network responses", () => {
  test.use({ serviceWorkers: "block" });
  test("clean SSE rollover revalidates REST without another journal event", async ({
    page,
    controller,
  }) => {
    let calls = 0,
      snapshots = 0;
    await page.route(
      "**/api/control/v1/projects/project-a/snapshot",
      async (r) => {
        snapshots++;
        await r.continue();
      },
    );
    await page.route(
      "**/api/control/v1/projects/project-a/events",
      async (r) => {
        if (calls++ === 0)
          await r.fulfill({
            headers: {
              "Content-Type": "text/event-stream",
              "Cache-Control": "no-store",
            },
            body: ": keepalive\n\n",
          });
        else await r.continue();
      },
    );
    await controller.signIn(page);
    await expect.poll(() => snapshots).toBeGreaterThan(1);
    await expect(page.locator("[data-ui=connectivity-banner]")).toContainText(
      "Snapshot current",
    );
  });
  test("untrusted repository text is never executable browser markup", async ({
    page,
    controller,
  }) => {
    const text = '<img src=x onerror="window.pwned=true">';
    await controller.signIn(page);
    // Obtain the authorized redacted data through the real browser before this
    // display-only adversarial fixture substitutes repository text. Authentication,
    // membership, cookies and capabilities are not supplied by this fixture.
    const snapshot = await page.evaluate(async () => {
      const response = await fetch(
        "/api/control/v1/projects/project-a/snapshot",
        { cache: "no-store" },
      );
      if (!response.ok)
        throw new Error("Authorized fixture snapshot unavailable");
      return await response.json();
    });
    snapshot.tasks[0].title = text;
    snapshot.recoveryRequired = true;
    await page.route("**/api/control/v1/projects/project-a/snapshot", (route) =>
      route.fulfill({
        json: snapshot,
        headers: { "Cache-Control": "no-store" },
      }),
    );
    // The quiet live status bar has no refresh control; reload instead.
    await page.reload();
    await showHierarchy(page);
    await expect(page.getByText(text, { exact: true }).last()).toBeVisible();
    const notice = page.locator("[data-ui=connectivity-banner]");
    await expect(notice).toContainText("external state needs reconciliation");
    await expect(notice).not.toContainText("Snapshot current");
    await page.setViewportSize({ width: 320, height: 700 });
    expect(
      await page.evaluate(
        () => document.documentElement.scrollWidth <= innerWidth,
      ),
    ).toBe(true);

    expect(
      await page.evaluate(() => Reflect.get(window, "pwned")),
    ).toBeUndefined();
  });
  test("explicit SSE project denial clears private state without demo fallback", async ({
    page,
    controller,
  }) => {
    await page.route("**/api/control/v1/projects/project-a/events", (route) =>
      route.fulfill({
        status: 403,
        json: { schema: 1, error: "project_access_denied" },
      }),
    );
    await controller.signIn(page, false, false);
    await expect(
      page.getByRole("heading", { name: "Project access denied" }),
    ).toBeVisible();
    await expect(
      page.getByText("Bounded panel task", { exact: true }),
    ).toHaveCount(0);
    await expect(page.getByText("Demo workspace", { exact: true })).toHaveCount(
      0,
    );
  });
});

test("operational TOTP Owner inspects real R09/Git evidence and commits one exact budget increase", async ({
  page,
  controller,
}) => {
  await controller.signIn(page);
  const base = `/api/control/v1/projects/${controller.info.project}`;
  const initial = await page.evaluate(
    async (path) =>
      (await fetch(path + "/snapshot", { cache: "no-store" })).json(),
    base,
  );
  expect(initial.schema).toBe(2);
  expect(initial.attempts).toHaveLength(2);
  expect(
    initial.results.filter((r: { accepted: boolean }) => r.accepted),
  ).toHaveLength(1);
  expect(
    initial.results.filter((r: { published: boolean }) => r.published),
  ).toHaveLength(1);
  expect(BigInt(initial.finance.reserved)).toBeGreaterThan(0n);
  // Attempt details, with the log notice, open in the task sheet of the
  // Execution section; a direct link selects the attempt's task.
  await page.goto(
    `${controller.info.url}/p/${encodeURIComponent(controller.info.project)}/execution?task=${encodeURIComponent(initial.attempts[0].task)}`,
  );
  await expect(
    page
      .getByText("Raw logs have no approved redacted projection", {
        exact: false,
      })
      .first(),
  ).toBeVisible();
  // The task sheet is modal: close it before moving to another section.
  await page.keyboard.press("Escape");
  await expect(page.getByRole("dialog")).toHaveCount(0);
  await section(page, "Connections");
  await expect(
    page.getByText("GitHub App", { exact: true }).first(),
  ).toBeVisible();
  await section(page, "Results & Activity");
  const results = page.getByRole("region", { name: "Results", exact: true });
  await expect(
    results.getByText("Accepted", { exact: true }).first(),
  ).toBeVisible();
  await expect(
    results.getByText("Unverified", { exact: true }).first(),
  ).toBeVisible();
  await expect(
    page
      .getByText("Published to the remote repository", { exact: true })
      .first(),
  ).toBeVisible();
  await section(page, "Costs & Approvals");
  const dialog = await ceilingDialog(page);
  const total = (BigInt(initial.finance.ceiling) + 5000n).toString();
  await dialog
    .getByLabel("New total ceiling", { exact: true })
    .fill(major(BigInt(total), initial.finance.currency));
  await dialog
    .getByRole("checkbox", { name: /I confirm this exact project/ })
    .check();
  await dialog.getByRole("button", { name: "Prepare exact approval" }).click();
  // Real journal invalidations must not discard an unfinished ceremony.
  await page.waitForTimeout(2200);
  await expect(dialog).toBeVisible();
  await privateInput(
    dialog.getByLabel("Current password · fresh Owner verification"),
    controller.info.password,
  );
  await privateInput(
    dialog.getByLabel("Fresh authenticator code"),
    await controller.freshFactor(),
  );
  await dialog.getByRole("button", { name: "Verify this action" }).click();
  await expect(dialog.getByText(/Fresh action proof:/)).toBeVisible();
  await page.waitForTimeout(2200);
  await expect(dialog).toBeVisible();
  await dialog
    .getByRole("button", { name: "Commit exact ceiling increase" })
    .click();
  await expect(dialog.getByText(/Ceiling increase committed/)).toBeVisible();
  const after = await page.evaluate(
    async (path) =>
      (await fetch(path + "/snapshot", { cache: "no-store" })).json(),
    base,
  );
  expect(after.finance.ceiling).toBe(total);
  expect(after.finance.version).toBe(initial.finance.version + 1);
  expect(after.finance.reserved).toBe(initial.finance.reserved);
  expect(after.attempts).toHaveLength(2);
  expect(after.plan.fingerprint).toBe(initial.plan.fingerprint);
  expect(after.cursor).toBeGreaterThan(initial.cursor);
  expect(after.finance.approvals[0].total).toBe(total);
  expect(await axeViolations(page)).toEqual([]);
  // The approval dialog is modal: close it before using the account menu.
  await page.keyboard.press("Escape");
  await expect(dialog).toHaveCount(0);
  await accountAction(page, "Sign out");
  await expect(
    page.getByRole("heading", { name: "Sign in to Rolvya" }),
  ).toBeVisible();
  expect(
    await page.evaluate(
      async (path) => (await fetch(path + "/snapshot")).status,
      base,
    ),
  ).toBe(401);
});

test("operational Viewer sees candidate versus acceptance but no financial or connection records", async ({
  page,
  controller,
}) => {
  await controller.signIn(page, true);
  const base = `/api/control/v1/projects/${controller.info.project}`;
  const snapshot = await page.evaluate(
    async (path) => (await fetch(path + "/snapshot")).json(),
    base,
  );
  expect(snapshot.finance).toBeNull();
  expect(snapshot.connections).toEqual([]);
  expect(
    snapshot.results.filter((r: { accepted: boolean }) => r.accepted),
  ).toHaveLength(1);
  for (const resource of ["approvals", "activity/finance", "connections/model"])
    expect(
      await page.evaluate(
        async (path) => (await fetch(path)).status,
        base + "/" + resource,
      ),
    ).toBe(403);
  await section(page, "Costs & Approvals");
  await expect(
    page.getByText("Financial view unavailable", { exact: true }),
  ).toBeVisible();
  await expect(
    page.getByRole("button", { name: "Prepare exact approval" }),
  ).toHaveCount(0);
});

test("operational membership version change closes an open SSE and clears the old projection", async ({
  page,
  controller,
}) => {
  await controller.signIn(page, true);
  const old = await page.evaluate(
    async (project) =>
      (await fetch(`/api/control/v1/projects/${project}/snapshot`)).json(),
    controller.info.project,
  );
  await controller.command("role");
  await expect(
    page.getByRole("heading", { name: "Project access denied" }),
  ).toBeVisible();
  await expect(
    page.getByRole("region", { name: "Results", exact: true }),
  ).toHaveCount(0);
  const current = await page.evaluate(
    async (project) =>
      (await fetch(`/api/control/v1/projects/${project}/snapshot`)).json(),
    controller.info.project,
  );
  expect(old.role).toBe("viewer");
  expect(current.role).toBe("editor");
  expect(current.eventCursor).not.toBe(old.eventCursor);
  expect(current.finance).toBeNull();
});

test.describe("controlled approval acknowledgements", () => {
  test.use({ serviceWorkers: "block" });
  test("operational lost approval response is reconciled without repeating the financial effect", async ({
    page,
    controller,
  }) => {
    await controller.signIn(page);
    const base = `/api/control/v1/projects/${controller.info.project}`;
    const initial = await page.evaluate(
      async (p) => (await fetch(p + "/snapshot")).json(),
      base,
    );
    await section(page, "Costs & Approvals");
    const dialog = await ceilingDialog(page);
    const total = (BigInt(initial.finance.ceiling) + 50n).toString();
    await dialog
      .getByLabel("New total ceiling", { exact: true })
      .fill(major(BigInt(total), initial.finance.currency));
    await dialog
      .getByRole("checkbox", { name: /I confirm this exact project/ })
      .check();
    await watchRevalidation(page);
    await dialog
      .getByRole("button", { name: "Prepare exact approval" })
      .click();
    await afterRevalidation(page);
    await privateInput(
      dialog.getByLabel("Current password · fresh Owner verification"),
      controller.info.password,
    );
    // Hold the revalidation that the proof starts, so the pause cannot end
    // before the press below.
    let release = () => {};
    const held = new Promise<void>((done) => (release = done));
    await page.route(`**${base}/snapshot`, async (route) => {
      await held;
      await route.continue();
    });
    await watchRevalidation(page);
    await dialog.getByRole("button", { name: "Verify this action" }).click();
    const commit = dialog.getByRole("button", {
      name: "Commit exact ceiling increase",
    });
    await expect(commit).toHaveAttribute("aria-disabled", "true");
    // Keep the genuine browser TLS/cookie/Fetch-Metadata request. Discard its
    // successful response before the application can observe the receipt.
    await page.evaluate(() => {
      const original = window.fetch.bind(window);
      Reflect.set(window, "budgetExecutions", 0);
      window.fetch = async (...args: Parameters<typeof fetch>) => {
        const response = await original(...args);
        if (
          typeof args[0] === "string" &&
          args[0].endsWith("/budget") &&
          typeof args[1]?.body === "string" &&
          JSON.parse(args[1].body).stage === "execute"
        ) {
          Reflect.set(
            window,
            "budgetExecutions",
            Number(Reflect.get(window, "budgetExecutions")) + 1,
          );
          if (response.status === 200) {
            await response.body?.cancel();
            throw new TypeError("Private fixture discarded acknowledgement");
          }
        }
        return response;
      };
    });
    // #92: a press during the pause is answered and never sent. `force` skips
    // Playwright's own wait for the button to become enabled.
    await commit.click({ force: true });
    await expect(dialog.getByText(/^Not submitted:/)).toBeVisible();
    release();
    await afterRevalidation(page);
    await page.unroute(`**${base}/snapshot`);
    expect(
      await page.evaluate(() => Reflect.get(window, "budgetExecutions")),
    ).toBe(0);
    // The commit records server events too: wait for that pause as well.
    await watchRevalidation(page);
    await commit.click();
    await expect(dialog.getByText(/effect is unconfirmed/)).toBeVisible();
    await expect(dialog.getByText(/^Not submitted:/)).toHaveCount(0);
    await afterRevalidation(page);
    await dialog
      .getByRole("button", { name: "Inspect recorded status" })
      .click();
    await expect(dialog.getByText(/Ceiling increase committed/)).toBeVisible();
    expect(
      await page.evaluate(() => Reflect.get(window, "budgetExecutions")),
    ).toBe(1);
    const after = await page.evaluate(
      async (p) => (await fetch(p + "/snapshot")).json(),
      base,
    );
    expect(after.finance.ceiling).toBe(total);
    expect(after.finance.version).toBe(initial.finance.version + 1);
    expect(after.finance.reserved).toBe(initial.finance.reserved);
    expect(after.attempts).toHaveLength(2);
  });
  test("operational browser reload during preparation cannot restore generic approval authority", async ({
    page,
    controller,
  }) => {
    await controller.signIn(page);
    await section(page, "Costs & Approvals");
    const dialog = await ceilingDialog(page);
    const path = `/api/control/v1/projects/${controller.info.project}/snapshot`;
    const initial = await page.evaluate(
      async (p) => (await fetch(p)).json(),
      path,
    );
    await dialog
      .getByLabel("New total ceiling", { exact: true })
      .fill(
        major(BigInt(initial.finance.ceiling) + 50n, initial.finance.currency),
      );
    await dialog
      .getByRole("checkbox", { name: /I confirm this exact project/ })
      .check();
    await dialog
      .getByRole("button", { name: "Prepare exact approval" })
      .click();
    await expect(
      dialog.getByLabel("Current password · fresh Owner verification"),
    ).toBeVisible();
    await page.reload();
    // A reload keeps no proof: the reopened form starts again at preparation.
    await ceilingDialog(page);
    await expect(
      page.getByRole("button", { name: "Prepare exact approval" }),
    ).toBeVisible();
    await expect(
      page.getByRole("button", { name: "Commit exact ceiling increase" }),
    ).toHaveCount(0);
    const after = await page.evaluate(
      async (p) => (await fetch(p)).json(),
      path,
    );
    expect(after.finance.ceiling).toBe(initial.finance.ceiling);
    expect(after.finance.version).toBe(initial.finance.version);
  });
});
