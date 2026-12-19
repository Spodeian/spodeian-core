import { defineConfig, devices } from "@playwright/test";

// `BASE_URL` points the suite at a deployment; without it, `xtask serve` runs locally.
const remote = process.env.BASE_URL;
// tools/local-ci.sh gives each run on this machine its own port.
const local = `http://127.0.0.1:${process.env.E2E_PORT ?? "8787"}`;

export default defineConfig({
  // Absolute: a relative path would resolve against the site's own config.
  testDir: __dirname,
  testMatch: "*.spec.ts",
  fullyParallel: true,
  forbidOnly: !!(process.env.CI || process.env.E2E_PORT),
  reporter: "list",
  use: { baseURL: remote ?? local },
  projects: [{ name: "chromium", use: { ...devices["Desktop Chrome"] } }],
  webServer: remote
    ? undefined
    : {
        command: "cargo xtask serve",
        cwd: process.env.SITE_ROOT,
        url: `${local}/`,
        timeout: 300_000,
      },
});
