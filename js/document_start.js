(() => {
    if (window.__grabDocumentStart) return;
    window.__grabDocumentStart = true;
    const state = window.__grabReadinessState = {
        domMutations: 0, timers: new Set(), intervals: new Set(), idleCallbacks: new Set(),
        frames: new Set(), network: new Set(), images: new Set(), videos: new Set(), xhr: new Set(),
        webSockets: new Set(), eventSources: new Set(), customElements: new Set(),
        fonts: new Set(), microtasks: 0, stylesheetUrls: new Set(), stylesheetOrder: [],
        stylesheetDetails: [],
        lazyStrategies: [],
        policyChanges: [],
        lazyObservers: 0,
        elementClassifications: {content: 0, controls: 0, overlays: 0, loading: 0, decorative: 0},
        hiddenContentSamples: [], hiddenContentBounds: [], activityQuietPolls: 0, activityDeadlineMs: 0,
        stableFrames: 0, layoutShifts: 0,
        lastMutation: performance.now()
    };
    // Layout-shift entries complement the lightweight geometry sampling in
    // final_readiness.js, which can miss shifts that occur between samples.
    try {
        if (window.PerformanceObserver) {
            const observer = new PerformanceObserver(list => {
                list.getEntries().forEach(entry => {
                    if (!entry.hadRecentInput) state.layoutShifts++;
                });
            });
            observer.observe({type: 'layout-shift', buffered: true});
        }
    } catch (_) {}
    const remember = (set, value) => { set.add(value); return value; };
    const forget = (set, value) => set.delete(value);
    window.__grabClosedShadowRoots = window.__grabClosedShadowRoots || [];
    try {
        const OriginalAttachShadow = Element.prototype.attachShadow;
        if (OriginalAttachShadow && !window.__grabOriginalAttachShadow) {
            window.__grabOriginalAttachShadow = OriginalAttachShadow;
            Object.defineProperty(Element.prototype, 'attachShadow', {
                configurable: true,
                writable: true,
                value: function (init) {
                const root = OriginalAttachShadow.call(this, init);
                if (init && init.mode === 'closed') {
                    window.__grabClosedShadowRoots.push({host: this, root});
                }
                return root;
                }
            });
        }
    } catch (_) {}
    const observeCustomElement = (element) => {
        if (!window.customElements || !element || !element.localName || !element.localName.includes('-')) return;
        const name = element.localName;
        if (state.customElements.has(name)) return;
        state.customElements.add(name);
        window.customElements.whenDefined(name).catch(() => {}).finally(() => state.customElements.delete(name));
    };
    const observeImage = (image) => {
        if (!image || image.tagName !== 'IMG' || image.complete) return;
        const token = {};
        remember(state.images, token);
        const finish = () => forget(state.images, token);
        image.addEventListener('load', finish, {once: true});
        image.addEventListener('error', finish, {once: true});
    };
    const observeVideo = (video) => {
        if (!video || video.tagName !== 'VIDEO' || video.readyState >= 1) return;
        const token = {};
        remember(state.videos, token);
        const finish = () => forget(state.videos, token);
        video.addEventListener('loadedmetadata', finish, {once: true});
        video.addEventListener('error', finish, {once: true});
        video.addEventListener('emptied', finish, {once: true});
    };
    const observeNode = (node) => {
        if (!node || node.nodeType !== Node.ELEMENT_NODE) return;
        observeCustomElement(node);
        if (node.matches && node.matches('img')) observeImage(node);
        if (node.matches && node.matches('video')) observeVideo(node);
        if (node.querySelectorAll) {
            Array.from(node.querySelectorAll('img')).forEach(observeImage);
            Array.from(node.querySelectorAll('video')).forEach(observeVideo);
            Array.from(node.querySelectorAll('*')).forEach(observeCustomElement);
        }
    };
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
            records.forEach(record => {
                const nodes = Array.from(record.addedNodes || []);
                rememberStylesheets(nodes);
                nodes.forEach(observeNode);
            });
            callback(records, observer);
        });
    };
    window.MutationObserver.prototype = OriginalMutationObserver.prototype;
    new OriginalMutationObserver(records => {
        records.forEach(record => {
            const nodes = Array.from(record.addedNodes || []);
            rememberStylesheets(nodes);
            nodes.forEach(observeNode);
        });
    }).observe(document, {childList: true, subtree: true});

    if (document.images) Array.from(document.images).forEach(observeImage);
    if (document.querySelectorAll) Array.from(document.querySelectorAll('video')).forEach(observeVideo);
    if (document.fonts) {
        let fontToken;
        const finishFonts = () => {
            if (fontToken) forget(state.fonts, fontToken);
            fontToken = undefined;
        };
        document.fonts.addEventListener('loading', () => {
            if (!fontToken) fontToken = remember(state.fonts, {});
        });
        document.fonts.addEventListener('loadingdone', finishFonts);
        document.fonts.addEventListener('loadingerror', finishFonts);
        if (document.fonts.status === 'loading') fontToken = remember(state.fonts, {});
    }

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

    const originalInterval = window.setInterval;
    const originalClearInterval = window.clearInterval;
    window.setInterval = function (callback, delay, ...args) {
        const id = originalInterval(callback, delay, ...args);
        return remember(state.intervals, id);
    };
    window.clearInterval = function (id) { forget(state.intervals, id); return originalClearInterval(id); };

    if (window.requestIdleCallback) {
        const originalIdle = window.requestIdleCallback;
        const originalCancelIdle = window.cancelIdleCallback;
        window.requestIdleCallback = function (callback, options) {
            let id;
            id = originalIdle((deadline) => {
                forget(state.idleCallbacks, id);
                callback(deadline);
            }, options);
            return remember(state.idleCallbacks, id);
        };
        window.cancelIdleCallback = function (id) {
            forget(state.idleCallbacks, id);
            return originalCancelIdle(id);
        };
    }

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
            try {
                return Promise.resolve(originalFetch.apply(this, args))
                    .finally(() => forget(state.network, token));
            } catch (error) {
                forget(state.network, token);
                throw error;
            }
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

    const OriginalWebSocket = window.WebSocket;
    if (OriginalWebSocket) {
        window.WebSocket = new Proxy(OriginalWebSocket, {
            construct(target, args, newTarget) {
                const socket = Reflect.construct(target, args, newTarget);
                remember(state.webSockets, socket);
                socket.addEventListener('close', () => forget(state.webSockets, socket), {once: true});
                return socket;
            }
        });
    }

    const OriginalEventSource = window.EventSource;
    if (OriginalEventSource) {
        window.EventSource = new Proxy(OriginalEventSource, {
            construct(target, args, newTarget) {
                const source = Reflect.construct(target, args, newTarget);
                remember(state.eventSources, source);
                const originalClose = source.close;
                source.close = function (...closeArgs) {
                    forget(state.eventSources, source);
                    return originalClose.apply(this, closeArgs);
                };
                return source;
            }
        });
    }

    if (window.HTMLImageElement && HTMLImageElement.prototype.decode) {
        const originalDecode = HTMLImageElement.prototype.decode;
        HTMLImageElement.prototype.decode = function (...args) {
            const token = {};
            remember(state.images, token);
            return Promise.resolve(originalDecode.apply(this, args))
                .catch(() => {})
                .finally(() => forget(state.images, token));
        };
    }

    if (window.queueMicrotask) {
        const originalQueueMicrotask = window.queueMicrotask;
        window.queueMicrotask = function (callback) {
            state.microtasks++;
            return originalQueueMicrotask(() => {
                try { return callback(); }
                finally { state.microtasks = Math.max(0, state.microtasks - 1); }
            });
        };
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
            state.lazyObservers = observers.length;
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
        lastMutation: state.lastMutation || 0,
        pendingTimers: state.timers.size,
        pendingIntervals: state.intervals.size,
        pendingIdleCallbacks: state.idleCallbacks.size,
        pendingAnimationFrames: state.frames.size,
        pendingNetwork: state.network.size,
        pendingImages: state.images.size,
        pendingVideos: state.videos.size,
        pendingXhr: state.xhr.size,
        pendingWebSockets: state.webSockets.size,
        pendingEventSources: state.eventSources.size,
        pendingCustomElements: state.customElements.size,
        pendingFonts: state.fonts.size,
        pendingMicrotasks: state.microtasks,
        cdpActiveRequests: state.cdpActiveRequests || 0,
        cdpOpenStreams: state.cdpOpenStreams || 0,
        cdpSeenRequests: state.cdpSeenRequests || 0,
        cdpRequestTypes: state.cdpRequestTypes || [],
        lazyStrategies: state.lazyStrategies || [],
        outstandingLazyObservers: state.lazyObservers || 0,
        policyChanges: state.policyChanges || [],
        contentElements: state.elementClassifications?.content || 0,
        controlElements: state.elementClassifications?.controls || 0,
        overlayElements: state.elementClassifications?.overlays || 0,
        loadingElements: state.elementClassifications?.loading || 0,
        decorativeElements: state.elementClassifications?.decorative || 0,
        networkCompletedRequests: state.networkCompletedRequests || 0,
        networkFailedRequests: state.networkFailedRequests || 0,
        networkCanceledRequests: state.networkCanceledRequests || 0,
        networkRedirects: state.networkRedirects || 0,
        navigationCount: state.navigationCount || 0,
        targetCount: state.targetCount || 0,
        frameTargetCount: state.frameTargetCount || 0,
        workerTargetCount: state.workerTargetCount || 0,
        serviceWorkerTargetCount: state.serviceWorkerTargetCount || 0,
        extensionTargetCount: state.extensionTargetCount || 0,
        detachedTargetCount: state.detachedTargetCount || 0,
        lastMutation: state.lastMutation,
        stylesheetCount: state.stylesheetCount || 0,
        stylesheetOrder: state.stylesheetOrder || [],
        stylesheetDetails: state.stylesheetDetails || [],
        unreadableStylesheets: state.unreadableStylesheets || 0,
        hiddenContent: state.hiddenContent || 0,
        hiddenContentSamples: state.hiddenContentSamples || [],
        hiddenContentBounds: state.hiddenContentBounds || [],
        componentFinalizations: state.componentFinalizations || 0,
        activityQuietPolls: state.activityQuietPolls || 0,
        activityDeadlineMs: state.activityDeadlineMs || 0,
        stableFrames: state.stableFrames || 0,
        layoutShifts: state.layoutShifts || 0,
        termination: state.termination || "unknown",
        terminationReason: state.terminationReason || "unknown"
    });
})();
