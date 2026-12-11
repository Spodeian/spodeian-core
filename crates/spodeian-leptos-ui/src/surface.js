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

  // False while egui has a popup or modal open, which the key then belongs to.
  const leave = (back) => {
    const next = outside(back);
    if (!next || !surface.release_focus()) return false;
    setTimeout(() => next.focus(), 100); // egui must see the release first
    return true;
  };

  const keydown = (e) => {
    const active = document.activeElement;
    if (!surface || !host.contains(active)) return;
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
    await module.start(canvas.id);
    surface = module;
    host.querySelector(".sk-surface-fallback").hidden = true;
  }).observe(host);
})();
