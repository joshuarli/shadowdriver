"use strict";
(async () => {
    const state = window.__grabReadinessState ?? {};
    const ownerHref = (sheet) => {
        const owner = sheet.ownerNode;
        return owner instanceof HTMLLinkElement ? owner.href : null;
    };
    let layoutMutationObserver = null;
    try {
        const { body } = document;
        if (typeof MutationObserver !== "undefined" && body !== null) {
            layoutMutationObserver = new MutationObserver((records) => {
                state.layoutShifts = (state.layoutShifts ?? 0) + records.length;
            });
            layoutMutationObserver.observe(body, {
                attributeFilter: ["class", "style"],
                attributes: true,
                subtree: true,
            });
        }
    }
    catch {
        // Mutation tracking must not break readiness on locked-down pages.
    }
    const wait = (promise, ms) => Promise.race([
        promise,
        new Promise((resolve) => {
            window.setTimeout(resolve, ms);
        }),
    ]);
    // Chromium can defer requestAnimationFrame indefinitely for backgrounded tabs.
    // Layout sampling still gains a frame when one is available.
    // Progress must stay bounded when the tab is not scheduled for painting.
    const raf = () => Promise.race([
        new Promise((resolve) => {
            window.requestAnimationFrame(resolve);
        }),
        new Promise((resolve) => {
            window.setTimeout(resolve, 100);
        }),
    ]);
    const waitFonts = async () => {
        try {
            if (document.fonts !== undefined) {
                await wait(document.fonts.ready, 5000);
            }
        }
        catch {
            // Font loading must not block readiness.
        }
        const deadline = performance.now() + 5000;
        while ((state.fonts?.size ?? 0) > 0 && performance.now() < deadline) {
            // oxlint-disable-next-line eslint/no-await-in-loop -- font settlement must be polled sequentially until the deadline
            await new Promise((resolve) => {
                window.setTimeout(resolve, 100);
            });
        }
    };
    // Videos without a usable source or with preload="none" fire no media event, so
    // readiness reads the element state and waits only while Chromium loads metadata.
    const loadingVideos = () => [...document.querySelectorAll("video")].filter((video) => video.readyState === HTMLMediaElement.HAVE_NOTHING &&
        video.networkState === HTMLMediaElement.NETWORK_LOADING).length;
    const waitVideos = async () => {
        const deadline = performance.now() + 5000;
        while (loadingVideos() > 0 && performance.now() < deadline) {
            // oxlint-disable-next-line eslint/no-await-in-loop -- media state must be polled sequentially until the deadline
            await new Promise((resolve) => {
                window.setTimeout(resolve, 100);
            });
        }
    };
    await waitFonts();
    const decodeImages = () => {
        const images = [...document.images];
        return Promise.all(images.map(async (image) => {
            try {
                await image.decode();
            }
            catch {
                // Broken images must not block readiness.
            }
        }));
    };
    await wait(decodeImages(), 5000);
    const forceObservers = window.__grabForceObservers;
    if (forceObservers !== undefined) {
        for (let index = 0; index < 3; index += 1) {
            forceObservers();
            // oxlint-disable-next-line eslint/no-await-in-loop -- observer kicks must settle sequentially before re-checking
            await new Promise((resolve) => {
                window.setTimeout(resolve, 100);
            });
        }
        await wait(decodeImages(), 5000);
        await waitFonts();
    }
    await waitVideos();
    if (document.adoptedStyleSheets.length > 0 && state.documentAdoptedSerialized !== true) {
        for (const sheet of document.adoptedStyleSheets) {
            try {
                const style = document.createElement("style");
                style.setAttribute("data-grab-adopted-cssom", "");
                style.textContent = [...sheet.cssRules].map((rule) => rule.cssText).join("\n");
                (document.head ?? document.documentElement).append(style);
            }
            catch {
                // A locked-down stylesheet must not break readiness.
            }
        }
        state.documentAdoptedSerialized = true;
    }
    let stylesheetCount = 0;
    let unreadable = 0;
    const stylesheetOrder = [];
    const serializedStylesheets = new Set([...document.querySelectorAll('link[rel~="stylesheet"][href]')].map((link) => link.href));
    for (const sheet of document.styleSheets) {
        stylesheetCount += 1;
        stylesheetOrder.push(sheet.href ?? ownerHref(sheet) ?? `inline:${stylesheetCount}`);
        let rules = null;
        try {
            rules = sheet.cssRules;
        }
        catch {
            unreadable += 1;
        }
        const owner = sheet.ownerNode;
        const present = owner !== null && document.documentElement.contains(owner);
        if (sheet.href !== null && !serializedStylesheets.has(sheet.href)) {
            const link = document.createElement("link");
            link.rel = "stylesheet";
            link.href = sheet.href;
            if (sheet.media.mediaText !== "") {
                link.media = sheet.media.mediaText;
            }
            link.setAttribute("data-grab-cssom", "");
            (document.head ?? document.documentElement).append(link);
            serializedStylesheets.add(sheet.href);
        }
        else if (!present && rules !== null) {
            try {
                const style = document.createElement("style");
                style.setAttribute("data-grab-cssom", "");
                style.textContent = [...rules].map((rule) => rule.cssText).join("\n");
                (document.head ?? document.documentElement).append(style);
            }
            catch {
                unreadable += 1;
            }
        }
    }
    for (const url of state.stylesheetUrls ?? []) {
        if (url === "" || serializedStylesheets.has(url)) {
            continue;
        }
        const link = document.createElement("link");
        link.rel = "stylesheet";
        link.href = url;
        link.setAttribute("data-grab-cssom", "");
        (document.head ?? document.documentElement).append(link);
        serializedStylesheets.add(url);
    }
    state.stylesheetCount = stylesheetCount;
    state.stylesheetOrder = stylesheetOrder;
    state.unreadableStylesheets = unreadable;
    state.stylesheetOrder = [...document.styleSheets].map((sheet, index) => sheet.href ?? ownerHref(sheet) ?? `inline:${index + 1}`);
    state.stylesheetCount = document.styleSheets.length;
    state.stylesheetDetails = [...document.styleSheets].map((sheet, index) => {
        let detailRules = null;
        try {
            detailRules = [...sheet.cssRules];
        }
        catch {
            // Cross-origin sheets cannot be read; keep the unreadable marker.
        }
        return {
            disabled: sheet.disabled,
            media: sheet.media.mediaText,
            order: index,
            readable: detailRules !== null,
            ruleCount: detailRules?.length ?? 0,
            url: sheet.href ?? ownerHref(sheet) ?? "",
        };
    });
    const classifications = state.elementClassifications ?? {
        content: 0,
        controls: 0,
        decorative: 0,
        loading: 0,
        overlays: 0,
    };
    for (const element of document.querySelectorAll("body *")) {
        const className = Reflect.get(element, "className");
        const classes = typeof className === "string" ? className : "";
        const role = element.getAttribute("role") ?? "";
        const text = (element.textContent ?? "").trim();
        const protectedUi = /modal|dialog|drawer|menu|cookie|consent|popup|newsletter|overlay/iu.test(classes) ||
            /modal|dialog|drawer|menu|cookie|consent|popup|newsletter|overlay/iu.test(element.id);
        const control = /^(A|BUTTON|INPUT|SELECT|TEXTAREA|SUMMARY)$/u.test(element.tagName) ||
            /button|link|menuitem|tab|checkbox|radio|slider/u.test(role);
        const loading = /loading|skeleton|placeholder|spinner|shimmer/iu.test(classes) ||
            element.getAttribute("aria-busy") === "true";
        const decorative = element.getAttribute("aria-hidden") === "true" ||
            (element.tagName === "IMG" && (element.getAttribute("alt") ?? "") === "");
        if (protectedUi) {
            classifications.overlays += 1;
        }
        else if (control) {
            classifications.controls += 1;
        }
        else if (loading) {
            classifications.loading += 1;
        }
        else if (decorative) {
            classifications.decorative += 1;
        }
        else if (text !== "" || element.querySelector("img,video,canvas,svg") !== null) {
            classifications.content += 1;
        }
    }
    state.elementClassifications = classifications;
    const finitePending = () => (state.network?.size ?? 0) +
        (state.xhr?.size ?? 0) +
        (state.images?.size ?? 0) +
        loadingVideos() +
        (state.customElements?.size ?? 0) +
        (state.fonts?.size ?? 0) +
        (state.frames?.size ?? 0) +
        (state.intervals?.size ?? 0) +
        (state.microtasks ?? 0);
    const activityDeadline = performance.now() + 5000;
    let activityQuiet = 0;
    while (performance.now() < activityDeadline && activityQuiet < 3) {
        if (finitePending() === 0) {
            activityQuiet += 1;
        }
        else {
            activityQuiet = 0;
        }
        // oxlint-disable-next-line eslint/no-await-in-loop -- activity polls must run sequentially to observe settling
        await new Promise((resolve) => {
            window.setTimeout(resolve, 100);
        });
    }
    let resizeObserver = null;
    try {
        const { body } = document;
        if (typeof ResizeObserver !== "undefined" && body !== null) {
            let previousSize = null;
            resizeObserver = new ResizeObserver((entries) => {
                for (const entry of entries) {
                    const size = `${entry.contentRect.width},${entry.contentRect.height}`;
                    if (previousSize !== null && size !== previousSize) {
                        state.layoutShifts = (state.layoutShifts ?? 0) + 1;
                    }
                    previousSize = size;
                }
            });
            resizeObserver.observe(body);
        }
    }
    catch {
        // Resize tracking must not break readiness on locked-down pages.
    }
    let previous = "";
    let stable = 0;
    for (let index = 0; index < 8 && stable < 3; index += 1) {
        // oxlint-disable-next-line eslint/no-await-in-loop -- frame samples must be sequential rAF delays to detect stability
        await raf();
        const root = document.documentElement;
        const current = [
            root.scrollWidth,
            root.scrollHeight,
            root.clientWidth,
            root.clientHeight,
            ...[...document.querySelectorAll("main,body")].slice(0, 2).map((element) => {
                const rect = element.getBoundingClientRect();
                return `${rect.x},${rect.y},${rect.width},${rect.height}`;
            }),
        ].join("|");
        if (previous !== "" && current !== previous) {
            state.layoutShifts = (state.layoutShifts ?? 0) + 1;
        }
        if (current === previous) {
            stable += 1;
        }
        else {
            stable = 0;
        }
        previous = current;
    }
    resizeObserver?.disconnect();
    layoutMutationObserver?.disconnect();
    state.activityQuietPolls = activityQuiet;
    state.activityDeadlineMs = 5000;
    state.stableFrames = stable;
    state.pendingVideos = loadingVideos();
    state.termination = stable >= 3 && activityQuiet >= 3 ? "stable" : "deadline";
    if (state.termination === "stable") {
        state.terminationReason = "stable";
    }
    else if ((state.network?.size ?? 0) > 0) {
        state.terminationReason = "network";
    }
    else if ((state.xhr?.size ?? 0) > 0) {
        state.terminationReason = "xhr";
    }
    else if ((state.images?.size ?? 0) > 0) {
        state.terminationReason = "images";
    }
    else if (state.pendingVideos > 0) {
        state.terminationReason = "videos";
    }
    else if ((state.fonts?.size ?? 0) > 0) {
        state.terminationReason = "fonts";
    }
    else if ((state.customElements?.size ?? 0) > 0) {
        state.terminationReason = "custom_elements";
    }
    else if ((state.frames?.size ?? 0) > 0) {
        state.terminationReason = "animation_frames";
    }
    else if ((state.intervals?.size ?? 0) > 0) {
        state.terminationReason = "intervals";
    }
    else if ((state.domMutations ?? 0) !== 0 &&
        state.domMutations !== state.lastSettledDomMutations) {
        state.terminationReason = "dom_mutations";
    }
    else {
        state.terminationReason = "deadline";
    }
})();
