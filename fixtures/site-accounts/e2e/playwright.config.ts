import path from "node:path";
import { defineConfig, devices } from "@playwright/test";

// tools/local-ci.sh gives each run on this machine its own port.
const base = `http://localhost:${process.env.E2E_PORT ?? "8788"}`;

export default defineConfig({
  testDir: __dirname,
  fullyParallel: true,
  forbidOnly: !!(process.env.CI || process.env.E2E_PORT),
  reporter: "list",
  // `localhost`, not an IP address: passkeys are bound to a domain name.
  use: { baseURL: base },
  // Chromium only: the virtual authenticator that stands in for a passkey is a Chromium feature.
  projects: [{ name: "chromium", use: { ...devices["Desktop Chrome"] } }],
  webServer: {
    command: `wrangler d1 migrations apply DB --local --env preview && wrangler dev --env preview --port ${new URL(base).port} --var ORIGIN:${base}`,
    cwd: path.resolve(__dirname, ".."),
    env: { CI: "1" },
    url: `${base}/`,
    timeout: 300_000,
  },
});
