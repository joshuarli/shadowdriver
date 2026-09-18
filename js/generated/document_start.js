"use strict";
(() => {
    if (window.__grabDocumentStart === true) {
        return;
    }
    window.__grabDocumentStart = true;
    const state = {
        activityDeadlineMs: 0,
        activityQuietPolls: 0,
        customElements: new Set(),
        domMutations: 0,
        elementClassifications: { content: 0, controls: 0, decorative: 0, loading: 0, overlays: 0 },
        eventSources: new Set(),
        fonts: new Set(),
        frames: new Set(),
        hiddenContentBounds: [],
        hiddenContentSamples: [],
        idleCallbacks: new Set(),
        images: new Set(),
        intervals: new Set(),
        lastMutation: performance.now(),
        layoutShifts: 0,
        lazyObservers: 0,
        lazyStrategies: [],
        microtasks: 0,
        network: new Set(),
        policyChanges: [],
        stableFrames: 0,
        stylesheetDetails: [],
        stylesheetOrder: [],
        stylesheetUrls: new Set(),
        timers: new Set(),
        videos: new Set(),
        webSockets: new Set(),
        xhr: new Set(),
    };
    window.__grabReadinessState = state;
    // Layout-shift entries complement the lightweight geometry sampling.
    // Shifts that occur between samples would otherwise be missed.
    try {
        if (typeof window.PerformanceObserver === "function") {
            const layoutObserver = new PerformanceObserver((list) => {
                for (const entry of list.getEntries()) {
                    const hadRecentInput = Reflect.get(entry, "hadRecentInput");
                    if (hadRecentInput !== true) {
                        state.layoutShifts += 1;
                    }
                }
            });
            layoutObserver.observe({ buffered: true, type: "layout-shift" });
        }
    }
    catch {
        // Layout-shift telemetry is best-effort; older builds may reject the entry type.
    }
    // oxlint-disable-next-line eslint/id-length -- single-letter type parameter follows the generic-helper convention
    const remember = (set, value) => {
        set.add(value);
        return value;
    };
    // oxlint-disable-next-line eslint/id-length -- single-letter type parameter follows the generic-helper convention
    const forget = (set, value) => set.delete(value);
    const closedRoots = window.__grabClosedShadowRoots ?? [];
    window.__grabClosedShadowRoots = closedRoots;
    try {
        // oxlint-disable-next-line typescript/unbound-method -- capture is intentional; the wrapper forwards the receiver with .call
        const originalAttachShadow = Element.prototype.attachShadow;
        if (typeof originalAttachShadow === "function" &&
            window.__grabOriginalAttachShadow === undefined) {
            window.__grabOriginalAttachShadow = originalAttachShadow;
            Object.defineProperty(Element.prototype, "attachShadow", {
                configurable: true,
                value(init) {
                    const root = originalAttachShadow.call(this, init);
                    if (init !== undefined && init.mode === "closed") {
                        closedRoots.push({ host: this, root });
                    }
                    return root;
                },
                writable: true,
            });
        }
    }
    catch {
        // A locked-down Element prototype must not break page setup.
    }
    const observeCustomElement = (element) => {
        if (element === null || element === undefined || window.customElements === undefined) {
            return;
        }
        const name = element.localName;
        if (!name.includes("-")) {
            return;
        }
        if (state.customElements.has(name)) {
            return;
        }
        state.customElements.add(name);
        void window.customElements
            .whenDefined(name)
            .catch(() => {
            // Unregistered names never resolve; the pending entry is dropped below.
        })
            .finally(() => {
            state.customElements.delete(name);
        });
    };
    const observeImage = (image) => {
        if (!(image instanceof HTMLImageElement) || image.complete) {
            return;
        }
        const token = {};
        remember(state.images, token);
        const finish = () => {
            forget(state.images, token);
        };
        image.addEventListener("load", finish, { once: true });
        image.addEventListener("error", finish, { once: true });
    };
    const observeVideo = (video) => {
        if (!(video instanceof HTMLVideoElement) || video.readyState >= 1) {
            return;
        }
        const token = {};
        remember(state.videos, token);
        const finish = () => {
            forget(state.videos, token);
        };
        video.addEventListener("loadedmetadata", finish, { once: true });
        video.addEventListener("error", finish, { once: true });
        video.addEventListener("emptied", finish, { once: true });
    };
    const observeNode = (node) => {
        if (!(node instanceof Element)) {
            return;
        }
        observeCustomElement(node);
        if (node instanceof HTMLImageElement) {
            observeImage(node);
        }
        if (node instanceof HTMLVideoElement) {
            observeVideo(node);
        }
        for (const image of node.querySelectorAll("img")) {
            observeImage(image);
        }
        for (const video of node.querySelectorAll("video")) {
            observeVideo(video);
        }
        for (const child of node.querySelectorAll("*")) {
            observeCustomElement(child);
        }
    };
    const rememberStylesheets = (nodes) => {
        for (const node of nodes) {
            if (node instanceof HTMLLinkElement && node.matches('link[rel~="stylesheet"][href]')) {
                const href = node.href === "" ? (node.getAttribute("href") ?? "") : node.href;
                state.stylesheetUrls.add(href);
            }
            if (node instanceof Element) {
                rememberStylesheets([...node.querySelectorAll('link[rel~="stylesheet"][href]')]);
            }
        }
    };
    const OriginalMutationObserver = window.MutationObserver;
    const PatchedMutationObserver = function PatchedMutationObserver(callback) {
        const wrapped = (records, observer) => {
            state.domMutations += records.length || 1;
            state.lastMutation = performance.now();
            for (const record of records) {
                const nodes = [...record.addedNodes];
                rememberStylesheets(nodes);
                for (const node of nodes) {
                    observeNode(node);
                }
            }
            callback(records, observer);
        };
        return new OriginalMutationObserver(wrapped);
    };
    Object.defineProperty(window, "MutationObserver", {
        configurable: true,
        value: PatchedMutationObserver,
        writable: true,
    });
    window.MutationObserver.prototype = OriginalMutationObserver.prototype;
    new OriginalMutationObserver((records) => {
        for (const record of records) {
            const nodes = [...record.addedNodes];
            rememberStylesheets(nodes);
            for (const node of nodes) {
                observeNode(node);
            }
        }
    }).observe(document, { childList: true, subtree: true });
    if (document.images !== undefined) {
        for (const image of document.images) {
            observeImage(image);
        }
    }
    if (typeof document.querySelectorAll === "function") {
        for (const video of document.querySelectorAll("video")) {
            observeVideo(video);
        }
    }
    if (document.fonts !== undefined) {
        let fontToken = undefined;
        const finishFonts = () => {
            if (fontToken !== undefined) {
                forget(state.fonts, fontToken);
            }
            fontToken = undefined;
        };
        document.fonts.addEventListener("loading", () => {
            fontToken ??= remember(state.fonts, {});
        });
        document.fonts.addEventListener("loadingdone", finishFonts);
        document.fonts.addEventListener("loadingerror", finishFonts);
        if (document.fonts.status === "loading") {
            fontToken = remember(state.fonts, {});
        }
    }
    const originalSetTimeout = window.setTimeout;
    const originalClearTimeout = window.clearTimeout;
    Object.defineProperty(window, "setTimeout", {
        configurable: true,
        value(callback, delay, ...args) {
            let timerId = 0;
            const wrapped = (...callbackArgs) => {
                forget(state.timers, timerId);
                if (typeof callback === "function") {
                    Reflect.apply(callback, undefined, callbackArgs);
                }
                else {
                    // oxlint-disable-next-line eslint/no-new-func, typescript/no-implied-eval -- must preserve legacy string timer callbacks that compile source text
                    Reflect.apply(new Function(callback), undefined, callbackArgs);
                }
            };
            timerId = originalSetTimeout(wrapped, delay, ...args);
            return remember(state.timers, timerId);
        },
        writable: true,
    });
    Object.defineProperty(window, "clearTimeout", {
        configurable: true,
        value(timerId) {
            forget(state.timers, timerId);
            originalClearTimeout(timerId);
        },
        writable: true,
    });
    const originalSetInterval = window.setInterval;
    const originalClearInterval = window.clearInterval;
    Object.defineProperty(window, "setInterval", {
        configurable: true,
        value(callback, delay, ...args) {
            const intervalId = originalSetInterval(callback, delay, ...args);
            return remember(state.intervals, intervalId);
        },
        writable: true,
    });
    Object.defineProperty(window, "clearInterval", {
        configurable: true,
        value(intervalId) {
            forget(state.intervals, intervalId);
            originalClearInterval(intervalId);
        },
        writable: true,
    });
    const originalIdleCallback = window.requestIdleCallback;
    const originalCancelIdleCallback = window.cancelIdleCallback;
    if (typeof originalIdleCallback === "function" &&
        typeof originalCancelIdleCallback === "function") {
        Object.defineProperty(window, "requestIdleCallback", {
            configurable: true,
            value(callback, options) {
                let idleId = 0;
                idleId = originalIdleCallback((deadline) => {
                    forget(state.idleCallbacks, idleId);
                    callback(deadline);
                }, options);
                return remember(state.idleCallbacks, idleId);
            },
            writable: true,
        });
        Object.defineProperty(window, "cancelIdleCallback", {
            configurable: true,
            value(handle) {
                forget(state.idleCallbacks, handle);
                originalCancelIdleCallback(handle);
            },
            writable: true,
        });
    }
    const originalRaf = window.requestAnimationFrame;
    const originalCancelRaf = window.cancelAnimationFrame;
    if (typeof originalRaf === "function" && typeof originalCancelRaf === "function") {
        Object.defineProperty(window, "requestAnimationFrame", {
            configurable: true,
            value(callback) {
                let frameId = 0;
                frameId = originalRaf((time) => {
                    forget(state.frames, frameId);
                    callback(time);
                });
                return remember(state.frames, frameId);
            },
            writable: true,
        });
        Object.defineProperty(window, "cancelAnimationFrame", {
            configurable: true,
            value(frameId) {
                forget(state.frames, frameId);
                originalCancelRaf(frameId);
            },
            writable: true,
        });
    }
    const originalFetch = window.fetch;
    if (typeof originalFetch === "function") {
        Object.defineProperty(window, "fetch", {
            configurable: true,
            value(...args) {
                const token = {};
                remember(state.network, token);
                try {
                    return Promise.resolve(originalFetch.apply(this, args)).finally(() => {
                        forget(state.network, token);
                    });
                }
                catch (error) {
                    forget(state.network, token);
                    throw error;
                }
            },
            writable: true,
        });
    }
    const OriginalXHR = window.XMLHttpRequest;
    if (typeof OriginalXHR === "function") {
        const PatchedXHR = function PatchedXHR() {
            const xhr = new OriginalXHR();
            let token = undefined;
            const finish = () => {
                if (token !== undefined) {
                    forget(state.xhr, token);
                }
            };
            xhr.addEventListener("loadend", finish);
            // oxlint-disable-next-line typescript/unbound-method -- capture is intentional; the wrappers forward the instance with .call
            const originalOpen = XMLHttpRequest.prototype.open;
            // oxlint-disable-next-line typescript/unbound-method -- capture is intentional; the wrappers forward the instance with .call
            const originalSend = XMLHttpRequest.prototype.send;
            xhr.open = (method, url, isAsync, username, password) => {
                originalOpen.call(xhr, method, url, isAsync ?? true, username ?? null, password ?? null);
            };
            xhr.send = (body) => {
                token = {};
                remember(state.xhr, token);
                originalSend.call(xhr, body);
            };
            return xhr;
        };
        Object.defineProperty(window, "XMLHttpRequest", {
            configurable: true,
            value: PatchedXHR,
            writable: true,
        });
        window.XMLHttpRequest.prototype = OriginalXHR.prototype;
    }
    const OriginalWebSocket = window.WebSocket;
    if (typeof OriginalWebSocket === "function") {
        const PatchedWebSocket = new Proxy(OriginalWebSocket, {
            construct(target, args, newTarget) {
                // oxlint-disable-next-line typescript/no-unsafe-assignment -- Proxy construct trap: Reflect.construct returns any by lib typing, but target is the original constructor so the result is the patched instance
                const socket = Reflect.construct(target, args, newTarget);
                remember(state.webSockets, socket);
                socket.addEventListener("close", () => {
                    forget(state.webSockets, socket);
                }, { once: true });
                return socket;
            },
        });
        Object.defineProperty(window, "WebSocket", {
            configurable: true,
            value: PatchedWebSocket,
            writable: true,
        });
    }
    const OriginalEventSource = window.EventSource;
    if (typeof OriginalEventSource === "function") {
        const PatchedEventSource = new Proxy(OriginalEventSource, {
            construct(target, args, newTarget) {
                // oxlint-disable-next-line typescript/no-unsafe-assignment -- Proxy construct trap: Reflect.construct returns any by lib typing, but target is the original constructor so the result is the patched instance
                const source = Reflect.construct(target, args, newTarget);
                remember(state.eventSources, source);
                const originalClose = source.close.bind(source);
                source.close = () => {
                    forget(state.eventSources, source);
                    originalClose();
                };
                return source;
            },
        });
        Object.defineProperty(window, "EventSource", {
            configurable: true,
            value: PatchedEventSource,
            writable: true,
        });
    }
    if (typeof HTMLImageElement.prototype.decode === "function") {
        // oxlint-disable-next-line typescript/unbound-method -- capture is intentional; the wrapper forwards the receiver with .call
        const originalDecode = HTMLImageElement.prototype.decode;
        Object.defineProperty(HTMLImageElement.prototype, "decode", {
            configurable: true,
            value() {
                const token = {};
                remember(state.images, token);
                return originalDecode
                    .call(this)
                    .catch(() => {
                    // Decode failures surface to the caller; only release the token here.
                })
                    .finally(() => {
                    forget(state.images, token);
                });
            },
            writable: true,
        });
    }
    const originalQueueMicrotask = window.queueMicrotask;
    if (typeof originalQueueMicrotask === "function") {
        Object.defineProperty(window, "queueMicrotask", {
            configurable: true,
            value(callback) {
                state.microtasks += 1;
                originalQueueMicrotask(() => {
                    try {
                        callback();
                    }
                    finally {
                        state.microtasks = Math.max(0, state.microtasks - 1);
                    }
                });
            },
            writable: true,
        });
    }
    const OriginalIntersectionObserver = window.IntersectionObserver;
    if (typeof OriginalIntersectionObserver === "function") {
        const observerRecords = [];
        const PatchedIntersectionObserver = function PatchedIntersectionObserver(callback, options) {
            const observer = new OriginalIntersectionObserver(callback, options);
            const record = { callback, observer, targets: [] };
            const originalObserve = observer.observe.bind(observer);
            observer.observe = (target) => {
                record.targets.push(target);
                originalObserve(target);
            };
            observerRecords.push(record);
            state.lazyObservers = observerRecords.length;
            return observer;
        };
        Object.defineProperty(window, "IntersectionObserver", {
            configurable: true,
            value: PatchedIntersectionObserver,
            writable: true,
        });
        window.IntersectionObserver.prototype = OriginalIntersectionObserver.prototype;
        window.__grabForceObservers = () => {
            const rootBounds = document.documentElement?.getBoundingClientRect() ?? null;
            for (const record of observerRecords) {
                const entries = [];
                for (const target of record.targets) {
                    const rect = target.getBoundingClientRect();
                    if (rect.width !== 0 || rect.height !== 0) {
                        entries.push({
                            boundingClientRect: rect,
                            intersectionRatio: 1,
                            intersectionRect: rect,
                            isIntersecting: true,
                            rootBounds,
                            target,
                            time: performance.now(),
                        });
                    }
                }
                if (entries.length > 0) {
                    try {
                        record.callback(entries, record.observer);
                    }
                    catch {
                        // A throwing page callback must not break forced observation.
                    }
                }
            }
        };
    }
    window.__grabReadinessSnapshot = () => ({
        activityDeadlineMs: state.activityDeadlineMs,
        activityQuietPolls: state.activityQuietPolls,
        cdpActiveRequests: state.cdpActiveRequests ?? 0,
        cdpOpenStreams: state.cdpOpenStreams ?? 0,
        cdpRequestTypes: state.cdpRequestTypes ?? [],
        cdpSeenRequests: state.cdpSeenRequests ?? 0,
        componentFinalizations: state.componentFinalizations ?? 0,
        contentElements: state.elementClassifications.content,
        controlElements: state.elementClassifications.controls,
        decorativeElements: state.elementClassifications.decorative,
        detachedTargetCount: state.detachedTargetCount ?? 0,
        domMutations: state.domMutations,
        extensionTargetCount: state.extensionTargetCount ?? 0,
        frameTargetCount: state.frameTargetCount ?? 0,
        hiddenContent: state.hiddenContent ?? 0,
        hiddenContentBounds: state.hiddenContentBounds,
        hiddenContentSamples: state.hiddenContentSamples,
        lastMutation: state.lastMutation,
        layoutShifts: state.layoutShifts,
        lazyStrategies: state.lazyStrategies,
        loadingElements: state.elementClassifications.loading,
        navigationCount: state.navigationCount ?? 0,
        networkCanceledRequests: state.networkCanceledRequests ?? 0,
        networkCompletedRequests: state.networkCompletedRequests ?? 0,
        networkFailedRequests: state.networkFailedRequests ?? 0,
        networkRedirects: state.networkRedirects ?? 0,
        outstandingLazyObservers: state.lazyObservers,
        overlayElements: state.elementClassifications.overlays,
        pendingAnimationFrames: state.frames.size,
        pendingCustomElements: state.customElements.size,
        pendingEventSources: state.eventSources.size,
        pendingFonts: state.fonts.size,
        pendingIdleCallbacks: state.idleCallbacks.size,
        pendingImages: state.images.size,
        pendingIntervals: state.intervals.size,
        pendingMicrotasks: state.microtasks,
        pendingNetwork: state.network.size,
        pendingTimers: state.timers.size,
        pendingVideos: state.videos.size,
        pendingWebSockets: state.webSockets.size,
        pendingXhr: state.xhr.size,
        policyChanges: state.policyChanges,
        serviceWorkerTargetCount: state.serviceWorkerTargetCount ?? 0,
        stableFrames: state.stableFrames,
        stylesheetCount: state.stylesheetCount ?? 0,
        stylesheetDetails: state.stylesheetDetails,
        stylesheetOrder: state.stylesheetOrder,
        targetCount: state.targetCount ?? 0,
        termination: state.termination ?? "unknown",
        terminationReason: state.terminationReason ?? "unknown",
        unreadableStylesheets: state.unreadableStylesheets ?? 0,
        workerTargetCount: state.workerTargetCount ?? 0,
    });
})();
