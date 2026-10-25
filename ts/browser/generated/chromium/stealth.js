"use strict";
(() => {
    const dg = (obj, prop, value) => {
        try {
            Object.defineProperty(obj, prop, {
                configurable: true,
                get() {
                    return value;
                },
            });
        }
        catch {
            // Best-effort hardening; a locked-down page object must not break navigation.
        }
    };
    const dgIf = (obj, prop, value) => {
        try {
            if (Reflect.get(obj, prop) !== value) {
                dg(obj, prop, value);
            }
        }
        catch {
            // Best-effort hardening; a locked-down page object must not break navigation.
        }
    };
    try {
        Object.defineProperty(Navigator.prototype, "webdriver", {
            configurable: true,
            get() {
                return undefined;
            },
        });
        Object.defineProperty(navigator, "webdriver", {
            configurable: true,
            get() {
                return undefined;
            },
        });
    }
    catch {
        // Best-effort hardening; a locked-down page object must not break navigation.
    }
    try {
        dg(navigator, "languages", ["en-US", "en"]);
        dg(navigator, "platform", "MacIntel");
    }
    catch {
        // Best-effort hardening; a locked-down page object must not break navigation.
    }
    try {
        if (navigator.hardwareConcurrency <= 1) {
            dg(navigator, "hardwareConcurrency", 8);
        }
    }
    catch {
        // Best-effort hardening; a locked-down page object must not break navigation.
    }
    try {
        const { deviceMemory } = navigator;
        if (deviceMemory === undefined || deviceMemory <= 0.5) {
            dg(navigator, "deviceMemory", 8);
        }
    }
    catch {
        // Best-effort hardening; a locked-down page object must not break navigation.
    }
    try {
        if (navigator.maxTouchPoints > 0) {
            dg(navigator, "maxTouchPoints", 0);
        }
    }
    catch {
        // Best-effort hardening; a locked-down page object must not break navigation.
    }
    try {
        if (navigator.vendor.length === 0) {
            dg(navigator, "vendor", "Google Inc.");
        }
    }
    catch {
        // Best-effort hardening; a locked-down page object must not break navigation.
    }
    try {
        if (navigator.plugins.length <= 2) {
            const makeMime = (type, suffixes, description) => {
                // oxlint-disable-next-line typescript/no-unsafe-type-assertion -- bridge deliberate plugin spoof; DOM lib types Object.create as any
                const mime = Object.create(MimeType.prototype);
                Object.defineProperties(mime, {
                    description: { enumerable: true, value: description },
                    enabledPlugin: {
                        enumerable: true,
                        get() {
                            return null;
                        },
                    },
                    suffixes: { enumerable: true, value: suffixes },
                    type: { enumerable: true, value: type },
                });
                return mime;
            };
            const pdfType = makeMime("application/pdf", "pdf", "Portable Document Format");
            const txtType = makeMime("text/plain", "txt", "Text Document");
            const pnaclType = makeMime("application/x-pnacl", "pexe", "Native Client Executable");
            const makePlugin = (name, filename, description, mimeTypes) => {
                // oxlint-disable-next-line typescript/no-unsafe-type-assertion -- bridge deliberate plugin spoof; DOM lib types Object.create as any
                const plugin = Object.create(Plugin.prototype);
                const properties = {
                    description: { enumerable: true, value: description },
                    filename: { enumerable: true, value: filename },
                    length: { enumerable: true, value: mimeTypes.length },
                    name: { enumerable: true, value: name },
                };
                for (let index = 0; index < mimeTypes.length; index += 1) {
                    const mime = mimeTypes[index];
                    if (mime !== undefined) {
                        properties[String(index)] = { enumerable: true, value: mime };
                        Object.defineProperty(mime, "enabledPlugin", {
                            enumerable: true,
                            get() {
                                return plugin;
                            },
                        });
                    }
                }
                Object.defineProperties(plugin, properties);
                plugin.item = (index) => mimeTypes[index] ?? null;
                plugin.namedItem = (mimeType) => mimeTypes.find((mime) => mime.type === mimeType) ?? null;
                return plugin;
            };
            const plugins = [
                makePlugin("Chrome PDF Plugin", "internal-pdf-viewer", "Portable Document Format", [
                    pdfType,
                ]),
                makePlugin("Chrome PDF Viewer", "mhjfbmdgcfjbbpaeojofohoefgiehjai", "", [pdfType]),
                makePlugin("Native Client", "internal-nacl-plugin", "", [pnaclType, txtType]),
            ];
            // oxlint-disable-next-line typescript/no-unsafe-type-assertion -- bridge deliberate plugin spoof; DOM lib types Object.create as any
            const pluginArray = Object.create(PluginArray.prototype);
            for (let index = 0; index < plugins.length; index += 1) {
                Object.defineProperty(pluginArray, String(index), {
                    enumerable: true,
                    value: plugins[index],
                });
            }
            Object.defineProperty(pluginArray, "length", { value: plugins.length });
            pluginArray.item = (index) => plugins[index] ?? null;
            pluginArray.namedItem = (pluginName) => plugins.find((plugin) => plugin.name === pluginName) ?? null;
            pluginArray.refresh = () => { };
            dg(navigator, "plugins", pluginArray);
            const mimeList = [pdfType, txtType, pnaclType];
            dg(navigator, "mimeTypes", {
                0: pdfType,
                1: txtType,
                2: pnaclType,
                item(index) {
                    return mimeList[index] ?? null;
                },
                length: 3,
                namedItem(mimeType) {
                    return mimeList.find((mime) => mime.type === mimeType) ?? null;
                },
            });
        }
    }
    catch {
        // Best-effort hardening; a locked-down page object must not break navigation.
    }
    try {
        if (navigator.connection === undefined) {
            // oxlint-disable-next-line typescript/no-unsafe-type-assertion -- bridge deliberate connection spoof; DOM lib types Object.create as any
            const connection = Object.create(EventTarget.prototype);
            Object.defineProperties(connection, {
                downlink: {
                    get() {
                        return 10;
                    },
                },
                effectiveType: {
                    get() {
                        return "4g";
                    },
                },
                rtt: {
                    get() {
                        return 50;
                    },
                },
                saveData: {
                    get() {
                        return false;
                    },
                },
                type: {
                    get() {
                        return "unknown";
                    },
                },
            });
            dg(navigator, "connection", connection);
        }
    }
    catch {
        // Best-effort hardening; a locked-down page object must not break navigation.
    }
    try {
        const patchGl = (gl) => {
            const getParameter = Reflect.get(gl, "getParameter");
            if (typeof getParameter !== "function") {
                return;
            }
            const patched = (parameter) => {
                const value = Reflect.apply(getParameter, gl, [parameter]);
                if (parameter === 37_445 &&
                    typeof value === "string" &&
                    /swiftshader|google|microsoft basic/iu.test(value)) {
                    return "Apple";
                }
                if (parameter === 37_446 &&
                    typeof value === "string" &&
                    /swiftshader|google|microsoft basic/iu.test(value)) {
                    return "Apple GPU";
                }
                return value;
            };
            try {
                Object.defineProperty(gl, "getParameter", {
                    configurable: true,
                    value: patched,
                    writable: true,
                });
            }
            catch {
                // Best-effort hardening; a locked-down page object must not break navigation.
            }
        };
        const offscreen = document.createElement("canvas");
        const gl = offscreen.getContext("webgl") ?? offscreen.getContext("experimental-webgl");
        if (gl !== null) {
            patchGl(gl);
        }
        const originalGetContext = Reflect.get(HTMLCanvasElement.prototype, "getContext");
        if (typeof originalGetContext === "function") {
            Object.defineProperty(HTMLCanvasElement.prototype, "getContext", {
                configurable: true,
                value(...args) {
                    const context = Reflect.apply(originalGetContext, this, args);
                    const first = args[0];
                    if (context !== null &&
                        typeof context === "object" &&
                        (first === "webgl" || first === "webgl2" || first === "experimental-webgl")) {
                        try {
                            patchGl(context);
                        }
                        catch {
                            // Best-effort hardening; a locked-down page object must not break navigation.
                        }
                    }
                    return context;
                },
                writable: true,
            });
        }
    }
    catch {
        // Best-effort hardening; a locked-down page object must not break navigation.
    }
    try {
        const existing = window.chrome ?? { runtime: {} };
        window.chrome = existing;
        const runtime = existing.runtime ?? {};
        existing.runtime = runtime;
        if (Object.keys(runtime).length === 0) {
            const isArm = navigator.userAgent.includes("arm");
            const platformInfo = {
                arch: isArm ? "arm64" : "x86-64",
                nacl_arch: isArm ? "arm" : "x86-64",
                os: "mac",
            };
            // oxlint-disable-next-line typescript/no-unsafe-type-assertion -- bridge deliberate chrome.runtime spoof; DOM lib types Object.create as any
            const runtimeWithProto = Object.create(runtime);
            Object.defineProperties(runtimeWithProto, {
                PlatformArch: {
                    enumerable: true,
                    get() {
                        return platformInfo.arch;
                    },
                },
                PlatformNaclArch: {
                    enumerable: true,
                    get() {
                        return platformInfo.nacl_arch;
                    },
                },
                PlatformOs: {
                    enumerable: true,
                    get() {
                        return "mac";
                    },
                },
            });
            runtimeWithProto.getPlatformInfo = (callback) => {
                try {
                    callback(platformInfo);
                }
                catch {
                    // Consumer callback errors must not break stealth installation.
                }
            };
            existing.runtime = runtimeWithProto;
        }
    }
    catch {
        // Best-effort hardening; a locked-down page object must not break navigation.
    }
    try {
        if (Notification.permission !== "default") {
            Object.defineProperty(Notification, "permission", {
                configurable: true,
                get() {
                    return "default";
                },
            });
            const originalQuery = navigator.permissions.query.bind(navigator.permissions);
            navigator.permissions.query = (parameters) => {
                if (parameters?.name === "notifications") {
                    const state = Notification.permission === "default" ? "prompt" : Notification.permission;
                    return Promise.resolve(Object.assign(new EventTarget(), {
                        name: "notifications",
                        onchange: null,
                        state,
                    }));
                }
                if (parameters === null || parameters === undefined) {
                    throw new TypeError("PermissionDescriptor is required");
                }
                return originalQuery(parameters);
            };
        }
    }
    catch {
        // Best-effort hardening; a locked-down page object must not break navigation.
    }
    try {
        if (document.hidden) {
            Object.defineProperty(document, "hidden", {
                configurable: true,
                get() {
                    return false;
                },
            });
        }
        if (document.visibilityState !== "visible") {
            Object.defineProperty(document, "visibilityState", {
                configurable: true,
                get() {
                    return "visible";
                },
            });
        }
    }
    catch {
        // Best-effort hardening; a locked-down page object must not break navigation.
    }
    try {
        const noiseCanvas = (canvas) => {
            try {
                const { height, width } = canvas;
                if (width < 1 || height < 1 || width * height > 60_000) {
                    return;
                }
                const context = canvas.getContext("2d", { willReadFrequently: true });
                if (context === null) {
                    return;
                }
                const image = context.getImageData(0, 0, width, height);
                const { data } = image;
                if (data.length === 0) {
                    return;
                }
                const count = Math.max(1, Math.floor(data.length / 4096));
                for (let index = 0; index < count; index += 1) {
                    const pixel = Math.floor(Math.random() * (data.length / 4)) * 4;
                    if ((data[pixel + 3] ?? 0) > 0) {
                        data[pixel] = (data[pixel] ?? 0) ^ 1;
                    }
                }
                context.putImageData(image, 0, 0);
            }
            catch {
                // Canvas hardening must never break page rendering.
            }
        };
        const originalToDataURL = Reflect.get(HTMLCanvasElement.prototype, "toDataURL");
        if (typeof originalToDataURL === "function") {
            Object.defineProperty(HTMLCanvasElement.prototype, "toDataURL", {
                configurable: true,
                value(...args) {
                    noiseCanvas(this);
                    return Reflect.apply(originalToDataURL, this, args);
                },
                writable: true,
            });
        }
        const originalToBlob = Reflect.get(HTMLCanvasElement.prototype, "toBlob");
        if (typeof originalToBlob === "function") {
            Object.defineProperty(HTMLCanvasElement.prototype, "toBlob", {
                configurable: true,
                value(...args) {
                    noiseCanvas(this);
                    return Reflect.apply(originalToBlob, this, args);
                },
                writable: true,
            });
        }
    }
    catch {
        // Best-effort hardening; a locked-down page object must not break navigation.
    }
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
})();
