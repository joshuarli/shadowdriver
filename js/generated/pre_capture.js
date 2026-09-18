"use strict";
// oxlint-disable-next-line eslint/require-await, typescript/require-await -- CDP eval_optional awaits the IIFE promise; the async wrapper preserves completion semantics.
(async () => {
    const readPublicationParam = () => {
        const nextData = window.__NEXT_DATA__;
        if (nextData === null || typeof nextData !== "object") {
            return "";
        }
        if (!("props" in nextData)) {
            return "";
        }
        const props = Reflect.get(nextData, "props");
        if (props === null || typeof props !== "object") {
            return "";
        }
        if (!("pageProps" in props)) {
            return "";
        }
        const pageProps = Reflect.get(props, "pageProps");
        if (pageProps === null || typeof pageProps !== "object") {
            return "";
        }
        if (!("publication" in pageProps)) {
            return "";
        }
        const publication = Reflect.get(pageProps, "publication");
        if (publication === null || typeof publication !== "object") {
            return "";
        }
        if (!("id" in publication)) {
            return "";
        }
        const publicationId = Reflect.get(publication, "id");
        if (typeof publicationId === "string") {
            if (publicationId === "") {
                return "";
            }
            return `&override_publication_id=${publicationId}`;
        }
        if (typeof publicationId === "number" && publicationId !== 0) {
            return `&override_publication_id=${String(publicationId)}`;
        }
        return "";
    };
    const readChromeShadowRoot = (host) => {
        if (typeof chrome === "undefined" || chrome === undefined) {
            return null;
        }
        const { dom } = chrome;
        if (dom === undefined) {
            return null;
        }
        const opener = dom.openOrClosedShadowRoot;
        if (typeof opener !== "function") {
            return null;
        }
        return opener(host);
    };
    const readSheetText = (sheet) => {
        const sheetMap = window._grabSheetText;
        if (sheetMap !== undefined && sheetMap.has(sheet)) {
            return sheetMap.get(sheet) ?? "";
        }
        try {
            return [...sheet.cssRules].map((rule) => rule.cssText).join("\n");
        }
        catch {
            // Cross-origin or locked sheets cannot be read; skip them.
            return "";
        }
    };
    const appendAdoptedStyles = (root, target) => {
        const adopted = root.adoptedStyleSheets;
        if (adopted.length === 0) {
            return;
        }
        for (const sheet of adopted) {
            const text = readSheetText(sheet);
            if (text === "") {
                continue;
            }
            const styleElement = document.createElement("style");
            styleElement.textContent = text;
            target.append(styleElement);
        }
    };
    const preserveSelectOptions = (select) => {
        for (const option of select.options) {
            if (option.selected) {
                option.setAttribute("selected", "");
            }
        }
    };
    try {
        // Restore capture-only viewport scaling before serializing HTML.
        // The scale lets browser-side lazy-load checks see the full document.
        // It is not authored page state and would otherwise distort the offline layout.
        for (const mutation of (window.__grabTemporaryMutations ?? []).toReversed()) {
            const { element } = mutation;
            const style = Reflect.get(element, "style");
            if (!(style instanceof CSSStyleDeclaration)) {
                continue;
            }
            for (const property of mutation.properties) {
                if (property.value === "") {
                    style.removeProperty(property.name);
                }
                else {
                    style.setProperty(property.name, property.value, property.priority);
                }
            }
            for (const attribute of mutation.attributes) {
                if (attribute.value === null || attribute.value === undefined) {
                    element.removeAttribute(attribute.name);
                }
                else {
                    element.setAttribute(attribute.name, attribute.value);
                }
            }
        }
        window.__grabTemporaryMutations = [];
        const readiness = window.__grabReadinessState;
        if (readiness !== undefined) {
            readiness.policyChanges.push("temporary-mutations:restored");
        }
        // -- blob-backed video source injection --
        // Substack and some other video hosts create blob:// URLs (via URL.createObjectURL).
        // Those blob URLs are set as <video> src but are ephemeral browser-memory references.
        // Ephemeral references cannot be downloaded via HTTP.
        // Fetching the blob itself fails for MediaSource-backed videos.
        // Large files would also make direct fetching impractically slow.
        // Reconstruct the original source URL from data attributes and inject <source> children.
        // Preload fetches these URLs while the CDP network collector captures the responses at drain time.
        const srcCandidates = [];
        for (const video of document.querySelectorAll('video[src^="blob:"]')) {
            const videoId = video.getAttribute("data-video-id");
            if (videoId === null || videoId === "") {
                continue;
            }
            // Build the API URL.
            // When override_publication_id is required, look it up in Substack runtime globals.
            // Omit the parameter otherwise because the API may still serve the video without it.
            let publicationParam = "";
            try {
                publicationParam = readPublicationParam();
            }
            catch {
                // Runtime globals may be locked down; omit the param.
            }
            const mp4Url = `https://${location.host}/api/v1/video/upload/${videoId}/src?type=mp4${publicationParam}`;
            // Only add the source element when no source for this videoId exists yet.
            // Never inject a duplicate.
            const existing = video.querySelector(`source[src*="${videoId}"]`);
            if (existing === null) {
                const sourceElement = document.createElement("source");
                sourceElement.setAttribute("src", mp4Url);
                sourceElement.setAttribute("type", "video/mp4");
                video.append(sourceElement);
                srcCandidates.push(mp4Url);
            }
            // Remove the blob src so the element falls back to <source> children in the offline copy.
            // Blob URLs are dead outside the live page.
            video.removeAttribute("src");
        }
        // Trigger fetch() on the constructed URLs.
        // Responses then flow through the browser network stack for capture by CDP drain_bodies.
        // Fire-and-forget: never block capture on video download completion.
        const FETCH_TIMEOUT = 15_000;
        for (const candidate of srcCandidates) {
            try {
                const controller = new AbortController();
                const timer = window.setTimeout(() => {
                    controller.abort();
                }, FETCH_TIMEOUT);
                void fetch(candidate, { mode: "no-cors", signal: controller.signal })
                    .catch(() => {
                    // CDP drain_bodies still captures the response body even when the fetch rejects.
                })
                    .finally(() => {
                    window.clearTimeout(timer);
                });
            }
            catch (error) {
                console.error(`grab: video source fetch failed for ${candidate}`, error);
            }
        }
    }
    catch (error) {
        console.error("grab: video source injection error", error);
    }
    try {
        // -- scroll unlock --
        // Modal banners (cookie consent, newsletter popups, interstitials) often lock scrolling.
        // They set overflow: hidden on <body> or <html> while the modal is open.
        // Strip these inline styles so the saved page stays scrollable.
        document.documentElement.style.removeProperty("overflow");
        document.documentElement.style.removeProperty("overflow-x");
        document.documentElement.style.removeProperty("overflow-y");
        if (document.body !== null) {
            document.body.style.removeProperty("overflow");
            document.body.style.removeProperty("overflow-x");
            document.body.style.removeProperty("overflow-y");
        }
        // -- input value preservation --
        // Save current form control values as attributes.
        // Persisted attributes carry the values into the offline copy.
        for (const control of document.querySelectorAll("input, textarea, select")) {
            if (control instanceof HTMLInputElement &&
                (control.type === "checkbox" || control.type === "radio")) {
                if (control.checked) {
                    control.setAttribute("checked", "");
                }
            }
            else if (control instanceof HTMLSelectElement) {
                preserveSelectOptions(control);
            }
            else if (control instanceof HTMLInputElement || control instanceof HTMLTextAreaElement) {
                control.setAttribute("value", control.value);
            }
        }
        // -- video poster capture --
        // Videos without an explicit poster attribute reuse their current frame.
        // Draw that frame to a canvas and use it as the poster.
        for (const video of document.querySelectorAll("video")) {
            const poster = video.getAttribute("poster");
            if (poster !== null && poster !== "") {
                continue;
            }
            if (video.videoWidth === 0 || video.videoHeight === 0) {
                continue;
            }
            const posterCanvas = document.createElement("canvas");
            posterCanvas.width = video.videoWidth;
            posterCanvas.height = video.videoHeight;
            try {
                const context = posterCanvas.getContext("2d");
                if (context === null) {
                    continue;
                }
                context.drawImage(video, 0, 0, posterCanvas.width, posterCanvas.height);
                video.setAttribute("poster", posterCanvas.toDataURL("image/png"));
            }
            catch {
                // Tainted or detached videos cannot provide a poster; skip them.
            }
        }
        // -- picture element simplification --
        // Resolve <picture> + <source> to a plain <img>.
        // The offline copy avoids redundant <source> elements the browser cannot use.
        for (const picture of document.querySelectorAll("picture")) {
            const image = picture.querySelector("img");
            if (image === null) {
                continue;
            }
            let resolvedSource = image.currentSrc;
            if (resolvedSource === "") {
                resolvedSource = image.src;
            }
            if (resolvedSource === "") {
                const sources = [...picture.querySelectorAll("source")].toReversed();
                const found = sources.find((candidate) => candidate.srcset !== "" || candidate.src !== "");
                if (found !== undefined) {
                    resolvedSource = found.srcset === "" ? found.src : found.srcset;
                }
            }
            if (resolvedSource !== "") {
                image.src = resolvedSource;
            }
            if (picture.parentElement !== null) {
                picture.parentElement.insertBefore(image, picture);
                picture.remove();
            }
        }
        // Picture simplification can change the selected slide intrinsic height.
        // That change postdates the readiness-pass carousel measurement.
        // Recalculate only carousels already marked for static offline output.
        // Authored layout containers remain untouched.
        for (const slider of document.querySelectorAll("[data-grab-static-carousel]")) {
            if (!(slider instanceof HTMLElement) && !(slider instanceof SVGElement)) {
                continue;
            }
            const viewport = slider.parentElement;
            if (viewport === null) {
                continue;
            }
            if (/flickity-viewport|swiper-container/iu.test(viewport.className)) {
                // Keep the static carousel in normal flow after picture simplification.
                // The selected slide supplies its intrinsic height instead of stale runtime geometry.
                slider.style.position = "relative";
                viewport.style.setProperty("height", "auto", "important");
                slider.style.setProperty("height", "auto", "important");
            }
        }
        // -- canvas rasterization --
        // Convert canvas elements to data URIs.
        // Data URIs carry canvas content into the offline copy.
        // Tainted canvases (cross-origin drawImage) throw on toDataURL and are skipped.
        const canvasStore = [];
        window._grabCanvases = canvasStore;
        const canvases = [...document.querySelectorAll("canvas")];
        for (const [canvasIndex, canvasElement] of canvases.entries()) {
            try {
                canvasStore.push(canvasElement.toDataURL("image/png"));
                canvasElement.setAttribute("data-grab-canvas", String(canvasIndex));
            }
            catch {
                // Tainted canvases throw on toDataURL; skip them.
            }
        }
        // -- shadow DOM serialization --
        // Shadow DOM content is invisible to outerHTML.
        // Walk every shadow root and clone it as a <template shadowrootmode="open"> child.
        // Host elements then carry their shadow content in the captured HTML.
        for (const host of document.querySelectorAll("*")) {
            let root = null;
            try {
                root = host.shadowRoot;
            }
            catch {
                // Reading shadowRoot may throw for locked-down hosts; skip them.
                continue;
            }
            if (root === null) {
                try {
                    root = readChromeShadowRoot(host);
                }
                catch {
                    // The chrome helper may throw for detached hosts; treat as no root.
                }
            }
            if (root === null) {
                continue;
            }
            const template = document.createElement("template");
            template.setAttribute("shadowrootmode", root.mode);
            for (const child of root.childNodes) {
                template.content.append(child.cloneNode(true));
            }
            // Collect adopted stylesheets.
            // Constructed CSSStyleSheet objects attach via shadowRoot.adoptedStyleSheets.
            // Prefer tracked text from the CSSStyleSheet shims when available.
            // Fall back to reading cssRules otherwise.
            appendAdoptedStyles(root, template.content);
            host.append(template);
        }
        // Closed roots stay hidden from host.shadowRoot by design.
        // The document-start attachShadow hook retains a capture-only handle.
        // Serialized handles preserve rendered content and adopted styles too.
        const closedEntries = window.__grabClosedShadowRoots ?? [];
        for (const entry of closedEntries) {
            const { host: closedHost, root: closedRoot } = entry;
            if (closedHost.querySelector("template[shadowrootmode]") !== null) {
                continue;
            }
            const container = document.createElement("div");
            container.setAttribute("data-grab-shadow-root", "closed");
            for (const child of closedRoot.childNodes) {
                container.append(child.cloneNode(true));
            }
            appendAdoptedStyles(closedRoot, container);
            closedHost.append(container);
        }
        // -- computed-style hidden element detection + overlay removal --
        // The HTML rewriter removes elements with inline display:none or visibility:hidden.
        // Stylesheet-driven hiding via CSS classes or rules would otherwise be missed.
        // Fixed-position overlays (cookie banners, newsletter popups, interstitials) also obscure content.
        // Walk all body elements once, calling getComputedStyle per element.
        // This logic adapts SingleFile testHiddenElement and preProcessDoc behavior.
        if (document.body !== null) {
            const COOKIE_WORDS = /cookie|consent|gdpr|ccpa|privacy|this site uses|we use|accept all|manage prefer/iu;
            const OVERLAY_IDS = /cookie|consent|gdpr|ccpa|newsletter|subscribe|popup|modal|overlay|banner|interstitial|dialog/iu;
            const RESOURCE_TAG = /^(LINK|STYLE|META|BASE|TITLE)$/u;
            const PROTECTED_UI = /modal|dialog|drawer|menu|tooltip|cookie|consent|popup|newsletter|overlay/iu;
            const LOADING_UI = /loading|skeleton|placeholder|spinner|shimmer/iu;
            const markHiddenElement = (element, computed, classText, roleText) => {
                if (RESOURCE_TAG.test(element.tagName)) {
                    return;
                }
                const uiIdentity = `${element.id} ${classText} ${roleText}`;
                if (PROTECTED_UI.test(uiIdentity)) {
                    return;
                }
                if (LOADING_UI.test(uiIdentity) || element.getAttribute("aria-busy") === "true") {
                    return;
                }
                if (computed.display !== "none") {
                    return;
                }
                element.setAttribute("data-grab-hidden", "");
            };
            const markOverlayElement = (element, computed, classText, roleText) => {
                if (computed.position !== "fixed" && computed.position !== "sticky") {
                    return;
                }
                if (!(Number(computed.zIndex) >= 1000)) {
                    return;
                }
                // Fixed overlays announce themselves through cookie and popup signals.
                const idText = element.id.toLowerCase();
                const clsText = classText.toLowerCase();
                const roleLower = roleText.toLowerCase();
                const isOverlay = OVERLAY_IDS.test(idText) || OVERLAY_IDS.test(clsText) || OVERLAY_IDS.test(roleLower);
                if (!isOverlay) {
                    return;
                }
                // Confirm with text content: genuine cookie and popup banners mention cookies, consent, or signups.
                const text = (element.textContent ?? "").slice(0, 200);
                if (!COOKIE_WORDS.test(text)) {
                    return;
                }
                element.setAttribute("data-grab-overlay", "");
            };
            const classifyBodyElement = (element) => {
                try {
                    const computed = getComputedStyle(element);
                    // Hidden by display:none.
                    // Resource elements never render by design, yet their serialized links and styles still control the offline page.
                    const classText = element.getAttribute("class") ?? "";
                    const roleText = element.getAttribute("role") ?? "";
                    markHiddenElement(element, computed, classText, roleText);
                    markOverlayElement(element, computed, classText, roleText);
                }
                catch {
                    // Detached elements may throw in getComputedStyle; skip them.
                }
            };
            const descendants = document.body.querySelectorAll("*");
            for (const element of descendants) {
                classifyBodyElement(element);
            }
        }
    }
    catch {
        // Best-effort fixups must not break capture.
    }
})();
