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
  const channel = (el) => ("BroadcastChannel" in window ? new BroadcastChannel(`sk-account-${site(el)}`) : null);

  // Tells this page and the site's other tabs that who is signed in changed. `ending` comes
  // first, so a tab can stop saving before the account's local data is removed.
  const announce = (el, kind) => {
    document.dispatchEvent(new CustomEvent(`sk-account-${kind}`));
    const c = channel(el);
    if (c) {
      c.postMessage(kind);
      c.close();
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
      button.addEventListener("click", async () => {
        const need = button.dataset.action === "link" ? "email" : "handle";
        if (!form.elements[need].value.trim()) {
          say(form, need === "email" ? "Enter your email address." : "Enter a name.");
          form.elements[need].focus();
          return;
        }
        button.disabled = true;
        say(form, "Working…");
        try {
          say(form, await actions[button.dataset.action](form));
        } catch {
          say(form, "Something went wrong. Please try again.");
        }
        button.disabled = false;
      });
    }
    // A link opens `{page}#{token}`: finishing is the visitor's own press, so a mail scanner
    // that opens the link uses nothing up.
    const finish = form.querySelector("[data-sk-finish]");
    if (finish) {
      const show = () => (finish.hidden = location.hash.length <= 1);
      show();
      window.addEventListener("hashchange", show);
      finish.querySelector("button").addEventListener("click", async () => {
        const token = location.hash.slice(1);
        const done = await call(paths(form)["email-link-finish"], "POST", { token });
        history.replaceState(null, "", location.pathname + location.search);
        if (done.status === 200 || done.status === 201) {
          finish.hidden = true;
          announce(form, "changed");
          say(form, `You are signed in as ${done.body.handle}.`);
        } else {
          say(form, problem(done, "That link has run out or was already used."));
        }
      });
    }
  }

  // --- Account menu -------------------------------------------------------------------------
  for (const root of document.querySelectorAll("[data-sk-account]")) {
    const q = (name) => root.querySelector(`[data-sk-${name}]`);
    const [toggle, panel, name, del, out] = ["toggle", "panel", "name", "delete", "out"].map(q);
    let me = null;

    const close = (focus) => {
      panel.hidden = true;
      toggle.setAttribute("aria-expanded", "false");
      // The typed name must not wait there for the next opening.
      name.value = "";
      del.disabled = true;
      if (focus) toggle.focus();
    };

    async function refresh() {
      const r = await call(paths(root).me, "GET").catch(() => ({ status: 0 }));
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

    const end = async (request) => {
      const user = me.user;
      announce(root, "ending");
      await new Promise((resolve) => setTimeout(resolve, 100));
      const r = await request();
      if (r.status !== 200) {
        say(root, problem(r, "That did not work. Please try again."));
        announce(root, "changed");
        return;
      }
      await forgetAccount(site(root), user);
      say(root, "");
      announce(root, "changed");
      close(false);
    };
    q("sign-out").addEventListener("click", () => end(() => call(paths(root)["sign-out"], "POST")));
    del.addEventListener("click", () => end(() => call(paths(root)["delete-account"], "POST", { handle: name.value.trim() })));
    q("export").addEventListener("click", async () => {
      const response = await fetch(paths(root).export);
      if (!response.ok) return say(root, "Could not export your data.");
      const link = document.createElement("a");
      link.href = URL.createObjectURL(await response.blob());
      link.download = "my-data.json";
      link.click();
      URL.revokeObjectURL(link.href);
    });

    document.addEventListener("sk-account-changed", refresh);
    const c = channel(root);
    if (c) {
      c.onmessage = (event) => {
        document.dispatchEvent(new CustomEvent(`sk-account-${event.data}`));
      };
    }
    refresh();
  }
})();
