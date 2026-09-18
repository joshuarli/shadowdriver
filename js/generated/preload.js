"use strict";
(async () => {
    const FETCH_TIMEOUT = 8000;
    const OVERALL_TIMEOUT = 45_000;
    const BATCH = 8;
    const urls = [];
    const seen = new Set();
    const add = (candidate) => {
        if (candidate === null || candidate === undefined || candidate === "") {
            return;
        }
        try {
            const absolute = new URL(candidate, location.href).href;
            if (!seen.has(absolute)) {
                seen.add(absolute);
                urls.push(absolute);
            }
        }
        catch {
            // Relative-URL parsing must not break the preload sweep.
        }
    };
    const addSrcset = (source) => {
        const descriptor = /\s+(\d+(?:\.\d+)?)(w|x)(?=\s*(?:,|$))/gu;
        let found = false;
        let match = null;
        while ((match = descriptor.exec(source)) !== null) {
            const before = source.slice(0, match.index).trim();
            const commaParts = before.split(/\s*,\s*/u);
            const lastPart = commaParts.pop();
            if (lastPart !== undefined) {
                const [urlPart] = lastPart.split(/\s+/u);
                if (urlPart !== undefined && urlPart !== "") {
                    add(urlPart);
                    found = true;
                }
            }
        }
        if (!found) {
            const [firstComma] = source.trim().split(/\s*,\s*/u);
            if (firstComma !== undefined) {
                const [fallback] = firstComma.split(/\s+/u);
                if (fallback !== undefined) {
                    add(fallback);
                }
            }
        }
    };
    const scanLazyNode = (root) => {
        if (root === null || root === undefined) {
            return;
        }
        if (!(root instanceof Document) && !(root instanceof Element)) {
            return;
        }
        const selfElements = [];
        if (root instanceof Element && root.matches("img,source,video,audio")) {
            selfElements.push(root);
        }
        const descendants = [...root.querySelectorAll("img,source,video,audio,a[href]")];
        for (const element of [...descendants, ...selfElements]) {
            add(element.getAttribute("data-src"));
            addSrcset(element.getAttribute("data-srcset") ?? "");
            add(element.getAttribute("src"));
            addSrcset(element.getAttribute("srcset") ?? "");
            if (element.tagName === "A") {
                add(element.getAttribute("href"));
            }
        }
    };
    scanLazyNode(document);
    for (const element of document.querySelectorAll("img[srcset], source[srcset]")) {
        addSrcset(element.getAttribute("srcset") ?? "");
    }
    for (const anchor of document.querySelectorAll("a[href]")) {
        const href = anchor.getAttribute("href");
        if (href !== null && /\.(jpe?g|png|gif|svg|webp|bmp|ico)(\?|$)/iu.test(href)) {
            add(href);
        }
    }
    for (const image of document.querySelectorAll("img[data-src]")) {
        const dataSrc = image.getAttribute("data-src");
        if (dataSrc !== null) {
            add(dataSrc);
        }
    }
    for (const element of document.querySelectorAll("video > source[src], audio > source[src]")) {
        const src = element.getAttribute("src");
        if (src !== null) {
            add(src);
        }
    }
    const collectUrlsFromText = (text, base) => {
        for (const match of text.matchAll(/url\(["']?([^"')]+)["']?\)/gu)) {
            const [, candidate] = match;
            if (candidate === undefined || candidate.startsWith("data:")) {
                continue;
            }
            try {
                const absolute = new URL(candidate, base).href;
                if (!seen.has(absolute)) {
                    seen.add(absolute);
                    urls.push(absolute);
                }
            }
            catch {
                // Relative-URL parsing must not break the preload sweep.
            }
        }
    };
    const collectStylesheetUrls = () => {
        for (const sheet of document.styleSheets) {
            try {
                const base = sheet.href ?? location.href;
                for (const rule of sheet.cssRules) {
                    collectUrlsFromText(rule.cssText, base);
                }
            }
            catch {
                // Cross-origin sheets cannot be read; skip them.
            }
        }
    };
    collectStylesheetUrls();
    collectStylesheetUrls();
    const fetchOne = (target) => {
        const controller = new AbortController();
        const timer = window.setTimeout(() => {
            controller.abort();
        }, FETCH_TIMEOUT);
        return fetch(target, { mode: "no-cors", signal: controller.signal })
            .catch(() => { })
            .finally(() => {
            window.clearTimeout(timer);
        });
    };
    const lazyObserver = new MutationObserver((records) => {
        for (const record of records) {
            for (const node of record.addedNodes) {
                scanLazyNode(node);
            }
            if (record.type === "attributes") {
                scanLazyNode(record.target);
            }
        }
    });
    lazyObserver.observe(document, {
        attributeFilter: ["src", "srcset", "data-src", "data-srcset", "href", "style", "loading"],
        attributes: true,
        childList: true,
        subtree: true,
    });
    const work = (async () => {
        for (let index = 0; index < urls.length; index += BATCH) {
            const batch = urls.slice(index, index + BATCH).map((target) => fetchOne(target));
            // oxlint-disable-next-line eslint/no-await-in-loop -- batches must run sequentially with pacing delays to avoid overwhelming the network
            await Promise.allSettled(batch);
            // oxlint-disable-next-line eslint/no-await-in-loop -- pacing delay between batches must be sequential
            await new Promise((resolve) => {
                window.setTimeout(resolve, 200);
            });
        }
    })();
    await Promise.race([
        work,
        new Promise((resolve) => {
            window.setTimeout(resolve, OVERALL_TIMEOUT);
        }),
    ]);
    lazyObserver.disconnect();
})();
