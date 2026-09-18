"use strict";
// Viewport override + IntersectionObserver + lazy-load tricks.
// Adapted from SingleFile's loadDeferredImagesStart.
// Shared by every backend.
// Classic script (no imports/exports) running inside a sync IIFE.
// The original used deprecated `__defineGetter__`/`__defineSetter__` calls.
// This port uses equivalent `Object.defineProperty` getters instead.
// Every install stays best-effort so a failure cannot break capture.
(() => {
    const defineGetter = (target, property, get) => {
        try {
            Object.defineProperty(target, property, { configurable: true, get });
        }
        catch {
            // Getter overrides are best-effort; a locked-down page object must not break capture.
        }
    };
    try {
        const scroller = document.scrollingElement ?? document.documentElement;
        const visibleHeight = scroller.clientHeight;
        const visibleWidth = scroller.clientWidth;
        const fullHeight = Math.max(scroller.scrollHeight - visibleHeight, visibleHeight);
        const fullWidth = Math.max(scroller.scrollWidth - visibleWidth, visibleWidth);
        // Save real viewport dimensions before installing getters.
        // Getters installed below would otherwise report the full scroll size.
        const realViewportHeight = window.innerHeight;
        const realViewportWidth = window.innerWidth;
        for (const element of document.querySelectorAll("[loading=lazy]")) {
            Reflect.set(element, "loading", "eager");
        }
        // Block cookies and storage during capture.
        // Tracking scripts must not interfere with page state.
        // Adapted from SingleFile's blockCookies / blockStorage.
        if (window._grabBlockStorage !== true) {
            window._grabBlockStorage = true;
            const thrower = () => {
                throw new DOMException("Blocked during capture", "SecurityError");
            };
            try {
                Object.defineProperty(document, "cookie", {
                    configurable: true,
                    enumerable: true,
                    get: thrower,
                    set: thrower,
                });
            }
            catch {
                // Storage blocking is best-effort; a locked-down document must not break capture.
            }
            try {
                Object.defineProperty(window, "localStorage", { configurable: true, get: thrower });
            }
            catch {
                // Storage blocking is best-effort; a locked-down window must not break capture.
            }
            try {
                Object.defineProperty(window, "sessionStorage", { configurable: true, get: thrower });
            }
            catch {
                // Storage blocking is best-effort; a locked-down window must not break capture.
            }
            try {
                if (window.indexedDB !== null && window.indexedDB !== undefined) {
                    window.indexedDB.open = () => {
                        throw new DOMException("Blocked during capture", "SecurityError");
                    };
                }
            }
            catch {
                // Storage blocking is best-effort; a locked-down window must not break capture.
            }
        }
        // Override viewport dimensions so JS sees the full scroll size.
        defineGetter(scroller, "clientHeight", () => fullHeight);
        defineGetter(scroller, "clientWidth", () => fullWidth);
        defineGetter(screen, "height", () => fullHeight);
        defineGetter(screen, "width", () => fullWidth);
        defineGetter(window, "innerHeight", () => fullHeight);
        defineGetter(window, "innerWidth", () => fullWidth);
        // Override getBoundingClientRect on the scrolling element so lazy-loaders see the full height.
        // A rect.top versus window.innerHeight check then passes on both sides.
        if (window._grabGBCR !== true) {
            window._grabGBCR = true;
            // oxlint-disable-next-line typescript/unbound-method -- captured once and always invoked with an explicit receiver below, so `this` stays bound
            const origGetBoundingClientRect = Element.prototype.getBoundingClientRect;
            Element.prototype.getBoundingClientRect = function getBoundingClientRect() {
                const rect = origGetBoundingClientRect.call(this);
                if (this === scroller) {
                    defineGetter(rect, "height", () => fullHeight);
                    defineGetter(rect, "bottom", () => fullHeight + rect.top);
                    defineGetter(rect, "width", () => fullWidth);
                    defineGetter(rect, "right", () => fullWidth + rect.left);
                }
                return rect;
            };
        }
        // Scale the page so the full scroll height fits into the physical viewport.
        // IntersectionObserver uses the visual viewport, not JS getters.
        // The browser's internal intersection check would otherwise keep using the real viewport.
        // Elements outside it would not count as intersecting.
        const ratio = Math.min(realViewportHeight / fullHeight, realViewportWidth / fullWidth);
        if (ratio < 1) {
            const origin = `${realViewportHeight / fullHeight < 1 ? "50%" : "0"} ${realViewportWidth / fullWidth < 1 ? "50%" : "0"} 0`;
            const rootStyle = document.documentElement.style;
            window.__grabTemporaryMutations ??= [];
            window.__grabTemporaryMutations.push({
                attributes: [
                    {
                        name: "data-grab-temporary",
                        value: document.documentElement.getAttribute("data-grab-temporary"),
                    },
                ],
                element: document.documentElement,
                properties: ["transform", "transform-origin", "min-height"].map((name) => ({
                    name,
                    priority: rootStyle.getPropertyPriority(name),
                    value: rootStyle.getPropertyValue(name),
                })),
            });
            document.documentElement.setAttribute("data-grab-temporary", "viewport");
            document.documentElement.style.setProperty("transform", `scale3d(${ratio}, ${ratio}, 1)`, "important");
            document.documentElement.style.setProperty("transform-origin", origin, "important");
            document.documentElement.style.setProperty("min-height", `${100 / ratio}vh`, "important");
        }
        // Wake up event-based lazy loaders.
        // Those listen for resize/scroll rather than using IntersectionObserver.
        window.dispatchEvent(new UIEvent("resize"));
        window.dispatchEvent(new UIEvent("scroll"));
        // Intercept new Image() so dynamically created images are tracked.
        // JS creating images via `new Image().src = "…" bypasses the preload DOM walk.
        // It also bypasses the browser's lazy-load mechanisms.
        // The wrapper must stay constructible with `new`, so it cannot be an arrow function.
        if (window._grabImage !== true) {
            window._grabImage = true;
            const RealImage = window.Image;
            const grabImage = function grabImage() {
                const real = new RealImage();
                const proxy = new RealImage();
                Object.defineProperty(proxy, "src", {
                    configurable: true,
                    get() {
                        return real.src;
                    },
                    set(url) {
                        real.src = url;
                        document.dispatchEvent(new CustomEvent("grab-new-image", { detail: real.src }));
                    },
                });
                Object.defineProperty(proxy, "srcset", {
                    configurable: true,
                    get() {
                        return real.srcset;
                    },
                    set(value) {
                        document.dispatchEvent(new CustomEvent("grab-new-image"));
                        real.srcset = value;
                    },
                });
                Object.defineProperty(proxy, "height", {
                    configurable: true,
                    get() {
                        return real.height;
                    },
                });
                Object.defineProperty(proxy, "width", {
                    configurable: true,
                    get() {
                        return real.width;
                    },
                });
                Object.defineProperty(proxy, "naturalHeight", {
                    configurable: true,
                    get() {
                        return real.naturalHeight;
                    },
                });
                Object.defineProperty(proxy, "naturalWidth", {
                    configurable: true,
                    get() {
                        return real.naturalWidth;
                    },
                });
                const decodeOrig = Reflect.get(real, "decode");
                if (typeof decodeOrig === "function") {
                    Object.defineProperty(proxy, "decode", {
                        configurable: true,
                        get() {
                            return () => Reflect.apply(decodeOrig, real, []);
                        },
                    });
                }
                const forwardLoad = (event) => {
                    document.dispatchEvent(new CustomEvent("grab-image-loaded", { detail: real.src }));
                    proxy.dispatchEvent(new Event(event.type, event));
                };
                // oxlint-disable-next-line unicorn/prefer-add-event-listener -- replacing onload preserves the original shim, which forwards the page handler exactly once
                real.onload = forwardLoad;
                // The DOM lib lacks these handler types on images.
                // The original assigned the same function to all three handlers.
                // Install them the same way via Reflect to preserve the expando the page may read.
                Reflect.set(real, "onerror", forwardLoad);
                Reflect.set(real, "onloadend", forwardLoad);
                return proxy;
            };
            Object.defineProperty(window, "Image", {
                configurable: true,
                value: grabImage,
                writable: true,
            });
            // The DOM lib declares Image without a prototype field, so copy it via Reflect.
            Reflect.set(grabImage, "prototype", Reflect.get(RealImage, "prototype"));
        }
        // Track constructed CSSStyleSheet text so adopted stylesheets in shadow roots stay capturable.
        // Covers replaceSync, replace, insertRule, and deleteRule modifications.
        if (window._grabCSSSheet !== true) {
            window._grabCSSSheet = true;
            const sheetText = new WeakMap();
            // oxlint-disable-next-line typescript/unbound-method -- captured once and always invoked with an explicit receiver below, so `this` stays bound
            const origReplaceSync = CSSStyleSheet.prototype.replaceSync;
            CSSStyleSheet.prototype.replaceSync = function replaceSync(...args) {
                const [text] = args;
                if (typeof text === "string") {
                    sheetText.set(this, text);
                }
                origReplaceSync.apply(this, args);
            };
            // oxlint-disable-next-line typescript/unbound-method -- captured once and always invoked with an explicit receiver below, so `this` stays bound
            const origReplace = CSSStyleSheet.prototype.replace;
            CSSStyleSheet.prototype.replace = async function replace(...args) {
                const [text] = args;
                if (typeof text === "string") {
                    sheetText.set(this, text);
                }
                const updated = await origReplace.apply(this, args);
                return updated;
            };
            // oxlint-disable-next-line typescript/unbound-method -- captured once and always invoked with an explicit receiver below, so `this` stays bound
            const origInsertRule = CSSStyleSheet.prototype.insertRule;
            CSSStyleSheet.prototype.insertRule = function insertRule(...args) {
                sheetText.delete(this);
                return origInsertRule.apply(this, args);
            };
            // oxlint-disable-next-line typescript/unbound-method -- captured once and always invoked with an explicit receiver below, so `this` stays bound
            const origDeleteRule = CSSStyleSheet.prototype.deleteRule;
            CSSStyleSheet.prototype.deleteRule = function deleteRule(...args) {
                sheetText.delete(this);
                origDeleteRule.apply(this, args);
            };
            window._grabSheetText = sheetText;
        }
        // Track FontFace constructor calls and font deletions.
        // The used-font set then reflects what the page rendered.
        if (window._grabFonts !== true) {
            window._grabFonts = true;
            if (typeof window.FontFace === "function") {
                const RealFontFace = window.FontFace;
                const grabFontFace = function grabFontFace(...args) {
                    const [family, source, descriptors] = args;
                    try {
                        const detail = { family, src: source };
                        if (descriptors) {
                            // Copy the known descriptor keys by name.
                            // Only these fields were tracked by the original.
                            const descriptorKeys = [
                                "ascentOverride",
                                "descentOverride",
                                "display",
                                "featureSettings",
                                "stretch",
                                "style",
                                "unicodeRange",
                                "weight",
                            ];
                            for (const key of descriptorKeys) {
                                const value = descriptors[key];
                                if (typeof value === "string" && value !== "") {
                                    detail[key] = value;
                                }
                            }
                        }
                        document.dispatchEvent(new CustomEvent("grab-new-font-face", { detail }));
                    }
                    catch {
                        // Descriptor inspection must not break font construction.
                    }
                    return new RealFontFace(...args);
                };
                Object.defineProperty(window, "FontFace", {
                    configurable: true,
                    value: grabFontFace,
                    writable: true,
                });
                window.FontFace.prototype = RealFontFace.prototype;
            }
            const origFontsDelete = document.fonts.delete.bind(document.fonts);
            document.fonts.delete = (font) => {
                document.dispatchEvent(new CustomEvent("grab-delete-font", { detail: font.family }));
                return origFontsDelete(font);
            };
            const origFontsClear = document.fonts.clear.bind(document.fonts);
            document.fonts.clear = () => {
                document.dispatchEvent(new CustomEvent("grab-clear-fonts"));
                origFontsClear();
            };
        }
        // Track CSS Houdini paint worklet registrations.
        // Worklet JS is rare but needed for correct rendering.
        // The DOM lib has no `CSS.paintWorklet`.
        // Reach the worklet via Reflect with explicit shape checks instead of typed access.
        if (window._grabWorklet !== true) {
            const css = Reflect.get(window, "CSS");
            const paintWorklet = typeof css === "object" && css !== null ? Reflect.get(css, "paintWorklet") : undefined;
            const origAddModule = typeof paintWorklet === "object" && paintWorklet !== null
                ? Reflect.get(paintWorklet, "addModule")
                : undefined;
            if (typeof paintWorklet === "object" &&
                paintWorklet !== null &&
                typeof origAddModule === "function") {
                window._grabWorklet = true;
                Object.defineProperty(paintWorklet, "addModule", {
                    configurable: true,
                    value(moduleURL, options) {
                        try {
                            const absolute = new URL(moduleURL, location.href).href;
                            document.dispatchEvent(new CustomEvent("grab-new-worklet", {
                                detail: { moduleURL: absolute, options },
                            }));
                        }
                        catch {
                            // URL resolution must not break worklet registration.
                        }
                        return Reflect.apply(origAddModule, paintWorklet, [moduleURL, options]);
                    },
                    writable: true,
                });
            }
        }
        // Intercept IntersectionObserver to track observed targets.
        // Synthetically fire all callbacks with isIntersecting true.
        // A retry loop (up to 10 iterations, 300ms apart) handles chained lazy-loaders.
        // Loading A can create B with its own IntersectionObserver, as in SingleFile's loadDeferredImages.
        // The wrapper must stay constructible with `new`, so it cannot be an arrow function.
        if (window._grabIO !== true) {
            window._grabIO = true;
            const entries = [];
            const RealObserver = window.IntersectionObserver;
            if (typeof RealObserver === "function") {
                const grabObserver = function grabObserver(callback, options) {
                    const observer = new RealObserver(callback, options);
                    const record = { callback, observer, targets: [] };
                    const origObserve = observer.observe.bind(observer);
                    observer.observe = (target) => {
                        record.targets.push(target);
                        origObserve(target);
                    };
                    entries.push(record);
                    return observer;
                };
                Object.defineProperty(window, "IntersectionObserver", {
                    configurable: true,
                    value: grabObserver,
                    writable: true,
                });
                window.IntersectionObserver.prototype = RealObserver.prototype;
                let iteration = 0;
                const MAX_ITERATIONS = 10;
                const RETRY_MS = 300;
                const INITIAL_MS = 100;
                const fireLoop = () => {
                    const previousCount = entries.length;
                    const rootRect = scroller.getBoundingClientRect();
                    for (const record of entries) {
                        if (record.targets.length === 0) {
                            continue;
                        }
                        const params = record.targets
                            .map((target) => {
                            const rect = target.getBoundingClientRect();
                            return {
                                boundingClientRect: rect,
                                intersectionRatio: 1,
                                intersectionRect: rect,
                                isIntersecting: true,
                                rootBounds: rootRect,
                                target,
                                time: 0,
                            };
                        })
                            .filter((param) => param.boundingClientRect.width && param.boundingClientRect.height);
                        if (params.length > 0) {
                            try {
                                record.callback(params, record.observer);
                            }
                            catch {
                                // A throwing page callback must not stop the retry loop.
                            }
                        }
                    }
                    window.dispatchEvent(new UIEvent("resize"));
                    window.dispatchEvent(new UIEvent("scroll"));
                    iteration += 1;
                    if (iteration >= MAX_ITERATIONS) {
                        return;
                    }
                    // Always retry at least twice to handle a simple chain.
                    // Retry further only while new observers keep appearing.
                    if (iteration < 2 || entries.length > previousCount) {
                        window.setTimeout(fireLoop, RETRY_MS);
                    }
                };
                window.setTimeout(fireLoop, INITIAL_MS);
            }
        }
        // Re-install viewport overrides if the DOM is replaced by SPA navigation.
        // Constructor shim guards (_grabIO etc.) live on `window` and survive DOM replacement.
        // Getter overrides need re-application for the new scrolling element.
        new MutationObserver(() => {
            const nextScroller = document.scrollingElement ?? document.documentElement;
            const nextVisibleHeight = nextScroller.clientHeight;
            const nextVisibleWidth = nextScroller.clientWidth;
            const nextFullHeight = Math.max(nextScroller.scrollHeight - nextVisibleHeight, nextVisibleHeight);
            const nextFullWidth = Math.max(nextScroller.scrollWidth - nextVisibleWidth, nextVisibleWidth);
            defineGetter(nextScroller, "clientHeight", () => nextFullHeight);
            defineGetter(nextScroller, "clientWidth", () => nextFullWidth);
            defineGetter(screen, "height", () => nextFullHeight);
            defineGetter(screen, "width", () => nextFullWidth);
            defineGetter(window, "innerHeight", () => nextFullHeight);
            defineGetter(window, "innerWidth", () => nextFullWidth);
        }).observe(document, { childList: true });
    }
    catch {
        // Every override above is best-effort; a hostile page must not break capture setup.
    }
})();
