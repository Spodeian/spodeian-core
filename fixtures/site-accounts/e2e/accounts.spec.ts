import AxeBuilder from "@axe-core/playwright";
import { expect, test, type Page } from "@playwright/test";

async function virtualPasskey(page: Page) {
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("WebAuthn.enable");
  await cdp.send("WebAuthn.addVirtualAuthenticator", {
    options: {
      protocol: "ctap2",
      transport: "internal",
      hasResidentKey: true,
      hasUserVerification: true,
      isUserVerified: true,
      automaticPresenceSimulation: true,
    },
  });
}

const errors = (page: Page) => {
  const seen: string[] = [];
  page.on("pageerror", (e) => seen.push(e.message));
  page.on("console", (m) => m.type() === "error" && seen.push(m.text()));
  return seen;
};

// Tests share one database and run at once, so names need more than the time.
const unique = () => `${Date.now()}${test.info().parallelIndex}`;

test("create, export, sign out, sign in and delete, all from the keyboard", async ({ page }) => {
  await virtualPasskey(page);
  const seen = errors(page);
  const name = `m${unique()}`;
  await page.goto("/sign-in");

  // Nobody is signed in: the page offers the form and a link, and passes axe.
  await expect(page.getByRole("link", { name: "Sign in", exact: true }).first()).toBeVisible();
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);

  const status = page.locator("form[data-sk-signin]").getByRole("status");
  await page.getByLabel("Name", { exact: true }).fill(name);
  await page.getByRole("button", { name: "Create an account with a passkey" }).focus();
  await page.keyboard.press("Enter");
  await expect(status).toHaveText(`Welcome, ${name}. You are signed in.`);

  // The menu appears by itself and opens with the keyboard.
  const toggle = page.getByRole("button", { name: `Account: ${name}` });
  await toggle.focus();
  await page.keyboard.press("Enter");
  await expect(toggle).toHaveAttribute("aria-expanded", "true");
  expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);

  // Export downloads the member's data.
  const download = page.waitForEvent("download");
  await page.getByRole("button", { name: "Export my data" }).click();
  const file = await download;
  expect(file.suggestedFilename()).toBe("my-data.json");

  // Escape closes the panel, gives focus back and forgets a half-typed name.
  const typed = page.getByLabel("Type your account name to delete it");
  const del = page.getByRole("button", { name: "Delete account" });
  await typed.fill(name);
  await expect(del).toBeEnabled();
  await page.keyboard.press("Escape");
  await expect(toggle).toBeFocused();
  await toggle.click();
  await expect(typed).toHaveValue("");
  await expect(del).toBeDisabled();
  await page.keyboard.press("Escape");

  // Sign out, then back in with the same passkey.
  await toggle.click();
  await page.getByRole("button", { name: "Sign out" }).click();
  await expect(toggle).toBeHidden();
  // The result is announced and focus lands on the sign-in link, not on nothing.
  await expect(page.locator("[data-sk-note]")).toHaveText("You are signed out.");
  await expect(page.locator("a[data-sk-out]")).toBeFocused();
  await page.getByRole("button", { name: "Sign in with a passkey" }).click();
  await expect(status).toHaveText(`Welcome back, ${name}. You are signed in.`);
  await expect(toggle).toBeVisible();

  // Delete needs the name, then the name is free and the passkey is worthless.
  await toggle.click();
  await typed.fill("someone-else");
  await expect(del).toBeDisabled();
  await typed.fill(name);
  await del.click();
  await expect(toggle).toBeHidden();
  await page.getByRole("button", { name: "Sign in with a passkey" }).click();
  await expect(status).not.toHaveText(/Welcome/);
  await page.getByRole("button", { name: "Create an account with a passkey" }).click();
  await expect(status).toHaveText(`Welcome, ${name}. You are signed in.`);
  expect(seen.filter((m) => !/40[19]|409|401/.test(m))).toEqual([]);
});

test("an emailed link signs in only when its button is pressed", async ({ page }) => {
  const seen = errors(page);
  const name = `l${unique()}`;
  await page.goto("/sign-in");
  await page.getByLabel("Name", { exact: true }).fill(name);
  await page.getByText("Email me a link instead").click();
  await page.getByLabel("Email address").fill(`${name}@club.test`);
  await page.getByRole("button", { name: "Email me a link" }).click();
  await expect(page.locator("form[data-sk-signin]").getByRole("status")).toContainText("a link is on its way");
  const mail = await (await page.request.get("/last-mail")).text();
  const fragment = mail.split("#")[1].split(/\s/)[0];
  const token = fragment.split(".")[0];

  // Opening the link alone uses nothing up and signs nobody in.
  await page.goto(`/sign-in#${fragment}`);
  const toggle = page.getByRole("button", { name: `Account: ${name}` });
  await expect(toggle).toBeHidden();
  // The page says whose link it is before anything is posted.
  await expect(page.locator("[data-sk-for]")).toHaveText(`${name}@club.test`);

  // The same token edited to show another address is refused, and not used up.
  await page.goto(`/sign-in#${token}.someone%40club.test`);
  await expect(page.locator("[data-sk-for]")).toHaveText("someone@club.test");
  const refused = page.waitForResponse((r) => r.url().includes("finish") && r.request().method() === "POST");
  await page.getByRole("button", { name: "Finish signing in" }).click();
  expect((await refused).status()).toBe(400);
  await expect(toggle).toBeHidden();

  await page.goto(`/sign-in#${fragment}`);
  await page.getByRole("button", { name: "Finish signing in" }).click();
  await expect(toggle).toBeVisible();
  // 400: the edited link above.
  expect(seen.filter((m) => !/40[019]/.test(m))).toEqual([]);
});

test("signing out in one tab shows in another", async ({ page, context }) => {
  await virtualPasskey(page);
  const name = `t${unique()}`;
  await page.goto("/sign-in");
  await page.getByLabel("Name", { exact: true }).fill(name);
  await page.getByRole("button", { name: "Create an account with a passkey" }).click();
  const other = await context.newPage();
  await other.goto("/");
  const toggle = other.getByRole("button", { name: `Account: ${name}` });
  await expect(toggle).toBeVisible();
  await page.getByRole("button", { name: `Account: ${name}` }).click();
  await page.getByRole("button", { name: "Sign out" }).click();
  await expect(toggle).toBeHidden();
});

test("sign-out removes this member's data from the browser, and only theirs", async ({ page }) => {
  await virtualPasskey(page);
  const name = `f${unique()}`;
  await page.goto("/sign-in");
  await page.getByLabel("Name", { exact: true }).fill(name);
  await page.getByRole("button", { name: "Create an account with a passkey" }).click();
  const toggle = page.getByRole("button", { name: `Account: ${name}` });
  await expect(toggle).toBeVisible();
  const user = (await (await page.request.get("/api/v1/me")).json()).user;
  await page.evaluate(async (user) => {
    localStorage.setItem(`club.u.${user}.draft`, "x");
    localStorage.setItem("club.prefs", "keep");
    await new Promise((resolve, reject) => {
      const open = indexedDB.open(`club.u.${user}`);
      open.onsuccess = () => (open.result.close(), resolve(null));
      open.onerror = () => reject(open.error);
    });
  }, user);
  await toggle.click();
  await page.getByRole("button", { name: "Sign out" }).click();
  await expect(page.locator("[data-sk-note]")).toHaveText("You are signed out.");
  const left = await page.evaluate(async (user) => ({
    draft: localStorage.getItem(`club.u.${user}.draft`),
    prefs: localStorage.getItem("club.prefs"),
    databases: (await indexedDB.databases()).map((d) => d.name).filter((n) => n?.startsWith(`club.u.${user}`)),
  }), user);
  expect(left).toEqual({ draft: null, prefs: "keep", databases: [] });
});

test("an ordinary page anchor is not a sign-in link", async ({ page }) => {
  await page.goto("/sign-in#main-content");
  await expect(page.getByRole("button", { name: "Finish signing in" })).toBeHidden();
  await page.goto("/sign-in#" + "a".repeat(43) + ".ann%40club.test");
  await expect(page.getByRole("button", { name: "Finish signing in" })).toBeVisible();
});

test("a profile edit publishes a page and data, and deleting the account unpublishes them", async ({ page }) => {
  await virtualPasskey(page);
  const name = `p${unique()}`;
  await page.goto("/sign-in");
  await page.getByLabel("Name", { exact: true }).fill(name);
  await page.getByRole("button", { name: "Create an account with a passkey" }).click();
  const toggle = page.getByRole("button", { name: `Account: ${name}` });
  await expect(toggle).toBeVisible();

  const bio = `Hello <script>alert(1)</script> & "friends"`;
  const edited = await page.evaluate(async (bio) => {
    const response = await fetch("/api/v1/me/profile", { method: "POST", body: JSON.stringify({ bio }) });
    return { status: response.status, body: await response.json() };
  }, bio);
  expect(edited.status).toBe(200);
  expect(edited.body.published).toEqual([`/u/${name}`, `/data/u/${name}.json`]);

  // Anyone, signed in or not, reads the published files, and the page is escaped text.
  const anonymous = await page.context().browser()!.newContext({ baseURL: page.url() });
  const html = await (await anonymous.request.get(`/u/${name}`)).text();
  expect(html).toContain(`<title>${name} · Club</title>`);
  expect(html).not.toContain("<script>alert");
  expect(html).toContain("&lt;script&gt;alert(1)&lt;/script&gt;");
  const data = await (await anonymous.request.get(`/data/u/${name}.json`)).json();
  expect(data).toMatchObject({ handle: name, bio });
  expect((await anonymous.request.get(`/u/${name}x`)).status()).toBe(404);

  // The export holds the profile; deleting the account takes both files away.
  const exported = await (await page.request.get("/api/v1/me/export")).json();
  expect(exported.profile.bio).toBe(bio);
  await toggle.click();
  await page.getByLabel("Type your account name to delete it").fill(name);
  await page.getByRole("button", { name: "Delete account" }).click();
  await expect(page.locator("[data-sk-note]")).toHaveText("Your account is deleted.");
  expect((await anonymous.request.get(`/u/${name}`)).status()).toBe(404);
  expect((await anonymous.request.get(`/data/u/${name}.json`)).status()).toBe(404);
  await anonymous.close();
});

test("republishing rebuilds the published files from D1, for staff only", async ({ page }) => {
  await virtualPasskey(page);
  const name = `r${unique()}`;
  await page.goto("/sign-in");
  await page.getByLabel("Name", { exact: true }).fill(name);
  await page.getByRole("button", { name: "Create an account with a passkey" }).click();
  await expect(page.getByRole("button", { name: `Account: ${name}` })).toBeVisible();
  await page.evaluate(() => fetch("/api/v1/me/profile", { method: "POST", body: JSON.stringify({ bio: "kept in D1" }) }));
  const read = async () => (await page.request.get(`/data/u/${name}.json`)).text();
  const before = await read();

  const origin = new URL(page.url()).origin;
  const asks = (headers: Record<string, string>) =>
    page.request.post("/api/v1/admin/republish", { headers: { origin, ...headers } });
  expect((await asks({})).status()).toBe(403);
  const done = await asks({ "x-test-staff": "1" });
  expect(done.status()).toBe(200);
  expect((await done.json()).republished).toBeGreaterThanOrEqual(1);
  expect(await read()).toBe(before);
});

test("reports reach staff, taking a profile down unpublishes it, and blocks are private", async ({ browser, page }) => {
  await virtualPasskey(page);
  const stamp = unique();
  const other = `m${stamp}`;
  const reporter = `q${stamp}`;
  await page.goto("/sign-in");
  await page.getByLabel("Name", { exact: true }).fill(reporter);
  await page.getByRole("button", { name: "Create an account with a passkey" }).click();
  await expect(page.getByRole("button", { name: `Account: ${reporter}` })).toBeVisible();
  const origin = new URL(page.url()).origin;
  const api = (path: string, body: unknown, headers: Record<string, string> = {}) =>
    page.request.post(`/api/v1/${path}`, { data: JSON.stringify(body), headers: { origin, ...headers } });

  // A second member, in a second browser context, publishes a profile.
  const second = await browser.newContext({ baseURL: origin });
  const secondPage = await second.newPage();
  await virtualPasskey(secondPage);
  await secondPage.goto("/sign-in");
  await secondPage.getByLabel("Name", { exact: true }).fill(other);
  await secondPage.getByRole("button", { name: "Create an account with a passkey" }).click();
  await expect(secondPage.getByRole("button", { name: `Account: ${other}` })).toBeVisible();
  expect((await secondPage.request.post("/api/v1/me/profile", { data: JSON.stringify({ bio: "buy now" }), headers: { origin } })).status()).toBe(200);
  expect((await page.request.get(`/u/${other}`)).status()).toBe(200);

  // Report it twice (one open report), and staff see it without who reported.
  expect((await api("report", { handle: other, reason: "spam" })).status()).toBe(200);
  expect((await api("report", { handle: other, reason: "spam again" })).status()).toBe(200);
  const staff = { "x-test-staff": "1" };
  expect((await page.request.get("/api/v1/admin/reports")).status()).toBe(403);
  const queue = (await (await page.request.get("/api/v1/admin/reports", { headers: staff })).json()).reports;
  const mine = queue.filter((r: { handle: string }) => r.handle === other);
  expect(mine).toHaveLength(1);
  expect(mine[0].reporter).toBeUndefined();

  // Taking it down removes the files and the member cannot put them back.
  expect((await api("admin/resolve", { id: mine[0].id, action: "remove" }, staff)).status()).toBe(200);
  expect((await page.request.get(`/u/${other}`)).status()).toBe(404);
  expect((await page.request.get(`/data/u/${other}.json`)).status()).toBe(404);
  expect((await secondPage.request.post("/api/v1/me/profile", { data: JSON.stringify({ bio: "back" }), headers: { origin } })).status()).toBe(403);
  expect((await api("admin/republish", {}, staff)).status()).toBe(200);
  expect((await page.request.get(`/u/${other}`)).status()).toBe(404);

  // Deleting the account and signing up again with the same name does not undo it.
  expect((await secondPage.request.post("/api/v1/me/delete", { data: JSON.stringify({ handle: other }), headers: { origin } })).status()).toBe(200);
  const third = await browser.newContext({ baseURL: origin });
  const thirdPage = await third.newPage();
  await virtualPasskey(thirdPage);
  await thirdPage.goto("/sign-in");
  await thirdPage.getByLabel("Name", { exact: true }).fill(other);
  await thirdPage.getByRole("button", { name: "Create an account with a passkey" }).click();
  await expect(thirdPage.getByRole("button", { name: `Account: ${other}` })).toBeVisible();
  expect((await thirdPage.request.post("/api/v1/me/profile", { data: JSON.stringify({ bio: "back again" }), headers: { origin } })).status()).toBe(403);
  expect((await page.request.get(`/u/${other}`)).status()).toBe(404);
  await third.close();

  // A report on a handle with no profile is accepted but not queued.
  expect((await api("report", { handle: `ghost${stamp}`, reason: "x" })).status()).toBe(200);
  const later = (await (await page.request.get("/api/v1/admin/reports", { headers: staff })).json()).reports;
  expect(later.filter((r: { handle: string }) => r.handle === `ghost${stamp}`)).toHaveLength(0);

  // Blocks and mutes are private, and the export holds them.
  expect((await api("block", { handle: other })).status()).toBe(200);
  expect((await api("mute", { handle: other })).status()).toBe(200);
  const lists = await (await page.request.get("/api/v1/me/relations")).json();
  expect(lists).toEqual({ blocked: [other], muted: [other] });
  expect((await (await page.request.get("/api/v1/me/export")).json()).moderation.blocked).toEqual([other]);
  expect((await api("unblock", { handle: other })).status()).toBe(200);
  expect((await (await page.request.get("/api/v1/me/relations")).json()).blocked).toEqual([]);
  await second.close();
});

const PIXEL = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==", "base64");

test("uploads are checked, named at random, served as images, and deleted with the account", async ({ page }) => {
  await virtualPasskey(page);
  const name = `u${unique()}`;
  await page.goto("/sign-in");
  await page.getByLabel("Name", { exact: true }).fill(name);
  await page.getByRole("button", { name: "Create an account with a passkey" }).click();
  await expect(page.getByRole("button", { name: `Account: ${name}` })).toBeVisible();
  const origin = new URL(page.url()).origin;
  const up = (data: Buffer | string, type: string) =>
    page.request.post("/api/v1/upload", { data, headers: { origin, "content-type": type } });

  expect((await up("<svg onload=alert(1)/>", "image/svg+xml")).status()).toBe(415);
  expect((await up("<html><script>alert(1)</script>", "image/png")).status()).toBe(415);
  expect((await up(PIXEL, "image/jpeg")).status()).toBe(415);
  // A real photo is bigger than the default body limit: 100 KiB passes, over 1 MiB does not.
  const padded = (n: number) => Buffer.concat([PIXEL, Buffer.alloc(n)]);
  const big = await up(padded(100 * 1024), "image/png");
  expect(big.status()).toBe(201);
  expect((await up(padded(1100 * 1024), "image/png")).status()).toBe(413);
  const made = await up(PIXEL, "image/png");
  expect(made.status()).toBe(201);
  const { url } = await made.json();
  expect(url).toMatch(/^\/uploads\/[0-9a-f]{16}\/[0-9a-f]{32}\.png$/);

  const anonymous = await page.context().browser()!.newContext({ baseURL: origin });
  const served = await anonymous.request.get(url);
  expect(served.status()).toBe(200);
  expect(served.headers()["content-type"]).toBe("image/png");
  expect(served.headers()["x-content-type-options"]).toBe("nosniff");
  expect(Buffer.compare(await served.body(), PIXEL)).toBe(0);
  expect((await (await page.request.get("/api/v1/me/export")).json()).uploads).toHaveLength(2);

  await page.getByRole("button", { name: `Account: ${name}` }).click();
  await page.getByLabel("Type your account name to delete it").fill(name);
  await page.getByRole("button", { name: "Delete account" }).click();
  await expect(page.locator("[data-sk-note]")).toHaveText("Your account is deleted.");
  expect((await anonymous.request.get(url)).status()).toBe(404);
  await anonymous.close();
});
