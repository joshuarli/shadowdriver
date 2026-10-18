import { HookFailurePolicy, HookPhase, ScriptHook } from "shadowdriver";

interface RevealState {
  hiddenContentBounds?: Array<{ selector: string; x: number; y: number; width: number; height: number }>;
  policyChanges?: string[];
  hiddenContent?: number;
  hiddenContentSamples?: string[];
  componentFinalizations?: number;
}

/** Finalize recognized reveal states and carousels before removing page scripts. */
export function offline_reveal_hook(): ScriptHook {
  return new ScriptHook("grab.offline-reveal-static-components", HookPhase.BEFORE_CAPTURE, offline_reveal_source(), HookFailurePolicy.FAIL_RENDER);
}

export function offline_reveal_source(): string {
  return `(${offlineReveal.toString()})()`;
}

function offlineReveal(): string {
    const browserWindow = window as Window & { __grabReadinessState?: RevealState };
    const state = browserWindow.__grabReadinessState ?? {};
    const hiddenPattern = /animate-on-scroll|aos-init|scroll-reveal|reveal-on-scroll|fade-in/i;
    const protectedPattern = /modal|dialog|drawer|menu|cookie|consent|popup|newsletter|overlay/i;
    let hiddenContent = 0, finalized = 0;
    const hiddenContentSamples: string[] = [];

    document.querySelectorAll('body *').forEach(element => {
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
                const matrix = (values[1] ?? '').split(',').map(Number);
                const tx = style.transform.startsWith('matrix3d') ? matrix[12] : matrix[4];
                const ty = style.transform.startsWith('matrix3d') ? matrix[13] : matrix[5];
                const scaleX = style.transform.startsWith('matrix3d') ? matrix[0] : matrix[0];
                const scaleY = style.transform.startsWith('matrix3d') ? matrix[5] : matrix[3];
                transformHidden = (Number.isFinite(tx) && Math.abs(tx ?? 0) > innerWidth) ||
                    (Number.isFinite(ty) && Math.abs(ty ?? 0) > innerHeight) ||
                    scaleX === 0 || scaleY === 0;
            }
        }
        if (style.opacity !== '0' && style.visibility !== 'hidden' && !transformHidden) return;
        if (element.hasAttribute('hidden') || element.getAttribute('aria-hidden') === 'true' ||
            element.closest('[aria-hidden="true"]') ||
            (element instanceof HTMLDialogElement && !element.open) ||
            (element instanceof HTMLDetailsElement && !element.open)) return;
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
    state.hiddenContent = hiddenContent;
    state.hiddenContentSamples = hiddenContentSamples;
    state.componentFinalizations = finalized;

    // Some carousel runtimes retain the inline media line-box contribution
    // from a <noscript> fallback after sizing the cell. The offline sanitizer
    // removes that fallback, so preserve only the line-box contribution on
    // recognized media cells before switching them to normal flow.
    document.querySelectorAll<HTMLElement>('.carousel-cell').forEach(cell => {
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

    document.querySelectorAll<HTMLElement>('.flickity-slider, .swiper-wrapper, [data-grab-carousel-slider]').forEach(slider => {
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
        const slides = Array.from(slider.children).filter((slide): slide is HTMLElement => slide instanceof HTMLElement);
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

    return JSON.stringify({hiddenContent, componentFinalizations: state.componentFinalizations || 0});
}
