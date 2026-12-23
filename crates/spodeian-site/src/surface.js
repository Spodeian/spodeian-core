// Loads one embedded egui surface when it scrolls into view and lets the keyboard leave it
// (spike P0i): egui keeps Tab and Escape for itself and takes focus back unless it lets go
// first. NAME is replaced by the component.
(() => {
  const canvas = document.getElementById("sk-canvas-NAME");
  const host = canvas.parentElement;
  const sel = "a[href],button,input,textarea,select,[tabindex]";
  let surface;

  // The next page control after (or before) the surface.
  const outside = (back) => {
    const all = [...document.querySelectorAll(sel)].filter(
      (x) => !host.contains(x) && x.tabIndex >= 0 && !x.closest("[inert]"),
    );
    const side = back ? Node.DOCUMENT_POSITION_PRECEDING : Node.DOCUMENT_POSITION_FOLLOWING;
    if (back) all.reverse();
    return all.find((x) => host.compareDocumentPosition(x) & side);
  };

  // Once egui has drawn: its own frame callback is already queued ahead of the second one.
  const drawn = () =>
    new Promise((done) => requestAnimationFrame(() => requestAnimationFrame(done)));

  const release = () =>
    surface.release_focus_for ? surface.release_focus_for(canvas.id) : surface.release_focus();

  // False while egui has a popup or modal open, which the key then belongs to.
  const leave = (back) => {
    const next = outside(back);
    if (!next || !release()) return false;
    // egui may not have seen the focus it must let go of, and would take it back when it does:
    // let it draw, release again, and leave once it has drawn that too.
    drawn().then(async () => {
      if (!release()) return;
      await drawn();
      // Unless the visitor has moved on meanwhile. Letting go may leave nothing focused.
      const now = document.activeElement;
      if (now === document.body || host.contains(now)) next.focus();
    });
    return true;
  };

  const keydown = (e) => {
    const active = document.activeElement;
    if (!surface || !host.contains(active)) return;
    // Shortcuts and input-method composition are not ours.
    if (e.ctrlKey || e.altKey || e.metaKey || e.isComposing || e.keyCode === 229) return;
    const stop = () => {
      e.preventDefault();
      e.stopPropagation();
    };
    if (e.key === "Escape") {
      if (leave(false)) stop();
      return;
    }
    if (e.key !== "Tab") return;
    const controls = [...host.querySelectorAll("[data-egui-accesskit] :is(" + sel + ")")].filter(
      (x) => x.tabIndex >= 0,
    );
    const at = controls.indexOf(active);
    // eframe's text box, in use after a click into a text field: egui moves on itself.
    if (at < 0 && active !== canvas) return;
    if (at < 0) {
      // On the canvas: step into the surface from the matching end.
      const first = controls[e.shiftKey ? controls.length - 1 : 0];
      if (first) {
        stop();
        first.focus();
      } else if (leave(e.shiftKey)) stop();
    } else if (at === (e.shiftKey ? 0 : controls.length - 1)) {
      if (leave(e.shiftKey)) stop();
    } else {
      e.stopPropagation(); // the browser walks the mirrored controls; egui must not also
    }
  };

  new IntersectionObserver(async (entries, observer) => {
    if (!entries.some((e) => e.isIntersecting)) return;
    observer.disconnect();
    // Before eframe starts, so this listener runs ahead of egui's.
    window.addEventListener("keydown", keydown, true);
    const module = await import("/egui/NAME/NAME.js");
    await module.default();
    const was = document.activeElement;
    await module.start(canvas.id);
    // eframe takes focus as it starts; give it back to wherever the visitor was.
    if (!host.contains(was) && host.contains(document.activeElement)) {
      document.activeElement.blur();
      if (was !== document.body) was.focus({ preventScroll: true });
    }
    surface = module;
    host.querySelector(".sk-surface-fallback").hidden = true;
  }).observe(host);
})();
