// Single-pass HTML rewriting + sanitization via lol-html.
//
// Handles URL reference rewriting, inline style="" CSS rewriting, script removal,
// event handler stripping, javascript: URL neutralization, dead link removal,
// meta-refresh removal, conditional comment removal, noscript unwrapping,
// charset injection, and banner insertion.
//
// CSS in <style> elements is handled by a regex post-pass since lol-html does
// not expose inner text content for reading.

use lol_html::html_content::{ContentType, Element};
use lol_html::{DocumentContentHandlers, RewriteStrSettings, element, rewrite_str};
use regex_lite::Regex;
use rustc_hash::FxHashSet;
use std::sync::{Arc, LazyLock};
use url::Url;

use crate::asset::RefSink;
use crate::asset::css::rewrite_css;
use crate::urlx;

// Pattern to find <style>...</style> blocks (lazy match, dot-matches-newline).
static STYLE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<style[^>]*>(.*?)</style\s*>").unwrap());

/// Options for the HTML pass.
#[derive(Debug, Clone)]
pub struct HtmlOptions {
    pub keep_noscript: bool,
    pub preserve_hidden_states: bool,
    pub keep_meta_refresh: bool,
    pub respect_meta_robots: bool,
    pub banner: String,
    pub accept_exts: Arc<FxHashSet<String>>,
    pub canvas_data_uris: Arc<Vec<String>>,
}

impl Default for HtmlOptions {
    fn default() -> Self {
        HtmlOptions {
            keep_noscript: false,
            preserve_hidden_states: false,
            keep_meta_refresh: false,
            respect_meta_robots: false,
            banner: String::new(),
            accept_exts: Arc::new(FxHashSet::default()),
            canvas_data_uris: Arc::new(Vec::new()),
        }
    }
}

/// Report of what was removed/changed.
#[derive(Debug, Default)]
pub struct HtmlReport {
    pub scripts_removed: usize,
    pub handlers_removed: usize,
    pub noscript_removed: usize,
    pub noscript_unwrapped: usize,
    pub js_urls_neutralized: usize,
    pub meta_refresh_removed: usize,
    pub dead_links_removed: usize,
    pub cond_comments_removed: usize,
    pub tracking_pixels_removed: usize,
    pub shopify_checkout_web_removed: usize,
    pub hidden_inputs_removed: usize,
    pub computed_hidden_removed: usize,
    pub overlays_removed: usize,
    pub hidden_elements_removed: usize,
    pub alt_media_removed: usize,
    pub canvases_rasterized: usize,
    pub empty_stylesheet_links_removed: usize,
    pub templates_removed: usize,
    pub base_removed: usize,
    pub meta_robots_nofollow: bool,
    pub charset_added: bool,
    pub banner_added: bool,
}

/// Known event-handler attributes (common set covering virtually all real-world
/// on* handlers; lol-html does not expose attribute iteration).
const EVENT_ATTRS: &[&str] = &[
    "onclick",
    "ondblclick",
    "onmousedown",
    "onmouseup",
    "onmouseover",
    "onmousemove",
    "onmouseout",
    "onkeypress",
    "onkeydown",
    "onkeyup",
    "onload",
    "onerror",
    "onsubmit",
    "onchange",
    "onfocus",
    "onblur",
    "onresize",
    "onscroll",
    "onunload",
    "onabort",
    "oncanplay",
    "oncanplaythrough",
    "ondurationchange",
    "onemptied",
    "onended",
    "oninput",
    "oninvalid",
    "onpause",
    "onplay",
    "onplaying",
    "onprogress",
    "onratechange",
    "onreset",
    "onseeked",
    "onseeking",
    "onselect",
    "onshow",
    "onstalled",
    "onsuspend",
    "ontimeupdate",
    "onvolumechange",
    "onwaiting",
    "oncopy",
    "oncut",
    "onpaste",
    "oncontextmenu",
    "ontouchstart",
    "ontouchend",
    "ontouchmove",
    "ontouchcancel",
    "onwheel",
    "onanimationend",
    "onanimationiteration",
    "onanimationstart",
    "ontransitionend",
    "ondrag",
    "ondragend",
    "ondragenter",
    "ondragleave",
    "ondragover",
    "ondragstart",
    "ondrop",
];

/// Attributes that may carry javascript: URLs.
const JS_URL_ATTRS: &[&str] = &[
    "href",
    "src",
    "action",
    "formaction",
    "poster",
    "data",
    "background",
    "xlink:href",
];

/// Rewrite and sanitize HTML in a single pass. Returns the rewritten HTML and a
/// report of what was changed.
pub fn rewrite_html(
    html: &str,
    base: &Url,
    sink: &RefSink,
    opts: &HtmlOptions,
    sort_query: bool,
    strip_www: bool,
) -> Result<(String, HtmlReport), String> {
    let (mut output, report) = lol_html_pass(html, base, sink, opts, sort_query, strip_www)?;

    // Post-pass: rewrite CSS url() in <style> elements (lol-html can't read
    // inner text content, but it CAN read/write attributes).
    output = rewrite_style_blocks(&output, base, sink, sort_query, strip_www);

    Ok((output, report))
}

fn lol_html_pass(
    html: &str,
    base: &Url,
    sink: &RefSink,
    opts: &HtmlOptions,
    sort_query: bool,
    strip_www: bool,
) -> Result<(String, HtmlReport), String> {
    use std::cell::Cell;
    use std::rc::Rc;

    let report = Rc::new(Cell::new(HtmlReport::default()));
    let report2 = report.clone();
    let rep = report.clone();

    let base2 = base.clone();
    let sink2 = sink.clone();
    let base3 = base.clone();
    let sink3 = sink.clone();
    let base_lazy = base.clone();
    let sink_lazy = sink.clone();
    let base5 = base.clone();
    let sink5 = sink.clone();

    let mut element_handlers = Vec::new();

    let canvas_data_uris = Arc::clone(&opts.canvas_data_uris);
    let canvas_report = report.clone();
    element_handlers.push(element!("canvas[data-grab-canvas]", move |el| {
        let Some(index) = el
            .get_attribute("data-grab-canvas")
            .and_then(|value| value.parse::<usize>().ok())
        else {
            return Ok(());
        };
        let Some(data_uri) = canvas_data_uris.get(index) else {
            return Ok(());
        };
        let dimensions = ["width", "height"]
            .into_iter()
            .filter_map(|name| {
                el.get_attribute(name)
                    .map(|value| format!(" {name}=\"{value}\""))
            })
            .collect::<String>();
        let replacement =
            format!("<img src=\"{data_uri}\" data-grab-canvas-rasterized=\"{index}\"{dimensions}>");
        el.before(&replacement, ContentType::Html);
        el.remove();
        let mut current = canvas_report.take();
        current.canvases_rasterized += 1;
        canvas_report.set(current);
        Ok(())
    }));

    // --- URL rewriting handlers ---

    // <a href>, <area href>
    let opts_a = opts.clone();
    element_handlers.push(element!("a[href], area[href]", move |el| {
        if let Some(href) = el.get_attribute("href")
            && let Ok(u) = normalize_html_url(Some(&base2), &href, sort_query, strip_www)
        {
            let page_candidate = base2.join(&href).ok();
            let kind = if page_candidate.as_ref().is_some_and(urlx::likely_page) {
                urlx::Kind::Page
            } else {
                urlx::Kind::Asset
            };
            let ext = urlx::ext(&u);
            let is_html_page = kind == urlx::Kind::Page
                && (ext.eq_ignore_ascii_case(".html") || ext.eq_ignore_ascii_case(".htm"));
            if !is_html_page
                && !ext.is_empty()
                && !opts_a.accept_exts.is_empty()
                && !opts_a.accept_exts.contains(&ext)
            {
                el.before("<!--", ContentType::Html);
                el.after("-->", ContentType::Html);
                return Ok(());
            }
            el.set_attribute("href", &sink2(u, kind)).ok();
        }
        Ok(())
    }));

    // <iframe src>, <frame src>
    element_handlers.push(element!("iframe[src], frame[src]", move |el| {
        if let Some(src) = el.get_attribute("src")
            && let Ok(u) = normalize_html_url(Some(base), &src, sort_query, strip_www)
        {
            let kind = if urlx::likely_page(&u) {
                urlx::Kind::Page
            } else {
                urlx::Kind::Asset
            };
            el.set_attribute("src", &(sink)(u, kind)).ok();
        }
        Ok(())
    }));

    // <link href> — only downloadable rels
    let opts_link = opts.clone();
    let checkout_links_removed = report.clone();
    element_handlers.push(element!("link[href][rel]", move |el| {
        if let Some(rel) = el.get_attribute("rel")
            && link_rel_downloadable(&rel)
            && let Some(href) = el.get_attribute("href")
            && let Ok(u) = normalize_html_url(Some(&base3), &href, sort_query, strip_www)
        {
            if urlx::is_shopify_checkout_web(&u) {
                el.remove();
                let mut r = checkout_links_removed.take();
                r.shopify_checkout_web_removed += 1;
                checkout_links_removed.set(r);
                return Ok(());
            }
            if link_is_script_preload(&rel, el.get_attribute("as").as_deref()) {
                return Ok(());
            }
            let ext = urlx::ext(&u);
            if !ext.is_empty()
                && !opts_link.accept_exts.is_empty()
                && !opts_link.accept_exts.contains(&ext)
            {
                el.before("<!--", ContentType::Html);
                el.after("-->", ContentType::Html);
                return Ok(());
            }
            el.set_attribute("href", &(sink3)(u, urlx::Kind::Asset))
                .ok();
        }
        Ok(())
    }));

    // <img src>, <img srcset>, and the common data-src lazy-load forms.
    let rep_pixels = rep.clone();
    element_handlers.push(element!(
        "img[src], img[srcset], img[data-src], img[data-srcset]",
        move |el| {
            // Skip tracking pixels: invisible 1×1 images used for analytics.
            // Removes the entire DOM node so the HTML doesn't reference a
            // now-dead src-less <img> tag.
            let is_pixel = is_tracking_pixel_el(&*el);
            if is_pixel {
                let mut r = rep_pixels.take();
                r.tracking_pixels_removed += 1;
                rep_pixels.set(r);
                el.remove();
                return Ok(());
            }
            let src = el
                .get_attribute("src")
                .or_else(|| el.get_attribute("data-src"));
            if let Some(src) = src
                && !src.is_empty()
                && let Ok(u) = normalize_html_url(Some(&base_lazy), &src, sort_query, strip_www)
            {
                el.set_attribute("src", &(sink_lazy)(u, urlx::Kind::Asset))
                    .ok();
                el.remove_attribute("data-src");
            }
            let srcset = el
                .get_attribute("srcset")
                .or_else(|| el.get_attribute("data-srcset"));
            if let Some(srcset) = srcset {
                el.set_attribute(
                    "srcset",
                    &rewrite_srcset_value(&srcset, &base_lazy, &sink_lazy, sort_query, strip_www),
                )
                .ok();
                el.remove_attribute("data-srcset");
            }
            Ok(())
        }
    ));

    // SVG <image href>, <feImage href>, <use href>
    // Rewrite external references in inline SVG elements. Fragment-only
    // references (e.g. <use href="#icon">) are left alone.
    element_handlers.push(element!(
        "image[href], feImage[href], use[href]",
        move |el| {
            if let Some(href) = el.get_attribute("href") {
                if href.starts_with('#') {
                    return Ok(());
                }
                if let Ok(u) = normalize_html_url(Some(&base5), &href, sort_query, strip_www) {
                    el.set_attribute("href", &(sink5)(u, urlx::Kind::Asset))
                        .ok();
                }
            }
            Ok(())
        }
    ));

    // <source src/srcset>
    element_handlers.push(element!("source[src], source[srcset]", move |el| {
        if let Some(src) = el.get_attribute("src")
            && let Ok(u) = normalize_html_url(Some(base), &src, sort_query, strip_www)
        {
            el.set_attribute("src", &(sink)(u, urlx::Kind::Asset)).ok();
        }
        if let Some(srcset) = el.get_attribute("srcset") {
            el.set_attribute(
                "srcset",
                &rewrite_srcset_value(&srcset, base, sink, sort_query, strip_www),
            )
            .ok();
        }
        Ok(())
    }));

    // <video src>, <video poster>
    element_handlers.push(element!("video[src], video[poster]", move |el| {
        if let Some(src) = el.get_attribute("src")
            && let Ok(u) = normalize_html_url(Some(base), &src, sort_query, strip_www)
        {
            el.set_attribute("src", &(sink)(u, urlx::Kind::Asset)).ok();
        }
        if let Some(poster) = el.get_attribute("poster")
            && let Ok(u) = normalize_html_url(Some(base), &poster, sort_query, strip_www)
        {
            el.set_attribute("poster", &(sink)(u, urlx::Kind::Asset))
                .ok();
        }
        Ok(())
    }));

    // <audio src>, <track src>, <embed src>, <object data>
    element_handlers.push(element!(
        "audio[src], track[src], embed[src], object[data]",
        move |el| {
            for attr in &["src", "data"] {
                if let Some(val) = el.get_attribute(attr)
                    && let Ok(u) = normalize_html_url(Some(base), &val, sort_query, strip_www)
                {
                    el.set_attribute(attr, &(sink)(u, urlx::Kind::Asset)).ok();
                }
            }
            Ok(())
        }
    ));

    // Inline style="" on any element — rewrite CSS url()
    element_handlers.push(element!("*[style]", move |el| {
        if let Some(style_val) = el.get_attribute("style") {
            let rewritten = rewrite_css(style_val.as_bytes(), base, sink, sort_query, strip_www);
            el.set_attribute("style", &String::from_utf8_lossy(&rewritten))
                .ok();
        }
        Ok(())
    }));

    // Strip viewport-optimization inline styles from <html> that were
    // injected by force_lazy.js. The script applies transform: scale3d,
    // transform-origin, and min-height to trick IntersectionObserver
    // into seeing the full scroll height, but these become baked into
    // the saved HTML and make the page appear tiny in a real browser.
    element_handlers.push(element!("html[style]", move |el| {
        if let Some(style_val) = el.get_attribute("style") {
            let cleaned = strip_viewport_styles(&style_val);
            if cleaned.is_empty() {
                el.remove_attribute("style");
            } else {
                el.set_attribute("style", &cleaned).ok();
            }
        }
        Ok(())
    }));

    // --- Sanitization handlers ---

    // Remove <input type=hidden> — invisible form fields that carry
    // server state; useless in an offline copy.
    let rep_hidden_inputs = rep.clone();
    element_handlers.push(element!("input[type=hidden]", move |el| {
        let mut r = rep_hidden_inputs.take();
        r.hidden_inputs_removed += 1;
        rep_hidden_inputs.set(r);
        el.remove();
        Ok(())
    }));

    // Remove inert templates, but preserve declarative shadow-root templates
    // emitted by shadowdriver's final snapshot pass.
    let rep_templates = rep.clone();
    element_handlers.push(element!("template:not([shadowrootmode])", move |el| {
        let mut r = rep_templates.take();
        r.templates_removed += 1;
        rep_templates.set(r);
        el.remove();
        Ok(())
    }));

    // Remove <base> — the saved page lives on the local filesystem, so
    // document-relative URLs must resolve against the page's own path,
    // not the original base URL. All URLs have already been rewritten by
    // the handlers above; this is a safety net for any that were missed.
    let rep_base = rep.clone();
    element_handlers.push(element!("base", move |el| {
        let mut r = rep_base.take();
        r.base_removed += 1;
        rep_base.set(r);
        el.remove();
        Ok(())
    }));

    // Remove empty stylesheet links before the downloadable-link handler
    // sees them and tries to enqueue the (nonexistent) href.
    let rep_empty_links = rep.clone();
    element_handlers.push(element!(
        "link[rel*=stylesheet]:not([href]), link[rel*=stylesheet][href=\"\"]",
        move |el| {
            let mut r = rep_empty_links.take();
            r.empty_stylesheet_links_removed += 1;
            rep_empty_links.set(r);
            el.remove();
            Ok(())
        }
    ));

    // Remove <link>/<style> targeted at non-screen media (print, speech, etc.).
    // Placed before the downloadable-link handler so we don't wastefully enqueue
    // stylesheets destined for print.
    let rep_alt_media = rep.clone();
    element_handlers.push(element!(
        "link[rel*=stylesheet][media], style[media]",
        move |el| {
            if let Some(media) = el.get_attribute("media")
                && is_non_screen_media(&media)
            {
                let mut r = rep_alt_media.take();
                r.alt_media_removed += 1;
                rep_alt_media.set(r);
                el.remove();
            }
            Ok(())
        }
    ));

    // Remove <script>
    let rep_scripts = rep.clone();
    element_handlers.push(element!("script", move |el| {
        let mut r = rep_scripts.take();
        r.scripts_removed += 1;
        rep_scripts.set(r);
        el.remove();
        Ok(())
    }));

    // Handle <noscript>
    let rep_ns = rep.clone();
    let keep_ns = opts.keep_noscript;
    element_handlers.push(element!("noscript", move |el| {
        let mut r = rep_ns.take();
        if keep_ns {
            // lol-html doesn't expose inner text for reading, so for noscript
            // we use remove_and_keep_content to unwrap the content.
            el.remove_and_keep_content();
            r.noscript_unwrapped += 1;
        } else {
            el.remove();
            r.noscript_removed += 1;
        }
        rep_ns.set(r);
        Ok(())
    }));

    // Remove <meta http-equiv="refresh">
    let rep_meta = rep.clone();
    let keep_refresh = opts.keep_meta_refresh;
    element_handlers.push(element!("meta[http-equiv=\"refresh\"]", move |el| {
        let content = el.get_attribute("content").unwrap_or_default();
        let is_js = content.to_lowercase().contains("javascript:");
        if !keep_refresh || is_js {
            let mut r = rep_meta.take();
            r.meta_refresh_removed += 1;
            rep_meta.set(r);
            el.remove();
        }
        Ok(())
    }));

    let rep_meta_robots = rep.clone();
    let respect_meta_robots = opts.respect_meta_robots;
    element_handlers.push(element!("meta[name]", move |el| {
        if !respect_meta_robots {
            return Ok(());
        }
        let name = el.get_attribute("name").unwrap_or_default();
        if !name.eq_ignore_ascii_case("robots") {
            return Ok(());
        }
        let content = el.get_attribute("content").unwrap_or_default();
        if content
            .split(',')
            .map(|token| token.trim())
            .any(|token| token.eq_ignore_ascii_case("nofollow"))
        {
            let mut r = rep_meta_robots.take();
            r.meta_robots_nofollow = true;
            rep_meta_robots.set(r);
        }
        Ok(())
    }));

    // Remove dead <link> hints
    let rep_dead = rep.clone();
    element_handlers.push(element!("link[rel]", move |el| {
        if let Some(rel) = el.get_attribute("rel") {
            let rel_lower = rel.to_lowercase();
            for tok in rel_lower.split_whitespace() {
                let remove = match tok {
                    "preconnect" | "dns-prefetch" | "modulepreload" => true,
                    "preload" | "prefetch" => {
                        let as_attr = el.get_attribute("as").unwrap_or_default().to_lowercase();
                        let href = el.get_attribute("href").unwrap_or_default().to_lowercase();
                        as_attr == "script" || href.ends_with(".js")
                    }
                    _ => false,
                };
                if remove {
                    let mut r = rep_dead.take();
                    r.dead_links_removed += 1;
                    rep_dead.set(r);
                    el.remove();
                    return Ok(());
                }
            }
        }
        Ok(())
    }));

    // Remove elements marked by pre_capture.js's computed-style hidden
    // detection pass. These elements have computed display:none (via CSS
    // class or stylesheet, not inline style) and are invisible in the
    // offline copy.
    let rep_computed_hidden = rep.clone();
    let preserve_hidden_states = opts.preserve_hidden_states;
    element_handlers.push(element!("[data-grab-hidden]", move |el| {
        if preserve_hidden_states {
            return Ok(());
        }
        let mut r = rep_computed_hidden.take();
        r.computed_hidden_removed += 1;
        rep_computed_hidden.set(r);
        el.remove();
        Ok(())
    }));

    // Remove fixed-position overlays (cookie banners, newsletter
    // popups, interstitials) detected by pre_capture.js. These are
    // visible elements that obscure content in the saved page.
    let rep_overlays = rep.clone();
    element_handlers.push(element!("[data-grab-overlay]", move |el| {
        let mut r = rep_overlays.take();
        r.overlays_removed += 1;
        rep_overlays.set(r);
        el.remove();
        Ok(())
    }));

    // Catch-all: strip on* event handlers, neutralize javascript: URLs,
    // and remove elements hidden by inline style (display:none /
    // visibility:hidden). Skips <img> — tracking-pixel imgs are handled
    // by the img-specific handler above.
    let rep_strip = rep.clone();
    let preserve_hidden_states = opts.preserve_hidden_states;
    element_handlers.push(element!("*", move |el| {
        let mut r = rep_strip.take();
        if el.tag_name() == "iframe" {
            el.remove_attribute("srcdoc");
        }
        for attr_name in EVENT_ATTRS {
            if el.has_attribute(attr_name) {
                r.handlers_removed += 1;
                el.remove_attribute(attr_name);
            }
        }
        for attr_name in JS_URL_ATTRS {
            if let Some(val) = el.get_attribute(attr_name)
                && val.trim().to_lowercase().starts_with("javascript:")
            {
                r.js_urls_neutralized += 1;
                if *attr_name == "href" {
                    el.set_attribute(attr_name, "#").ok();
                } else {
                    el.remove_attribute(attr_name);
                }
            }
        }
        // Strip tracking attributes. ping sends beacon requests on link
        // click; attributionsrc triggers the Attribution Reporting API.
        el.remove_attribute("ping");
        el.remove_attribute("attributionsrc");
        // Remove elements hidden by inline style. Skip <img> — those are
        // handled by the img-specific handler (tracking pixel removal).
        if !preserve_hidden_states
            && !is_protected_ui(el)
            && !is_loading_ui(el)
            && el.tag_name() != "img"
            && let Some(style) = el.get_attribute("style")
            && is_hiding_style(&style)
        {
            r.hidden_elements_removed += 1;
            el.remove();
        }
        rep_strip.set(r);
        Ok(())
    }));

    // Charset injection
    let rep_charset = rep.clone();
    element_handlers.push(element!("head", move |el| {
        // We can't easily check for existing charset meta, so always inject.
        // If there's already a charset, the browser honors the first one.
        let mut r = rep_charset.take();
        r.charset_added = true;
        rep_charset.set(r);
        el.prepend("<meta charset=\"utf-8\">", ContentType::Html);
        Ok(())
    }));

    // Banner insertion
    let rep_banner = rep.clone();
    let banner_text = opts.banner.clone();
    if !banner_text.is_empty() {
        element_handlers.push(element!("html", move |el| {
            let mut r = rep_banner.take();
            r.banner_added = true;
            rep_banner.set(r);
            let comment = format!("<!-- {} -->", banner_text);
            el.prepend(&comment, ContentType::Html);
            Ok(())
        }));
    }

    // Document content handlers: remove conditional comments
    let rep_cc = rep.clone();
    let doc_handlers = DocumentContentHandlers::default().comments({
        move |c: &mut lol_html::html_content::Comment<'_>| {
            if is_conditional_comment(&c.text()) {
                let mut r = rep_cc.take();
                r.cond_comments_removed += 1;
                rep_cc.set(r);
                c.remove();
            }
            Ok(())
        }
    });

    let settings = element_handlers
        .into_iter()
        .fold(RewriteStrSettings::new(), |settings, handler| {
            settings.append_element_content_handler(handler)
        })
        .append_document_content_handler(doc_handlers);

    let output = rewrite_str(html, settings).map_err(|e| format!("lol-html: {e}"))?;
    let report = report2.take();
    Ok((output, report))
}

/// Rewrite CSS url() references inside <style> blocks via regex post-pass.
/// lol-html can't read inner text, so we handle style element content here.
fn rewrite_style_blocks(
    html: &str,
    base: &Url,
    sink: &RefSink,
    sort_query: bool,
    strip_www: bool,
) -> String {
    map_style_blocks(html, |inner| {
        String::from_utf8_lossy(&rewrite_css(
            inner.as_bytes(),
            base,
            sink,
            sort_query,
            strip_www,
        ))
        .into_owned()
    })
}

/// Applies a narrow transform to the CSS content of every `<style>` block.
/// The finalizer uses this same post-pass rather than inventing a second HTML
/// text-block parser.
static STYLE_ATTRIBUTE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)(\sstyle=")([^"]*)(")"#).unwrap());

pub(crate) fn anchor_custom_property_urls(html: &str, from_dir: &str) -> String {
    let html = map_style_blocks(html, |inner| {
        crate::asset::css::anchor_custom_property_urls(inner, from_dir)
    });
    STYLE_ATTRIBUTE_RE
        .replace_all(&html, |caps: &regex_lite::Captures| {
            let value = caps.get(2).unwrap().as_str().replace("&quot;", "\"");
            let anchored = crate::asset::css::anchor_custom_property_urls(&value, from_dir);
            if anchored == value {
                caps.get(0).unwrap().as_str().to_string()
            } else {
                format!(
                    "{}{}{}",
                    caps.get(1).unwrap().as_str(),
                    anchored.replace('"', "&quot;"),
                    caps.get(3).unwrap().as_str()
                )
            }
        })
        .to_string()
}

pub(crate) fn map_style_blocks<F>(html: &str, mut map: F) -> String
where
    F: FnMut(&str) -> String,
{
    STYLE_RE
        .replace_all(html, |caps: &regex_lite::Captures| {
            let full = caps.get(0).unwrap().as_str();
            let inner = caps.get(1).unwrap().as_str();
            let new_inner = map(inner);
            if let Some(split) = full.find('>') {
                let open_tag = &full[..=split];
                format!("{open_tag}{new_inner}</style>")
            } else {
                full.to_string()
            }
        })
        .to_string()
}

fn link_rel_downloadable(rel: &str) -> bool {
    for tok in rel.to_lowercase().split_whitespace() {
        match tok {
            "stylesheet"
            | "icon"
            | "apple-touch-icon"
            | "apple-touch-icon-precomposed"
            | "mask-icon"
            | "manifest"
            | "preload"
            | "prefetch" => return true,
            _ => {}
        }
    }
    false
}

fn link_is_script_preload(rel: &str, as_attr: Option<&str>) -> bool {
    let is_preload = rel
        .to_lowercase()
        .split_whitespace()
        .any(|token| token == "preload" || token == "prefetch");
    is_preload
        && as_attr
            .is_some_and(|value| matches!(value.to_ascii_lowercase().as_str(), "script" | "module"))
}

/// Remove viewport-optimization CSS declarations from an inline style
/// string. force_lazy.js injects transform: scale3d, transform-origin, and
/// min-height on <html> to trick IntersectionObserver; these must be
/// stripped so the saved page renders at normal size in a browser.
///
/// transform and transform-origin are always stripped (no real page applies
/// scale3d to the root element). min-height is only stripped when scale3d
/// is also present, since legitimate pages often set min-height on <html>.
fn strip_viewport_styles(style: &str) -> String {
    let has_scale3d = style.to_lowercase().contains("scale3d(");
    let mut result = String::with_capacity(style.len());
    for declaration in style.split(';') {
        let trimmed = declaration.trim();
        if trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_lowercase();
        if lower.starts_with("transform:")
            || lower.starts_with("transform-origin:")
            || (has_scale3d && lower.starts_with("min-height:"))
        {
            continue;
        }
        if !result.is_empty() {
            result.push_str("; ");
        }
        result.push_str(trimmed);
    }
    result
}

/// Check whether an element's inline style hides it (display:none or
/// visibility:hidden), making it invisible in an offline copy.
fn is_hiding_style(style: &str) -> bool {
    let s = style.to_lowercase();
    let compact: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    compact.contains("display:none") || compact.contains("visibility:hidden")
}

/// Preserve the captured state of legitimate controls and transient UI. A
/// closed dialog or drawer is still meaningful state; removing it because its
/// inline style contains `display:none` would silently change the page.
fn is_protected_ui(el: &Element) -> bool {
    ["id", "class", "role"].iter().any(|attribute| {
        el.get_attribute(attribute).is_some_and(|value| {
            let value = value.to_lowercase();
            [
                "modal",
                "dialog",
                "drawer",
                "menu",
                "tooltip",
                "cookie",
                "consent",
                "popup",
                "newsletter",
                "overlay",
            ]
            .iter()
            .any(|marker| value.contains(marker))
        })
    })
}

fn is_loading_ui(el: &Element) -> bool {
    let identity = ["id", "class"]
        .iter()
        .filter_map(|attribute| el.get_attribute(attribute))
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    identity.contains("loading")
        || identity.contains("skeleton")
        || identity.contains("placeholder")
        || identity.contains("spinner")
        || identity.contains("shimmer")
        || el.get_attribute("aria-busy").as_deref() == Some("true")
}

/// Check whether a media attribute targets only non-screen/non-all media.
/// Returns true for print, speech, braille, etc. — stylesheets that are
/// useless in a screen-only offline copy.
fn is_non_screen_media(media: &str) -> bool {
    let media = media.trim();
    if media.is_empty() {
        return false;
    }
    // A media list can be comma-separated: "screen, print". If any
    // query targets screen or all, keep the element.
    for query in media.split(',') {
        let query = query.trim();
        // Tokenize by whitespace and '(' (which starts a media feature).
        // Skip "only" (legacy no-op) and "and" (combiner).
        let tokens: Vec<&str> = query
            .split(|c: char| c.is_whitespace() || c == '(')
            .map(|t| t.trim())
            .filter(|t| !t.is_empty() && *t != "only" && *t != "and")
            .collect();
        let (inverted, media_type) = if tokens.first() == Some(&"not") {
            (true, tokens.get(1).copied().unwrap_or(""))
        } else {
            (false, tokens.first().copied().unwrap_or(""))
        };
        let keep = match (inverted, media_type) {
            // "screen", "all", "only screen" — screen-targeted
            (false, "all" | "screen") => true,
            // "not print", "not speech" — excludes a non-screen type, so
            // screen IS included
            (true, mt) if mt != "screen" && mt != "all" && !mt.is_empty() => true,
            // "not screen", "not all", or unknown — doesn't target screen
            _ => false,
        };
        if keep {
            return false;
        }
    }
    true
}

/// Check whether an <img> element looks like a tracking pixel.
/// These are invisible 1×1 images used for analytics — their src is never enqueued.
fn is_tracking_pixel_el(el: &Element) -> bool {
    // width="1" AND height="1" — classic tracking pixel
    if el.get_attribute("width").as_deref() == Some("1")
        && el.get_attribute("height").as_deref() == Some("1")
    {
        return true;
    }
    // HTML hidden attribute
    if el.has_attribute("hidden") {
        return true;
    }
    // aria-hidden="true"
    if el.get_attribute("aria-hidden").as_deref() == Some("true") {
        return true;
    }
    // Inline style hiding
    if let Some(style) = el.get_attribute("style")
        && is_hiding_style(&style)
    {
        return true;
    }
    // WordPress Stats tracking pixel (hidden via CSS, not inline style)
    if el.get_attribute("id").as_deref() == Some("wpstats") {
        return true;
    }
    // src URL host is a known tracking subdomain (e.g. pixel.wp.com).
    // Catches tracking pixels that don't match the attribute-based checks
    // above — for example, wpstats has width=6 height=5 and no inline style.
    if let Some(src) = el.get_attribute("src") {
        let host = Url::parse(&src).ok().and_then(|u| {
            let h = u.host_str()?;
            Some(h.to_string())
        });
        if let Some(ref h) = host
            && urlx::is_tracking_subdomain(h)
        {
            return true;
        }
    }
    false
}

fn rewrite_srcset_value(
    val: &str,
    base: &Url,
    sink: &RefSink,
    sort_query: bool,
    strip_www: bool,
) -> String {
    let entries = merge_srcset_entries(&decode_html_entities(val));
    let retained = highest_resolution_srcset_entry(&entries).unwrap_or_default();
    rewrite_srcset_urls(&retained, |reference| {
        normalize_html_url(Some(base), reference, sort_query, strip_www)
            .ok()
            .map(|url| sink(url, urlx::Kind::Asset))
    })
}

/// Rewrites all existing srcset candidates without touching their descriptors.
/// Capture deliberately keeps only the chosen source candidate; finalization
/// needs the complementary operation over the local srcset already emitted.
pub(crate) fn rewrite_srcset_urls<F>(val: &str, mut rewrite: F) -> String
where
    F: FnMut(&str) -> Option<String>,
{
    merge_srcset_entries(&decode_html_entities(val))
        .into_iter()
        .map(|entry| {
            let fields: Vec<&str> = entry.split_whitespace().collect();
            let Some((reference, descriptors)) = fields.split_first() else {
                return entry.trim().to_string();
            };
            let Some(replacement) = rewrite(reference) else {
                return entry.trim().to_string();
            };
            let mut result = replacement;
            for descriptor in descriptors {
                result.push(' ');
                result.push_str(descriptor);
            }
            result
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn highest_resolution_srcset_entry(entries: &[String]) -> Option<String> {
    entries
        .iter()
        .max_by_key(|entry| {
            entry
                .split_whitespace()
                .find_map(|field| field.strip_suffix('w').or_else(|| field.strip_suffix('x')))
                .and_then(|value| value.parse::<u64>().ok())
                .unwrap_or(0)
        })
        .cloned()
}

fn normalize_html_url(
    base: Option<&Url>,
    reference: &str,
    sort_query: bool,
    strip_www: bool,
) -> Result<Url, String> {
    urlx::normalize(
        base,
        &decode_html_entities(reference),
        sort_query,
        strip_www,
    )
}

fn decode_html_entities(value: &str) -> String {
    value
        .replace("&amp;", "&")
        .replace("&AMP;", "&")
        .replace("&#38;", "&")
        .replace("&#x26;", "&")
        .replace("&#X26;", "&")
}

/// Merge comma-separated segments that belong to the same srcset entry.
///
/// Certain CDNs (Substack/Imgix) use commas as path-level parameter
/// separators inside URLs — e.g.
/// `w_424,c_limit,f_webp,q_auto:good/https://.../img.jpeg 424w`.
/// A naive split on every comma would fragment that single URL into
/// several bogus "entries". Instead, we re-join consecutive segments
/// when the accumulated buffer hasn't yet reached a descriptor (the
/// marker of a complete srcset entry) and the next segment does not
/// begin a new URL.
///
/// A new srcset entry starts when:
/// - The segment begins a URL (`http://`, `https://`, `/`, `./`, `../`), or
/// - The previous entry already ended with a descriptor (`\d+[wx]`).
///
/// Otherwise the segment is a continuation of the current URL and is
/// re-joined with a comma.
fn merge_srcset_entries(val: &str) -> Vec<String> {
    let raw: Vec<&str> = val.split(',').collect();
    let mut entries: Vec<String> = Vec::new();
    let mut buf = String::new();

    for seg in raw {
        let trimmed = seg.trim();
        if trimmed.is_empty() {
            continue;
        }
        if buf.is_empty() {
            buf = seg.to_string();
        } else if starts_new_entry(trimmed) || ends_with_descriptor(&buf) {
            entries.push(buf);
            buf = seg.to_string();
        } else {
            buf.push(',');
            buf.push_str(seg);
        }
    }
    if !buf.trim().is_empty() {
        entries.push(buf);
    }
    entries
}

/// Returns true when the segment starts a URL (scheme, root-relative,
/// or directory-relative), meaning it begins a new srcset entry.
fn starts_new_entry(s: &str) -> bool {
    s.starts_with("http://")
        || s.starts_with("https://")
        || s.starts_with('/')
        || s.starts_with("./")
        || s.starts_with("../")
}

/// Returns true when the last whitespace-delimited field of an
/// accumulated srcset entry is a descriptor (`\d+[wx]`).
fn ends_with_descriptor(entry: &str) -> bool {
    let last = entry.split_whitespace().next_back().unwrap_or("");
    descriptor_pat(last)
}

fn descriptor_pat(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() < 2 {
        return false;
    }
    let last = b[b.len() - 1];
    if last != b'w' && last != b'x' {
        return false;
    }
    b[..b.len() - 1].iter().all(|ch| ch.is_ascii_digit())
}

fn is_conditional_comment(data: &str) -> bool {
    let d = data.trim();
    d.starts_with("[if") || d.starts_with("<![endif]") || d.starts_with("[endif]")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn test_sink() -> RefSink {
        Arc::new(|u: Url, kind: urlx::Kind| -> String {
            match kind {
                urlx::Kind::Page => {
                    let p = u.path().trim_matches('/');
                    if p.is_empty() {
                        "index.html".into()
                    } else {
                        format!("{p}/index.html")
                    }
                }
                urlx::Kind::Asset => format!("assets/{}", u.path().trim_matches('/')),
            }
        })
    }

    fn test_base() -> Url {
        Url::parse("https://example.com").unwrap()
    }

    #[test]
    fn test_rewrite_href() {
        let (out, _) = rewrite_html(
            "<a href=\"/docs\">Docs</a>",
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert!(out.contains("docs/index.html"), "got: {out}");
    }

    #[test]
    fn test_iframe_srcdoc_is_removed() {
        let (out, _) = rewrite_html(
            r#"<iframe srcdoc="<p>inline</p>" src="/frame"></iframe>"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert!(!out.contains("srcdoc"), "got: {out}");
        assert!(out.contains("frame"), "got: {out}");
    }

    #[test]
    fn custom_property_urls_anchor_style_blocks_and_attributes() {
        let html = r#"<style>.x{--bg:url(../img/a.png)}</style><div style="--bg:url(&quot;../img/b.png&quot;)"></div>"#;
        let out = anchor_custom_property_urls(html, "_grab/site/css");
        assert!(out.contains("url(\"/_grab/site/img/a.png\")"), "{out}");
        assert!(out.contains("url(&quot;/_grab/site/img/b.png&quot;)"), "{out}");
    }

    #[test]
    fn test_rasterizes_captured_canvas() {
        let mut opts = HtmlOptions::default();
        opts.canvas_data_uris = Arc::new(vec!["data:image/png;base64,AAAA".into()]);
        let (out, report) = rewrite_html(
            r#"<canvas data-grab-canvas="0" width="4" height="2"></canvas>"#,
            &test_base(),
            &test_sink(),
            &opts,
            true,
            true,
        )
        .unwrap();
        assert!(!out.contains("<canvas"), "got: {out}");
        assert!(out.contains("data:image/png;base64,AAAA"), "got: {out}");
        assert!(out.contains("width=\"4\"") && out.contains("height=\"2\""));
        assert_eq!(report.canvases_rasterized, 1);
    }

    #[test]
    fn test_rewrite_img_src() {
        let (out, _) = rewrite_html(
            "<img src=\"/img/logo.png\">",
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert!(out.contains("assets/img/logo.png"), "got: {out}");
    }

    #[test]
    fn test_rewrite_link_stylesheet() {
        let (out, _) = rewrite_html(
            "<link rel=\"stylesheet\" href=\"/css/site.css\">",
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert!(out.contains("assets/css/site.css"), "got: {out}");
    }

    #[test]
    fn test_rewrite_body_stylesheet_with_media_all() {
        let (out, _) = rewrite_html(
            r#"<body><div><link href="/css/section.css" rel="stylesheet" type="text/css" media="all"></div></body>"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert!(out.contains("assets/css/section.css"), "got: {out}");
    }

    #[test]
    fn test_script_preload_is_not_discovered() {
        let captured = Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured_sink = Arc::clone(&captured);
        let sink: RefSink = Arc::new(move |u: Url, _kind: urlx::Kind| {
            captured_sink.lock().unwrap().push(u);
            "asset.js".into()
        });
        let html = r#"<link rel="preload" as="script" href="/app.js"><link rel="preload" as="style" href="/site.css">"#;

        rewrite_html(
            html,
            &test_base(),
            &sink,
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();

        let captured = captured.lock().unwrap();
        assert_eq!(captured.len(), 1);
        assert_eq!(captured[0].path(), "/site.css");
    }

    #[test]
    fn test_meta_robots_nofollow_reported_when_respected() {
        let opts = HtmlOptions {
            respect_meta_robots: true,
            ..Default::default()
        };
        let (_, rep) = rewrite_html(
            "<html><head><meta name=\"robots\" content=\"noindex, nofollow\"></head><body><a href=\"/next\">next</a></body></html>",
            &test_base(),
            &test_sink(),
            &opts,
            true,
            true,
        )
        .unwrap();
        assert!(rep.meta_robots_nofollow);
    }

    #[test]
    fn test_meta_robots_nofollow_ignored_when_not_respected() {
        let (_, rep) = rewrite_html(
            "<html><head><meta name=\"robots\" content=\"nofollow\"></head></html>",
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert!(!rep.meta_robots_nofollow);
    }

    #[test]
    fn test_remove_scripts() {
        let (out, rep) = rewrite_html(
            "<html><body><script>alert(1)</script><p>hi</p></body></html>",
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep.scripts_removed, 1);
        assert!(!out.contains("<script>"));
    }

    #[test]
    fn test_strip_event_handlers() {
        let (out, rep) = rewrite_html(
            "<div onclick=\"alert(1)\">click</div>",
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep.handlers_removed, 1);
        assert!(!out.contains("onclick"));
    }

    #[test]
    fn test_neutralize_javascript_href() {
        let (out, rep) = rewrite_html(
            "<a href=\"javascript:void(0)\">link</a>",
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep.js_urls_neutralized, 1);
        assert!(out.contains("href=\"#\""));
    }

    #[test]
    fn test_remove_dead_link() {
        let (out, rep) = rewrite_html(
            "<html><head><link rel=\"preconnect\" href=\"https://cdn.com\"></head></html>",
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert!(rep.dead_links_removed >= 1);
        assert!(!out.contains("preconnect"));
    }

    #[test]
    fn test_inject_charset() {
        let (out, rep) = rewrite_html(
            "<html><head><title>Test</title></head><body></body></html>",
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert!(rep.charset_added);
        assert!(out.contains("utf-8"));
    }

    #[test]
    fn test_rewrite_style_block_css() {
        let (out, _) = rewrite_html(
            "<html><head><style>body { background: url(/img/bg.png); }</style></head></html>",
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert!(out.contains("assets/img/bg.png"), "got: {out}");
    }

    #[test]
    fn test_tracking_pixel_removed() {
        // 1×1 pixel — entire element removed
        let (out, rep) = rewrite_html(
            "<div>before</div><img src=\"https://pixel.example.com/g.gif\" width=\"1\" height=\"1\"><div>after</div>",
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(), true, true
        )
        .unwrap();
        assert_eq!(rep.tracking_pixels_removed, 1);
        assert!(
            !out.contains("<img"),
            "tracking pixel element must be removed entirely: {out}"
        );
        assert!(
            out.contains("<div>before</div>"),
            "surrounding content preserved"
        );
        assert!(
            out.contains("<div>after</div>"),
            "surrounding content preserved"
        );

        // hidden attribute — element removed
        let (out2, rep2) = rewrite_html(
            r#"<img src="https://example.com/a.png" hidden>"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep2.tracking_pixels_removed, 1);
        assert!(
            !out2.contains("<img"),
            "hidden img element must be removed: {out2}"
        );

        // display:none style — element removed
        let (out3, rep3) = rewrite_html(
            r#"<img src="https://example.com/b.png" style="display:none">"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep3.tracking_pixels_removed, 1);
        assert!(
            !out3.contains("<img"),
            "display:none img element must be removed: {out3}"
        );

        // Normal img is rewritten normally (not counted as tracking pixel)
        let (out4, rep4) = rewrite_html(
            r#"<img src="https://example.com/logo.png" width="200" height="100">"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep4.tracking_pixels_removed, 0);
        assert!(
            out4.contains("assets/logo.png"),
            "normal img must be rewritten: {out4}"
        );
        assert!(out4.contains("<img"), "normal img element preserved");
    }

    #[test]
    fn test_tracking_pixel_wpstats_id_removed() {
        // WordPress Stats tracking pixel — width=6 height=5, hidden via
        // CSS stylesheet rule img#wpstats{display:none}, not inline style.
        let (out, rep) = rewrite_html(
            "<div>before</div><img src=\"https://pixel.wp.com/g.gif?v=ext&amp;blog=123\" alt=\"\" width=\"6\" height=\"5\" id=\"wpstats\"><div>after</div>",
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(), true, true
        )
        .unwrap();
        assert_eq!(rep.tracking_pixels_removed, 1);
        assert!(
            !out.contains("<img"),
            "wpstats pixel element must be removed: {out}"
        );
        assert!(
            out.contains("<div>before</div>"),
            "surrounding content preserved"
        );
        assert!(
            out.contains("<div>after</div>"),
            "surrounding content preserved"
        );
    }

    #[test]
    fn test_tracking_pixel_src_host_removed() {
        // Tracking pixel on a *.pixel.* host that doesn't match width/height
        // or style checks — caught by the src URL host check.
        let (out, rep) = rewrite_html(
            "<div>before</div><img src=\"https://pixel.facebook.com/tr?id=123\" width=\"6\" height=\"5\"><div>after</div>",
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(), true, true
        )
        .unwrap();
        assert_eq!(rep.tracking_pixels_removed, 1);
        assert!(
            !out.contains("<img"),
            "tracking host pixel must be removed: {out}"
        );
        assert!(
            out.contains("<div>before</div>"),
            "surrounding content preserved"
        );
        assert!(
            out.contains("<div>after</div>"),
            "surrounding content preserved"
        );

        // pixel.wp.com with non-1×1 dimensions — caught by host check
        let (out2, rep2) = rewrite_html(
            "<img src=\"https://pixel.wp.com/g.gif?v=ext\" width=\"6\" height=\"5\" id=\"wpstats\">",
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(), true, true
        )
        .unwrap();
        assert_eq!(rep2.tracking_pixels_removed, 1);
        assert!(
            !out2.contains("<img"),
            "pixel.wp.com host must be removed: {out2}"
        );

        // Non-tracking host with non-1×1 dimensions — not a tracking pixel
        let (out3, rep3) = rewrite_html(
            "<img src=\"https://pixelperfect.com/logo.png\" width=\"200\" height=\"100\">",
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep3.tracking_pixels_removed, 0);
        assert!(
            out3.contains("<img"),
            "non-tracking host pixelperfect.com preserved: {out3}"
        );
        assert!(out3.contains("assets/logo.png"), "src rewritten normally");
    }

    #[test]
    fn test_hidden_input_removed() {
        let (out, rep) = rewrite_html(
            r#"<form><input type="hidden" name="csrf" value="abc123"><input type="text" name="q"></form>"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(), true, true
        )
        .unwrap();
        assert_eq!(rep.hidden_inputs_removed, 1);
        assert!(
            !out.contains("type=\"hidden\""),
            "hidden input removed: {out}"
        );
        assert!(
            out.contains("type=\"text\""),
            "visible input preserved: {out}"
        );

        // Multiple hidden inputs
        let (_out2, rep2) = rewrite_html(
            r#"<form><input type="hidden" name="a" value="1"><input type="hidden" name="b" value="2"><input type="text"></form>"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(), true, true
        )
        .unwrap();
        assert_eq!(rep2.hidden_inputs_removed, 2);

        // Bare hidden input with no other attributes
        let (_out3, rep3) = rewrite_html(
            r#"<input type="hidden">"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep3.hidden_inputs_removed, 1);

        // type=hidden inside a div (no form) — still removed
        let (_out4, rep4) = rewrite_html(
            r#"<div><input type="hidden" name="x"></div>"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep4.hidden_inputs_removed, 1);
    }

    #[test]
    fn test_template_removed() {
        let (out, rep) = rewrite_html(
            r#"<div>before</div><template><p>hidden content</p></template><div>after</div>"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep.templates_removed, 1);
        assert!(!out.contains("<template"), "template removed: {out}");
        assert!(out.contains("<div>before</div>"), "surrounding preserved");
        assert!(out.contains("<div>after</div>"), "surrounding preserved");

        // Multiple templates
        let (_out2, rep2) = rewrite_html(
            r#"<template><span>a</span></template><template><span>b</span></template>"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep2.templates_removed, 2);
        assert!(
            !_out2.contains("<template"),
            "all templates removed: {_out2}"
        );

        // Declarative shadow-root templates are capture output, not inert page
        // templates, and must survive into the JavaScript-free mirror.
        let (out3, rep3) = rewrite_html(
            r#"<template id="tmpl" shadowrootmode="open"><p>x</p></template>"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep3.templates_removed, 0);
        assert!(out3.contains("shadowrootmode=\"open\""));
    }

    #[test]
    fn test_empty_stylesheet_link_removed() {
        // Missing href entirely
        let (out, rep) = rewrite_html(
            r#"<link rel="stylesheet"><link rel="stylesheet" href="/css/site.css">"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep.empty_stylesheet_links_removed, 1);
        assert!(
            !out.contains(r#"rel="stylesheet">"#),
            "empty link removed: {out}"
        );
        assert!(
            out.contains("assets/css/site.css"),
            "valid link preserved: {out}"
        );

        // Empty href
        let (out2, rep2) = rewrite_html(
            r#"<link rel="stylesheet" href=""><link rel="stylesheet" href="/css/main.css">"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep2.empty_stylesheet_links_removed, 1);
        assert!(
            out2.contains("assets/css/main.css"),
            "valid link preserved: {out2}"
        );

        // Multiple empty links
        let (_out3, rep3) = rewrite_html(
            r#"<link rel="stylesheet"><link rel="stylesheet" href="">"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep3.empty_stylesheet_links_removed, 2);

        // rel="alternate stylesheet" — [rel*=stylesheet] is a substring match
        let (_out4, rep4) = rewrite_html(
            r#"<link rel="alternate stylesheet">"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep4.empty_stylesheet_links_removed, 1);

        // link without rel=stylesheet — NOT affected
        let (_out5, rep5) = rewrite_html(
            r#"<link rel="icon" href=""><link rel="preload" as="style">"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep5.empty_stylesheet_links_removed, 0);

        // Both empty-href AND non-screen media — both handlers fire,
        // both conditions are true so both counters increment.
        let (_out6, rep6) = rewrite_html(
            r#"<link rel="stylesheet" href="" media="print">"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep6.empty_stylesheet_links_removed, 1);
        assert_eq!(
            rep6.alt_media_removed, 1,
            "both conditions true even though element was already removed"
        );
    }

    #[test]
    fn test_shopify_checkout_web_prefetches_removed() {
        let (out, report) = rewrite_html(
            r#"<link rel="prefetch" as="style" href="/cdn/shopifycloud/checkout-web/assets/app.css"><link rel="prefetch" as="script" href="/cdn/shopifycloud/checkout-web/app.js"><link rel="stylesheet" href="/css/site.css">"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(report.shopify_checkout_web_removed, 2);
        assert!(
            !out.contains("checkout-web"),
            "checkout prefetch remained: {out}"
        );
        assert!(
            out.contains("assets/css/site.css"),
            "normal stylesheet removed: {out}"
        );
    }

    #[test]
    fn test_alt_media_removed() {
        // print media — should be removed
        let (out, rep) = rewrite_html(
            r#"<link rel="stylesheet" href="/css/print.css" media="print"><link rel="stylesheet" href="/css/screen.css" media="screen">"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(), true, true
        )
        .unwrap();
        assert_eq!(rep.alt_media_removed, 1);
        assert!(!out.contains("print.css"), "print media removed: {out}");
        assert!(out.contains("screen.css"), "screen media preserved: {out}");

        // Multiple non-screen links
        let (_out1b, rep1b) = rewrite_html(
            r#"<link rel="stylesheet" href="/a.css" media="print"><link rel="stylesheet" href="/b.css" media="speech">"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(), true, true
        )
        .unwrap();
        assert_eq!(rep1b.alt_media_removed, 2);

        // screen with query — media type is still "screen", keep
        let (out2, rep2) = rewrite_html(
            r#"<link rel="stylesheet" href="/css/resp.css" media="screen and (max-width: 600px)">"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep2.alt_media_removed, 0);
        assert!(out2.contains("resp.css"), "screen+query preserved: {out2}");

        // No media attr on a stylesheet — keep (treated as "all")
        let (out3, _) = rewrite_html(
            r#"<link rel="stylesheet" href="/css/default.css">"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert!(
            out3.contains("default.css"),
            "no media attr preserved: {out3}"
        );

        // link with media attr but without rel*=stylesheet — NOT affected
        let (_out3b, rep3b) = rewrite_html(
            r#"<link rel="preload" as="style" href="/css/pre.css" media="print">"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep3b.alt_media_removed, 0);

        // <style media="print"> — removed
        let (out4, rep4) = rewrite_html(
            r#"<style media="print">body { font-size: 12pt; }</style><style>body { color: red; }</style>"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(), true, true
        )
        .unwrap();
        assert_eq!(rep4.alt_media_removed, 1);
        assert!(!out4.contains("12pt"), "print style removed: {out4}");
        assert!(
            out4.contains("color: red"),
            "screen style preserved: {out4}"
        );

        // <style media="all"> — keep
        let (_out5, rep5) = rewrite_html(
            r#"<style media="all">body { margin: 0; }</style>"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep5.alt_media_removed, 0);

        // "only print" — non-screen, remove
        let (_out6, rep6) = rewrite_html(
            r#"<link rel="stylesheet" href="/css/p.css" media="only print">"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep6.alt_media_removed, 1);

        // "not screen" — excludes screen, remove
        let (_out7, rep7) = rewrite_html(
            r#"<link rel="stylesheet" href="/css/ns.css" media="not screen">"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep7.alt_media_removed, 1);

        // "not print" — excludes print, so screen IS included, keep
        let (_out8, rep8) = rewrite_html(
            r#"<link rel="stylesheet" href="/css/np.css" media="not print">"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep8.alt_media_removed, 0);
        assert!(_out8.contains("np.css"), "not print preserved: {_out8}");
    }

    #[test]
    fn test_hidden_elements_removed() {
        // display:none on a div
        let (out, rep) = rewrite_html(
            r#"<div>visible</div><div style="display:none">hidden</div>"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep.hidden_elements_removed, 1);
        assert!(out.contains("visible"), "visible div preserved: {out}");
        assert!(!out.contains("hidden</div>"), "hidden div removed: {out}");

        // visibility:hidden on a span
        let (out2, rep2) = rewrite_html(
            r#"<span style="visibility:hidden">invisible</span><span>ok</span>"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep2.hidden_elements_removed, 1);
        assert!(
            !out2.contains("invisible</span>"),
            "hidden span removed: {out2}"
        );
        assert!(out2.contains("ok</span>"), "visible span preserved: {out2}");

        // display:none on an img is tracked by the img handler, not the catch-all
        let (out3, rep3) = rewrite_html(
            r#"<img src="https://example.com/p.png" style="display:none">"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep3.tracking_pixels_removed, 1);
        assert_eq!(
            rep3.hidden_elements_removed, 0,
            "img hidden style counted as tracking pixel, not hidden element"
        );
        assert!(!out3.contains("<img"), "hidden img removed: {out3}");

        // Element with style that does NOT hide — not removed
        let (_out4, rep4) = rewrite_html(
            r#"<div style="color:red; font-size:12px">styled</div>"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep4.hidden_elements_removed, 0);

        // Element with no style attribute — not removed
        let (_out5, rep5) = rewrite_html(
            r#"<div>plain</div>"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep5.hidden_elements_removed, 0);

        // Element with empty style attribute — not removed
        let (_out6, rep6) = rewrite_html(
            r#"<div style="">empty-style</div>"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep6.hidden_elements_removed, 0);

        // UPPERCASE display:none — should still match (we lowercase)
        let (_out7, rep7) = rewrite_html(
            r#"<div style="DISPLAY:NONE">caps</div>"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep7.hidden_elements_removed, 1);

        // Compound style with display:none among other properties
        let (_out8, rep8) = rewrite_html(
            r#"<p style="color:red; display:none; font-size:12px">compound</p>"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep8.hidden_elements_removed, 1);

        // Multiple hidden elements in one document
        let (_out9, rep9) = rewrite_html(
            r#"<div style="display:none">a</div><span style="visibility:hidden">b</span><p>c</p>"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep9.hidden_elements_removed, 2);
        assert!(_out9.contains("<p>c</p>"), "visible element preserved");

        // Element that is both hidden AND has event handlers — both actions apply
        let (_out10, rep10) = rewrite_html(
            r#"<div style="display:none" onclick="alert(1)">double</div>"#,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep10.hidden_elements_removed, 1);
        assert_eq!(rep10.handlers_removed, 1);
    }

    #[test]
    fn test_hidden_states_can_be_preserved() {
        let opts = HtmlOptions {
            preserve_hidden_states: true,
            ..Default::default()
        };
        let (out, rep) = rewrite_html(
            r#"<div style="display:none">hidden</div><span style="visibility:hidden">also hidden</span>"#,
            &test_base(),
            &test_sink(),
            &opts,
            true,
            true,
        )
        .unwrap();
        assert_eq!(rep.hidden_elements_removed, 0);
        assert!(
            out.contains("hidden"),
            "hidden content was discarded: {out}"
        );
        assert!(
            out.contains("display:none"),
            "hidden style was changed: {out}"
        );
    }

    #[test]
    fn test_is_non_screen_media() {
        assert!(is_non_screen_media("print"));
        assert!(is_non_screen_media("speech"));
        assert!(!is_non_screen_media("screen"));
        assert!(!is_non_screen_media("all"));
        assert!(!is_non_screen_media(""));
        assert!(!is_non_screen_media("screen and (max-width: 600px)"));
        assert!(!is_non_screen_media("only screen"));
        assert!(is_non_screen_media("not screen"));
        // "screen, print" — one screen query means keep
        assert!(!is_non_screen_media("screen, print"));
        // "print, braille" — all non-screen
        assert!(is_non_screen_media("print, braille"));
    }

    #[test]
    fn test_is_hiding_style() {
        assert!(is_hiding_style("display:none"));
        assert!(is_hiding_style("display: none"));
        assert!(is_hiding_style("visibility:hidden"));
        assert!(is_hiding_style("color:red;display:none;font-size:12px"));
        assert!(!is_hiding_style("color: red"));
        assert!(!is_hiding_style("display: block"));
        assert!(!is_hiding_style(""));
    }

    #[test]
    fn test_strip_viewport_styles() {
        // Typical force_lazy.js output — all three stripped
        assert_eq!(
            strip_viewport_styles(
                "transform: scale3d(0.101171, 0.101171, 1) !important; transform-origin: 50% 0px 0px !important; min-height: 988.426vh !important"
            ),
            ""
        );

        // Viewport styles mixed with legitimate styles
        assert_eq!(
            strip_viewport_styles(
                "color: red; transform: scale3d(0.5, 0.5, 1) !important; font-size: 12px; min-height: 200vh !important"
            ),
            "color: red; font-size: 12px"
        );

        // Only legitimate styles — no change
        assert_eq!(
            strip_viewport_styles("color: red; font-size: 12px"),
            "color: red; font-size: 12px"
        );

        // Empty style
        assert_eq!(strip_viewport_styles(""), "");

        // Only transform-origin (edge case)
        assert_eq!(
            strip_viewport_styles("transform-origin: 0 0 0 !important"),
            ""
        );

        // Legitimate min-height WITHOUT scale3d — preserved
        assert_eq!(
            strip_viewport_styles("min-height: 100vh; color: red"),
            "min-height: 100vh; color: red"
        );

        // Legitimate min-height WITH scale3d — stripped (optimization detected)
        assert_eq!(
            strip_viewport_styles("transform: scale3d(0.5, 0.5, 1); min-height: 100vh; color: red"),
            "color: red"
        );
    }

    #[test]
    fn test_viewport_styles_stripped_from_html() {
        // Simulates the full HTML path: <html> with viewport optimization
        // styles should have them stripped.
        let (out, _) = rewrite_html(
            "<html style=\"transform: scale3d(0.1, 0.1, 1) !important; transform-origin: 50% 0 0 !important; min-height: 1000vh !important;\"><head></head><body><p>hi</p></body></html>",
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(), true, true
        )
        .unwrap();
        assert!(!out.contains("scale3d"), "scale3d stripped: {out}");
        assert!(
            !out.contains("transform-origin"),
            "transform-origin stripped: {out}"
        );
        assert!(!out.contains("min-height"), "min-height stripped: {out}");
        assert!(out.contains("<p>hi</p>"), "content preserved: {out}");
    }

    #[test]
    fn test_viewport_styles_preserve_legitimate_html_style() {
        // <html> with only legitimate styles should not be affected
        let (out, _) = rewrite_html(
            "<html style=\"color: red; font-size: 16px;\"><head></head><body><p>hi</p></body></html>",
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(), true, true
        )
        .unwrap();
        assert!(
            out.contains("color: red"),
            "legitimate style preserved: {out}"
        );
        assert!(
            out.contains("font-size: 16px"),
            "legitimate style preserved: {out}"
        );
    }

    // --- merge_srcset_entries tests ---

    #[test]
    fn test_merge_srcset_entries_normal() {
        // Normal srcset with comma-space separated entries.
        let entries = merge_srcset_entries("img.jpg 1x, img@2x.jpg 2x");
        assert_eq!(entries.len(), 2, "two normal entries");
        assert_eq!(entries[0].trim(), "img.jpg 1x");
        assert_eq!(entries[1].trim(), "img@2x.jpg 2x");
    }

    #[test]
    fn test_merge_srcset_entries_single() {
        let entries = merge_srcset_entries("img.jpg");
        assert_eq!(entries.len(), 1, "single entry");
        assert_eq!(entries[0].trim(), "img.jpg");
    }

    #[test]
    fn test_merge_srcset_entries_substack_cdn() {
        // Substack-style srcset: CDN URLs with embedded commas in path.
        let srcset = "w_424,c_limit,f_webp,q_auto:good,fl_progressive:steep/https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com%2Fpublic%2Fimages%2Fabcd_750x500.jpeg 424w, w_640,c_limit,f_webp,q_auto:good,fl_progressive:steep/https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com%2Fpublic%2Fimages%2Fabcd_750x500.jpeg 640w";
        let entries = merge_srcset_entries(srcset);
        assert_eq!(entries.len(), 2, "two srcset entries (not 12 fragments)");
        // Each entry should contain the full CDN URL with its descriptor.
        assert!(
            entries[0].contains("fl_progressive:steep/https%3A%2F%2Fsubstack-post-media"),
            "entry 0 has full CDN URL: {}",
            entries[0]
        );
        assert!(
            entries[0].trim().ends_with("424w"),
            "entry 0 ends with descriptor: {}",
            entries[0]
        );
        assert!(
            entries[1].contains("fl_progressive:steep/https%3A%2F%2Fsubstack-post-media"),
            "entry 1 has full CDN URL: {}",
            entries[1]
        );
        assert!(
            entries[1].trim().ends_with("640w"),
            "entry 1 ends with descriptor: {}",
            entries[1]
        );
    }

    #[test]
    fn test_merge_srcset_entries_substack_with_newlines() {
        // Multi-line srcset as commonly found in Substack HTML.
        let srcset = "w_424,c_limit,f_webp,q_auto:good,fl_progressive:steep/https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com%2Fpublic%2Fimages%2Fabcd_750x500.jpeg 424w,\nw_640,c_limit,f_webp,q_auto:good,fl_progressive:steep/https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com%2Fpublic%2Fimages%2Fabcd_750x500.jpeg 640w";
        let entries = merge_srcset_entries(srcset);
        assert_eq!(entries.len(), 2, "multiline srcset: two entries");
        assert!(
            entries[0].trim().ends_with("424w"),
            "first entry: {}",
            entries[0]
        );
        assert!(
            entries[1].trim().ends_with("640w"),
            "second entry: {}",
            entries[1]
        );
    }

    #[test]
    fn test_merge_srcset_entries_mixed_absolute_and_relative() {
        // Absolute URLs alongside relative CDN URLs — absolute ones start
        // new entries.
        let srcset = "https://cdn.example.com/a.jpg 1x, icon-32.png 2x";
        let entries = merge_srcset_entries(srcset);
        assert_eq!(entries.len(), 2);
        assert!(entries[0].contains("https://cdn.example.com/a.jpg"));
        assert!(entries[1].contains("icon-32.png"));
    }

    #[test]
    fn test_merge_srcset_entries_root_relative() {
        // Root-relative URLs should NOT be merged — each starts a new entry.
        let srcset = "/img/small.jpg 480w, /img/large.jpg 1024w";
        let entries = merge_srcset_entries(srcset);
        assert_eq!(entries.len(), 2);
        assert!(entries[0].contains("/img/small.jpg"));
        assert!(entries[1].contains("/img/large.jpg"));
    }

    // --- Full HTML rewrite with Substack srcset ---

    #[test]
    fn test_srcset_substack_cdn_through_html() {
        // Verify that Substack CDN srcset survives HTML rewriting
        // without being fragmented.
        let html = r#"<img srcset="w_424,c_limit,f_webp,q_auto:good,fl_progressive:steep/https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com%2Fpublic%2Fimages%2Fabcd_750x500.jpeg 424w, w_640,c_limit,f_webp,q_auto:good,fl_progressive:steep/https%3A%2F%2Fsubstack-post-media.s3.amazonaws.com%2Fpublic%2Fimages%2Fabcd_750x500.jpeg 640w">"#;
        let (out, _) = rewrite_html(
            html,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        // Only the highest-resolution candidate is retained. Check that no
        // fragment became a separate srcset entry and the source URL remains.
        assert!(!out.contains("424w"), "smaller descriptor removed: {out}");
        assert!(out.contains("640w"), "640w descriptor preserved: {out}");
        assert!(
            out.contains("substack-post-media"),
            "source URL preserved: {out}"
        );
        // Verify one entry by counting occurrences of the sink prefix.
        assert_eq!(
            out.matches("assets/").count(),
            1,
            "exactly 1 rewritten URL in srcset: {out}"
        );
    }

    #[test]
    fn test_srcset_normal_entries_unaffected() {
        // Normal srcset retains only the highest-resolution candidate.
        let html = r#"<img srcset="/img/small.jpg 480w, /img/large.jpg 1024w">"#;
        let (out, _) = rewrite_html(
            html,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        assert!(!out.contains("img/small.jpg"), "small image removed: {out}");
        assert!(out.contains("img/large.jpg"), "large image present: {out}");
        assert!(out.contains("1024w"), "descriptor preserved: {out}");
    }

    #[test]
    fn test_srcset_decodes_amp_query_separator() {
        let captured = Arc::new(std::sync::Mutex::new(Vec::new()));
        let captured_sink = Arc::clone(&captured);
        let sink: RefSink = Arc::new(move |u: Url, _kind: urlx::Kind| {
            captured_sink.lock().unwrap().push(u);
            "asset.jpg".into()
        });
        let html = r#"<img srcset="/img/product.jpg?v=1&amp;width=200 200w">"#;

        rewrite_html(
            html,
            &test_base(),
            &sink,
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();

        let urls = captured.lock().unwrap();
        assert_eq!(urls.len(), 1);
        let pairs: Vec<_> = urls[0].query_pairs().collect();
        assert_eq!(
            pairs,
            vec![("v".into(), "1".into()), ("width".into(), "200".into())]
        );
    }

    #[test]
    fn test_srcset_source_element() {
        // <source srcset> should also be handled.
        let html = r#"<source srcset="w_424,c_limit,f_webp/https%3A%2F%2Fs3.example.com%2Fimg.jpeg 424w, w_640,c_limit,f_webp/https%3A%2F%2Fs3.example.com%2Fimg.jpeg 640w">"#;
        let (out, _) = rewrite_html(
            html,
            &test_base(),
            &test_sink(),
            &HtmlOptions::default(),
            true,
            true,
        )
        .unwrap();
        // Only the highest-resolution descriptor remains, with no bare fragments.
        assert!(!out.contains("424w"), "smaller descriptor removed: {out}");
        assert!(out.contains("640w"), "640w descriptor preserved: {out}");
        assert_eq!(out.matches("assets/").count(), 1, "one source URL: {out}");
    }

    #[test]
    fn rewrite_srcset_urls_preserves_every_descriptor() {
        let out = rewrite_srcset_urls("small.jpg 400w, large.jpg 2x", |reference| {
            Some(reference.replace(".jpg", ".webp"))
        });
        assert_eq!(out, "small.webp 400w, large.webp 2x");
    }

    // --- Unit tests for helpers ---

    #[test]
    fn test_descriptor_pat() {
        assert!(descriptor_pat("424w"));
        assert!(descriptor_pat("2x"));
        assert!(descriptor_pat("1x"));
        assert!(!descriptor_pat("424"));
        assert!(!descriptor_pat("w424"));
        assert!(!descriptor_pat("abc"));
        assert!(!descriptor_pat(""));
        assert!(!descriptor_pat("w"));
        assert!(!descriptor_pat("x"));
    }

    #[test]
    fn test_starts_new_entry() {
        assert!(starts_new_entry("https://example.com/img.jpg"));
        assert!(starts_new_entry("http://example.com/img.jpg"));
        assert!(starts_new_entry("/img.jpg"));
        assert!(starts_new_entry("./img.jpg"));
        assert!(starts_new_entry("../img.jpg"));
        assert!(!starts_new_entry("w_424"));
        assert!(!starts_new_entry("fl_progressive:steep"));
        assert!(!starts_new_entry("img.jpg 1x"));
    }

    #[test]
    fn test_ends_with_descriptor() {
        assert!(ends_with_descriptor(
            "w_424,c_limit/https://.../img.jpeg 424w"
        ));
        assert!(!ends_with_descriptor("w_424,c_limit"));
        assert!(ends_with_descriptor("https://ex.com/img.jpg 2x"));
        assert!(!ends_with_descriptor("https://ex.com/img.jpg"));
    }

    #[test]
    fn test_accept_exts_comments_out_banned_when_populated() {
        let opts = HtmlOptions {
            accept_exts: Arc::new(crate::config::default_accept_exts()),
            ..Default::default()
        };
        let base = test_base();
        let sink = test_sink();
        let sort_query = true;
        let strip_www = true;

        // .swf is NOT in default_accept_exts → commented out
        let (out, _) = rewrite_html(
            r#"<a href="/game.swf">Play</a>"#,
            &base,
            &sink,
            &opts,
            sort_query,
            strip_www,
        )
        .unwrap();
        assert!(
            out.contains("<!--<a href"),
            ".swf link must be wrapped in comments, got: {out}"
        );
        assert!(
            out.contains("-->"),
            ".swf link must be wrapped in comments, got: {out}"
        );
        assert!(
            out.contains("game.swf"),
            ".swf URL text preserved inside comment, got: {out}"
        );

        // .png IS in default_accept_exts → rewritten normally (not commented)
        let (out2, _) = rewrite_html(
            r#"<a href="/img/photo.png">Photo</a>"#,
            &base,
            &sink,
            &opts,
            sort_query,
            strip_www,
        )
        .unwrap();
        assert!(
            !out2.starts_with("<!--"),
            ".png link must not be commented out, got: {out2}"
        );
        assert!(
            out2.contains("photo.png"),
            ".png URL rewritten to local path, got: {out2}"
        );

        // Extensionless paths are always accepted
        let (out3, _) = rewrite_html(
            r#"<a href="/api/data">Data</a>"#,
            &base,
            &sink,
            &opts,
            sort_query,
            strip_www,
        )
        .unwrap();
        assert!(
            !out3.starts_with("<!--"),
            "extensionless link must not be commented out, got: {out3}"
        );
    }

    #[test]
    fn test_accept_exts_empty_set_comments_nothing_out() {
        let opts = HtmlOptions {
            accept_exts: Arc::new(FxHashSet::default()),
            ..Default::default()
        };
        let base = test_base();
        let sink = test_sink();
        let sort_query = true;
        let strip_www = true;

        let (out, _) = rewrite_html(
            r#"<a href="/game.swf">Play</a>"#,
            &base,
            &sink,
            &opts,
            sort_query,
            strip_www,
        )
        .unwrap();
        assert!(
            !out.starts_with("<!--"),
            "empty accept set must not comment anything out (backwards compat), got: {out}"
        );
    }
}
