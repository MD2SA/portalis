const HEADING_OFFSET = 160;

const menuButton = document.querySelector(".menu-button");
const isMenuOpen = () => menuButton.getAttribute("aria-expanded") === "true";
const setMenuOpen = (open) => menuButton.setAttribute("aria-expanded", String(open));

menuButton.addEventListener("click", () => setMenuOpen(!isMenuOpen()));
document.querySelector(".sidebar").addEventListener("keydown", (event) => {
  if (event.key !== "Escape" || !isMenuOpen()) return;
  setMenuOpen(false);
  menuButton.focus();
});

const sections = [...document.querySelectorAll(".toc li a")].map((link) => ({
  link,
  target: document.querySelector(link.hash),
}));

function currentSection() {
  const pageHeight = document.documentElement.scrollHeight;
  if (innerHeight + scrollY >= pageHeight - 2) return sections.at(-1);
  const isPassed = ({ target }) => target.getBoundingClientRect().top < HEADING_OFFSET;
  return sections.findLast(isPassed) ?? sections[0];
}

function markCurrentSection() {
  const current = currentSection();
  for (const section of sections) {
    if (section === current) section.link.setAttribute("aria-current", "true");
    else section.link.removeAttribute("aria-current");
  }
}

if (sections.length > 0) {
  addEventListener("scroll", markCurrentSection, { passive: true });
  markCurrentSection();
}
