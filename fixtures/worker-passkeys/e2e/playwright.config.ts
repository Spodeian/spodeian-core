import path from "node:path";
import { defineConfig, devices } from "@playwright/test";

export default defineConfig({
  testDir: __dirname,
  reporter: "list",
  // `localhost`, not an IP address: passkeys are bound to a domain name.
  use: { baseURL: "http://localhost:8788" },
  projects: [{ name: "chromium", use: { ...devices["Desktop Chrome"] } }],
  webServer: {
    command:
      "worker-build --release && wrangler d1 migrations apply DB --local && wrangler dev --port 8788",
    cwd: path.resolve(__dirname, ".."),
    env: { CI: "1" },
    url: "http://localhost:8788/",
    timeout: 600_000,
  },
});
