function revealLinkedFold() {
  const target = document.getElementById(location.hash.slice(1));
  if (!target) return;
  if (target.matches("details")) target.open = true;
  target.scrollIntoView();
}

addEventListener("hashchange", revealLinkedFold);
revealLinkedFold();
