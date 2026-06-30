// Chromium auto-scroll: step through the page to trigger scroll-based
// lazy loaders. Uses a promise that resolves when scrolling completes.
new Promise((resolve) => {
    let total = 0;
    const step = 800;
    const timer = setInterval(() => {
        window.scrollBy(0, step);
        total += step;
        if (total >= document.body.scrollHeight) {
            clearInterval(timer);
            window.scrollTo(0, 0);
            resolve(true);
        }
    }, 100);
})
