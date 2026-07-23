(() => {
    if (window.__grabDocumentStart) return;
    window.__grabDocumentStart = true;
    const state = window.__grabReadinessState = {
        domMutations: 0, timers: new Set(), frames: new Set(), network: new Set(),
        images: new Set(), xhr: new Set(), stylesheetUrls: new Set(), lastMutation: performance.now()
    };
    const remember = (set, value) => { set.add(value); return value; };
    const forget = (set, value) => set.delete(value);
    const rememberStylesheets = (nodes) => {
        nodes.forEach(node => {
            if (node.nodeType !== Node.ELEMENT_NODE) return;
            if (node.matches && node.matches('link[rel~="stylesheet"][href]')) {
                state.stylesheetUrls.add(node.href || node.getAttribute('href'));
            }
            if (node.querySelectorAll) rememberStylesheets(Array.from(node.querySelectorAll('link[rel~="stylesheet"][href]')));
        });
    };

    const OriginalMutationObserver = window.MutationObserver;
    window.MutationObserver = function (callback) {
        return new OriginalMutationObserver((records, observer) => {
            state.domMutations += records.length || 1;
            state.lastMutation = performance.now();
            records.forEach(record => rememberStylesheets(Array.from(record.addedNodes || [])));
            callback(records, observer);
        });
    };
    window.MutationObserver.prototype = OriginalMutationObserver.prototype;
    new OriginalMutationObserver(records => {
        records.forEach(record => rememberStylesheets(Array.from(record.addedNodes || [])));
    }).observe(document, {childList: true, subtree: true});

    const originalTimeout = window.setTimeout;
    const originalClearTimeout = window.clearTimeout;
    window.setTimeout = function (callback, delay, ...args) {
        let id;
        const wrapped = (...callbackArgs) => {
            forget(state.timers, id);
            return typeof callback === "function" ? callback(...callbackArgs) : Function(callback)();
        };
        id = originalTimeout(wrapped, delay, ...args);
        return remember(state.timers, id);
    };
    window.clearTimeout = function (id) { forget(state.timers, id); return originalClearTimeout(id); };

    const originalRaf = window.requestAnimationFrame;
    const originalCancelRaf = window.cancelAnimationFrame;
    if (originalRaf) {
        window.requestAnimationFrame = function (callback) {
            let id;
            id = originalRaf((time) => { forget(state.frames, id); callback(time); });
            return remember(state.frames, id);
        };
        window.cancelAnimationFrame = function (id) { forget(state.frames, id); return originalCancelRaf(id); };
    }

    const originalFetch = window.fetch;
    if (originalFetch) {
        window.fetch = function (...args) {
            const token = {};
            remember(state.network, token);
            return originalFetch.apply(this, args).finally(() => forget(state.network, token));
        };
    }

    const OriginalXHR = window.XMLHttpRequest;
    if (OriginalXHR) {
        window.XMLHttpRequest = function () {
            const xhr = new OriginalXHR();
            let token;
            const finish = () => { if (token) forget(state.xhr, token); };
            xhr.addEventListener("loadend", finish);
            const originalOpen = xhr.open;
            const originalSend = xhr.send;
            xhr.open = function (...args) { return originalOpen.apply(this, args); };
            xhr.send = function (...args) {
                token = {};
                remember(state.xhr, token);
                return originalSend.apply(this, args);
            };
            return xhr;
        };
        window.XMLHttpRequest.prototype = OriginalXHR.prototype;
    }

    const OriginalIO = window.IntersectionObserver;
    if (OriginalIO) {
        const observers = [];
        window.IntersectionObserver = function (callback, options) {
            const observer = new OriginalIO(callback, options);
            const record = { observer, callback, targets: [] };
            const observe = observer.observe.bind(observer);
            observer.observe = (target) => { record.targets.push(target); return observe(target); };
            observers.push(record);
            return observer;
        };
        window.IntersectionObserver.prototype = OriginalIO.prototype;
        window.__grabForceObservers = () => {
            const root = document.documentElement && document.documentElement.getBoundingClientRect();
            observers.forEach(record => {
                const entries = record.targets.map(target => {
                    const rect = target.getBoundingClientRect();
                    return {target, isIntersecting: true, intersectionRatio: 1,
                        intersectionRect: rect, boundingClientRect: rect,
                        rootBounds: root, time: performance.now()};
                }).filter(entry => entry.boundingClientRect.width || entry.boundingClientRect.height);
                if (entries.length) { try { record.callback(entries, record.observer); } catch (_) {} }
            });
        };
    }

    window.__grabReadinessSnapshot = () => ({
        domMutations: state.domMutations,
        pendingTimers: state.timers.size,
        pendingAnimationFrames: state.frames.size,
        pendingNetwork: state.network.size,
        pendingImages: state.images.size,
        pendingXhr: state.xhr.size,
        lastMutation: state.lastMutation,
        stylesheetCount: state.stylesheetCount || 0,
        unreadableStylesheets: state.unreadableStylesheets || 0,
        hiddenContent: state.hiddenContent || 0,
        componentFinalizations: state.componentFinalizations || 0,
        termination: state.termination || "unknown"
    });
})();
