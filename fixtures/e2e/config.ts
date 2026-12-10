import { defineConfig, devices } from "@playwright/test";

// `BASE_URL` points the suite at a deployment; without it, `xtask serve` runs locally.
const remote = process.env.BASE_URL;

export default defineConfig({
  // Absolute: a relative path would resolve against the site's own config.
  testDir: __dirname,
  testMatch: "*.spec.ts",
  forbidOnly: !!process.env.CI,
  reporter: "list",
  use: { baseURL: remote ?? "http://127.0.0.1:8787" },
  projects: [{ name: "chromium", use: { ...devices["Desktop Chrome"] } }],
  webServer: remote
    ? undefined
    : {
        command: "cargo xtask serve",
        cwd: process.env.SITE_ROOT,
        url: "http://127.0.0.1:8787/",
        timeout: 300_000,
      },
});
