const RESET_DELAY_MS = 2000;

const announcer = document.createElement("div");
announcer.className = "sr-only";
announcer.setAttribute("role", "status");
document.body.append(announcer);

function addCopyButton(command) {
  const head = command.querySelector(".cmd-head");
  const button = document.createElement("button");
  let resetTimer;
  button.type = "button";
  button.className = "copy";
  button.textContent = "Copy";
  button.setAttribute("aria-label", `Copy command: ${head.textContent.trim()}`);

  const report = (label, message) => {
    button.textContent = label;
    announcer.textContent = message;
    clearTimeout(resetTimer);
    resetTimer = setTimeout(() => {
      button.textContent = "Copy";
      announcer.textContent = "";
    }, RESET_DELAY_MS);
  };

  button.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(command.querySelector("code").textContent);
      report("Copied", "Command copied");
    } catch {
      report("Not copied", "Could not copy. Select the command and copy it yourself.");
    }
  });
  head.append(button);
}

document.querySelectorAll(".cmd").forEach(addCopyButton);
