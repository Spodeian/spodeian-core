import { readFileSync } from "node:fs";
import path from "node:path";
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

test("register, sign in, and refuse replays", async ({ page }) => {
  await virtualPasskey(page);
  await page.goto("/");

  const result = await page.evaluate(async (handle) => {
    const post = async (step: string, body: unknown) => {
      const response = await fetch(`/api/v1/passkey/${step}`, {
        method: "POST",
        body: JSON.stringify(body),
      });
      return { status: response.status, body: await response.json() };
    };
    const create = async (options: any) =>
      (
        (await navigator.credentials.create({
          publicKey: PublicKeyCredential.parseCreationOptionsFromJSON(options.publicKey),
        })) as PublicKeyCredential
      ).toJSON();
    const get = async (options: any) =>
      (
        (await navigator.credentials.get({
          publicKey: PublicKeyCredential.parseRequestOptionsFromJSON(options.publicKey),
        })) as PublicKeyCredential
      ).toJSON();

    const human = { "cf-turnstile-response": "ok" };
    // Someone else asking for the same name before either finishes.
    const rivalStart = await post("register/start", { handle, ...human });
    const start = await post("register/start", { handle, ...human });
    const made = {
      ceremony: start.body.ceremony,
      credential: await create(start.body.options),
    };
    const registered = await post("register/finish", made);
    const replayedRegistration = await post("register/finish", made);
    const taken = await post("register/start", { handle, ...human });
    const robot = (await post("register/start", { handle: `${handle}x` })).status;
    const rival = await post("register/finish", {
      ceremony: rivalStart.body.ceremony,
      credential: await create(rivalStart.body.options),
    });

    const asked = await post("sign-in/start", { handle });
    const assertion = await get(asked.body.options);
    const signedIn = await post("sign-in/finish", {
      ceremony: asked.body.ceremony,
      credential: assertion,
    });
    // The same signature against a fresh challenge.
    const again = await post("sign-in/start", { handle });
    const replayed = await post("sign-in/finish", {
      ceremony: again.body.ceremony,
      credential: assertion,
    });
    // A second sign-in proves the saved passkey still works.
    const next = await post("sign-in/start", { handle });
    const secondSignIn = await post("sign-in/finish", {
      ceremony: next.body.ceremony,
      credential: await get(next.body.options),
    });
    return {
      registered,
      replayedRegistration: replayedRegistration.status,
      taken: taken.status,
      rival: rival.status,
      robot,
      signedIn,
      replayed: replayed.status,
      secondSignIn: secondSignIn.status,
    };
  }, `u${Date.now()}${test.info().parallelIndex}`);

  expect(result.registered.status, JSON.stringify(result.registered.body)).toBe(201);
  expect(result.replayedRegistration).toBe(400);
  expect(result.taken).toBe(409);
  expect(result.rival).toBe(409);
  expect(result.robot).toBe(403);
  expect(result.signedIn.status, JSON.stringify(result.signedIn.body)).toBe(200);
  expect(result.signedIn.body.user).toBe(result.registered.body.user);
  expect(result.replayed).toBe(401);
  expect(result.secondSignIn).toBe(200);
});

test("the session cookie signs in until sign-out clears the account's data", async ({ page }) => {
  await virtualPasskey(page);
  await page.goto("/");
  const forget = readFileSync(
    path.resolve(__dirname, "../../../crates/spodeian-site/src/forget.js"),
    "utf8",
  );
  await page.addScriptTag({
    type: "module",
    content: `${forget}\nwindow.forgetAccount = forgetAccount;`,
  });

  const result = await page.evaluate(async (handle) => {
    const me = async () => (await fetch("/api/v1/me")).status;
    const post = async (url: string, body: unknown) =>
      (await fetch(url, { method: "POST", body: JSON.stringify(body) })).json();

    const before = await me();
    const start = await post("/api/v1/passkey/register/start", {
      handle,
      "cf-turnstile-response": "ok",
    });
    const made = (await navigator.credentials.create({
      publicKey: PublicKeyCredential.parseCreationOptionsFromJSON(start.options.publicKey),
    })) as PublicKeyCredential;
    const { user } = await post("/api/v1/passkey/register/finish", {
      ceremony: start.ceremony,
      credential: made.toJSON(),
    });
    const signedIn = await me();
    const visible = document.cookie;
    const listed = (await (await fetch("/api/v1/me/sessions")).json()).sessions.length;

    localStorage.setItem(`passkeys.u.${user}.draft`, "mine");
    localStorage.setItem("passkeys.prefs", "everyone's");
    await caches.open(`passkeys.u.${user}`);
    await new Promise((done) => {
      const open = indexedDB.open(`passkeys.u.${user}.cache`);
      open.onsuccess = () => {
        open.result.close();
        done(null);
      };
    });

    await post("/api/v1/me/sign-out", {});
    await (window as any).forgetAccount("passkeys", user);
    return {
      before,
      signedIn,
      visible,
      listed,
      after: await me(),
      keys: Object.keys(localStorage),
      caches: await caches.keys(),
      databases: (await indexedDB.databases()).map((d) => d.name),
    };
  }, `s${Date.now()}${test.info().parallelIndex}`);

  expect(result).toEqual({
    before: 401,
    signedIn: 200,
    visible: "",
    listed: 1,
    after: 401,
    keys: ["passkeys.prefs"],
    caches: [],
    // Only the record of when members signed out, which holds nothing of theirs.
    databases: ["passkeys.out"],
  });
});

test("after sign-out, another open tab cannot write the account's data back", async ({ context }) => {
  const forget = readFileSync(
    path.resolve(__dirname, "../../../crates/spodeian-site/src/forget.js"),
    "utf8",
  );
  const tab = async () => {
    const page = await context.newPage();
    await page.goto("/");
    await page.addScriptTag({
      type: "module",
      content: `${forget}\nwindow.forgetAccount = forgetAccount;\nwindow.saveForAccount = saveForAccount;`,
    });
    await page.waitForFunction(() => "saveForAccount" in window);
    return page;
  };
  const [stays, leaves] = [await tab(), await tab()];
  const user = `w${Date.now()}${test.info().parallelIndex}`;
  // Cache Storage, not localStorage: it reads the same from every tab at once.
  const name = `passkeys.u.${user}.drafts`;
  const has = () => stays.evaluate(async (name) => (await caches.keys()).includes(name), name);
  const save = (since: number, slow: boolean) =>
    stays.evaluate(
      ({ user, name, since, slow }) => {
        const w = window as any;
        const result = w.saveForAccount("passkeys", user, since, async () => {
          if (slow) await new Promise((resolve) => (w.letGo = resolve));
          await (await caches.open(name)).put("/draft", new Response("x"));
        });
        if (!slow) return result;
        w.slow = result;
      },
      { user, name, since, slow },
    );

  // The open tab learned of the member, and starts a slow write just before the sign-out.
  const since = await stays.evaluate(() => Date.now() - 1);
  await save(since, true);
  await stays.waitForFunction(() => "letGo" in window);

  // Signing out in the other tab waits for that write, then removes it.
  await leaves.evaluate((user) => {
    const w = window as any;
    w.forgot = false;
    w.forgetAccount("passkeys", user).then(() => (w.forgot = true));
  }, user);
  await leaves.waitForFunction(async () =>
    (await navigator.locks.query()).pending!.some((lock) => lock.mode === "exclusive"),
  );
  expect(await leaves.evaluate(() => (window as any).forgot)).toBe(false);
  await stays.evaluate(() => (window as any).letGo());
  expect(await stays.evaluate(() => (window as any).slow)).toBe(true);
  await leaves.waitForFunction(() => (window as any).forgot);
  expect(await has()).toBe(false);

  // A write asked for afterwards, by the tab that still thinks the member is signed in, is refused.
  expect(await save(since, false)).toBe(false);
  expect(await has()).toBe(false);

  // Once the member signs in again and the tab asks anew, it writes again.
  expect(await save(await stays.evaluate(() => Date.now()), false)).toBe(true);
  expect(await has()).toBe(true);
});

test("an emailed link makes an account and works once", async ({ page }) => {
  await page.goto("/");
  const result = await page.evaluate(async (name) => {
    const post = async (url: string, body: unknown) =>
      (await fetch(url, { method: "POST", body: JSON.stringify(body) })).status;
    const token = async () => (await (await fetch("/last-mail")).text()).split("#")[1].split(/\s/)[0];
    // The page posts the link's token and the address it shows: `#{token}.{address}`.
    const finish = (link: string) => {
      // Only the first dot: the address has its own.
      const at = link.indexOf(".");
      const [token, address] = [link.slice(0, at), link.slice(at + 1)];
      return post("/api/v1/email/finish", { token, email: decodeURIComponent(address) });
    };
    const email = `${name}@passkeys.test`;

    const human = { "cf-turnstile-response": "ok" };
    const asked = await post("/api/v1/email/start", { email, handle: name, ...human });
    const first = await token();
    // A second request within a minute sends nothing new.
    const again = await post("/api/v1/email/start", { email, ...human });
    const throttled = (await token()) === first;
    const opened = await finish(first);
    const me = (await (await fetch("/api/v1/me")).json()).handle;
    const reused = await finish(first);
    // An account without a passkey still holds its name.
    const taken = await post("/api/v1/passkey/register/start", { handle: name, ...human });
    const noPasskey = await post("/api/v1/passkey/sign-in/start", { handle: name });
    return { asked, again, throttled, opened, me, reused, taken, noPasskey };
  }, `m${Date.now()}${test.info().parallelIndex}`);

  expect(result).toMatchObject({
    asked: 200,
    again: 200,
    throttled: true,
    opened: 201,
    reused: 400,
    taken: 409,
    noPasskey: 401,
  });
  expect(result.me).toMatch(/^m\d+$/);
});

test("a member exports their data, then deletes the account and frees the name", async ({ page }) => {
  await page.goto("/");
  const result = await page.evaluate(async (name) => {
    const post = async (url: string, body: unknown) =>
      (await fetch(url, { method: "POST", body: JSON.stringify(body) })).status;
    const email = `${name}@passkeys.test`;
    const human = { "cf-turnstile-response": "ok" };
    await post("/api/v1/email/start", { email, handle: name, ...human });
    const link = (await (await fetch("/last-mail")).text()).split("#")[1].split(/\s/)[0];
    const at = link.indexOf(".");
    const [token, address] = [link.slice(0, at), link.slice(at + 1)];
    await post("/api/v1/email/finish", { token, email: decodeURIComponent(address) });

    const exported = await fetch("/api/v1/me/export");
    const data = await exported.json();
    const wrongName = await post("/api/v1/me/delete", { handle: "someone-else" });
    const stillIn = (await fetch("/api/v1/me")).status;
    const deleted = await post("/api/v1/me/delete", { handle: name });
    const after = (await fetch("/api/v1/me")).status;
    const exportAfter = (await fetch("/api/v1/me/export")).status;
    // The name is free again, so the account row is really gone.
    const free = await post("/api/v1/passkey/register/start", { handle: name, ...human });
    return {
      status: exported.status,
      disposition: exported.headers.get("content-disposition"),
      handle: data.account.handle,
      email: data.account.email,
      sessions: data.account.sessions.length,
      wrongName,
      stillIn,
      deleted,
      after,
      exportAfter,
      free,
    };
  }, `d${Date.now()}${test.info().parallelIndex}`);

  expect(result).toMatchObject({
    status: 200,
    disposition: expect.stringContaining("attachment"),
    email: expect.stringMatching(/@passkeys\.test$/),
    sessions: 1,
    wrongName: 400,
    stillIn: 200,
    deleted: 200,
    after: 401,
    exportAfter: 401,
    free: 200,
  });
  expect(result.handle).toMatch(/^d\d+$/);
});
