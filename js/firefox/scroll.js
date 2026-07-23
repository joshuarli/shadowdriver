// Firefox auto-scroll: smoothly scroll through the page to trigger
// scroll-based lazy loaders. Uses async/await with per-step delays.
(async () => {
    const delay = ms => new Promise(r => setTimeout(r, ms));
    const step = Math.max(window.innerHeight * 0.8, 100);
    const scrollElement = document.scrollingElement || document.documentElement;
    const originalDocumentTop = scrollElement.scrollTop;
    if (window.__grabReadinessState) window.__grabReadinessState.lazyStrategies.push("document-scroll");
    for (let y = 0; y <= scrollElement.scrollHeight - scrollElement.clientHeight; y += step) {
        scrollElement.scrollTop = y;
        window.dispatchEvent(new Event("scroll"));
        await delay(100);
    }
    scrollElement.scrollTop = originalDocumentTop;
    const containers = Array.from(document.querySelectorAll("*")).filter(element => {
        if (element === scrollElement) return false;
        const style = getComputedStyle(element);
        return ((/auto|scroll|overlay/.test(style.overflowY) && element.scrollHeight > element.clientHeight + 2)
            || (/auto|scroll|overlay/.test(style.overflowX) && element.scrollWidth > element.clientWidth + 2));
    });
    for (const element of containers) {
        const top = element.scrollTop;
        const left = element.scrollLeft;
        if (window.__grabReadinessState) window.__grabReadinessState.lazyStrategies.push("scroll-container");
        const maxTop = Math.max(0, element.scrollHeight - element.clientHeight);
        const maxLeft = Math.max(0, element.scrollWidth - element.clientWidth);
        for (let y = 0; y <= maxTop; y += step) {
            element.scrollTop = y;
            element.dispatchEvent(new Event("scroll", {bubbles: true}));
            await delay(75);
        }
        for (let x = 0; x <= maxLeft; x += step) {
            element.scrollLeft = x;
            element.dispatchEvent(new Event("scroll", {bubbles: true}));
            await delay(75);
        }
        element.scrollTop = top;
        element.scrollLeft = left;
    }
    window.dispatchEvent(new Event("scroll"));
})()
