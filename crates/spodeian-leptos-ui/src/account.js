// Sign-in form and account menu behaviour (plan §15.8). Inlined into the page by the `SignIn`
// and `AccountMenu` components, which are plain server-rendered markup; this wires them up.
// Needs `forgetAccount` (spodeian-site's forget.js) in scope: the components put it first.
// shortcut: passkeys use PublicKeyCredential.parse*OptionsFromJSON (Chrome 129, Firefox 119,
// Safari 18.4); older browsers get a message pointing to the emailed link instead.
(() => {
  if (window.__skAccount) return;
  window.__skAccount = true;

  const text = (response) => response.json().catch(() => ({}));
  const call = async (path, method, body) => {
    const response = await fetch(path, { method, body: body === undefined ? undefined : JSON.stringify(body) });
    return { status: response.status, body: await text(response) };
  };
  const problem = (r, fallback) => (r.body && r.body.detail) || fallback;
  const paths = (el) => JSON.parse(el.closest("[data-sk-paths]").dataset.skPaths);
  const site = (el) => el.closest("[data-sk-paths]").dataset.skSite;
  // One channel for the page: it posts to the site's other tabs and hears them. A channel
  // never hears its own posts, so each event fires once here.
  let shared = null;
  const channel = (el) => {
    if (!shared && "BroadcastChannel" in window) {
      shared = new BroadcastChannel(`sk-account-${site(el)}`);
      shared.onmessage = (event) => document.dispatchEvent(new CustomEvent(`sk-account-${event.data}`));
    }
    return shared;
  };

  // Tells this page and the site's other tabs that who is signed in changed. `ending` comes
  // first, so a tab can stop saving before the account's local data is removed; a tab that
  // stopped saving starts again on `changed` if the same member is still signed in.
  const announce = (el, kind) => {
    document.dispatchEvent(new CustomEvent(`sk-account-${kind}`));
    const c = channel(el);
    if (c) c.postMessage(kind);
  };

  // Runs `work` with `button` marked busy, so a second press cannot start a second request.
  // aria-disabled, not disabled: a disabled button can drop the keyboard focus.
  const busy = async (button, work) => {
    if (button.getAttribute("aria-busy") === "true") return;
    button.setAttribute("aria-busy", "true");
    try {
      await work();
    } finally {
      button.removeAttribute("aria-busy");
    }
  };

  const say = (root, message) => {
    const status = root.querySelector("[role=status]");
    if (status) status.textContent = message;
  };

  // --- Sign-in form -------------------------------------------------------------------------
  const widget = (form) => (form.elements["cf-turnstile-response"] || {}).value || "";

  const passkeyError = (error) =>
    error && error.name === "NotAllowedError"
      ? "That was cancelled or not allowed. Please try again."
      : "This browser could not use a passkey. You can ask for an emailed link instead.";

  async function create(form) {
    const handle = form.elements.handle.value.trim();
    const start = await call(paths(form)["passkey-register-start"], "POST", {
      handle,
      "cf-turnstile-response": widget(form),
    });
    if (start.status !== 200) return problem(start, "Could not start. Please try again.");
    let credential;
    try {
      credential = await navigator.credentials.create({
        publicKey: PublicKeyCredential.parseCreationOptionsFromJSON(start.body.options.publicKey),
      });
    } catch (error) {
      return passkeyError(error);
    }
    const done = await call(paths(form)["passkey-register-finish"], "POST", {
      ceremony: start.body.ceremony,
      credential: credential.toJSON(),
    });
    if (done.status !== 201) return problem(done, "Could not create the account.");
    announce(form, "changed");
    return `Welcome, ${done.body.handle}. You are signed in.`;
  }

  async function signIn(form) {
    const handle = form.elements.handle.value.trim();
    const start = await call(paths(form)["passkey-sign-in-start"], "POST", { handle });
    if (start.status !== 200) return problem(start, "Could not sign in with that name.");
    let credential;
    try {
      credential = await navigator.credentials.get({
        publicKey: PublicKeyCredential.parseRequestOptionsFromJSON(start.body.options.publicKey),
      });
    } catch (error) {
      return passkeyError(error);
    }
    const done = await call(paths(form)["passkey-sign-in-finish"], "POST", {
      ceremony: start.body.ceremony,
      credential: credential.toJSON(),
    });
    if (done.status !== 200) return problem(done, "Could not sign in.");
    announce(form, "changed");
    return `Welcome back, ${done.body.handle}. You are signed in.`;
  }

  async function mail(form) {
    const email = form.elements.email.value.trim();
    const handle = form.elements.handle.value.trim();
    const sent = await call(paths(form)["email-link-start"], "POST", {
      email,
      handle: handle || undefined,
      "cf-turnstile-response": widget(form),
    });
    // The server answers the same whether or not the address has an account.
    return sent.status === 200 ? "If that address can sign in, a link is on its way." : problem(sent, "Could not send a link.");
  }

  const actions = { create, "sign-in": signIn, link: mail };

  for (const form of document.querySelectorAll("form[data-sk-signin]")) {
    form.addEventListener("submit", (event) => event.preventDefault());
    for (const button of form.querySelectorAll("button[data-action]")) {
      button.addEventListener("click", () => busy(button, async () => {
        const need = button.dataset.action === "link" ? "email" : "handle";
        if (!form.elements[need].value.trim()) {
          say(form, need === "email" ? "Enter your email address." : "Enter a name.");
          form.elements[need].focus();
          return;
        }
        say(form, "Working…");
        try {
          say(form, await actions[button.dataset.action](form));
        } catch {
          say(form, "Something went wrong. Please try again.");
        }
      }));
    }
    // A link opens `{page}#{token}.{address}`: finishing is the visitor's own press, so a mail
    // scanner that opens the link uses nothing up. The page shows the address first, so a link
    // someone sent for their own account is seen for what it is; the server refuses the token
    // with any other address, so an edited link cannot show the visitor's.
    const finish = form.querySelector("[data-sk-finish]");
    if (finish) {
      // Only a token-shaped fragment counts: the skip link's `#main-content` must not.
      const link = () => {
        const m = /^#([A-Za-z0-9_-]{32,})\.([^#\s]+)$/.exec(location.hash);
        try {
          return m ? { token: m[1], email: decodeURIComponent(m[2]) } : null;
        } catch {
          return null;
        }
      };
      const show = () => {
        const l = link();
        finish.hidden = !l;
        finish.querySelector("[data-sk-for]").textContent = l ? l.email : "";
      };
      show();
      window.addEventListener("hashchange", show);
      const button = finish.querySelector("button");
      button.addEventListener("click", () => busy(button, async () => {
        const used = link();
        history.replaceState(null, "", location.pathname + location.search);
        show();
        if (!used) return;
        try {
          const done = await call(paths(form)["email-link-finish"], "POST", used);
          if (done.status === 200 || done.status === 201) {
            announce(form, "changed");
            say(form, `You are signed in as ${done.body.handle}.`);
          } else {
            say(form, problem(done, "That link has run out or was already used."));
          }
        } catch {
          say(form, "Something went wrong. Please ask for a new link.");
        }
      }));
    }
  }

  // --- Account menu -------------------------------------------------------------------------
  for (const root of document.querySelectorAll("[data-sk-account]")) {
    const q = (name) => root.querySelector(`[data-sk-${name}]`);
    const [toggle, panel, name, del, out] = ["toggle", "panel", "name", "delete", "out"].map(q);
    let me = null;
    let latest = 0;

    const close = (focus) => {
      panel.hidden = true;
      toggle.setAttribute("aria-expanded", "false");
      // The typed name must not wait there for the next opening.
      name.value = "";
      del.disabled = true;
      if (focus) toggle.focus();
    };

    async function refresh() {
      const turn = ++latest;
      const r = await call(paths(root).me, "GET").catch(() => ({ status: 0 }));
      // An older answer arriving after a newer one must not undo it.
      if (turn !== latest) return;
      me = r.status === 200 ? r.body : null;
      q("handle").textContent = me ? me.handle : "";
      toggle.hidden = !me;
      if (out) out.hidden = !!me;
      if (!me) close(false);
    }

    toggle.addEventListener("click", () => {
      if (panel.hidden) {
        panel.hidden = false;
        toggle.setAttribute("aria-expanded", "true");
      } else {
        close(true);
      }
    });
    root.addEventListener("keydown", (event) => {
      if (event.key === "Escape" && !panel.hidden) close(true);
    });
    name.addEventListener("input", () => {
      del.disabled = !me || name.value.trim().toLowerCase() !== me.handle;
    });

    // The announcement sits outside the panel, which closes with the sign-out.
    const note = root.querySelector("[data-sk-note]");
    const end = async (request, done) => {
      const user = me.user;
      announce(root, "ending");
      await new Promise((resolve) => setTimeout(resolve, 100));
      let message = done;
      try {
        const r = await request();
        if (r.status !== 200) {
          note.textContent = problem(r, "That did not work. Please try again.");
          return;
        }
        try {
          await forgetAccount(site(root), user);
        } catch {
          message += " This browser's saved data for the account could not be cleared.";
        }
      } catch {
        note.textContent = "That did not work. Please check your connection and try again.";
        return;
      } finally {
        announce(root, "changed");
      }
      close(false);
      await refresh();
      note.textContent = message;
      // Where the panel's buttons were, there is now the sign-in link.
      if (out) out.focus();
    };
    const press = (button, work) => button.addEventListener("click", () => busy(button, work));
    press(q("sign-out"), () => end(() => call(paths(root)["sign-out"], "POST"), "You are signed out."));
    press(del, () =>
      end(() => call(paths(root)["delete-account"], "POST", { handle: name.value.trim() }), "Your account is deleted."),
    );
    press(q("export"), async () => {
      try {
        const response = await fetch(paths(root).export);
        if (!response.ok) {
          note.textContent = "Could not export your data.";
          return;
        }
        const link = document.createElement("a");
        link.href = URL.createObjectURL(await response.blob());
        link.download = "my-data.json";
        link.click();
        // Revoked later: some browsers start the download after the click returns.
        setTimeout(() => URL.revokeObjectURL(link.href), 10000);
      } catch {
        note.textContent = "Could not export your data. Please try again.";
      }
    });

    document.addEventListener("sk-account-changed", refresh);
    channel(root);
    refresh();
  }
})();
