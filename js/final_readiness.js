(async () => {
    const state = window.__grabReadinessState || {};
    const wait = (promise, ms) => Promise.race([promise, new Promise(resolve => setTimeout(resolve, ms))]);
    const raf = () => new Promise(resolve => requestAnimationFrame(resolve));

    try { if (document.fonts) await wait(document.fonts.ready, 5000); } catch (_) {}
    const images = Array.from(document.images || []);
    await wait(Promise.all(images.map(image => image.decode ? image.decode().catch(() => {}) : Promise.resolve())), 5000);

    if (window.__grabForceObservers) {
        for (let i = 0; i < 3; i++) {
            window.__grabForceObservers();
            await new Promise(resolve => setTimeout(resolve, 100));
        }
    }

    let stylesheetCount = 0, unreadable = 0;
    const serializedStylesheets = new Set(Array.from(document.querySelectorAll('link[rel~="stylesheet"][href]'))
        .map(link => link.href));
    Array.from(document.styleSheets || []).forEach(sheet => {
        stylesheetCount++;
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
    if (state) { state.stylesheetCount = stylesheetCount; state.unreadableStylesheets = unreadable; }

    const hiddenPattern = /animate-on-scroll|aos-init|scroll-reveal|reveal-on-scroll|fade-in/i;
    const protectedPattern = /modal|dialog|drawer|menu|cookie|consent|popup|newsletter|overlay/i;
    let hiddenContent = 0, finalized = 0;
    document.querySelectorAll('body *').forEach(element => {
        const classes = typeof element.className === 'string' ? element.className : '';
        if (!hiddenPattern.test(classes)) return;
        const style = getComputedStyle(element);
        if (style.opacity !== '0' && style.visibility !== 'hidden') return;
        hiddenContent++;
        if (protectedPattern.test(classes) || protectedPattern.test(element.id || '')) return;
        element.classList.add('is-visible');
        element.classList.add('aos-animate');
        finalized++;
    });
    if (state) { state.hiddenContent = hiddenContent; state.componentFinalizations = finalized; }

    document.querySelectorAll('.flickity-slider, .swiper-wrapper, [data-grab-carousel-slider]').forEach(slider => {
        const className = typeof slider.className === 'string' ? slider.className : '';
        if (!/flickity|swiper|carousel/i.test(className) && !slider.hasAttribute('data-grab-carousel-slider')) return;
        slider.style.transform = 'none';
        slider.style.left = 'auto';
        slider.style.top = 'auto';
        slider.setAttribute('data-grab-static-carousel', '');
        const slides = Array.from(slider.children).filter(slide =>
            /flickity|swiper|slide|media/i.test(typeof slide.className === 'string' ? slide.className : '')
        );
        const selected = slides.find(slide =>
            slide.classList.contains('is-selected') ||
            slide.classList.contains('swiper-slide-active') ||
            slide.getAttribute('aria-selected') === 'true'
        );
        slides.forEach(slide => {
            if (!/flickity|swiper|slide|media/i.test(typeof slide.className === 'string' ? slide.className : '')) return;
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
        if (selected && slider.parentElement && /flickity-viewport|swiper-container/i.test(slider.parentElement.className || '')) {
            const height = Math.ceil(selected.getBoundingClientRect().height);
            if (height > 0) slider.parentElement.style.height = `${height}px`;
        }
        state.componentFinalizations = (state.componentFinalizations || 0) + 1;
    });

    let previous = '';
    let stable = 0;
    for (let i = 0; i < 8 && stable < 3; i++) {
        await raf();
        const root = document.documentElement;
        const current = [root.scrollWidth, root.scrollHeight, root.clientWidth, root.clientHeight,
            ...Array.from(document.querySelectorAll('main,body')).slice(0, 2).map(el => {
                const r = el.getBoundingClientRect(); return `${r.x},${r.y},${r.width},${r.height}`;
            })].join('|');
        if (current === previous) stable++; else stable = 0;
        previous = current;
    }
    if (state) state.termination = stable >= 3 ? 'stable' : 'deadline';
})();
