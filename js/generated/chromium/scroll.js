"use strict";
(async () => {
    const delay = (ms) => new Promise((resolve) => {
        window.setTimeout(resolve, ms);
    });
    const state = window.__grabReadinessState;
    const step = Math.max(window.innerHeight * 0.8, 100);
    const scrollElement = document.scrollingElement ?? document.documentElement;
    const originalDocumentTop = scrollElement.scrollTop;
    if (state) {
        state.lazyStrategies.push("document-scroll");
    }
    const maxDocumentY = scrollElement.scrollHeight - scrollElement.clientHeight;
    for (let docY = 0; docY <= maxDocumentY; docY += step) {
        scrollElement.scrollTop = docY;
        window.dispatchEvent(new Event("scroll"));
        // oxlint-disable-next-line eslint/no-await-in-loop -- scroll steps must run sequentially to trigger lazy loaders
        await delay(100);
    }
    scrollElement.scrollTop = originalDocumentTop;
    const containers = [...document.querySelectorAll("*")].filter((element) => {
        if (element === scrollElement) {
            return false;
        }
        const style = getComputedStyle(element);
        const vertical = /auto|scroll|overlay/u.test(style.overflowY);
        const horizontal = /auto|scroll|overlay/u.test(style.overflowX);
        return ((vertical && element.scrollHeight > element.clientHeight + 2) ||
            (horizontal && element.scrollWidth > element.clientWidth + 2));
    });
    for (const element of containers) {
        const top = element.scrollTop;
        const left = element.scrollLeft;
        if (state) {
            state.lazyStrategies.push("scroll-container");
        }
        const maxTop = Math.max(0, element.scrollHeight - element.clientHeight);
        const maxLeft = Math.max(0, element.scrollWidth - element.clientWidth);
        for (let containerTop = 0; containerTop <= maxTop; containerTop += step) {
            element.scrollTop = containerTop;
            element.dispatchEvent(new Event("scroll", { bubbles: true }));
            // oxlint-disable-next-line eslint/no-await-in-loop -- container scroll steps must run sequentially to trigger lazy loaders
            await delay(75);
        }
        for (let containerLeft = 0; containerLeft <= maxLeft; containerLeft += step) {
            element.scrollLeft = containerLeft;
            element.dispatchEvent(new Event("scroll", { bubbles: true }));
            // oxlint-disable-next-line eslint/no-await-in-loop -- container scroll steps must run sequentially to trigger lazy loaders
            await delay(75);
        }
        element.scrollTop = top;
        element.scrollLeft = left;
    }
    window.dispatchEvent(new Event("scroll"));
    return true;
})();
