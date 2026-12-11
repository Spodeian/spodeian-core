import path from "node:path";

process.env.SITE_ROOT = path.resolve(__dirname, "..");
// What this site has; the shared suite fails if any of it is missing.
process.env.EXPECT = "egui,surface";

export { default } from "../../e2e/config";
