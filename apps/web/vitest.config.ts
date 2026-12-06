import { resolve } from "node:path";
import { defineConfig } from "vitest/config";
export default defineConfig({
  define: {
    __DEMO__: "true",
    __BUILD_ID__: '"test"',
    __LOCALE_FILES__: '{"tr":"/locales/tr.json"}',
  },
  // Brand SVGs live at the repository root (assets/brand).
  server: {
    fs: { allow: [__dirname, resolve(__dirname, "../../assets/brand")] },
  },
  test: {
    environment: "jsdom",
    environmentOptions: { jsdom: { url: "https://control.invalid/" } },
    setupFiles: ["./src/testing/setup.ts"],
    include: ["src/**/*.test.{ts,tsx}"],
    pool: "threads",
    maxWorkers: 2,
  },
});
