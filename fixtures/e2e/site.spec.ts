// What every site on the kit must do (plan §14.1). Pages come from the sitemap.
import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page, type APIRequestContext } from "@playwright/test";

// Set by each site's config, never read from the build under test.
const has = (feature: string) => (process.env.EXPECT ?? "").split(",").includes(feature);

const themes = ["light", "dark", "high-contrast-light", "high-contrast-dark"];

async function paths(request: APIRequestContext): Promise<string[]> {
  const xml = await (await request.get("/sitemap.xml")).text();
  const found = [...xml.matchAll(/<loc>(.*?)<\/loc>/g)].map((m) => new URL(m[1]).pathname);
  expect(found.length).toBeGreaterThan(0);
  return found;
}

// Waits for what arrives after the load event: the page's own wasm, whose effects mark its
// buttons `data-live`, and any embedded surface.
async function ready(page: Page) {
  const live = (test: string) => expect(page.locator(`[data-test=${test}][data-live]`)).toBeAttached({ timeout: 30_000 });
  if (has("wasm")) await live("counter");
  if (has("worker")) await live("places");
  await expect(page.locator(".sk-surface-fallback:visible")).toHaveCount(0, { timeout: 30_000 });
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
    const response = await page.goto(path);
    expect(response?.status(), path).toBe(200);
    await expect(page.locator("main h1"), path).toBeVisible();
    await ready(page);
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

test("a page that ships wasm runs it", async ({ page }) => {
  test.skip(!has("wasm"), "no wasm");
  await page.goto("/");
  await ready(page);
  const counter = page.locator("[data-test=counter]");
  await counter.click();
  await expect(counter).toHaveText("Count: 1");
});

test("the API answers its own pages and nobody else", async ({ page, request }) => {
  test.skip(!has("worker"), "no Worker");
  const health = await (await request.get("/api/health")).json();
  expect(health.mode).toBe("preview");
  // No `Origin`, as from another site's script or a bare client.
  expect((await request.post("/api/v1/places")).status()).toBe(403);
  await page.goto("/");
  await ready(page);
  await page.locator("[data-test=places]").click();
  await expect(page.locator("[data-test=answer]")).toHaveText("Places left: 4");
});

test("the egui app is usable through the accessibility tree", async ({ page }) => {
  test.skip(!has("egui"), "no egui app");
  const seen = errors(page);
  await page.goto("/");
  await page.getByRole("link", { name: "Open the planner" }).click();
  const add = page.getByRole("button", { name: "Add a pot" });
  await add.focus({ timeout: 30_000 });
  await page.keyboard.press("Enter");
  await expect(page.getByText("Pots: 1")).toBeAttached();
  expect(seen).toEqual([]);
});

test("the account menu works from the keyboard and asks for the name before deleting", async ({ page }) => {
  test.skip(!has("egui"), "no egui app");
  const seen = errors(page);
  await page.goto("/app/");
  const menu = page.getByRole("button", { name: "Account: demo" });
  await menu.focus({ timeout: 30_000 });
  await page.keyboard.press("Enter");
  const del = page.getByRole("button", { name: "Delete account" });
  await del.waitFor({ state: "attached" });
  // Not offered until the member's own name is typed.
  await expect(del).toBeDisabled();
  await page.getByRole("textbox", { name: "Type your name to delete the account" }).focus();
  await page.keyboard.type("demo");
  await expect(del).toBeEnabled();
  await del.focus();
  await page.keyboard.press("Enter");
  await expect(page.getByText("Account says: Delete")).toBeAttached();
  await expect(page.getByRole("button", { name: "Sign in" })).toBeAttached();
  expect(seen).toEqual([]);
});

test("an embedded egui surface loads late and follows the page's theme", async ({ page }) => {
  test.skip(!has("surface"), "no embedded surface");
  const seen = errors(page);
  await page.goto("/classes");
  const turn = page.getByRole("button", { name: "Turn the pot" });
  await turn.focus({ timeout: 30_000 });
  await expect(page.locator(".sk-surface-fallback")).toBeHidden();
  await page.keyboard.press("Enter");
  await expect(page.getByText("Turns: 1")).toBeAttached();
  const theme = page.getByText("Viewer theme:");
  const before = await theme.textContent();
  // Buttons cycle dark, light, then the high contrast pair: at most two clicks flip dark.
  for (let i = 0; i < 2; i++) {
    await page.locator("[data-sk-pref=theme]").first().click();
    try {
      await expect(theme).not.toHaveText(before ?? "", { timeout: 3_000 });
      break;
    } catch {}
  }
  await expect(theme).not.toHaveText(before ?? "");
  expect(seen).toEqual([]);
});

test("Escape leaves a surface that draws slowly, even straight after focus", async ({ page }) => {
  test.skip(!has("surface"), "no embedded surface");
  await page.addInitScript(() => {
    const real = window.requestAnimationFrame.bind(window);
    window.requestAnimationFrame = (draw) => window.setTimeout(() => real(draw), 150);
  });
  await page.goto("/classes");
  const turn = page.getByRole("button", { name: "Turn the pot" });
  await turn.waitFor({ state: "attached", timeout: 30_000 });
  await expect(page.locator(".sk-surface-fallback")).toBeHidden();
  const after = page.getByRole("link", { name: "Back to before the interactive area" });
  // Whether the key is lost depends on where in a frame it lands, so try several times.
  for (let i = 0; i < 6; i++) {
    await turn.focus();
    await page.keyboard.press("Escape");
    await expect(after).toBeFocused();
    // Still there once egui has caught up.
    await page.waitForTimeout(500);
    await expect(after).toBeFocused();
  }

  // A visitor who moves on before the surface has let go stays where they went.
  const before = page.getByRole("link", { name: "Skip the interactive area" });
  await turn.focus();
  await page.waitForTimeout(500);
  await page.keyboard.press("Escape");
  await before.focus();
  await page.waitForTimeout(1500);
  await expect(before).toBeFocused();
});

test("the keyboard can get through and out of an embedded surface", async ({ page }) => {
  test.skip(!has("surface"), "no embedded surface");
  const seen = errors(page);
  await page.goto("/classes");
  const turn = page.getByRole("button", { name: "Turn the pot" });
  await turn.waitFor({ state: "attached", timeout: 30_000 });
  // Loading must not pull focus into the surface: wait until it has loaded, then look.
  await expect(page.locator(".sk-surface-fallback")).toBeHidden();
  expect(await page.evaluate(() => document.activeElement?.tagName)).toBe("BODY");
  const before = page.getByRole("link", { name: "Skip the interactive area" });
  const after = page.getByRole("link", { name: "Back to before the interactive area" });
  // A Tab moves focus at once between controls, but a moment later when the surface lets go:
  // wait for the move, or the next key lands where the last one did and a late move undoes it.
  const tab = async (key: string) => {
    const was = await page.evaluateHandle(() => document.activeElement);
    await page.keyboard.press(key);
    await page.waitForFunction((was) => document.activeElement !== was, was);
  };

  await turn.focus();
  await page.keyboard.press("Escape");
  await expect(after).toBeFocused();

  for (const [key, from, to] of [
    ["Tab", before, after],
    ["Shift+Tab", after, before],
  ] as const) {
    await from.focus();
    let presses = 0;
    let visited = false;
    while (presses++ < 20 && !(await to.evaluate((el) => el === document.activeElement))) {
      await tab(key);
      visited ||= await turn.evaluate((el) => el === document.activeElement);
    }
    await expect(to, key).toBeFocused();
    expect(visited, `${key} passes through the surface`).toBe(true);
  }

  // With a menu open, Escape closes it and stays inside.
  await page.getByRole("button", { name: "Glaze" }).focus();
  await page.keyboard.press("Enter");
  await expect(page.getByText("Celadon")).toBeAttached();
  await page.keyboard.press("Escape");
  await expect(page.getByText("Celadon")).not.toBeAttached();
  // surface.js leaves within four frames.
  await page.evaluate(async () => {
    for (let i = 0; i < 5; i++) await new Promise(requestAnimationFrame);
  });
  await expect(after).not.toBeFocused();
  expect(seen).toEqual([]);
});

test("a surface and a Leptos island share a page, and the surface calls the Worker", async ({ page }) => {
  test.skip(!has("surface") || !has("wasm") || !has("worker"), "needs a surface, a Leptos client and a Worker");
  const seen = errors(page);
  await page.goto("/classes");
  await ready(page);
  const ask = page.getByRole("button", { name: "Ask the Worker" });
  await ask.focus({ timeout: 30_000 });
  await page.keyboard.press("Enter");
  await expect(page.getByText("Places left: 4")).toBeAttached();
  // The page's own wasm still runs beside the surface's.
  const counter = page.locator("[data-test=counter]");
  await counter.click();
  await expect(counter).toHaveText("Count: 1");
  expect(seen).toEqual([]);
});

test("a page and an embedded surface exchange messages", async ({ page }) => {
  test.skip(!has("surface"), "no embedded surface");
  const seen = errors(page);
  await page.goto("/classes");
  await page.getByRole("button", { name: "Turn the pot" }).waitFor({ state: "attached", timeout: 30_000 });
  // The test stands in for the page's side of the bridge.
  const answer = await page.evaluate(
    () =>
      new Promise<string>((resolve) => {
        const host = document.querySelector('[data-spodeian-surface="viewer"]')!;
        host.addEventListener("sk-message", (e) => {
          // The garbage sent below reaches this listener too.
          const message = (e as CustomEvent<string>).detail.startsWith("{")
            ? JSON.parse((e as CustomEvent<string>).detail)
            : {};
          if (message.Renamed) resolve(message.Renamed);
        });
        host.dispatchEvent(new CustomEvent("sk-message", { detail: "not a message" }));
        host.dispatchEvent(new CustomEvent("sk-message", { detail: '{"Rename":"Teapot"}' }));
      }),
  );
  expect(answer).toBe("Teapot");
  // The surface redraws for a message without any input.
  await expect(page.getByText("Named: Teapot")).toBeAttached();
  expect(seen).toEqual([]);
});

test("an unknown path says there is nothing there", async ({ page, request }) => {
  // A client-side app is served its shell for any path; the app itself says not found.
  if (has("spa")) {
    await page.goto("/no-such-page");
    await expect(page.locator("main h1")).toHaveText("Page not found");
  } else {
    expect((await request.get("/no-such-page")).status()).toBe(404);
  }
});
