async function readPage(link) {
  const path = link.getAttribute("href");
  const response = await fetch(path);
  if (!response.ok) throw new Error(`${path}: ${response.status}`);
  const main = new DOMParser()
    .parseFromString(await response.text(), "text/html")
    .querySelector("main");
  const page = link.textContent;
  const entry = (title, url, text = "") => ({
    page,
    title,
    url,
    searchTitle: title.toLowerCase(),
    searchText: `${page} ${title} ${text}`.toLowerCase(),
  });

  const systems = [...main.querySelectorAll(".picker option")].map((option) =>
    entry(`Install on ${option.textContent}`, `${path}?system=${option.value}`),
  );
  const headings = [...main.querySelectorAll("h2, h3, .q, dt")].map((heading) => {
    const block = heading.closest(
      "details, section > div > *, article, dl > div, li, section, div",
    );
    const anchor = heading.closest("[id]:not(main)") ?? block.closest("[id]:not(main)");
    const url = anchor ? `${path}#${anchor.id}` : path;
    return entry(heading.firstChild.textContent.trim(), url, block.textContent);
  });
  return [entry(main.querySelector("h1").textContent, path), ...systems, ...headings];
}

let index;

export function loadIndex() {
  const pages = [...document.querySelectorAll('.nav a:not([href^="http"])')];
  index ??= Promise.all(pages.map(readPage))
    .then((entries) => entries.flat())
    .catch((error) => {
      index = undefined;
      throw error;
    });
  return index;
}

export function findEntries(entries, words) {
  if (words.length === 0) return [];
  const titleMatches = ({ searchTitle }) => words.filter((word) => searchTitle.includes(word)).length;
  return entries
    .filter(({ searchText }) => words.every((word) => searchText.includes(word)))
    .sort((a, b) => titleMatches(b) - titleMatches(a));
}
