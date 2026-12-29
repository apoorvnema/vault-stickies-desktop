// Light or dark, set on <html data-theme> before the first paint: the theme
// picked in Settings, or the system's. The app keeps the choice; the copy in
// localStorage only saves asking for it before the page shows.
(() => {
  const systemDark = matchMedia("(prefers-color-scheme: dark)");
  let choice = "system";
  try {
    choice = localStorage.getItem("theme") || choice;
  } catch {}
  const apply = () => {
    const dark = choice === "dark" || (choice !== "light" && systemDark.matches);
    document.documentElement.dataset.theme = dark ? "dark" : "light";
  };
  const set = (c) => {
    choice = c;
    try {
      localStorage.setItem("theme", c);
    } catch {}
    apply();
  };
  apply();
  systemDark.addEventListener("change", apply);
  const T = window.__TAURI__;
  T.event.listen("theme-changed", (e) => set(e.payload));
  T.core.invoke("get_theme").then(set);
})();
