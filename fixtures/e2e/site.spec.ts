// What every site on the kit must do (plan §14.1). Pages come from the sitemap.
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page, type APIRequestContext } from "@playwright/test";

const themes = ["light", "dark", "high-contrast-light", "high-contrast-dark"];

async function paths(request: APIRequestContext): Promise<string[]> {
  const xml = await (await request.get("/sitemap.xml")).text();
  const found = [...xml.matchAll(/<loc>(.*?)<\/loc>/g)].map((m) => new URL(m[1]).pathname);
  expect(found.length).toBeGreaterThan(0);
  return found;
}

// Anything the console reports as an error fails, which includes CSP refusals.
function errors(page: Page): string[] {
  const seen: string[] = [];
  page.on("pageerror", (e) => seen.push(e.message));
  page.on("console", (m) => m.type() === "error" && seen.push(m.text()));
  return seen;
}

test("every sitemap page loads cleanly and passes axe in every theme", async ({ page, request }) => {
  const seen = errors(page);
  for (const path of await paths(request)) {
    const response = await page.goto(path, { waitUntil: "networkidle" });
    expect(response?.status(), path).toBe(200);
    await expect(page.locator("main h1"), path).toBeVisible();
    for (const theme of themes) {
      await page.evaluate((t) => document.documentElement.setAttribute("data-theme", t), theme);
      const { violations } = await new AxeBuilder({ page }).analyze();
      expect(violations.map((v) => v.id), `${path} ${theme}`).toEqual([]);
    }
  }
  expect(seen).toEqual([]);
});

test("a preference survives a reload", async ({ page }) => {
  await page.goto("/");
  const html = page.locator("html");
  const before = await html.getAttribute("data-theme");
  await page.locator(".sk-bar [data-sk-pref=theme]").click();
  const after = await html.getAttribute("data-theme");
  expect(after).not.toBe(before);
  await page.locator(".sk-bar [data-sk-pref=dyslexia]").click();
  await page.reload();
  await expect(html).toHaveAttribute("data-theme", after!);
  await expect(html).toHaveAttribute("data-dyslexia", "true");
});

test("the phone menu is a modal that gives focus back", async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 812 });
  await page.goto("/");
  const menu = page.getByRole("button", { name: "Menu" });
  const dialog = page.getByRole("dialog", { name: "Menu" });
  await menu.click();
  await expect(dialog).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog).toBeHidden();
  await expect(menu).toBeFocused();
  await menu.click();
  await dialog.getByRole("link", { name: "Classes" }).click();
  await expect(page).toHaveURL(/\/classes$/);
  await expect(page.locator("[aria-current=page]").first()).toHaveAttribute("href", "/classes");
});

test("a page that ships wasm is hydrated", async ({ page, request }) => {
  test.skip(!(await (await request.get("/")).text()).includes("/pkg/"), "no wasm");
  await page.goto("/", { waitUntil: "networkidle" });
  const counter = page.locator("[data-test=counter]");
  await counter.click();
  await expect(counter).toHaveText("Count: 1");
});

test("an unknown path is a 404", async ({ request }) => {
  expect((await request.get("/no-such-page")).status()).toBe(404);
});
