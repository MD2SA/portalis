const root = document.documentElement;
const button = document.querySelector(".theme");
const darkImages = document.querySelectorAll("picture source");
const systemDark = matchMedia("(prefers-color-scheme: dark)");

const systemTheme = () => (systemDark.matches ? "dark" : "light");
const currentTheme = () => root.dataset.theme ?? systemTheme();
const otherTheme = () => (currentTheme() === "dark" ? "light" : "dark");

function saveTheme(theme) {
  try {
    if (theme) localStorage.setItem("theme", theme);
    else localStorage.removeItem("theme");
  } catch {
    // Storage can be blocked. The choice then lasts until the page closes.
  }
}

function render() {
  const media = { light: "not all", dark: "all" }[root.dataset.theme] ?? systemDark.media;
  for (const image of darkImages) image.media = media;
  button.setAttribute("aria-label", `Switch to ${otherTheme()} theme`);
}

button.addEventListener("click", () => {
  const theme = otherTheme();
  // Choosing the system's own theme goes back to following the system.
  const override = theme === systemTheme() ? null : theme;
  if (override) root.dataset.theme = override;
  else delete root.dataset.theme;
  saveTheme(override);
  render();
});
systemDark.addEventListener("change", render);
render();
