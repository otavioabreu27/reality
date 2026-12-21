(() => {
  const copyButtons = document.querySelectorAll("[data-copy-target]");
  if (!copyButtons.length) return;

  const copyText = async (text) => {
    if (navigator.clipboard && window.isSecureContext) {
      await navigator.clipboard.writeText(text);
      return;
    }

    const textarea = document.createElement("textarea");
    textarea.value = text;
    textarea.setAttribute("readonly", "");
    textarea.style.position = "fixed";
    textarea.style.opacity = "0";
    document.body.appendChild(textarea);
    textarea.select();
    const copied = document.execCommand("copy");
    textarea.remove();
    if (!copied) throw new Error("copy command failed");
  };

  copyButtons.forEach((button) => {
    const target = document.getElementById(button.dataset.copyTarget);
    const status = document.getElementById("copy-status");
    const label = button.querySelector(".copy-button-label");
    if (!target) return;

    let resetTimer;

    const showResult = (message, copied) => {
      button.classList.toggle("is-copied", copied);
      if (label) label.textContent = copied ? "Copied" : "Copy";
      if (status) status.textContent = message;
      window.clearTimeout(resetTimer);
      if (copied) {
        resetTimer = window.setTimeout(() => {
          button.classList.remove("is-copied");
          if (label) label.textContent = "Copy";
          if (status) status.textContent = "";
        }, 4000);
      }
    };

    button.addEventListener("click", async () => {
      document.dispatchEvent(
        new CustomEvent("reality:copy", {
          bubbles: true,
          detail: { targetId: button.dataset.copyTarget || "" },
        })
      );
      const text = button.dataset.copyText || target.textContent.trim();
      try {
        await copyText(text);
        showResult("Copied to clipboard.", true);
      } catch (error) {
        showResult("Copy failed. Select the command and copy it manually.", false);
      }
    });
  });
})();
