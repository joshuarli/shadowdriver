"use strict";
function __shadowdriverCrawlerStealth() {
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
        if (navigator.webdriver !== undefined) {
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
                    return Promise.resolve({
                        onchange: null,
                        state: Notification.permission,
                        // oxlint-disable-next-line typescript/no-unsafe-type-assertion -- stub PermissionStatus; DOM lib cannot express the minimal notifications shape
                    });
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
}
