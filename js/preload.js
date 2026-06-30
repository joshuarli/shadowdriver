// Force-fetch lazy-load images, srcset variants, CSS url() references,
// and image links so they flow through the browser's network stack and
// are captured by the network collector.
(async () => {
    const FETCH_TIMEOUT = 8000, OVERALL_TIMEOUT = 45000;
    const urls = [];
    const seen = new Set();
    const add = (u) => {
        try {
            const abs = new URL(u, location.href).href;
            if (!seen.has(abs)) { seen.add(abs); urls.push(abs); }
        } catch (_) {}
    };

    // srcset image variants
    document.querySelectorAll('img[srcset], source[srcset]').forEach(el => {
        (el.getAttribute('srcset') || '').split(',').forEach(e => {
            const u = e.trim().split(/\s+/)[0];
            if (u) add(u);
        });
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
})()
