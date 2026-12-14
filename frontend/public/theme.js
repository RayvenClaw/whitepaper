// Runs before first paint (loaded synchronously from <head>) so the page never flashes the wrong theme.
try {
  var t = localStorage.getItem("wp_theme");
  if (t === "light" || t === "dark") document.documentElement.setAttribute("data-theme", t);
} catch (e) { /* storage unavailable: follow the system */ }
