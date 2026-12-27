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
        let content = el.get_attribute("content").unwrap_or_default();
        if crate::robots::meta_robots_nofollow(&name, &content) {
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
        let event_attrs: Vec<String> = el
            .attributes()
            .iter()
            .map(|attribute| attribute.name())
            .filter(|name| name.starts_with("on"))
            .collect();
        for attr_name in event_attrs {
            if el.has_attribute(&attr_name) {
                r.handlers_removed += 1;
                el.remove_attribute(&attr_name);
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

    fn rewrite(html: &str, opts: &HtmlOptions) -> (String, HtmlReport) {
        rewrite_html(html, &test_base(), &test_sink(), opts, true, true).unwrap()
    }

    fn rewrite_default(html: &str) -> (String, HtmlReport) {
        rewrite(html, &HtmlOptions::default())
    }

    fn rewrite_with_sink(html: &str, opts: &HtmlOptions, sink: &RefSink) -> (String, HtmlReport) {
        rewrite_html(html, &test_base(), sink, opts, true, true).unwrap()
    }

    fn element_predicate<F>(html: &str, predicate: F) -> bool
    where
        F: Fn(&Element) -> bool + 'static,
    {
        let result: Arc<std::sync::Mutex<Option<bool>>> =
            Arc::new(std::sync::Mutex::new(None));
        let capture = Arc::clone(&result);
        let handler = element!("*", move |el| {
            let mut slot = capture.lock().unwrap();
            if slot.is_none() {
                *slot = Some(predicate(&*el));
            }
            Ok(())
        });
        rewrite_str(
            html,
            RewriteStrSettings::new().append_element_content_handler(handler),
        )
        .unwrap();
        result.lock().unwrap().expect("element matched")
    }

    #[test]
    fn test_the_property_is_unicode_white_space_and_nothing_else() {
        for codepoint in [
            0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x20, 0x85, 0xA0, 0x1680, 0x2000, 0x2001, 0x2002,
            0x2003, 0x2004, 0x2005, 0x2006, 0x2007, 0x2008, 0x2009, 0x200A, 0x2028, 0x2029,
            0x202F, 0x205F, 0x3000,
        ] {
            assert!(
                char::from_u32(codepoint).unwrap().is_whitespace(),
                "U+{codepoint:04X}"
            );
        }
        for codepoint in [0x1C, 0x1D, 0x1E, 0x1F, 0x200B, 0xFEFF, 0x00] {
            assert!(
                !char::from_u32(codepoint).unwrap().is_whitespace(),
                "U+{codepoint:04X}"
            );
        }
    }

    #[test]
    fn test_trim_stops_at_bytes_python_would_strip() {
        let separator = "\u{1c}";
        assert_eq!(
            format!("{separator} padded {separator}").trim(),
            format!("{separator} padded {separator}")
        );
        assert_eq!(" \t padded \n ".trim(), "padded");
        assert_eq!(separator.trim(), separator);
        assert_eq!("".trim(), "");
    }

    #[test]
    fn test_split_whitespace_keeps_runs_python_would_split_on() {
        assert_eq!(
            "one two".split_whitespace().collect::<Vec<_>>(),
            ["one", "two"]
        );
        assert_eq!(
            "  one \n two  ".split_whitespace().collect::<Vec<_>>(),
            ["one", "two"]
        );
        let separator = "\u{1c}";
        let joined = format!("one{separator}two");
        assert_eq!(
            joined.split_whitespace().collect::<Vec<_>>(),
            [joined.as_str()]
        );
        assert!("".split_whitespace().collect::<Vec<_>>().is_empty());
        assert_eq!(
            separator.split_whitespace().collect::<Vec<_>>(),
            [separator]
        );
    }

    #[test]
    fn test_a_srcset_entry_holding_a_separator_is_one_field() {
        for separator in ["\x1c", "\x1d", "\x1e", "\x1f"] {
            let entry = format!("photo.png{separator}2x");
            assert_eq!(merge_srcset_entries(&entry), [entry.clone()]);
            assert_eq!(
                highest_resolution_srcset_entry(&[entry, "other.png 1x".to_string()]),
                Some("other.png 1x".to_string())
            );
        }
    }

    #[test]
    fn test_a_hidden_style_holding_a_separator_is_not_compacted_away() {
        assert!(is_hiding_style("display:none"));
        assert!(!is_hiding_style("display:\x1cnone"));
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

    #[test]
    fn test_meta_robots_nofollow_matches_case_insensitively() {
        let opts = HtmlOptions {
            respect_meta_robots: true,
            ..Default::default()
        };
        let (_, report) = rewrite("<meta NAME=\"ROBOTS\" CONTENT=\"index, NoFollow\">", &opts);
        assert!(report.meta_robots_nofollow);
        let (_, report2) = rewrite("<meta name=\"robots\" content=\"nofollowish\">", &opts);
        assert!(
            !report2.meta_robots_nofollow,
            "the token must match the whole word"
        );
    }

    #[test]
    fn test_dead_link_preload_of_a_script_href() {
        let (_, report) = rewrite_default("<link rel=\"modulepreload\" href=\"/app.js\">");
        assert_eq!(report.dead_links_removed, 1);
        let (_, report2) = rewrite_default("<link rel=\"prefetch\" as=\"style\" href=\"/app.js\">");
        assert_eq!(
            report2.dead_links_removed, 1,
            "a preload/prefetch of a .js href is dead whatever `as` says"
        );
        let (_, report3) = rewrite_default("<link rel=\"prefetch\" as=\"style\" href=\"/app.css\">");
        assert_eq!(report3.dead_links_removed, 0);
    }

    #[test]
    fn test_strip_all_html_and_svg_event_handlers() {
        let (out, report) = rewrite_default(
            "<details open ONtoggle=\"run()\" onunknown=\"run()\">details</details><svg><g onbegin=\"run()\"></g></svg>",
        );
        assert_eq!(report.handlers_removed, 3);
        assert!(!out.contains("ONtoggle"));
        assert!(!out.contains("onunknown"));
        assert!(!out.contains("onbegin"));
    }

    #[test]
    fn test_untouched_markup_is_byte_identical() {
        let html = "<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n  <meta charset=\"utf-8\">\n  <title>A &amp; B</title>\n</head>\n<body>\n<!-- keep me -->\n<p class='x' id=p1 data-q=\"say &quot;hi&quot;\">Hi &copy; there</p>\n<br/>\n<input type=text value=unquoted>\n</body>\n</html>";
        let (out, _) = rewrite_default(html);
        assert_eq!(
            out,
            html.replace("<head>", "<head><meta charset=\"utf-8\">")
        );
    }

    #[test]
    fn test_untouched_markup_is_byte_identical_without_head() {
        let html = "<div class='a' DATA-X=1><br/><p>a &lt; b &#169;</p><!-- c --></div>";
        let (out, _) = rewrite_default(html);
        assert_eq!(out, html);
    }

    #[test]
    fn test_doctype_and_processing_instructions_pass_through() {
        let html = "<!DOCTYPE html><?php echo \"x\"; ?><p>ok</p>";
        let (out, _) = rewrite_default(html);
        assert_eq!(out, html);
    }

    #[test]
    fn test_removed_element_leaves_no_gap() {
        let (out, _) = rewrite_default("<div><script>var x = 1;</script><p>keep</p></div>");
        assert_eq!(out, "<div><p>keep</p></div>");
    }

    #[test]
    fn test_removed_void_element_keeps_following_content() {
        let (out, report) = rewrite_default(
            "<p><img src=\"https://example.com/a.png\" width=\"1\" height=\"1\">tail</p>",
        );
        assert_eq!(report.tracking_pixels_removed, 1);
        assert_eq!(out, "<p>tail</p>");
    }

    #[test]
    fn test_mutated_tag_keeps_source_spelling() {
        let (out, _) = rewrite_default("<a HREF=\"/docs\" TITLE='X' data-a=1 tabindex>Docs</a>");
        assert_eq!(
            out,
            "<a HREF=\"docs/index.html\" TITLE='X' data-a=1 tabindex>Docs</a>"
        );
    }

    #[test]
    fn test_set_attribute_targets_the_first_duplicate() {
        let (out, _) =
            rewrite_default("<a href=\"/docs\" data-x=\"1\" href=\"/other\">Docs</a>");
        assert_eq!(
            out,
            "<a href=\"docs/index.html\" data-x=\"1\" href=\"/other\">Docs</a>"
        );
    }

    #[test]
    fn test_attribute_value_escaping_matches_lol_html() {
        let sink: RefSink = Arc::new(|_u, _k| "a&b\"c.png".into());
        let (out, _) =
            rewrite_with_sink("<img src=\"/a.png\" alt=\"b\">", &HtmlOptions::default(), &sink);
        assert_eq!(out, "<img src=\"a&b&quot;c.png\" alt=\"b\">");
    }

    #[test]
    fn test_self_closing_start_tag_gains_a_space_when_rewritten() {
        let (out, _) = rewrite_default("<svg><image href=\"a.png\"/></svg>");
        assert_eq!(out, "<svg><image href=\"assets/a.png\" /></svg>");
    }

    #[test]
    fn test_handlers_run_inside_removed_content() {
        let captured = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = Arc::clone(&captured);
        let sink: RefSink = Arc::new(move |u: Url, _kind| {
            recorded.lock().unwrap().push(u.to_string());
            "assets/a.png".into()
        });
        let (out, report) = rewrite_with_sink(
            "<template><img src=\"/img/a.png\"><input type=\"hidden\"></template>",
            &HtmlOptions::default(),
            &sink,
        );
        assert_eq!(out, "");
        assert_eq!(report.templates_removed, 1);
        assert_eq!(report.hidden_inputs_removed, 1);
        assert_eq!(*captured.lock().unwrap(), ["https://example.com/img/a.png"]);

        let (out2, report2) = rewrite_with_sink(
            "<template><!--[if IE]><p>old</p><![endif]--></template>",
            &HtmlOptions::default(),
            &sink,
        );
        assert_eq!(out2, "");
        assert_eq!(report2.cond_comments_removed, 1);
    }

    #[test]
    fn test_remove_and_keep_content_keeps_content_verbatim() {
        let opts = HtmlOptions {
            keep_noscript: true,
            ..Default::default()
        };
        let (out, report) = rewrite("<noscript>plain &amp; <b>bold</b></noscript>", &opts);
        assert_eq!(out, "plain &amp; <b>bold</b>");
        assert_eq!(report.noscript_unwrapped, 1);
        assert_eq!(report.noscript_removed, 0);
    }

    #[test]
    fn test_noscript_content_is_not_dispatched_to_handlers() {
        let captured = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = Arc::clone(&captured);
        let sink: RefSink = Arc::new(move |u: Url, _maybe| {
            recorded.lock().unwrap().push(u.to_string());
            "assets/a.png".into()
        });
        let opts = HtmlOptions {
            keep_noscript: true,
            ..Default::default()
        };
        let (out, report) = rewrite_with_sink(
            "<noscript><img src=\"/img/a.png\"></noscript>",
            &opts,
            &sink,
        );
        assert_eq!(out, "<img src=\"/img/a.png\">");
        assert!(captured.lock().unwrap().is_empty());
        assert_eq!(report.tracking_pixels_removed, 0);
        let (out2, report2) = rewrite_with_sink(
            "<noscript><img src=\"/img/a.png\"></noscript>",
            &HtmlOptions::default(),
            &sink,
        );
        assert_eq!(out2, "");
        assert_eq!(report2.noscript_removed, 1);
        assert!(captured.lock().unwrap().is_empty());
    }

    #[test]
    fn test_noscript_removed_by_default() {
        let (out, report) = rewrite_default("<div>a</div><noscript><p>x</p></noscript><div>b</div>");
        assert_eq!(out, "<div>a</div><div>b</div>");
        assert_eq!(report.noscript_removed, 1);
    }

    #[test]
    fn test_plaintext_makes_the_rest_of_the_document_opaque() {
        let html = "<div>a</div><plaintext><script>alert(1)</script>";
        let (out, report) = rewrite_default(html);
        assert_eq!(out, html);
        assert_eq!(report.scripts_removed, 0);
    }

    #[test]
    fn test_script_content_with_markup_is_not_rewritten() {
        let captured = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = Arc::clone(&captured);
        let sink: RefSink = Arc::new(move |u: Url, _kind| {
            recorded.lock().unwrap().push(u.to_string());
            "assets/a.png".into()
        });
        let (out, report) = rewrite_with_sink(
            "<script>var s = '<img src=\"/a.png\">';</script>",
            &HtmlOptions::default(),
            &sink,
        );
        assert_eq!(out, "");
        assert_eq!(report.scripts_removed, 1);
        assert!(captured.lock().unwrap().is_empty());
    }

    #[test]
    fn test_unclosed_removed_element_drops_the_tail() {
        let (out, report) = rewrite_default("<div><script>var x = 1;<p>tail</p>");
        assert_eq!(report.scripts_removed, 1);
        assert_eq!(out, "<div>");
    }

    #[test]
    fn test_element_stack_pops_to_the_last_matching_element() {
        let (out, _) = rewrite_default("<div><div><img src=\"/a.png\"></div></div>");
        assert_eq!(out, "<div><div><img src=\"assets/a.png\"></div></div>");
    }

    #[test]
    fn test_end_tag_without_an_open_element_is_preserved() {
        let (out, _) = rewrite_default("</div><p>x</p>");
        assert_eq!(out, "</div><p>x</p>");
    }

    #[test]
    fn test_stray_start_tag_at_eof_is_preserved() {
        let (out, _) = rewrite_default("<p>x</p><img src='/a.png'");
        assert_eq!(out, "<p>x</p><img src='/a.png'");
    }

    #[test]
    fn test_input_type_hidden_matches_case_insensitively() {
        let (_, report) = rewrite_default("<input TYPE=\"HIDDEN\">");
        assert_eq!(report.hidden_inputs_removed, 1);
    }

    #[test]
    fn test_svg_namespace_uses_case_sensitive_attribute_values() {
        let (_, report) = rewrite_default("<svg><link rel=\"STYLESHEET\"></svg>");
        assert_eq!(
            report.empty_stylesheet_links_removed, 0,
            "SVG attribute values compare case-sensitively"
        );
        let (_, report2) = rewrite_default("<link rel=\"STYLESHEET\">");
        assert_eq!(
            report2.empty_stylesheet_links_removed, 1,
            "HTML attribute values compare case-insensitively"
        );
    }

    #[test]
    fn test_font_with_a_face_attribute_leaves_foreign_content() {
        let (_, report) =
            rewrite_default("<svg><font color=\"red\"><link rel=\"STYLESHEET\"></font></svg>");
        assert_eq!(report.empty_stylesheet_links_removed, 1);
        let (_, report2) =
            rewrite_default("<svg><font><link rel=\"STYLESHEET\"></font></svg>");
        assert_eq!(report2.empty_stylesheet_links_removed, 0);
    }

    #[test]
    fn test_svg_self_closing_child_stays_in_svg() {
        let (out, _) =
            rewrite_default("<svg><image href=\"a.png\"/><image href=\"b.png\"></image></svg>");
        assert_eq!(
            out,
            "<svg><image href=\"assets/a.png\" /><image href=\"assets/b.png\"></image></svg>"
        );
    }

    #[test]
    fn test_integration_point_enters_html() {
        let (_, report) = rewrite_default("<svg><title><link rel=\"STYLESHEET\"></title></svg>");
        assert_eq!(report.empty_stylesheet_links_removed, 1);
        let (_, report2) =
            rewrite_default("<svg><title></title><link rel=\"STYLESHEET\"></svg>");
        assert_eq!(report2.empty_stylesheet_links_removed, 0);
    }

    #[test]
    fn test_annotation_xml_encoding_enters_html() {
        let (_, report) = rewrite_default(
            "<math><annotation-xml encoding=\"text/html\"><link rel=\"STYLESHEET\"></annotation-xml></math>",
        );
        assert_eq!(report.empty_stylesheet_links_removed, 1);
        let (_, report2) = rewrite_default(
            "<math><annotation-xml encoding=\"nope/html\"><link rel=\"STYLESHEET\"></annotation-xml></math>",
        );
        assert_eq!(report2.empty_stylesheet_links_removed, 0);
    }

    #[test]
    fn test_foreign_content_exit_tag_returns_to_html() {
        let (_, report) = rewrite_default("<svg><div><link rel=\"STYLESHEET\"></div></svg>");
        assert_eq!(report.empty_stylesheet_links_removed, 1);
    }

    #[test]
    fn test_rcdata_tags_are_markup_in_foreign_content() {
        let (out, _) = rewrite_default("<title><img src=\"/a.png\"></title>");
        assert_eq!(out, "<title><img src=\"/a.png\"></title>");
        let (out2, _) = rewrite_default("<svg><title><img src=\"/a.png\"></title></svg>");
        assert_eq!(out2, "<svg><title><img src=\"assets/a.png\"></title></svg>");
    }

    #[test]
    fn test_noscript_content_is_markup_in_foreign_content() {
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = Arc::clone(&calls);
        let sink: RefSink = Arc::new(move |u: Url, _kind| {
            recorded.lock().unwrap().push(u.to_string());
            "assets/a.png".into()
        });
        let (out, report) = rewrite_with_sink(
            "<svg><noscript><img src=\"/a.png\"></noscript></svg>",
            &HtmlOptions::default(),
            &sink,
        );
        assert_eq!(out, "<svg></svg>");
        assert_eq!(report.noscript_removed, 1);
        assert_eq!(*calls.lock().unwrap(), ["https://example.com/a.png"]);
        calls.lock().unwrap().clear();
        let (_, report2) = rewrite_with_sink(
            "<noscript><img src=\"/a.png\"></noscript>",
            &HtmlOptions::default(),
            &sink,
        );
        assert_eq!(report2.noscript_removed, 1);
        assert!(calls.lock().unwrap().is_empty());
    }

    #[test]
    fn test_cdata_section_only_in_foreign_content() {
        let (out, _) = rewrite_default("<svg><![CDATA[a > <img src=\"/x.png\">]]></svg>");
        assert_eq!(out, "<svg><![CDATA[a > <img src=\"/x.png\">]]></svg>");
        let (out2, _) = rewrite_default("<div><![CDATA[a > <img src=\"/x.png\">]]></div>");
        assert_eq!(
            out2,
            "<div><![CDATA[a > <img src=\"assets/x.png\">]]></div>"
        );
    }

    #[test]
    fn test_self_closing_svg_is_still_pushed() {
        let (out, report) =
            rewrite_default("<svg/><template><p>gone</p></template></svg><p>kept</p>");
        assert_eq!(out, "<svg/></svg><p>kept</p>");
        assert_eq!(report.templates_removed, 1);
    }

    #[test]
    fn test_svg_reference_fragment_is_left_alone() {
        let (out, _) = rewrite_default(
            "<svg><use href=\"#icon\"></use><use href=\"/sprite.svg#a\"></use></svg>",
        );
        assert_eq!(
            out,
            "<svg><use href=\"#icon\"></use><use href=\"assets/sprite.svg\"></use></svg>"
        );
    }

    #[test]
    fn test_url_attribute_handlers() {
        let cases = [
            (
                "<iframe src=\"/frame.html\"></iframe>",
                "<iframe src=\"frame.html/index.html\"></iframe>",
            ),
            (
                "<source src=\"/media/a.mp4\">",
                "<source src=\"assets/media/a.mp4\">",
            ),
            (
                "<video src=\"/media/a.mp4\" poster=\"/media/p.png\"></video>",
                "<video src=\"assets/media/a.mp4\" poster=\"assets/media/p.png\"></video>",
            ),
            (
                "<audio src=\"/media/a.mp3\"></audio>",
                "<audio src=\"assets/media/a.mp3\"></audio>",
            ),
            (
                "<track src=\"/media/a.vtt\">",
                "<track src=\"assets/media/a.vtt\">",
            ),
            (
                "<embed src=\"/media/a.swf\">",
                "<embed src=\"assets/media/a.swf\">",
            ),
            (
                "<object data=\"/media/a.pdf\"></object>",
                "<object data=\"assets/media/a.pdf\"></object>",
            ),
        ];
        for (html, expected) in cases {
            let (out, _) = rewrite_default(html);
            assert_eq!(out, expected);
        }
    }

    #[test]
    fn test_style_attribute_css_is_rewritten() {
        let (out, _) = rewrite_default(
            "<div style=\"background: url(/img/a.png); color: red\">x</div>",
        );
        assert_eq!(
            out,
            "<div style=\"background: url(&quot;assets/img/a.png&quot;); color: red\">x</div>"
        );
    }

    #[test]
    fn test_lazy_load_attributes_are_promoted() {
        let (out, _) =
            rewrite_default("<img data-src=\"/img/a.png\" data-srcset=\"/img/b.png 2x\">");
        assert_eq!(
            out,
            "<img src=\"assets/img/a.png\" srcset=\"assets/img/b.png 2x\">"
        );
    }

    #[test]
    fn test_img_srcset_highest_resolution_entry_wins() {
        let (out, _) = rewrite_default(
            "<img srcset=\"/img/a.jpg 480w, /img/b.jpg 1024w, /img/c.jpg 1024w\">",
        );
        assert_eq!(out, "<img srcset=\"assets/img/c.jpg 1024w\">");
    }

    #[test]
    fn test_rewrite_srcset_urls_keeps_unresolved_entries() {
        let out = rewrite_srcset_urls("a.jpg 1x, data:image/png;base64,AA 2x", |_| None);
        assert_eq!(out, "a.jpg 1x, data:image/png;base64,AA 2x");
    }

    #[test]
    fn test_highest_resolution_srcset_entry_last_maximum_wins() {
        assert_eq!(
            highest_resolution_srcset_entry(&["a.jpg 1x".into(), "b.jpg 1x".into()]),
            Some("b.jpg 1x".into())
        );
        assert_eq!(
            highest_resolution_srcset_entry(&["a.jpg 2x".into(), "b.jpg 1x".into()]),
            Some("a.jpg 2x".into())
        );
        assert_eq!(highest_resolution_srcset_entry(&[]), None);
    }

    #[test]
    fn test_normalize_html_url_decodes_amp_and_rejects_unusable() {
        let decoded =
            normalize_html_url(Some(&test_base()), "/p?a=1&amp;b=2", true, true).unwrap();
        assert_eq!(decoded.query(), Some("a=1&b=2"));
        assert!(normalize_html_url(Some(&test_base()), "javascript:void(0)", true, true).is_err());
        assert!(normalize_html_url(Some(&test_base()), "#frag", true, true).is_err());
    }

    #[test]
    fn test_decode_html_entities() {
        assert_eq!(decode_html_entities("a&amp;b"), "a&b");
        assert_eq!(decode_html_entities("a&AMP;b"), "a&b");
        assert_eq!(decode_html_entities("a&#38;b"), "a&b");
        assert_eq!(decode_html_entities("a&#x26;b"), "a&b");
        assert_eq!(decode_html_entities("a&#X26;b"), "a&b");
        assert_eq!(decode_html_entities("a&amp;amp;b"), "a&amp;b");
        assert_eq!(decode_html_entities("a&nbsp;b"), "a&nbsp;b");
    }

    #[test]
    fn test_link_rel_downloadable() {
        assert!(link_rel_downloadable("stylesheet"));
        assert!(link_rel_downloadable("alternate STYLESHEET"));
        assert!(link_rel_downloadable("apple-touch-icon-precomposed"));
        assert!(link_rel_downloadable("mask-icon"));
        assert!(link_rel_downloadable("manifest"));
        assert!(!link_rel_downloadable("iconic"));
        assert!(!link_rel_downloadable("preloads"));
        assert!(!link_rel_downloadable(""));
    }

    #[test]
    fn test_link_is_script_preload() {
        assert!(link_is_script_preload("preload", Some("script")));
        assert!(link_is_script_preload("prefetch", Some("MODULE")));
        assert!(!link_is_script_preload("preload", Some("style")));
        assert!(!link_is_script_preload("preload", None));
        assert!(!link_is_script_preload("stylesheet", Some("script")));
    }

    #[test]
    fn test_is_protected_ui() {
        assert!(element_predicate(
            "<div id=\"cookie-banner\" style=\"display:none\">",
            |el| is_protected_ui(el)
        ));
        assert!(element_predicate(
            "<div class=\"Modal__root\" style=\"display:none\">",
            |el| is_protected_ui(el)
        ));
        assert!(element_predicate(
            "<div role=\"dialog\" style=\"display:none\">",
            |el| is_protected_ui(el)
        ));
        assert!(!element_predicate(
            "<div class=\"content\" style=\"display:none\">",
            |el| is_protected_ui(el)
        ));
    }

    #[test]
    fn test_is_loading_ui() {
        assert!(element_predicate("<div class=\"skeleton-row\">", |el| {
            is_loading_ui(el)
        }));
        assert!(element_predicate("<div id=\"spinner\">", |el| {
            is_loading_ui(el)
        }));
        assert!(element_predicate("<div aria-busy=\"true\">", |el| {
            is_loading_ui(el)
        }));
        assert!(!element_predicate("<div class=\"content\">", |el| {
            is_loading_ui(el)
        }));
    }

    #[test]
    fn test_is_tracking_pixel_el() {
        assert!(element_predicate("<img width=\"1\" height=\"1\">", |el| {
            is_tracking_pixel_el(el)
        }));
        assert!(element_predicate("<img hidden>", |el| {
            is_tracking_pixel_el(el)
        }));
        assert!(element_predicate("<img aria-hidden=\"true\">", |el| {
            is_tracking_pixel_el(el)
        }));
        assert!(element_predicate("<img id=\"wpstats\">", |el| {
            is_tracking_pixel_el(el)
        }));
        assert!(element_predicate(
            "<img src=\"https://pixel.wp.com/g.gif\">",
            |el| is_tracking_pixel_el(el)
        ));
        assert!(!element_predicate(
            "<img src=\"/logo.png\" width=\"200\" height=\"100\">",
            |el| is_tracking_pixel_el(el)
        ));
        assert!(!element_predicate("<img src=\"not a url\">", |el| {
            is_tracking_pixel_el(el)
        }));
    }

    #[test]
    fn test_is_conditional_comment() {
        assert!(is_conditional_comment("[if IE]>x<![endif]"));
        assert!(is_conditional_comment("[endif]"));
        assert!(is_conditional_comment("<![endif]"));
        assert!(!is_conditional_comment(" a normal comment "));
        assert!(!is_conditional_comment(""));
    }

    #[test]
    fn test_conditional_comments_removed() {
        let (out, report) =
            rewrite_default("<!--[if IE]><p>old</p><![endif]--><div>a</div><!-- keep -->");
        assert_eq!(out, "<div>a</div><!-- keep -->");
        assert_eq!(report.cond_comments_removed, 1);
    }

    #[test]
    fn test_meta_refresh_removed_by_default() {
        let (out, report) = rewrite_default("<meta http-equiv=\"refresh\" content=\"0; url=/next\">");
        assert_eq!(out, "");
        assert_eq!(report.meta_refresh_removed, 1);
    }

    #[test]
    fn test_meta_refresh_kept_without_javascript() {
        let opts = HtmlOptions {
            keep_meta_refresh: true,
            ..Default::default()
        };
        let (out, report) = rewrite("<meta http-equiv=\"refresh\" content=\"5\">", &opts);
        assert_eq!(out, "<meta http-equiv=\"refresh\" content=\"5\">");
        assert_eq!(report.meta_refresh_removed, 0);
        let (out2, report2) = rewrite(
            "<meta http-equiv=\"refresh\" content=\"0; url=javascript:alert(1)\">",
            &opts,
        );
        assert_eq!(out2, "");
        assert_eq!(report2.meta_refresh_removed, 1);
    }

    #[test]
    fn test_base_removed() {
        let (out, report) = rewrite_default(
            "<html><head><base href=\"https://other.example/\"></head><body></body></html>",
        );
        assert!(!out.contains("<base"));
        assert_eq!(report.base_removed, 1);
    }

    #[test]
    fn test_computed_hidden_and_overlay_removed() {
        let (out, report) = rewrite_default(
            "<div data-grab-hidden>x</div><div data-grab-overlay>y</div><p>z</p>",
        );
        assert_eq!(out, "<p>z</p>");
        assert_eq!(report.computed_hidden_removed, 1);
        assert_eq!(report.overlays_removed, 1);
    }

    #[test]
    fn test_computed_hidden_preserved_on_request() {
        let opts = HtmlOptions {
            preserve_hidden_states: true,
            ..Default::default()
        };
        let (out, report) = rewrite("<div data-grab-hidden>x</div>", &opts);
        assert_eq!(out, "<div data-grab-hidden>x</div>");
        assert_eq!(report.computed_hidden_removed, 0);
        assert_eq!(report.hidden_elements_removed, 0);
    }

    #[test]
    fn test_ping_and_attributionsrc_are_stripped() {
        let (out, _) =
            rewrite_default("<a href=\"/docs\" ping=\"/track\" attributionsrc>Docs</a>");
        assert_eq!(out, "<a href=\"docs/index.html\">Docs</a>");
    }

    #[test]
    fn test_ping_stripped_from_a_removed_element_too() {
        let (out, _) = rewrite_default("<template ping=\"/track\">x</template>");
        assert_eq!(out, "");
    }

    #[test]
    fn test_javascript_urls_removed_from_non_href_attributes() {
        let (out, report) = rewrite_default(
            "<img src=\"javascript:alert(1)\" alt=\"x\"><form action=\"javascript:go()\"></form>",
        );
        assert_eq!(report.js_urls_neutralized, 2);
        assert_eq!(out, "<img alt=\"x\"><form></form>");
    }

    #[test]
    fn test_banner_is_prepended_after_the_html_start_tag() {
        let opts = HtmlOptions {
            banner: "archived 2026-09-18".into(),
            ..Default::default()
        };
        let (out, report) = rewrite("<html lang=\"en\"><body></body></html>", &opts);
        assert_eq!(
            out,
            "<html lang=\"en\"><!-- archived 2026-09-18 --><body></body></html>"
        );
        assert!(report.banner_added);
    }

    #[test]
    fn test_no_banner_handler_when_banner_is_empty() {
        let (out, report) = rewrite_default("<html><body></body></html>");
        assert_eq!(out, "<html><body></body></html>");
        assert!(!report.banner_added);
    }

    #[test]
    fn test_head_charset_is_prepended_to_every_head() {
        let (out, report) = rewrite_default("<head><title>a</title></head><head></head>");
        assert_eq!(
            out,
            "<head><meta charset=\"utf-8\"><title>a</title></head><head><meta charset=\"utf-8\"></head>"
        );
        assert!(report.charset_added);
    }

    #[test]
    fn test_html_style_is_removed_when_nothing_legitimate_remains() {
        let (out, _) = rewrite_default("<html style=\"transform: scale3d(1, 1, 1)\"><body></body></html>");
        assert_eq!(out, "<html><body></body></html>");
    }

    #[test]
    fn test_style_blocks_and_map_style_blocks() {
        let calls = Arc::new(std::sync::Mutex::new(Vec::new()));
        let recorded = Arc::clone(&calls);
        let out = map_style_blocks(
            "<style media=\"screen\">a{}</style><style>b{}</style><link rel=stylesheet>",
            |inner| {
                recorded.lock().unwrap().push(inner.to_string());
                "REWRITTEN".to_string()
            },
        );
        assert_eq!(
            out,
            "<style media=\"screen\">REWRITTEN</style><style>REWRITTEN</style><link rel=stylesheet>"
        );
        assert_eq!(*calls.lock().unwrap(), ["a{}", "b{}"]);
    }

    #[test]
    fn test_rewrite_style_blocks_rewrites_urls_only_inside_style() {
        let out = rewrite_style_blocks(
            "<style>a { background: url(/img/a.png) }</style><p>url(/img/a.png)</p>",
            &test_base(),
            &test_sink(),
            true,
            true,
        );
        assert_eq!(
            out,
            "<style>a { background: url(\"assets/img/a.png\") }</style><p>url(/img/a.png)</p>"
        );
    }

    #[test]
    fn test_iframe_srcdoc_is_removed_and_src_is_rewritten() {
        for attributes in [
            "srcdoc=\"&lt;script&gt;parent.marker=1&lt;/script&gt;\"",
            "SRCDOC='<script>parent.marker=1</script>'",
            "srcdoc=\"one\" SRCDOC=\"two\"",
            "srcdoc=\"&lt;iframe srcdoc=&quot;payload&quot;&gt;\"",
        ] {
            let html = format!("<iframe {attributes} src=\"/frame.html\"></iframe>");
            let (output, _) = rewrite_default(&html);
            assert!(!output.to_lowercase().contains("srcdoc"), "{output}");
            assert!(!output.contains("parent.marker"), "{output}");
            assert!(output.contains("src=\""), "{output}");
        }
    }

    fn chromium_dump_dom(document: &str, name: &str) -> String {
        use std::io::Read as _;
        use std::process::{Command, Stdio};
        use std::time::Instant;
        let root = std::env::temp_dir().join(format!(
            "grab-html-browser-{}-{}-{}",
            name,
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let page = root.join("page.html");
        std::fs::write(&page, document).unwrap();
        let mut options = shadowdriver::ChromiumStartupOptions::new(root.join("profile"));
        options.binary = std::env::var_os("SHADOWDRIVER_CHROMIUM_BINARY").map_or_else(
            || std::path::PathBuf::from(shadowdriver::DEFAULT_CHROMIUM_BINARY),
            std::path::PathBuf::from,
        );
        options.headless = true;
        options.ublock = false;
        let startup = async_io::block_on(shadowdriver::chromium_startup_environment(options))
            .expect("chromium startup environment");
        let mut args: Vec<String> = startup
            .args
            .into_iter()
            .filter(|arg| arg != "about:blank" && !arg.starts_with("--remote-debugging-port="))
            .collect();
        let url = url::Url::from_file_path(&page).unwrap().to_string();
        args.extend([
            "--virtual-time-budget=1000".to_string(),
            "--dump-dom".to_string(),
            url,
        ]);
        let mut child = Command::new(&startup.binary)
            .args(args)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn chromium");
        let deadline = Instant::now() + std::time::Duration::from_secs(15);
        loop {
            if let Some(_status) = child.try_wait().expect("poll chromium") {
                break;
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                let _ = std::fs::remove_dir_all(&root);
                panic!("Chromium did not return the replay DOM");
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let mut stdout = String::new();
        if let Some(mut pipe) = child.stdout.take() {
            let _ = pipe.read_to_string(&mut stdout);
        }
        let _ = std::fs::remove_dir_all(&root);
        stdout
    }

    #[test]
    #[ignore = "requires Chromium"]
    fn test_sanitized_ontoggle_does_not_execute_in_chromium() {
        let source = "<details open ontoggle=\"document.documentElement.setAttribute('data-ontoggle-proof','fired')\">details</details><a href=\"javascript:document.documentElement.setAttribute('data-javascript-url-proof','fired')\">link</a>";
        let (sanitized, report) = rewrite_default(source);
        assert_eq!(report.handlers_removed, 1);
        assert_eq!(report.js_urls_neutralized, 1);
        assert!(sanitized.contains("href=\"#\""));

        let raw_dom = chromium_dump_dom(source, "raw");
        let sanitized_dom = chromium_dump_dom(&sanitized, "sanitized");
        assert!(raw_dom.contains("data-ontoggle-proof"));
        assert!(sanitized_dom.contains("<details open"));
        assert!(!sanitized_dom.contains("data-ontoggle-proof"));
        assert!(!sanitized_dom.contains("data-javascript-url-proof"));
    }

    #[test]
    fn test_custom_property_urls_in_style_blocks_and_attributes_are_anchored() {
        let page = "<style>:root { --arrow: url(\"../../_grab/ex.com/a.png\") }</style><div style=\"--bg: url(&quot;../img/b.png&quot;); color: red\">x</div><p>--not: url(css.png)</p>";
        assert_eq!(
            anchor_custom_property_urls(page, "pages/press"),
            "<style>:root { --arrow: url(\"/_grab/ex.com/a.png\") }</style><div style=\"--bg: url(&quot;/pages/img/b.png&quot;); color: red\">x</div><p>--not: url(css.png)</p>"
        );
    }

    #[test]
    #[ignore = "requires Chromium"]
    fn test_sanitized_srcdoc_cannot_execute_in_browser() {
        let (output, _) =
            rewrite_default("<iframe srcdoc=\"&lt;script&gt;parent.marker=1&lt;/script&gt;\"></iframe>");
        let check = format!(
            "{output}<script>document.documentElement.setAttribute('data-marker-undefined', String(window.marker === undefined));document.documentElement.setAttribute('data-has-srcdoc', String(document.querySelector('iframe').hasAttribute('srcdoc')));</script>"
        );
        let dom = chromium_dump_dom(&check, "srcdoc");
        assert!(dom.contains("data-marker-undefined=\"true\""), "{dom}");
        assert!(dom.contains("data-has-srcdoc=\"false\""), "{dom}");
    }
}
