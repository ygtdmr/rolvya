import { expect, type Page } from "@playwright/test";
export const ready = async (page: Page) => {
  await page.goto("/");
  await expect(
    page.getByRole("heading", {
      name: "Atlas / developer platform",
      level: 1,
    }),
  ).toBeVisible();
};
/** Opens the shared display-settings popover and returns it. */
export async function openSettings(page: Page) {
  await page.getByRole("button", { name: "Display settings" }).click();
  await expect(
    page.getByRole("dialog", { name: "Display settings" }),
  ).toBeVisible();
  // Its accessible name follows the chosen language, so return it by role.
  return page.locator(".rv-settings-panel");
}
