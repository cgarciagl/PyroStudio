// Applies the saved theme before the first paint (loaded synchronously from
// index.html; the CSP does not allow inline scripts). Without it the window showed
// the default background until the app bundle loaded: a flash on every launch.
(function () {
  try {
    var prefs = JSON.parse(localStorage.getItem("pyro_preferences_v1") || "{}");
    var theme = prefs.theme === "light" || prefs.theme === "system" ? prefs.theme : "dark";
    var light =
      theme === "light" ||
      (theme === "system" && window.matchMedia && window.matchMedia("(prefers-color-scheme: light)").matches);
    var root = document.documentElement;
    root.setAttribute("data-theme", light ? "light" : "dark");
    root.classList.add(light ? "theme-light" : "theme-dark");
  } catch (e) {
    /* storage unavailable: the app applies the theme itself on load */
  }
})();
