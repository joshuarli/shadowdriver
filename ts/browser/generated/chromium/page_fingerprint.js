"use strict";
const __shadowdriverPageFingerprint = (limit) => {
    const body = document.body;
    // oxlint-disable-next-line unicorn/prefer-dom-node-text-content -- visible text required for fingerprint; textContent would include hidden text
    const raw = body === null ? "" : body.innerText;
    const text = raw.replaceAll(/\s+/gu, " ").trim();
    const images = [...document.images];
    const bodyScrollWidth = body === null ? 0 : body.scrollWidth;
    const bodyScrollHeight = body === null ? 0 : body.scrollHeight;
    return JSON.stringify({
        controlCount: document.querySelectorAll("input,select,textarea,button").length,
        documentHeight: Math.max(document.documentElement.scrollHeight, bodyScrollHeight),
        documentWidth: Math.max(document.documentElement.scrollWidth, bodyScrollWidth),
        elementCount: document.querySelectorAll("*").length,
        imageCount: document.images.length,
        linkCount: document.links.length,
        loadedImageCount: images.filter((image) => image.complete && image.naturalWidth > 0).length,
        stylesheetCount: document.styleSheets.length,
        text: text.slice(0, limit),
        textTruncated: text.length > limit,
        viewportHeight: window.innerHeight,
        viewportWidth: window.innerWidth,
    });
};
