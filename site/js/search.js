import { findEntries, loadIndex } from "./search-index.js";

const MAX_RESULTS = 8;

const dialog = document.createElement("dialog");
dialog.className = "search";
dialog.setAttribute("aria-label", "Search this site");
dialog.innerHTML = `
  <input type="search" placeholder="Search, for example certificate" aria-label="Search" autocomplete="off" autofocus>
  <p role="status"></p>
  <ul></ul>`;
document.body.append(dialog);
const input = dialog.querySelector("input");
const status = dialog.querySelector("p");
const results = dialog.querySelector("ul");

function resultItem({ page, title, url }) {
  const item = document.createElement("li");
  const link = document.createElement("a");
  const place = document.createElement("span");
  link.href = url;
  place.textContent = page;
  link.append(title, place);
  item.append(link);
  return item;
}

function statusText(words, count) {
  if (words.length === 0) return "Type a word, a system or an error.";
  if (count === 0) return "Nothing found. Try a shorter word.";
  return count === 1 ? "1 result" : `${count} results`;
}

async function runSearch() {
  const query = input.value;
  let entries;
  try {
    entries = await loadIndex();
  } catch {
    status.textContent = "Search could not load. Check your connection and try again.";
    return;
  }
  if (query !== input.value) return;
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const found = findEntries(entries, words).slice(0, MAX_RESULTS);
  results.replaceChildren(...found.map(resultItem));
  status.textContent = statusText(words, found.length);
}

function openSearch() {
  if (dialog.open) return;
  dialog.showModal();
  input.select();
  runSearch();
}

function moveFocus(step) {
  const links = [...results.querySelectorAll("a")];
  const next = links.indexOf(document.activeElement) + step;
  if (next < 0) input.focus();
  else links[Math.min(next, links.length - 1)]?.focus();
}

document.querySelector(".search-button").addEventListener("click", openSearch);
document.addEventListener("keydown", (event) => {
  if (!event.ctrlKey || event.key.toLowerCase() !== "k") return;
  event.preventDefault();
  openSearch();
});
input.addEventListener("input", runSearch);
dialog.addEventListener("click", (event) => {
  if (event.target === dialog || event.target.closest("a")) dialog.close();
});
dialog.addEventListener("keydown", (event) => {
  if (event.key === "Enter" && event.target === input) {
    results.querySelector("a")?.click();
    return;
  }
  const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
  if (!step) return;
  event.preventDefault();
  moveFocus(step);
});
