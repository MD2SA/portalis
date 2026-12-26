const picker = document.querySelector(".picker");
const select = picker.querySelector("select");
const answer = picker.querySelector("p");
const icon = picker.querySelector("use");
const systemBlocks = document.querySelectorAll("[data-for]");

function showSystem() {
  const system = select.value;
  for (const block of systemBlocks) block.hidden = !block.dataset.for.split(" ").includes(system);
  answer.textContent = select.selectedOptions[0].dataset.answer;
  icon.setAttribute("href", icon.getAttribute("href").replace(/#.*/, `#i-${system}`));
}

const requested = new URLSearchParams(location.search).get("system");
if ([...select.options].some(({ value }) => value === requested)) select.value = requested;
picker.hidden = false;
showSystem();
select.addEventListener("change", () => {
  showSystem();
  history.replaceState(null, "", `?system=${select.value}${location.hash}`);
});
