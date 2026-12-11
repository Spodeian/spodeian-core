import { expect, test } from "@playwright/test";

test("register, sign in, and refuse replays", async ({ page }) => {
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

    // Someone else asking for the same name before either finishes.
    const rivalStart = await post("register/start", { handle });
    const start = await post("register/start", { handle });
    const made = {
      ceremony: start.body.ceremony,
      credential: await create(start.body.options),
    };
    const registered = await post("register/finish", made);
    const replayedRegistration = await post("register/finish", made);
    const taken = await post("register/start", { handle });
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
      signedIn,
      replayed: replayed.status,
      secondSignIn: secondSignIn.status,
    };
  }, `u${Date.now()}`);

  expect(result.registered.status, JSON.stringify(result.registered.body)).toBe(201);
  expect(result.replayedRegistration).toBe(400);
  expect(result.taken).toBe(409);
  expect(result.rival).toBe(409);
  expect(result.signedIn.status, JSON.stringify(result.signedIn.body)).toBe(200);
  expect(result.signedIn.body.user).toBe(result.registered.body.user);
  expect(result.replayed).toBe(401);
  expect(result.secondSignIn).toBe(200);
});
