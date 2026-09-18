function () {
    const dg = (obj, prop, value) => {
        try { Object.defineProperty(obj, prop, { get: () => value, configurable: true }); } catch (_) {}
    };
    const dgIf = (obj, prop, value) => {
        try { if (obj[prop] !== value) dg(obj, prop, value); } catch (_) {}
    };
    try {
        if (navigator.webdriver !== undefined) {
            Object.defineProperty(Navigator.prototype, "webdriver", { get: () => undefined, configurable: true });
            Object.defineProperty(navigator, "webdriver", { get: () => undefined, configurable: true });
        }
    } catch (_) {}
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
    try {
        if (document.hidden !== false)
            Object.defineProperty(document, "hidden", { get: () => false, configurable: true });
        if (document.visibilityState !== "visible")
            Object.defineProperty(document, "visibilityState", { get: () => "visible", configurable: true });
    } catch (_) {}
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
