(async () => {
    const state = window.__grabReadinessState || {};
    let layoutMutationObserver;
    try {
        if (window.MutationObserver && document.body) {
            layoutMutationObserver = new MutationObserver(records => {
                state.layoutShifts = (state.layoutShifts || 0) + records.length;
            });
            layoutMutationObserver.observe(document.body, {
                subtree: true,
                attributes: true,
                attributeFilter: ['class', 'style'],
            });
        }
    } catch (_) {}
    const wait = (promise, ms) => Promise.race([promise, new Promise(resolve => setTimeout(resolve, ms))]);
    // Chromium can defer requestAnimationFrame indefinitely for background
    // targets during a high-tab headless capture. Layout sampling still gains
    // a frame when one is available, but must make bounded progress when this
    // tab is not scheduled for painting.
    const raf = () => Promise.race([
        new Promise(resolve => requestAnimationFrame(resolve)),
        new Promise(resolve => setTimeout(resolve, 100)),
    ]);
    const waitFonts = async () => {
        try { if (document.fonts) await wait(document.fonts.ready, 5000); } catch (_) {}
        const deadline = performance.now() + 5000;
        while (state.fonts?.size && performance.now() < deadline) {
            await new Promise(resolve => setTimeout(resolve, 100));
        }
    };
    const waitVideos = async () => {
        const videos = Array.from(document.querySelectorAll('video'));
        await Promise.all(videos.map(video => new Promise(resolve => {
            if (video.readyState >= 1) return resolve();
            const done = () => { video.removeEventListener('loadedmetadata', done); video.removeEventListener('error', done); resolve(); };
            video.addEventListener('loadedmetadata', done, {once: true});
            video.addEventListener('error', done, {once: true});
            setTimeout(done, 5000);
        })));
    };

    await waitFonts();
    const decodeImages = () => {
        const images = Array.from(document.images || []);
        return Promise.all(images.map(image => image.decode ? image.decode().catch(() => {}) : Promise.resolve()));
    };
    await wait(decodeImages(), 5000);

    if (window.__grabForceObservers) {
        for (let i = 0; i < 3; i++) {
            window.__grabForceObservers();
            await new Promise(resolve => setTimeout(resolve, 100));
        }
        await wait(decodeImages(), 5000);
        await waitFonts();
    }
    await waitVideos();

    if (document.adoptedStyleSheets && document.adoptedStyleSheets.length && !state.documentAdoptedSerialized) {
        document.adoptedStyleSheets.forEach(sheet => {
            try {
                const style = document.createElement('style');
                style.setAttribute('data-grab-adopted-cssom', '');
                style.textContent = Array.from(sheet.cssRules).map(rule => rule.cssText).join('\n');
                (document.head || document.documentElement).appendChild(style);
            } catch (_) {}
        });
        state.documentAdoptedSerialized = true;
    }

    let stylesheetCount = 0, unreadable = 0;
    const stylesheetOrder = [];
    const serializedStylesheets = new Set(Array.from(document.querySelectorAll('link[rel~="stylesheet"][href]'))
        .map(link => link.href));
    Array.from(document.styleSheets || []).forEach(sheet => {
        stylesheetCount++;
        stylesheetOrder.push(sheet.href || (sheet.ownerNode && sheet.ownerNode.href) || `inline:${stylesheetCount}`);
        let rules;
        try { rules = sheet.cssRules; } catch (_) { unreadable++; }
        const owner = sheet.ownerNode;
        const present = owner && document.documentElement && document.documentElement.contains(owner);
        if (sheet.href && !serializedStylesheets.has(sheet.href)) {
            const link = document.createElement('link');
            link.rel = 'stylesheet';
            link.href = sheet.href;
            if (sheet.media && sheet.media.mediaText) link.media = sheet.media.mediaText;
            link.setAttribute('data-grab-cssom', '');
            (document.head || document.documentElement).appendChild(link);
            serializedStylesheets.add(sheet.href);
        } else if (!present && rules) {
            try {
                const style = document.createElement('style');
                style.setAttribute('data-grab-cssom', '');
                style.textContent = Array.from(rules).map(rule => rule.cssText).join('\n');
                (document.head || document.documentElement).appendChild(style);
            } catch (_) { unreadable++; }
        }
    });
    (state.stylesheetUrls || []).forEach(url => {
        if (!url || serializedStylesheets.has(url)) return;
        const link = document.createElement('link');
        link.rel = 'stylesheet';
        link.href = url;
        link.setAttribute('data-grab-cssom', '');
        (document.head || document.documentElement).appendChild(link);
        serializedStylesheets.add(url);
    });
    if (state) {
        state.stylesheetCount = stylesheetCount;
        state.stylesheetOrder = stylesheetOrder;
        state.unreadableStylesheets = unreadable;
    }

    if (state) {
        state.stylesheetOrder = Array.from(document.styleSheets || []).map((sheet, index) =>
            sheet.href || (sheet.ownerNode && sheet.ownerNode.href) || `inline:${index + 1}`);
        state.stylesheetCount = document.styleSheets ? document.styleSheets.length : stylesheetCount;
        state.stylesheetDetails = Array.from(document.styleSheets || []).map((sheet, index) => {
            let rules = null;
            try { rules = Array.from(sheet.cssRules || []); } catch (_) {}
            return {
                url: sheet.href || (sheet.ownerNode && sheet.ownerNode.href) || '',
                media: sheet.media ? sheet.media.mediaText : '',
                disabled: Boolean(sheet.disabled),
                readable: rules !== null,
                ruleCount: rules ? rules.length : 0,
                order: index,
            };
        });
    }

    if (state) {
        const classifications = state.elementClassifications ||
            {content: 0, controls: 0, overlays: 0, loading: 0, decorative: 0};
        document.querySelectorAll('body *').forEach(element => {
            const classes = typeof element.className === 'string' ? element.className : '';
            const role = element.getAttribute('role') || '';
            const text = (element.textContent || '').trim();
            const protectedUi = /modal|dialog|drawer|menu|cookie|consent|popup|newsletter|overlay/i.test(classes) ||
                /modal|dialog|drawer|menu|cookie|consent|popup|newsletter|overlay/i.test(element.id || '');
            const control = /^(A|BUTTON|INPUT|SELECT|TEXTAREA|SUMMARY)$/.test(element.tagName) ||
                /button|link|menuitem|tab|checkbox|radio|slider/.test(role);
            const loading = /loading|skeleton|placeholder|spinner|shimmer/i.test(classes) ||
                element.getAttribute('aria-busy') === 'true';
            const decorative = element.getAttribute('aria-hidden') === 'true' ||
                (element.tagName === 'IMG' && !element.getAttribute('alt'));
            if (protectedUi) classifications.overlays++;
            else if (control) classifications.controls++;
            else if (loading) classifications.loading++;
            else if (decorative) classifications.decorative++;
            else if (text || element.querySelector('img,video,canvas,svg')) classifications.content++;
        });
        state.elementClassifications = classifications;
    }

    const finitePending = () => (state.network?.size || 0)
        + (state.xhr?.size || 0)
        + (state.images?.size || 0)
        + (state.videos?.size || 0)
        + (state.customElements?.size || 0)
        + (state.fonts?.size || 0)
        + (state.frames?.size || 0)
        + (state.intervals?.size || 0)
        + (state.microtasks || 0);
    const activityDeadline = performance.now() + 5000;
    let activityQuiet = 0;
    while (performance.now() < activityDeadline && activityQuiet < 3) {
        if (finitePending() === 0) activityQuiet++;
        else activityQuiet = 0;
        await new Promise(resolve => setTimeout(resolve, 100));
    }

    let resizeObserver;
    try {
        if (window.ResizeObserver && document.body) {
            let previousSize;
            resizeObserver = new ResizeObserver(entries => {
                entries.forEach(entry => {
                    const size = `${entry.contentRect.width},${entry.contentRect.height}`;
                    if (previousSize && size !== previousSize) state.layoutShifts = (state.layoutShifts || 0) + 1;
                    previousSize = size;
                });
            });
            resizeObserver.observe(document.body);
        }
    } catch (_) {}

    let previous = '';
    let stable = 0;
    for (let i = 0; i < 8 && stable < 3; i++) {
        await raf();
        const root = document.documentElement;
        const current = [root.scrollWidth, root.scrollHeight, root.clientWidth, root.clientHeight,
            ...Array.from(document.querySelectorAll('main,body')).slice(0, 2).map(el => {
                const r = el.getBoundingClientRect(); return `${r.x},${r.y},${r.width},${r.height}`;
            })].join('|');
        if (previous && current !== previous) state.layoutShifts = (state.layoutShifts || 0) + 1;
        if (current === previous) stable++; else stable = 0;
        previous = current;
    }
    resizeObserver?.disconnect();
    layoutMutationObserver?.disconnect();
    if (state) {
        state.activityQuietPolls = activityQuiet;
        state.activityDeadlineMs = 5000;
        state.stableFrames = stable;
        state.termination = stable >= 3 && activityQuiet >= 3 ? 'stable' : 'deadline';
        if (state.termination === 'stable') {
            state.terminationReason = 'stable';
        } else if ((state.network?.size || 0) > 0) {
            state.terminationReason = 'network';
        } else if ((state.xhr?.size || 0) > 0) {
            state.terminationReason = 'xhr';
        } else if ((state.images?.size || 0) > 0) {
            state.terminationReason = 'images';
        } else if ((state.videos?.size || 0) > 0) {
            state.terminationReason = 'videos';
        } else if ((state.fonts?.size || 0) > 0) {
            state.terminationReason = 'fonts';
        } else if ((state.customElements?.size || 0) > 0) {
            state.terminationReason = 'custom_elements';
        } else if ((state.frames?.size || 0) > 0) {
            state.terminationReason = 'animation_frames';
        } else if ((state.intervals?.size || 0) > 0) {
            state.terminationReason = 'intervals';
        } else if (state.domMutations && state.domMutations !== state.lastSettledDomMutations) {
            state.terminationReason = 'dom_mutations';
        } else {
            state.terminationReason = 'deadline';
        }
    }
})();
