import path from "node:path";
import { devices } from "@playwright/test";
import base from "../../e2e/config";

process.env.SITE_ROOT = path.resolve(__dirname, "..");
// What this site has; the shared suite fails if any of it is missing.
process.env.EXPECT = "wasm,worker,surface";

// Focus handling differs between engines, so the embedded surface is checked in Firefox too.
export default {
  ...base,
  projects: [...base.projects!, { name: "firefox", grep: /surface/, use: devices["Desktop Firefox"] }],
};
