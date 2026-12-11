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

test("create, export, sign out, sign in and delete, all from the keyboard", async ({ page }) => {
  await virtualPasskey(page);
  const seen = errors(page);
  const name = `m${Date.now()}`;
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
  const name = `l${Date.now()}`;
  await page.goto("/sign-in");
  await page.getByLabel("Name", { exact: true }).fill(name);
  await page.getByText("Email me a link instead").click();
  await page.getByLabel("Email address").fill(`${name}@club.test`);
  await page.getByRole("button", { name: "Email me a link" }).click();
  await expect(page.locator("form[data-sk-signin]").getByRole("status")).toContainText("a link is on its way");
  const mail = await (await page.request.get("/last-mail")).text();
  const token = mail.split("#")[1].split(/\s/)[0];

  // Opening the link alone uses nothing up and signs nobody in.
  await page.goto(`/sign-in#${token}`);
  const toggle = page.getByRole("button", { name: `Account: ${name}` });
  await expect(toggle).toBeHidden();
  await page.getByRole("button", { name: "Finish signing in" }).click();
  await expect(toggle).toBeVisible();
  expect(seen.filter((m) => !/40[19]/.test(m))).toEqual([]);
});

test("signing out in one tab shows in another", async ({ page, context }) => {
  await virtualPasskey(page);
  const name = `t${Date.now()}`;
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
  const name = `f${Date.now()}`;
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
  await page.goto("/sign-in#" + "a".repeat(43));
  await expect(page.getByRole("button", { name: "Finish signing in" })).toBeVisible();
});
