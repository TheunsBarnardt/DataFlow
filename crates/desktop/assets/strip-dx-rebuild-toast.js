// Dioxus CLI leaves a fullscreen "Your app is being rebuilt" toast that often
// never clears on Windows — it blocks all studio clicks. Strip it on load and
// whenever it reappears (CLI may re-inject after WASM boot).
(function () {
  // Dev script tag + WASM include_str boot both run this file — install once.
  if (typeof window !== "undefined" && window.__BF_STRIP_DX_TOAST__) return;
  if (typeof window !== "undefined") window.__BF_STRIP_DX_TOAST__ = true;

  const KEY = "SCHEDULED-DX-TOAST";
  const MATCH = /being rebuilt|non-hot-reloadable/i;
  let scheduled = false;

  function clearKey() {
    try {
      localStorage.removeItem(KEY);
    } catch (_) {}
  }

  function textOf(el) {
    return (el && (el.innerText || el.textContent)) || "";
  }

  function isOverlayRoot(el) {
    if (!el || el === document.body || el === document.documentElement) return false;
    var style = window.getComputedStyle ? window.getComputedStyle(el) : null;
    if (!style) return false;
    var pos = style.position;
    if (pos !== "fixed" && pos !== "absolute") return false;
    var insetish =
      style.inset === "0px" ||
      (style.top === "0px" &&
        style.right === "0px" &&
        style.bottom === "0px" &&
        style.left === "0px");
    var covers =
      insetish ||
      (parseInt(style.zIndex, 10) >= 100 &&
        (el.offsetWidth >= window.innerWidth * 0.8 ||
          el.offsetHeight >= window.innerHeight * 0.8));
    return covers && MATCH.test(textOf(el));
  }

  function removeToastTree(start) {
    var root = start;
    while (root && root !== document.body && root.parentElement) {
      var parent = root.parentElement;
      if (isOverlayRoot(root) || MATCH.test(textOf(root))) {
        // Prefer the outermost matching overlay so leftover backdrops go too.
        if (
          parent &&
          parent !== document.body &&
          (isOverlayRoot(parent) || MATCH.test(textOf(parent)))
        ) {
          root = parent;
          continue;
        }
        root.remove();
        return true;
      }
      root = parent;
    }
    return false;
  }

  function wipe() {
    clearKey();

    document
      .querySelectorAll(".dx-toast, #__dx-toast-inner, [id*='dx-toast'], [class*='dx-toast']")
      .forEach(function (el) {
        try {
          el.remove();
        } catch (_) {}
      });

    // Headings / copy the CLI uses for the rebuild fullscreen panel.
    var nodes = document.querySelectorAll("h1, h2, h3, h4, p, div, span");
    for (var i = 0; i < nodes.length; i++) {
      var n = nodes[i];
      if (!n || !n.isConnected) continue;
      var t = n.childElementCount === 0 ? textOf(n) : n.childElementCount < 6 ? textOf(n) : "";
      if (!t || !MATCH.test(t)) continue;
      if (!removeToastTree(n)) {
        try {
          n.style.setProperty("display", "none", "important");
          n.style.setProperty("pointer-events", "none", "important");
          n.setAttribute("aria-hidden", "true");
        } catch (_) {}
      }
    }

    // Catch fixed/absolute fullscreen shells that still match after partial removes.
    var all = document.body ? document.body.children : [];
    for (var j = 0; j < all.length; j++) {
      var child = all[j];
      if (isOverlayRoot(child) || (MATCH.test(textOf(child)) && child.children.length < 12)) {
        try {
          child.remove();
        } catch (_) {}
      }
    }
  }

  function scheduleWipe() {
    if (scheduled) return;
    scheduled = true;
    var run = function () {
      scheduled = false;
      wipe();
    };
    if (typeof requestAnimationFrame === "function") {
      requestAnimationFrame(run);
    } else {
      setTimeout(run, 0);
    }
  }

  clearKey();
  wipe();

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", wipe, { once: true });
  }
  window.addEventListener("load", wipe, { once: true });

  // Faster than 1s — overlay can block clicks immediately after CLI injects it.
  setInterval(wipe, 250);

  if (typeof MutationObserver !== "undefined") {
    new MutationObserver(scheduleWipe).observe(document.documentElement, {
      childList: true,
      subtree: true,
    });
  }
})();
