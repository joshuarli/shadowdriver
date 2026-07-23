// Viewport override + IntersectionObserver + lazy-load tricks.
// Adapted from SingleFile's loadDeferredImagesStart.
// Shared across Chromium and Firefox backends.
(() => {
    try {
        const se = document.scrollingElement || document.documentElement;
        const ch = se.clientHeight, cw = se.clientWidth;
        const sh = Math.max(se.scrollHeight - ch, ch);
        const sw = Math.max(se.scrollWidth - cw, cw);

        // Save real viewport dimensions before installing getters (they
        // will be overridden next, so innerHeight/innerWidth would return
        // the full scroll size if read after).
        const realVH = window.innerHeight;
        const realVW = window.innerWidth;

        document.querySelectorAll("[loading=lazy]").forEach(el => {
            el.loading = "eager";
        });

        // Block cookies and storage during capture to prevent tracking
        // scripts from interfering with page state. Adapted from
        // SingleFile's blockCookies / blockStorage.
        if (!window._grabBlockStorage) {
            window._grabBlockStorage = true;
            const thrower = () => { throw new DOMException("Blocked during capture", "SecurityError"); };
            try {
                Object.defineProperty(document, "cookie", {
                    get: thrower, set: thrower,
                    configurable: true, enumerable: true,
                });
            } catch (_) {}
            try { Object.defineProperty(window, "localStorage", { get: thrower, configurable: true }); } catch (_) {}
            try { Object.defineProperty(window, "sessionStorage", { get: thrower, configurable: true }); } catch (_) {}
            try {
                if (window.indexedDB) {
                    window.indexedDB.open = function () { throw new DOMException("Blocked during capture", "SecurityError"); };
                }
            } catch (_) {}
        }

        // Override viewport dimensions so JS sees the full scroll size.
        se.__defineGetter__("clientHeight", () => sh);
        se.__defineGetter__("clientWidth", () => sw);
        screen.__defineGetter__("height", () => sh);
        screen.__defineGetter__("width", () => sw);
        window.__defineGetter__("innerHeight", () => sh);
        window.__defineGetter__("innerWidth", () => sw);

        // Override getBoundingClientRect on the scrolling element so
        // lazy-loaders that check `el.getBoundingClientRect().top <
        // window.innerHeight` see the full height on both sides.
        if (!window._grabGBCR) {
            window._grabGBCR = true;
            const OrigGBCR = Element.prototype.getBoundingClientRect;
            Element.prototype.getBoundingClientRect = function () {
                const r = OrigGBCR.call(this);
                if (this === se) {
                    r.__defineGetter__("height", () => sh);
                    r.__defineGetter__("bottom", () => sh + r.top);
                    r.__defineGetter__("width", () => sw);
                    r.__defineGetter__("right", () => sw + r.left);
                }
                return r;
            };
        }

        // Scale the page so the full scroll height fits into the
        // physical viewport. IntersectionObserver uses the visual
        // viewport, not JS getters — without this transform, the
        // browser's internal intersection check still uses the real
        // (small) viewport and may not see elements as intersecting.
        const ratio = Math.min(realVH / sh, realVW / sw);
        if (ratio < 1) {
            const ox = (realVH / sh < 1 ? "50%" : "0") + " " + (realVW / sw < 1 ? "50%" : "0") + " 0";
            const rootStyle = document.documentElement.style;
            window.__grabTemporaryMutations = window.__grabTemporaryMutations || [];
            window.__grabTemporaryMutations.push({
                element: document.documentElement,
                properties: ["transform", "transform-origin", "min-height"].map(name => ({
                    name,
                    value: rootStyle.getPropertyValue(name),
                    priority: rootStyle.getPropertyPriority(name),
                })),
                attributes: [{
                    name: "data-grab-temporary",
                    value: document.documentElement.getAttribute("data-grab-temporary"),
                }],
            });
            document.documentElement.setAttribute("data-grab-temporary", "viewport");
            document.documentElement.style.setProperty("transform", "scale3d(" + ratio + ", " + ratio + ", 1)", "important");
            document.documentElement.style.setProperty("transform-origin", ox, "important");
            document.documentElement.style.setProperty("min-height", (100 / ratio) + "vh", "important");
        }

        // Wake up event-based lazy loaders that listen for resize/scroll
        // rather than using IntersectionObserver.
        window.dispatchEvent(new UIEvent("resize"));
        window.dispatchEvent(new UIEvent("scroll"));

        // Intercept new Image() so dynamically created images are
        // tracked. JS that creates images via `new Image().src = "…"`
        // bypasses both the preload script's DOM walk and the browser's
        // lazy-load mechanisms.
        if (!window._grabImage) {
            window._grabImage = true;
            const OrigImage = window.Image;
            window.Image = function () {
                const real = new OrigImage();
                const proxy = new OrigImage();
                proxy.__defineSetter__("src", function (url) {
                    real.src = url;
                    document.dispatchEvent(new CustomEvent("grab-new-image", { detail: real.src }));
                });
                proxy.__defineGetter__("src", function () { return real.src; });
                proxy.__defineSetter__("srcset", function (val) {
                    document.dispatchEvent(new CustomEvent("grab-new-image"));
                    real.srcset = val;
                });
                proxy.__defineGetter__("srcset", function () { return real.srcset; });
                proxy.__defineGetter__("height", function () { return real.height; });
                proxy.__defineGetter__("width", function () { return real.width; });
                proxy.__defineGetter__("naturalHeight", function () { return real.naturalHeight; });
                proxy.__defineGetter__("naturalWidth", function () { return real.naturalWidth; });
                if (real.decode) {
                    proxy.__defineGetter__("decode", function () { return function () { return real.decode(); }; });
                }
                real.onload = real.onloadend = real.onerror = function (e) {
                    document.dispatchEvent(new CustomEvent("grab-image-loaded", { detail: real.src }));
                    proxy.dispatchEvent(new Event(e.type, e));
                };
                return proxy;
            };
            window.Image.prototype = OrigImage.prototype;
        }

        // Track constructed CSSStyleSheet text so adopted stylesheets
        // in shadow roots can be captured even when modified via
        // replaceSync / replace / insertRule / deleteRule.
        if (!window._grabCSSSheet) {
            window._grabCSSSheet = true;
            var sheetText = new WeakMap();
            var OrigReplaceSync = CSSStyleSheet.prototype.replaceSync;
            CSSStyleSheet.prototype.replaceSync = function (text) {
                sheetText.set(this, text);
                return OrigReplaceSync.call(this, text);
            };
            var OrigReplace = CSSStyleSheet.prototype.replace;
            CSSStyleSheet.prototype.replace = async function (text) {
                sheetText.set(this, text);
                return OrigReplace.call(this, text);
            };
            var OrigInsertRule = CSSStyleSheet.prototype.insertRule;
            CSSStyleSheet.prototype.insertRule = function (rule, index) {
                sheetText.delete(this);
                return OrigInsertRule.call(this, rule, index);
            };
            var OrigDeleteRule = CSSStyleSheet.prototype.deleteRule;
            CSSStyleSheet.prototype.deleteRule = function (index) {
                sheetText.delete(this);
                return OrigDeleteRule.call(this, index);
            };
            window._grabSheetText = sheetText;
        }

        // Track FontFace constructor calls and font deletions so the
        // used-font set accurately reflects what the page rendered.
        if (!window._grabFonts) {
            window._grabFonts = true;
            if (window.FontFace) {
                var OrigFontFace = window.FontFace;
                window.FontFace = function (family, src, descriptors) {
                    try {
                        var detail = { family: family, src: src };
                        if (descriptors) {
                            if (descriptors.ascentOverride) detail.ascentOverride = descriptors.ascentOverride;
                            if (descriptors.descentOverride) detail.descentOverride = descriptors.descentOverride;
                            if (descriptors.display) detail.display = descriptors.display;
                            if (descriptors.featureSettings) detail.featureSettings = descriptors.featureSettings;
                            if (descriptors.stretch) detail.stretch = descriptors.stretch;
                            if (descriptors.style) detail.style = descriptors.style;
                            if (descriptors.unicodeRange) detail.unicodeRange = descriptors.unicodeRange;
                            if (descriptors.weight) detail.weight = descriptors.weight;
                        }
                        document.dispatchEvent(new CustomEvent("grab-new-font-face", { detail: detail }));
                    } catch (_) {}
                    return new OrigFontFace(family, src, descriptors);
                };
                window.FontFace.prototype = OrigFontFace.prototype;
            }
            var OrigFontsDelete = document.fonts.delete.bind(document.fonts);
            document.fonts.delete = function (font) {
                document.dispatchEvent(new CustomEvent("grab-delete-font", { detail: font.family }));
                return OrigFontsDelete(font);
            };
            var OrigFontsClear = document.fonts.clear.bind(document.fonts);
            document.fonts.clear = function () {
                document.dispatchEvent(new CustomEvent("grab-clear-fonts"));
                return OrigFontsClear();
            };
        }

        // Track CSS Houdini paint worklet registrations (rare, but the
        // worklet JS is needed for correct rendering).
        if (!window._grabWorklet && window.CSS && window.CSS.paintWorklet && window.CSS.paintWorklet.addModule) {
            window._grabWorklet = true;
            var OrigAddModule = window.CSS.paintWorklet.addModule;
            window.CSS.paintWorklet.addModule = function (moduleURL, options) {
                try {
                    var abs = new URL(moduleURL, location.href).href;
                    document.dispatchEvent(new CustomEvent("grab-new-worklet", { detail: { moduleURL: abs, options: options } }));
                } catch (_) {}
                return OrigAddModule.apply(window.CSS.paintWorklet, arguments);
            };
        }

        // Intercept IntersectionObserver to track observed targets and
        // synthetically fire all callbacks with isIntersecting: true.
        // Uses a retry loop (up to 10 iterations, 300ms apart) to handle
        // chained lazy-loaders where loading A creates B which creates
        // its own IntersectionObserver — the same strategy used by
        // SingleFile's loadDeferredImages.
        if (!window._grabIO) {
            window._grabIO = true;
            const entries = []; // {io, cb, targets[]}
            const OrigIO = window.IntersectionObserver;
            if (OrigIO) {
                window.IntersectionObserver = function (cb, opts) {
                    const io = new OrigIO(cb, opts);
                    const rec = { io, cb, targets: [] };
                    const origObserve = io.observe.bind(io);
                    io.observe = function (target) {
                        rec.targets.push(target);
                        return origObserve(target);
                    };
                    entries.push(rec);
                    return io;
                };
                window.IntersectionObserver.prototype = OrigIO.prototype;

                let iteration = 0;
                const MAX_ITERATIONS = 10;
                const RETRY_MS = 300;

                const fireLoop = () => {
                    const prevEntryCount = entries.length;
                    const rect = se.getBoundingClientRect();
                    for (const rec of entries) {
                        if (!rec.targets.length) continue;
                        const params = rec.targets.map(t => {
                            const r = t.getBoundingClientRect();
                            return { target: t, isIntersecting: true,
                                intersectionRatio: 1, intersectionRect: r,
                                boundingClientRect: r, rootBounds: rect, time: 0 };
                        }).filter(p => p.boundingClientRect.width && p.boundingClientRect.height);
                        if (params.length) {
                            try { rec.cb(params, rec.io); } catch (_) {}
                        }
                    }
                    window.dispatchEvent(new UIEvent("resize"));
                    window.dispatchEvent(new UIEvent("scroll"));

                    iteration++;
                    if (iteration >= MAX_ITERATIONS) return;

                    // Always retry at least twice — handles the simple
                    // chain A→B. After that, only retry if new observers
                    // appeared (chained lazy-load A→B→C→...).
                    if (iteration < 2 || entries.length > prevEntryCount) {
                        setTimeout(fireLoop, RETRY_MS);
                    }
                };

                setTimeout(fireLoop, 100);
            }
        }
        // Re-install viewport overrides if the DOM is replaced (SPA
        // navigation). The constructor shim guards (_grabIO etc.) are
        // on `window` and survive DOM replacement, but getter overrides
        // are on element prototypes and need re-application for the new
        // scrolling element.
        new MutationObserver(() => {
            const se2 = document.scrollingElement || document.documentElement;
            const ch2 = se2.clientHeight, cw2 = se2.clientWidth;
            const sh2 = Math.max(se2.scrollHeight - ch2, ch2);
            const sw2 = Math.max(se2.scrollWidth - cw2, cw2);
            se2.__defineGetter__("clientHeight", () => sh2);
            se2.__defineGetter__("clientWidth", () => sw2);
            screen.__defineGetter__("height", () => sh2);
            screen.__defineGetter__("width", () => sw2);
            window.__defineGetter__("innerHeight", () => sh2);
            window.__defineGetter__("innerWidth", () => sw2);
        }).observe(document, { childList: true });
    } catch (_) {}
})()
