"use strict";
JSON.stringify({
    canvases: window._grabCanvases ?? [],
    html: document.documentElement.outerHTML,
    readiness: window.__grabReadinessSnapshot ? window.__grabReadinessSnapshot() : {},
    title: document.title,
    url: location.href,
});
