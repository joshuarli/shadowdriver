(() => {
  document.documentElement.dataset.substackShell = "ready";
  const header = document.querySelector(".publication-header");
  if (header) header.classList.add("substack-shell-ready");
})();
