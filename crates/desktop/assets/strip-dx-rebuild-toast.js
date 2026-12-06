// The Dioxus CLI dev toast (`#__dx-toast`, e.g. "Your app is being rebuilt")
// can stay up on Windows and swallow every studio click. Hide it for good —
// a stylesheet rule costs nothing per frame, unlike scanning the DOM.
(function () {
  if (window.__BF_STRIP_DX_TOAST__) return;
  window.__BF_STRIP_DX_TOAST__ = true;

  try {
    sessionStorage.removeItem("SCHEDULED-DX-TOAST");
    localStorage.removeItem("SCHEDULED-DX-TOAST");
  } catch (_) {}

  var style = document.createElement("style");
  style.textContent =
    "#__dx-toast,.dx-toast{display:none!important;pointer-events:none!important}";
  (document.head || document.documentElement).appendChild(style);
})();
