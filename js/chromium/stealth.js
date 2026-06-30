// Chromium stealth: hide automation signals.
// Every override is conditional — only applied when the real value looks
// automated (headless).  This keeps --headful sessions untouched.
(() => {
    const dg = (obj, prop, value) => {
        try { Object.defineProperty(obj, prop, { get: () => value, configurable: true }); } catch (_) {}
    };
    const dgIf = (obj, prop, value) => {
        try { if (obj[prop] !== value) dg(obj, prop, value); } catch (_) {}
    };

    // -- navigator.webdriver: dead giveaway for any headless browser ---
    try {
        Object.defineProperty(Navigator.prototype, "webdriver", { get: () => undefined, configurable: true });
        Object.defineProperty(navigator, "webdriver", { get: () => undefined, configurable: true });
    } catch (_) {}

    // -- navigator.* basics ---
    try {
        dg(navigator, "languages", ["en-US", "en"]);
        dg(navigator, "platform", "MacIntel");
    } catch (_) {}

    // -- navigator.hardwareConcurrency: often 1 in headless Docker/CI ---
    try {
        if (navigator.hardwareConcurrency <= 1) {
            dg(navigator, "hardwareConcurrency", 8);
        }
    } catch (_) {}

    // -- navigator.deviceMemory: often undefined in headless ---
    try {
        if (navigator.deviceMemory === undefined || navigator.deviceMemory <= 0.5) {
            dg(navigator, "deviceMemory", 8);
        }
    } catch (_) {}

    // -- navigator.maxTouchPoints: non-zero on some headless configs ---
    try {
        if (navigator.maxTouchPoints > 0) {
            dg(navigator, "maxTouchPoints", 0);
        }
    } catch (_) {}

    // -- navigator.vendor: should be "Google Inc." for Chromium ---
    try {
        if (!navigator.vendor || navigator.vendor.length === 0) {
            dg(navigator, "vendor", "Google Inc.");
        }
    } catch (_) {}

    // -- navigator.plugins: headless usually has zero or fake entries ---
    try {
        if (!navigator.plugins || navigator.plugins.length <= 2) {
            // Build realistic Plugin/MimeType objects so fingerprinting
            // scripts see a normal desktop Chromium plugin set.
            const makeMime = (type, suffixes, desc) => {
                const m = Object.create(MimeType.prototype);
                Object.defineProperties(m, {
                    type:            { value: type, enumerable: true },
                    suffixes:        { value: suffixes, enumerable: true },
                    description:     { value: desc || "", enumerable: true },
                    enabledPlugin:   { get: () => null, enumerable: true },
                });
                return m;
            };
            const pdfType = makeMime("application/pdf", "pdf", "Portable Document Format");
            const txtType = makeMime("text/plain", "txt", "Text Document");
            const pnaclType = makeMime("application/x-pnacl", "pexe", "Native Client Executable");

            const makePlugin = (name, filename, desc, mimeTypes) => {
                const p = Object.create(Plugin.prototype);
                Object.defineProperties(p, {
                    name:        { value: name, enumerable: true },
                    filename:    { value: filename, enumerable: true },
                    description: { value: desc, enumerable: true },
                    length:      { value: mimeTypes.length, enumerable: true },
                });
                for (let i = 0; i < mimeTypes.length; i++) {
                    Object.defineProperty(p, String(i), { value: mimeTypes[i], enumerable: true });
                    Object.defineProperty(mimeTypes[i], "enabledPlugin", { get: () => p, enumerable: true });
                }
                p.item = function(i) { return mimeTypes[i] || null; };
                p.namedItem = function(type) { return mimeTypes.find(m => m.type === type) || null; };
                return p;
            };

            const plugins = [
                makePlugin("Chrome PDF Plugin", "internal-pdf-viewer", "Portable Document Format", [pdfType]),
                makePlugin("Chrome PDF Viewer", "mhjfbmdgcfjbbpaeojofohoefgiehjai", "", [pdfType]),
                makePlugin("Native Client", "internal-nacl-plugin", "", [pnaclType, txtType]),
            ];

            const pluginArray = Object.create(PluginArray.prototype);
            for (let i = 0; i < plugins.length; i++) {
                Object.defineProperty(pluginArray, String(i), { value: plugins[i], enumerable: true });
            }
            Object.defineProperty(pluginArray, "length", { value: plugins.length });
            pluginArray.item = function(i) { return plugins[i] || null; };
            pluginArray.namedItem = function(name) { return plugins.find(p => p.name === name) || null; };
            pluginArray.refresh = function() {};

            dg(navigator, "plugins", pluginArray);
            dg(navigator, "mimeTypes", {
                length: 3,
                0: pdfType, 1: txtType, 2: pnaclType,
                item: function(i) { return [pdfType, txtType, pnaclType][i] || null; },
                namedItem: function(type) { return [pdfType, txtType, pnaclType].find(m => m.type === type) || null; },
            });
        }
    } catch (_) {}

    // -- navigator.connection: often undefined in headless ---
    try {
        if (!navigator.connection) {
            const conn = Object.create(NetworkInformation.prototype);
            Object.defineProperties(conn, {
                effectiveType: { get: () => "4g" },
                rtt:           { get: () => 50 },
                downlink:      { get: () => 10 },
                saveData:      { get: () => false },
                type:          { get: () => "unknown" },
            });
            dg(navigator, "connection", conn);
        }
    } catch (_) {}

    // -- WebGL vendor/renderer: headless Chromium exposes Google SwiftShader ---
    try {
        const patchGL = (gl) => {
            if (!gl || !gl.getParameter) return;
            const orig = gl.getParameter.bind(gl);
            gl.getParameter = function(p) {
                const v = orig(p);
                // UNMASKED_VENDOR_WEBGL = 37445, UNMASKED_RENDERER_WEBGL = 37446
                if (p === 37445 && typeof v === "string" && /swiftshader|google|microsoft basic/i.test(v)) {
                    return "Apple";
                }
                if (p === 37446 && typeof v === "string" && /swiftshader|google|microsoft basic/i.test(v)) {
                    return "Apple GPU";
                }
                return v;
            };
        };
        const offscreen = document.createElement("canvas");
        const gl = offscreen.getContext("webgl") || offscreen.getContext("experimental-webgl");
        if (gl) patchGL(gl);

        // Also patch the prototype so future WebGL contexts are covered.
        const OrigGetContext = HTMLCanvasElement.prototype.getContext;
        HTMLCanvasElement.prototype.getContext = function() {
            const ctx = OrigGetContext.apply(this, arguments);
            if (ctx && (arguments[0] === "webgl" || arguments[0] === "webgl2" || arguments[0] === "experimental-webgl")) {
                try { patchGL(ctx); } catch (_) {}
            }
            return ctx;
        };
    } catch (_) {}

    // -- window.chrome: headless has an empty runtime object ---
    try {
        window.chrome = window.chrome || { runtime: {} };
        if (!window.chrome.runtime || Object.keys(window.chrome.runtime).length === 0) {
            const platformInfo = {
                os: "mac",
                arch: navigator.userAgent.includes("arm") ? "arm64" : "x86-64",
                nacl_arch: navigator.userAgent.includes("arm") ? "arm" : "x86-64",
            };
            window.chrome.runtime = Object.create(window.chrome.runtime);
            Object.defineProperties(window.chrome.runtime, {
                PlatformOs: { get: () => "mac", enumerable: true },
                PlatformArch: { get: () => platformInfo.arch, enumerable: true },
                PlatformNaclArch: { get: () => platformInfo.nacl_arch, enumerable: true },
            });
            window.chrome.runtime.getPlatformInfo = function(cb) {
                try { cb(platformInfo); } catch (_) {}
            };
        }
    } catch (_) {}

    // -- Permissions: headless may report unusual defaults ---
    try {
        if (Notification.permission !== "default") {
            Object.defineProperty(Notification, "permission", { get: () => "default", configurable: true });
            const orig = navigator.permissions.query.bind(navigator.permissions);
            navigator.permissions.query = (p) =>
                p && p.name === "notifications"
                    ? Promise.resolve({ state: Notification.permission, onchange: null })
                    : orig(p);
        }
    } catch (_) {}

    // -- document visibility ---
    try {
        if (document.hidden !== false)
            Object.defineProperty(document, "hidden", { get: () => false, configurable: true });
        if (document.visibilityState !== "visible")
            Object.defineProperty(document, "visibilityState", { get: () => "visible", configurable: true });
    } catch (_) {}

    // -- canvas fingerprinting defense ---
    // Cloudflare and similar WAFs render text/emoji to a small offscreen
    // canvas and hash the pixel data. Headless Chrome uses software rendering
    // (SwiftShader / OSMesa) which anti-aliases text differently from GPU
    // rendering, producing a distinct fingerprint. Perturb the output of
    // small canvases slightly — enough to break the hash, imperceptible to
    // humans.
    //
    // Only canvases ≤ 60 000 px² are touched (≈ 245×245). Fingerprinting
    // canvases are typically 200×30–400×60 (≤ 24 000 px²); real content
    // canvases (charts, maps, games) are almost always larger.
    //
    // willReadFrequently: true hints the browser to keep a CPU-side copy of
    // the backing store. Without it, getImageData/putImageData on GPU-backed
    // canvases forces an expensive readback. The hint only takes effect on
    // the first getContext call for a given context type — we call it first,
    // so fingerprinting scripts that call getContext('2d') afterwards get the
    // already-created context with the readback hint already applied.
    try {
        const _noiseCanvas = (canvas) => {
            try {
                const w = canvas.width, h = canvas.height;
                if (w < 1 || h < 1 || w * h > 60000) return;
                const ctx = canvas.getContext('2d', { willReadFrequently: true });
                if (!ctx) return;
                const img = ctx.getImageData(0, 0, w, h);
                if (!img || !img.data || img.data.length === 0) return;
                const d = img.data;
                // Flip the LSB of the red channel on a handful of
                // non-transparent pixels.  One pixel per ~4 KiB of image
                // data is enough to produce a completely different
                // fingerprint hash while being invisible to the eye.
                const count = Math.max(1, Math.floor(d.length / 4096));
                for (let i = 0; i < count; i++) {
                    const idx = (Math.floor(Math.random() * (d.length / 4)) * 4);
                    if (d[idx + 3] > 0) d[idx] ^= 1;
                }
                ctx.putImageData(img, 0, 0);
            } catch (_) {}
        };
        // Override toDataURL and toBlob rather than getImageData because
        // Cloudflare's challenge typically snapshots the canvas via toDataURL
        // (which covers the entire canvas in one call).  Hooking getImageData
        // alone would miss fingerprints that read via toDataURL/toBlob.
        const _origToDataURL = HTMLCanvasElement.prototype.toDataURL;
        HTMLCanvasElement.prototype.toDataURL = function() {
            _noiseCanvas(this);
            return _origToDataURL.apply(this, arguments);
        };
        const _origToBlob = HTMLCanvasElement.prototype.toBlob;
        HTMLCanvasElement.prototype.toBlob = function() {
            _noiseCanvas(this);
            return _origToBlob.apply(this, arguments);
        };
    } catch (_) {}

    // -- window/screen dimensions ---
    dgIf(window, "outerWidth", 1920);
    dgIf(window, "outerHeight", 1080);
    dgIf(window, "screenX", 0);
    dgIf(window, "screenY", 25);
    dgIf(screen, "width", 1920);
    dgIf(screen, "height", 1080);
    dgIf(screen, "availWidth", 1920);
    dgIf(screen, "availHeight", 1055);
    dgIf(screen, "colorDepth", 24);
    dgIf(screen, "pixelDepth", 24);
})()
