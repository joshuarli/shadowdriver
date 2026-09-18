"use strict";
const __shadowdriverDomSettle = (stabilityMs, maxMs) => new Promise((resolve) => {
    let settleTimer = 0;
    let maxTimer = 0;
    function done() {
        if (settleTimer !== 0) {
            window.clearTimeout(settleTimer);
            settleTimer = 0;
        }
        if (maxTimer !== 0) {
            window.clearTimeout(maxTimer);
            maxTimer = 0;
        }
        observer.disconnect();
        resolve();
    }
    function scheduleSettle() {
        if (settleTimer !== 0) {
            window.clearTimeout(settleTimer);
        }
        settleTimer = window.setTimeout(done, stabilityMs);
    }
    const observer = new MutationObserver(scheduleSettle);
    observer.observe(document.documentElement, {
        attributes: true,
        childList: true,
        subtree: true,
    });
    scheduleSettle();
    maxTimer = window.setTimeout(done, maxMs);
});
