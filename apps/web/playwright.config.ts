import { defineConfig, devices } from "@playwright/test";
const engines = process.env.ROLVYA_BROWSER_ENGINES?.split(",") ?? ["chromium"];
// CI runs the genuine-controller specs (which need the Rust fixture) and all
// other specs as separate jobs. The two selections are exact complements, so a
// new spec file always belongs to one of them; without a suite everything runs.
const CONTROLLER = "**/controller.spec.ts";
const suites: Record<string, { testMatch?: string; testIgnore?: string }> = {
  all: {},
  controller: { testMatch: CONTROLLER },
  panel: { testIgnore: CONTROLLER },
};
const suite = suites[process.env.ROLVYA_BROWSER_SUITE ?? "all"];
if (!suite) throw new Error("Unknown ROLVYA_BROWSER_SUITE");
export default defineConfig({
  testDir: "./tests",
  ...suite,
  fullyParallel: false,
  workers: 1,
  retries: 0,
  timeout: 45000,
  expect: { timeout: 8000 },
  reporter: [
    ["list"],
    ["json", { outputFile: ".artifacts/browser-results.json" }],
  ],
  outputDir: "test-results",
  use: {
    baseURL: "http://127.0.0.1:4174",
    trace: "retain-on-failure",
    screenshot: "only-on-failure",
  },
  projects: engines.map((name) => ({
    name,
    use: {
      ...devices[
        name === "webkit"
          ? "Desktop Safari"
          : name === "firefox"
            ? "Desktop Firefox"
            : "Desktop Chrome"
      ],
      ...(name === "chromium" && process.env.ROLVYA_CHROMIUM
        ? { launchOptions: { executablePath: process.env.ROLVYA_CHROMIUM } }
        : {}),
    },
  })),
  webServer: [
    {
      command: "npm run preview",
      url: "http://127.0.0.1:4173",
      reuseExistingServer: !process.env.CI,
    },
    {
      command: "npm run preview:demo",
      url: "http://127.0.0.1:4174",
      reuseExistingServer: !process.env.CI,
    },
  ],
});
