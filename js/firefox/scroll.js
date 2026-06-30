// Firefox auto-scroll: smoothly scroll through the page to trigger
// scroll-based lazy loaders. Uses async/await with per-step delays.
(async () => {
    const delay = ms => new Promise(r => setTimeout(r, ms));
    const h = document.documentElement.scrollHeight;
    const step = Math.max(window.innerHeight * 0.8, 100);
    for (let y = 0; y < h; y += step) {
        window.scrollTo(0, y);
        await delay(100);
    }
    window.scrollTo(0, 0);
})()
