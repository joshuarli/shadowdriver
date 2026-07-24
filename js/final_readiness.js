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
    const finalizeReveals = !window.__grabCaptureOptions ||
        window.__grabCaptureOptions.finalizeReveals !== false;
    const wait = (promise, ms) => Promise.race([promise, new Promise(resolve => setTimeout(resolve, ms))]);
    const raf = () => new Promise(resolve => requestAnimationFrame(resolve));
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

    const hiddenPattern = /animate-on-scroll|aos-init|scroll-reveal|reveal-on-scroll|fade-in/i;
    const protectedPattern = /modal|dialog|drawer|menu|cookie|consent|popup|newsletter|overlay/i;
    let hiddenContent = 0, finalized = 0;
    const hiddenContentSamples = [];
    if (finalizeReveals) document.querySelectorAll('body *').forEach(element => {
        const classes = typeof element.className === 'string' ? element.className : '';
        const style = getComputedStyle(element);
        const revealHidden = hiddenPattern.test(classes);
        const usefulContent = Boolean((element.textContent || '').trim()) ||
            Boolean(element.querySelector && element.querySelector('img, video, canvas, svg'));
        if (!revealHidden && !usefulContent) return;
        let transformHidden = false;
        if (style.transform && style.transform !== 'none') {
            const values = style.transform.match(/matrix(?:3d)?\(([^)]+)\)/);
            if (values) {
                const matrix = values[1].split(',').map(Number);
                const tx = style.transform.startsWith('matrix3d') ? matrix[12] : matrix[4];
                const ty = style.transform.startsWith('matrix3d') ? matrix[13] : matrix[5];
                const scaleX = style.transform.startsWith('matrix3d') ? matrix[0] : matrix[0];
                const scaleY = style.transform.startsWith('matrix3d') ? matrix[5] : matrix[3];
                transformHidden = (Number.isFinite(tx) && Math.abs(tx) > innerWidth) ||
                    (Number.isFinite(ty) && Math.abs(ty) > innerHeight) ||
                    scaleX === 0 || scaleY === 0;
            }
        }
        if (style.opacity !== '0' && style.visibility !== 'hidden' && !transformHidden) return;
        if (element.hasAttribute('hidden') || element.getAttribute('aria-hidden') === 'true' ||
            element.closest('[aria-hidden="true"]') ||
            (element.tagName === 'DIALOG' && !element.open) ||
            (element.tagName === 'DETAILS' && !element.open)) return;
        hiddenContent++;
        if (hiddenContentSamples.length < 8) {
            const selector = element.id ? `#${element.id}` :
                `${element.tagName.toLowerCase()}${classes ? `.${classes.trim().split(/\s+/).slice(0, 2).join('.')}` : ''}`;
            hiddenContentSamples.push(selector);
            const rect = element.getBoundingClientRect();
            state.hiddenContentBounds = state.hiddenContentBounds || [];
            state.hiddenContentBounds.push({
                selector,
                x: rect.x,
                y: rect.y,
                width: rect.width,
                height: rect.height,
            });
        }
        if (protectedPattern.test(classes) || protectedPattern.test(element.id || '')) return;
        element.classList.add('is-visible');
        element.classList.add('aos-animate');
        element.setAttribute('data-grab-reveal-finalized', '');
        state.policyChanges = state.policyChanges || [];
        if (state.policyChanges.length < 64) {
            state.policyChanges.push(`reveal:${element.id || element.tagName.toLowerCase()}`);
        }
        finalized++;
    });
    if (finalized) {
        // This narrow stylesheet is the JavaScript-free offline policy. It
        // restores content-bearing reveal states while leaving closed UI
        // protected by the class/id checks above.
        const policy = document.createElement('style');
        policy.setAttribute('data-grab-offline-policy', 'reveal-finalization');
        policy.textContent = '[data-grab-reveal-finalized]{opacity:1!important;visibility:visible!important;transform:none!important;}';
        (document.head || document.documentElement).appendChild(policy);
    }
    if (state) {
        state.hiddenContent = hiddenContent;
        state.hiddenContentSamples = hiddenContentSamples;
        state.componentFinalizations = finalized;
    }

    // Some carousel runtimes retain the inline media line-box contribution
    // from a <noscript> fallback after sizing the cell. The offline sanitizer
    // removes that fallback, so preserve only the line-box contribution on
    // recognized media cells before switching them to normal flow.
    if (finalizeReveals) document.querySelectorAll('.carousel-cell').forEach(cell => {
        if (!cell.querySelector('noscript, img, video, canvas')) return;
        if (!cell.querySelector('noscript')) return;
        const style = getComputedStyle(cell);
        const lineHeight = parseFloat(style.lineHeight);
        const fontSize = parseFloat(style.fontSize);
        if (Number.isFinite(lineHeight) && Number.isFinite(fontSize)) {
            const lineBoxContribution = Math.max(0, lineHeight - fontSize - 1);
            if (lineBoxContribution > 0) {
                cell.style.setProperty('padding-bottom', `${lineBoxContribution}px`, 'important');
            }
        }
    });

    if (finalizeReveals) document.querySelectorAll('.flickity-slider, .swiper-wrapper, [data-grab-carousel-slider]').forEach(slider => {
        const className = typeof slider.className === 'string' ? slider.className : '';
        if (!/flickity|swiper|carousel/i.test(className) && !slider.hasAttribute('data-grab-carousel-slider')) return;
        slider.style.transform = 'none';
        slider.style.left = 'auto';
        slider.style.top = 'auto';
        slider.style.position = 'relative';
        // Flickity's runtime height chain (`viewport` -> `slider` -> slide)
        // becomes stale once the runtime is removed. Let the selected slide
        // establish the intrinsic height of the static representation.
        slider.style.setProperty('height', 'auto', 'important');
        slider.setAttribute('data-grab-static-carousel', '');
        state.policyChanges = state.policyChanges || [];
        if (state.policyChanges.length < 64) state.policyChanges.push('carousel:static-gallery');
        const viewport = slider.parentElement;
        if (viewport && /flickity-viewport|swiper-container/i.test(viewport.className || '')) {
            viewport.style.setProperty('height', 'auto', 'important');
        }
        // Runtime carousel wrappers contain their slides as direct element
        // children, but sites do not use a consistent slide class (the
        // announcement bar is one common counterexample).
        const slides = Array.from(slider.children);
        const selected = slides.find(slide =>
            slide.classList.contains('is-selected') ||
            slide.classList.contains('swiper-slide-active') ||
            slide.getAttribute('aria-selected') === 'true'
        ) || slides[0];
        slides.forEach(slide => {
            slide.style.position = 'relative';
            slide.style.left = 'auto';
            slide.style.top = 'auto';
            slide.style.transform = 'none';
            if (selected && slide !== selected) {
                slide.style.display = 'none';
                slide.setAttribute('aria-hidden', 'true');
            } else {
                slide.style.display = '';
                slide.removeAttribute('aria-hidden');
            }
        });
        state.componentFinalizations = (state.componentFinalizations || 0) + 1;
    });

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
