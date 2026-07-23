// Force-fetch lazy-load images, the highest-resolution srcset candidate, CSS url() references,
// and image links so they flow through the browser's network stack and
// are captured by the network collector.
(async () => {
    const FETCH_TIMEOUT = 8000, OVERALL_TIMEOUT = 45000;
    const urls = [];
    const seen = new Set();
    const add = (u) => {
        if (!u) return;
        try {
            const abs = new URL(u, location.href).href;
            if (!seen.has(abs)) { seen.add(abs); urls.push(abs); }
        } catch (_) {}
    };
    const addSrcset = (value) => {
        const descriptor = /\s+(\d+(?:\.\d+)?)(w|x)(?=\s*(?:,|$))/g;
        let bestUrl = '', bestResolution = -1, match;
        while ((match = descriptor.exec(value || '')) !== null) {
            const before = value.slice(0, match.index).trim();
            const url = before.split(/\s*,\s*/).pop().split(/\s+/)[0];
            const resolution = Number(match[1]);
            if (url && resolution >= bestResolution) {
                bestUrl = url;
                bestResolution = resolution;
            }
        }
        const fallback = (value || '').trim().split(/\s*,\s*/)[0].split(/\s+/)[0];
        add(bestUrl || fallback);
    };
    const scanLazyNode = (root) => {
        if (!root || !root.querySelectorAll) return;
        const elements = root.matches && root.matches('img,source,video,audio') ? [root] : [];
        Array.from(root.querySelectorAll('img,source,video,audio,a[href]')).concat(elements).forEach(el => {
            add(el.getAttribute('data-src'));
            addSrcset(el.getAttribute('data-srcset') || '');
            add(el.getAttribute('src'));
            addSrcset(el.getAttribute('srcset') || '');
            if (el.tagName === 'A') add(el.getAttribute('href'));
        });
    };
    scanLazyNode(document);

    // Fetch only the highest-resolution srcset candidate. The crawler keeps
    // one candidate in the rewritten HTML, so this also bounds browser work
    // before the rewrite pass runs on the captured page.
    document.querySelectorAll('img[srcset], source[srcset]').forEach(el => {
        const value = el.getAttribute('srcset') || '';
        const descriptor = /\s+(\d+(?:\.\d+)?)(w|x)(?=\s*(?:,|$))/g;
        let start = 0, bestUrl = '', bestResolution = -1, match;
        while ((match = descriptor.exec(value)) !== null) {
            const candidate = value.slice(start, match.index + match[0].length).trim();
            const url = candidate.split(/\s+/)[0];
            const resolution = Number(match[1]);
            if (url && resolution >= bestResolution) {
                bestUrl = url;
                bestResolution = resolution;
            }
            start = match.index + match[0].length;
            while (value[start] === ' ' || value[start] === '\n' || value[start] === '\t') start++;
            if (value[start] === ',') start++;
            while (value[start] === ' ' || value[start] === '\n' || value[start] === '\t') start++;
        }
        if (bestUrl) add(bestUrl);
        else {
            const url = value.trim().split(/\s+/)[0];
            if (url) add(url);
        }
    });

    // <a> links to images (lightbox full-size)
    document.querySelectorAll('a[href]').forEach(a => {
        const h = a.getAttribute('href');
        if (h && /\.(jpe?g|png|gif|svg|webp|bmp|ico)(\?|$)/i.test(h)) add(h);
    });

    // lazy-load placeholders
    document.querySelectorAll('img[data-src]').forEach(img => {
        const u = img.getAttribute('data-src');
        if (u) add(u);
    });

    // <video> and <audio> source children. When a video/audio element
    // uses <source> children instead of a src attribute, and the
    // browser hasn't loaded them yet (e.g. preload="none"), force-fetch
    // them so the network collector captures them.
    document.querySelectorAll('video > source[src], audio > source[src]').forEach(el => {
        const u = el.getAttribute('src');
        if (u) add(u);
    });

    // CSS url() references from all stylesheets (fonts, bg images,
    // spinners, etc.). URLs are relative to the stylesheet href.
    for (const sheet of document.styleSheets) {
        try {
            const base = sheet.href || location.href;
            for (const rule of sheet.cssRules) {
                const text = rule.cssText;
                for (const m of text.matchAll(/url\(["']?([^"')]+)["']?\)/g)) {
                    if (m[1] && !m[1].startsWith('data:')) {
                        try {
                            const abs = new URL(m[1], base).href;
                            if (!seen.has(abs)) { seen.add(abs); urls.push(abs); }
                        } catch (_) {}
                    }
                }
            }
        } catch (_) {
            // cross-origin sheet, can't read cssRules
        }
    }

    // Re-scan stylesheets after the first batch — dynamically inserted
    // sheets may have appeared during the fetch cycle.
    for (const sheet of document.styleSheets) {
        try {
            const base = sheet.href || location.href;
            for (const rule of sheet.cssRules) {
                const text = rule.cssText;
                for (const m of text.matchAll(/url\(["']?([^"')]+)["']?\)/g)) {
                    if (m[1] && !m[1].startsWith('data:')) {
                        try {
                            const abs = new URL(m[1], base).href;
                            if (!seen.has(abs)) { seen.add(abs); urls.push(abs); }
                        } catch (_) {}
                    }
                }
            }
        } catch (_) {}
    }

    const fetchOne = (u) => {
        const ctrl = new AbortController();
        const timer = setTimeout(() => ctrl.abort(), FETCH_TIMEOUT);
        return fetch(u, {mode: 'no-cors', signal: ctrl.signal})
            .catch(() => {})
            .finally(() => clearTimeout(timer));
    };

    // Keep discovering assets while application code creates later DOM
    // generations. The queue is intentionally shared with the fetch loop so
    // newly discovered URLs are fetched in the same bounded preload phase.
    const lazyObserver = new MutationObserver(records => {
        records.forEach(record => {
            Array.from(record.addedNodes || []).forEach(scanLazyNode);
            if (record.type === 'attributes') scanLazyNode(record.target);
        });
    });
    lazyObserver.observe(document, {
        childList: true,
        subtree: true,
        attributes: true,
        attributeFilter: ['src', 'srcset', 'data-src', 'data-srcset', 'href', 'style', 'loading'],
    });

    const BATCH = 8;
    const work = (async () => {
        for (let i = 0; i < urls.length; i += BATCH) {
            const batch = urls.slice(i, i + BATCH).map(fetchOne);
            await Promise.allSettled(batch);
            await new Promise(r => setTimeout(r, 200));
        }
    })();
    await Promise.race([
        work,
        new Promise(r => setTimeout(r, OVERALL_TIMEOUT))
    ]);
    lazyObserver.disconnect();
})()
