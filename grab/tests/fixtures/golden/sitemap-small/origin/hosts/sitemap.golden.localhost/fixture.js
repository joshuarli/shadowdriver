(() => {
  const rendered = document.createElement("p");
  rendered.id = "rendered-by-browser";
  rendered.textContent = `Rendered by fixture JavaScript at ${new Date().toISOString()}`;
  document.querySelector("main").append(rendered);
})();
