// MutationObserver-based DOM settle. Resolves when no DOM mutations
// have occurred for {STABILITY}ms, with a {MAX}ms hard cap. Event-driven
// instead of a fixed sleep — static pages resolve almost instantly
// while JS-heavy pages get the time they need.
new Promise((resolve) => {{
    const STABILITY = {STABILITY}, MAX = {MAX};
    let settleTimer = null, maxTimer = null;
    const done = () => {{
        if (settleTimer) clearTimeout(settleTimer);
        if (maxTimer) clearTimeout(maxTimer);
        observer.disconnect();
        resolve();
    }};
    const scheduleSettle = () => {{
        if (settleTimer) clearTimeout(settleTimer);
        settleTimer = setTimeout(done, STABILITY);
    }};
    const observer = new MutationObserver(scheduleSettle);
    observer.observe(document.documentElement, {{
        subtree: true, childList: true, attributes: true,
    }});
    scheduleSettle();
    maxTimer = setTimeout(done, MAX);
}})
