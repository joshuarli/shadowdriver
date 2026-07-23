// Pre-capture DOM fixups that run after lazy load + DOM settle, right
// before HTML extraction. These modify the DOM in-place so outerHTML
// includes the fixup results.
(async () => {
    try {
        // Restore capture-only viewport scaling before serializing HTML. The
        // scale makes browser-side lazy-load checks see the full document but
        // is not authored page state and would otherwise distort the offline
        // layout.
        (window.__grabTemporaryMutations || []).reverse().forEach(function (mutation) {
            var element = mutation.element;
            if (!element || !element.style) return;
            mutation.properties.forEach(function (property) {
                if (property.value) element.style.setProperty(property.name, property.value, property.priority);
                else element.style.removeProperty(property.name);
            });
            (mutation.attributes || []).forEach(function (attribute) {
                if (attribute.value === null || attribute.value === undefined) element.removeAttribute(attribute.name);
                else element.setAttribute(attribute.name, attribute.value);
            });
        });
        window.__grabTemporaryMutations = [];
        if (window.__grabReadinessState) {
            window.__grabReadinessState.policyChanges = window.__grabReadinessState.policyChanges || [];
            window.__grabReadinessState.policyChanges.push('temporary-mutations:restored');
        }

        // -- blob-backed video source injection --
        // Substack and some other video hosts create blob:// URLs (via
        // URL.createObjectURL) and set them as <video> src. Blob URLs are
        // ephemeral browser-memory references and can't be downloaded via
        // HTTP. Instead of trying to fetch the blob itself (which fails for
        // MediaSource-backed videos and is impractically slow for large
        // files), reconstruct the original source URL from data attributes
        // and inject <source> children. Preload fetches these, and the CDP
        // network collector captures the responses at drain time.
        var srcCandidates = [];
        document.querySelectorAll('video[src^="blob:"]').forEach(function (v) {
            var videoId = v.getAttribute('data-video-id');
            if (!videoId) return;
            // Build the API URL. If override_publication_id is required,
            // try to find it from Substack's runtime globals; omit it
            // otherwise (the API may still serve the video without it).
            var pubParam = '';
            try {
                var nd = window.__NEXT_DATA__;
                var pubId = nd && nd.props && nd.props.pageProps && nd.props.pageProps.publication && nd.props.pageProps.publication.id;
                if (pubId) pubParam = '&override_publication_id=' + pubId;
            } catch (_) {}
            var mp4Url = 'https://' + location.host + '/api/v1/video/upload/' + videoId + '/src?type=mp4' + pubParam;
            // Only add the source element if one for this videoId doesn't
            // already exist. Don't inject a duplicate.
            var existing = v.querySelector('source[src*="' + videoId + '"]');
            if (!existing) {
                var s = document.createElement('source');
                s.setAttribute('src', mp4Url);
                s.setAttribute('type', 'video/mp4');
                v.appendChild(s);
                srcCandidates.push(mp4Url);
            }
            // Remove the blob src so the element falls back to <source>
            // children in the offline copy. Blob URLs are dead outside the
            // live page.
            v.removeAttribute('src');
        });
        // Trigger fetch() on the constructed URLs so responses flow through
        // the browser network stack and are captured by CDP drain_bodies.
        // Fire-and-forget — don't block capture on video download completion.
        var FETCH_TIMEOUT = 15000;
        srcCandidates.forEach(function (u) {
            try {
                var ctrl = new AbortController();
                var timer = setTimeout(function () { ctrl.abort(); }, FETCH_TIMEOUT);
                fetch(u, {mode: 'no-cors', signal: ctrl.signal})
                    .catch(function (e) {
                        // CDP drain_bodies will still capture the response
                        // body even if the fetch promise rejects.
                    })
                    .finally(function () { clearTimeout(timer); });
            } catch (e) {
                console.error('grab: video source fetch failed for ' + u, e);
            }
        });
    } catch (e) {
        console.error('grab: video source injection error', e);
    }

    try {
        // -- scroll unlock --
        // Modal banners (cookie consent, newsletter popups, interstitials)
        // often set overflow: hidden on <body> or <html> to block
        // scrolling while the modal is open. Strip these inline styles
        // so the saved page is scrollable.
        document.documentElement.style.removeProperty("overflow");
        document.documentElement.style.removeProperty("overflow-x");
        document.documentElement.style.removeProperty("overflow-y");
        if (document.body) {
            document.body.style.removeProperty("overflow");
            document.body.style.removeProperty("overflow-x");
            document.body.style.removeProperty("overflow-y");
        }

        // -- input value preservation --
        // Save current form control values as attributes so they survive
        // into the offline copy.
        document.querySelectorAll("input, textarea, select").forEach(function (el) {
            if (el.tagName === "INPUT" && (el.type === "checkbox" || el.type === "radio")) {
                if (el.checked) el.setAttribute("checked", "");
            } else if (el.tagName === "SELECT") {
                Array.from(el.options).forEach(function (opt) {
                    if (opt.selected) opt.setAttribute("selected", "");
                });
            } else {
                el.setAttribute("value", el.value);
            }
        });

        // -- video poster capture --
        // For videos without an explicit poster attribute, draw the
        // current frame to a canvas and use it as the poster.
        document.querySelectorAll("video").forEach(function (v) {
            if (!v.getAttribute("poster") && v.videoWidth && v.videoHeight) {
                var c = document.createElement("canvas");
                c.width = v.videoWidth;
                c.height = v.videoHeight;
                try {
                    c.getContext("2d").drawImage(v, 0, 0, c.width, c.height);
                    v.setAttribute("poster", c.toDataURL("image/png"));
                } catch (_) {}
            }
        });

        // -- picture element simplification --
        // Resolve <picture> + <source> to a plain <img> so the offline
        // copy doesn't have redundant <source> elements the browser
        // can't use.
        document.querySelectorAll("picture").forEach(function (pic) {
            var img = pic.querySelector("img");
            if (!img) return;
            var src = img.currentSrc || img.src;
            if (!src) {
                var sources = Array.from(pic.querySelectorAll("source")).reverse();
                var found = sources.find(function (s) { return s.srcset || s.src; });
                if (found) src = found.srcset || found.src;
            }
            if (src) img.src = src;
            if (pic.parentElement) {
                pic.parentElement.insertBefore(img, pic);
                pic.remove();
            }
        });

        // Picture simplification can change the selected slide's intrinsic
        // height after the readiness pass measured the carousel. Recalculate
        // only carousels already marked for static offline output so authored
        // layout containers remain untouched.
        document.querySelectorAll("[data-grab-static-carousel]").forEach(function (slider) {
            var viewport = slider.parentElement;
            if (!viewport) return;
            if (/flickity-viewport|swiper-container/i.test(viewport.className || "")) {
                // Keep the static carousel in normal flow after picture
                // simplification; the selected slide supplies its intrinsic
                // height instead of stale runtime geometry.
                slider.style.position = "relative";
                viewport.style.setProperty("height", "auto", "important");
                slider.style.setProperty("height", "auto", "important");
            }
        });

        // -- canvas rasterization --
        // Convert canvas elements to data URIs so their content survives
        // into the offline copy. Tainted canvases (cross-origin drawImage)
        // will throw on toDataURL and be skipped.
        window._grabCanvases = [];
        document.querySelectorAll("canvas").forEach(function (c, i) {
            try {
                window._grabCanvases.push(c.toDataURL("image/png"));
                c.setAttribute("data-grab-canvas", String(i));
            } catch (_) {}
        });

        // -- shadow DOM serialization --
        // Shadow DOM content is invisible to outerHTML. Walk all shadow
        // roots and clone them as <template shadowrootmode="open"> children
        // of the host element so they appear in the captured HTML.
        document.querySelectorAll("*").forEach(function (el) {
            var sr;
            try { sr = el.shadowRoot; } catch (_) { return; }
            if (!sr) {
                try { sr = (chrome && chrome.dom && chrome.dom.openOrClosedShadowRoot) ? chrome.dom.openOrClosedShadowRoot(el) : null; } catch (_) {}
            }
            if (sr) {
                var template = document.createElement("template");
                template.setAttribute("shadowrootmode", sr.mode || "open");
                Array.from(sr.childNodes).forEach(function (child) {
                    template.content.appendChild(child.cloneNode(true));
                });
                // Collect adopted stylesheets (constructed CSSStyleSheet
                // objects attached via shadowRoot.adoptedStyleSheets). Use
                // the tracked text from the CSSStyleSheet shims if available,
                // otherwise fall back to reading cssRules.
                var adopted = sr.adoptedStyleSheets;
                if (adopted && adopted.length) {
                    var sheetMap = window._grabSheetText;
                    adopted.forEach(function (sheet) {
                        var text = "";
                        if (sheetMap && sheetMap.has(sheet)) {
                            text = sheetMap.get(sheet);
                        } else {
                            try {
                                text = Array.from(sheet.cssRules).map(function (r) { return r.cssText; }).join("\n");
                            } catch (_) {}
                        }
                        if (text) {
                            var styleEl = document.createElement("style");
                            styleEl.textContent = text;
                            template.content.appendChild(styleEl);
                        }
                    });
                }
                el.appendChild(template);
            }
        });
        // Closed roots are intentionally not exposed through host.shadowRoot.
        // The document-start attachShadow hook retains a capture-only handle
        // so their rendered content and adopted styles are serialized too.
        var closedShadowRoots = window.__grabClosedShadowRoots || [];
        closedShadowRoots.forEach(function (entry) {
            var el = entry.host;
            var sr = entry.root;
            if (!el || !sr || el.querySelector("template[shadowrootmode]")) return;
            var template = document.createElement("div");
            template.setAttribute("data-grab-shadow-root", "closed");
            Array.from(sr.childNodes).forEach(function (child) {
                template.appendChild(child.cloneNode(true));
            });
            var adopted = sr.adoptedStyleSheets;
            if (adopted && adopted.length) {
                adopted.forEach(function (sheet) {
                    var text = "";
                    var sheetMap = window._grabSheetText;
                    if (sheetMap && sheetMap.has(sheet)) text = sheetMap.get(sheet);
                    else { try { text = Array.from(sheet.cssRules).map(function (r) { return r.cssText; }).join("\n"); } catch (_) {} }
                    if (text) {
                        var styleEl = document.createElement("style");
                        styleEl.textContent = text;
                        template.appendChild(styleEl);
                    }
                });
            }
            el.appendChild(template);
        });

        // -- computed-style hidden element detection + overlay removal --
        // The HTML rewriter removes elements with inline display:none or
        // visibility:hidden, but elements hidden by CSS classes/stylesheet
        // rules are missed. Also detect fixed-position overlays (cookie
        // banners, newsletter popups, interstitials) that obscure content.
        // Walk all body elements once, calling getComputedStyle per element.
        // Adapted from SingleFile's testHiddenElement / preProcessDoc.
        if (document.body) {
            var COOKIE_WORDS = /cookie|consent|gdpr|ccpa|privacy|this site uses|we use|accept all|manage prefer/i;
            var OVERLAY_IDS = /cookie|consent|gdpr|ccpa|newsletter|subscribe|popup|modal|overlay|banner|interstitial|dialog/i;
            var all = document.body.querySelectorAll("*");
            for (var i = 0; i < all.length; i++) {
                var el = all[i];
                try {
                    var cs = getComputedStyle(el);
                    // Hidden by display:none
                    // Resource elements are non-rendering by design, but their
                    // serialized links and styles still control the offline page.
                    var resourceElement = /^(LINK|STYLE|META|BASE|TITLE)$/.test(el.tagName);
                    var uiIdentity = (el.id || "") + " " + (el.className || "") + " " + (el.getAttribute("role") || "");
                    var protectedUi = /modal|dialog|drawer|menu|tooltip|cookie|consent|popup|newsletter|overlay/i.test(uiIdentity);
                    var loadingUi = /loading|skeleton|placeholder|spinner|shimmer/i.test(uiIdentity) || el.getAttribute("aria-busy") === "true";
                    if (!resourceElement && !protectedUi && !loadingUi && cs.display === "none") {
                        el.setAttribute("data-grab-hidden", "");
                    }
                    // Fixed overlay with cookie/popup signals
                    var isFixed = cs.position === "fixed" || cs.position === "sticky";
                    var hasHighZ = parseInt(cs.zIndex, 10) >= 1000;
                    if (isFixed && hasHighZ) {
                        var id = (el.id || "").toLowerCase();
                        var cls = (el.className || "").toString().toLowerCase();
                        var role = (el.getAttribute("role") || "").toLowerCase();
                        var isOverlay = OVERLAY_IDS.test(id) || OVERLAY_IDS.test(cls) || OVERLAY_IDS.test(role);
                        // Confirm with text content — real cookie/popup
                        // banners mention cookies, consent, or signups.
                        if (isOverlay) {
                            var text = (el.textContent || "").slice(0, 200);
                            if (COOKIE_WORDS.test(text)) {
                                el.setAttribute("data-grab-overlay", "");
                            }
                        }
                    }
                } catch (_) {}
            }
        }
    } catch (_) {}
})()
