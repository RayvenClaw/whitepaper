// Runs before first paint (loaded synchronously from <head>) so the page never flashes the wrong theme, colour or size.
try {
  var root = document.documentElement;
  var t = localStorage.getItem("wp_theme");
  if (t === "light" || t === "dark") root.setAttribute("data-theme", t);
  // written by theme.ts: { accent: "blue", … }
  var a = JSON.parse(localStorage.getItem("wp_appearance") || "{}");
  for (var k in a) if (/^[a-z]+$/.test(k + a[k])) root.setAttribute("data-" + k, a[k]);
} catch (e) { /* storage unavailable: follow the system */ }
