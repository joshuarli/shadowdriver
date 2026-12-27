//! The narrow, automatic final mirror stage.
//!
//! Capture continues to use `urlx` as the URL-to-filesystem contract. Only
//! after all crawl work has drained do we inspect manifest-backed artifacts,
//! convert useful images, update exact local references, and audit the result.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use lol_html::html_content::Element;
use lol_html::{RewriteStrSettings, element, rewrite_str};
use sha2::{Digest, Sha256};

use crate::asset::{css, html, webp};
use crate::check;
use crate::seen::{CapturedResource, ResourceMeta, Seen};
use crate::urlx;

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);
#[cfg(test)]
thread_local! {
    static REFUSE_PHOTO_MAPPING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[derive(Debug, Clone, Default)]
pub struct FinalizationSummary {
    pub image_candidates: usize,
    pub images_converted: usize,
    pub images_kept_original: usize,
    pub images_skipped: usize,
    pub bytes_before: u64,
    pub bytes_after: u64,
    pub bytes_saved: u64,
    pub broken_local_references: usize,
    pub remote_resource_dependencies: usize,
    pub external_navigation_count: usize,
    pub policy_excluded_references: usize,
    pub integrity_clean: bool,
    pub report_path: String,
    pub infrastructure_error: Option<String>,
}

impl FinalizationSummary {
    pub fn failed(reason: impl Into<String>) -> Self {
        FinalizationSummary {
            integrity_clean: false,
            infrastructure_error: Some(reason.into()),
            ..Self::default()
        }
    }

    pub fn percent_saved(&self) -> f64 {
        if self.bytes_before == 0 {
            0.0
        } else {
            self.bytes_saved as f64 * 100.0 / self.bytes_before as f64
        }
    }
}

#[derive(Debug)]
struct Conversion {
    key: String,
    source: String,
    destination: String,
    bytes: Vec<u8>,
    was_encoded: bool,
}

/// Execute finalization synchronously after the crawl queues have drained.
/// A single encoder at a time is intentionally conservative: compressed input
/// can expand dramatically while decoded, and finalization must remain bounded.
pub fn run(root: &Path, seen: &Seen) -> Result<FinalizationSummary, String> {
    let resources = seen.completed_resources();
    let initial = check::inspect_resources(root, &resources)?;
    let mut summary = FinalizationSummary::default();
    let mut conversions: Vec<Conversion> = Vec::new();
    let candidates = image_candidates(root, &resources, &initial.local_targets)?;
    let occupied: BTreeSet<String> = resources
        .iter()
        .map(|resource| resource.local_path.clone())
        .collect();
    let preferred_counts = preferred_destination_counts(&candidates);

    for resource in candidates {
        summary.image_candidates += 1;
        let source_path = mirror_file(root, &resource.local_path)?;
        let source_bytes = match crate::mirror::read_bytes(root, &resource.local_path) {
            Ok(bytes) => bytes,
            Err(error) => {
                summary.images_skipped += 1;
                summary.images_kept_original += 1;
                tracing::warn!(path = %source_path.display(), "cannot read image for finalization: {error}");
                continue;
            }
        };
        summary.bytes_before += source_bytes.len() as u64;
        let destination = destination_for(
            &resource.local_path,
            &resource.key,
            &preferred_counts,
            &occupied,
        )?;
        match webp::encode_webp(&source_bytes) {
            webp::OptimizeResult::Encoded(encoded)
                if webp::is_smaller(&encoded.bytes, &source_bytes) =>
            {
                atomic_write(root, &destination, &encoded.bytes)?;
                conversions.push(Conversion {
                    key: resource.key,
                    source: resource.local_path,
                    destination,
                    bytes: encoded.bytes,
                    was_encoded: true,
                });
            }
            webp::OptimizeResult::AlreadyWebp => {
                // A mislabelled WebP must be normalized to its real extension,
                // but never decoded/re-encoded. It has no size-saving claim.
                atomic_write(root, &destination, &source_bytes)?;
                conversions.push(Conversion {
                    key: resource.key,
                    source: resource.local_path,
                    destination,
                    bytes: source_bytes,
                    was_encoded: false,
                });
            }
            webp::OptimizeResult::Encoded(_) => {
                summary.images_kept_original += 1;
                summary.bytes_after += source_bytes.len() as u64;
            }
            webp::OptimizeResult::Skipped(reason) => {
                summary.images_skipped += 1;
                summary.images_kept_original += 1;
                summary.bytes_after += source_bytes.len() as u64;
                tracing::debug!(path = %source_path.display(), reason, "image optimization skipped");
            }
        }
    }

    let mapping: BTreeMap<String, String> = conversions
        .iter()
        .map(|conversion| (conversion.source.clone(), conversion.destination.clone()))
        .collect();
    if !mapping.is_empty() {
        rewrite_references(root, &resources, &mapping)?;
    }

    // Only a conversion whose old artifact is no longer referenced becomes the
    // manifest's final representation. If a future URL-bearing form was not
    // recognized, retaining both files is safer than declaring the source gone.
    let after_rewrite = check::inspect_resources(root, &resources)?;
    for conversion in conversions {
        if after_rewrite.local_targets.contains(&conversion.source) {
            summary.images_kept_original += 1;
            summary.bytes_after += fs::metadata(mirror_file(root, &conversion.source)?)
                .map(|metadata| metadata.len())
                .unwrap_or_default();
            continue;
        }
        let destination_path = mirror_file(root, &conversion.destination)?;
        let size = conversion.bytes.len() as u64;
        let hash = sha256_hex(&conversion.bytes);
        seen.mark_asset_finalized(
            &conversion.key,
            ResourceMeta {
                local_path: &conversion.destination,
                content_type: "image/webp",
                content_length: Some(size),
                content_hash: &hash,
                etag: None,
                last_modified: None,
            },
        )?;
        summary.images_converted += 1;
        summary.bytes_after += size;
        if conversion.was_encoded {
            summary.bytes_saved += fs::metadata(mirror_file(root, &conversion.source)?)
                .map(|metadata| metadata.len().saturating_sub(size))
                .unwrap_or_default();
        }
        // The destination was atomically published before any reference moved.
        // A failed removal merely leaves a harmless stale source, never a bad
        // reference or a false manifest record.
        let _ = crate::mirror::unlink(root, &conversion.source);
        debug_assert!(destination_path.is_file());
    }

    let final_resources = seen.completed_resources();
    let integrity = check::inspect_resources(root, &final_resources)?;
    summary.broken_local_references = integrity.broken.len();
    summary.remote_resource_dependencies = integrity.remote_resources.len();
    summary.external_navigation_count = integrity.external_navigation.len();
    summary.integrity_clean =
        summary.broken_local_references == 0 && summary.remote_resource_dependencies == 0;
    summary.report_path = "_grab/diagnostics/integrity.json".to_string();
    write_report(root, &summary, &integrity)?;
    Ok(summary)
}

fn image_candidates(
    root: &Path,
    resources: &[CapturedResource],
    referenced: &BTreeSet<String>,
) -> Result<Vec<CapturedResource>, String> {
    let mut candidates = Vec::new();
    for resource in resources {
        if resource.kind != "asset" || !referenced.contains(&resource.local_path) {
            continue;
        }
        if !nominal_image_resource(resource) {
            continue;
        }
        let path = mirror_file(root, &resource.local_path)?;
        let bytes = match crate::mirror::read_bytes(root, &resource.local_path) {
            Ok(bytes) => bytes,
            Err(_) => continue,
        };
        let _ = path;
        if matches!(
            webp::sniff(&bytes),
            webp::ImageFormat::Jpeg | webp::ImageFormat::Png | webp::ImageFormat::Webp
        ) {
            candidates.push(resource.clone());
        }
    }
    Ok(candidates)
}

fn nominal_image_resource(resource: &CapturedResource) -> bool {
    let extension = resource
        .local_path
        .rsplit_once('.')
        .map(|(_, extension)| extension);
    matches!(extension, Some(extension) if extension.eq_ignore_ascii_case("jpg") || extension.eq_ignore_ascii_case("jpeg") || extension.eq_ignore_ascii_case("png"))
        || resource.content_type.starts_with("image/jpeg")
        || resource.content_type.starts_with("image/png")
}

fn preferred_destination_counts(resources: &[CapturedResource]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for resource in resources {
        if let Some(path) = preferred_destination(&resource.local_path) {
            *counts.entry(path).or_default() += 1;
        }
    }
    counts
}

fn destination_for(
    source: &str,
    key: &str,
    counts: &BTreeMap<String, usize>,
    occupied: &BTreeSet<String>,
) -> Result<String, String> {
    let preferred =
        preferred_destination(source).ok_or_else(|| format!("no filename for {source}"))?;
    let conflicts = counts.get(&preferred).copied().unwrap_or_default() > 1
        || (occupied.contains(&preferred) && preferred != source);
    if !conflicts {
        return Ok(preferred);
    }
    let stem = preferred.strip_suffix(".webp").unwrap_or(&preferred);
    Ok(format!(
        "{stem}__src-{}.webp",
        &sha256_hex(key.as_bytes())[..12]
    ))
}

fn preferred_destination(source: &str) -> Option<String> {
    let slash = source.rfind('/').map(|index| index + 1).unwrap_or(0);
    let stem = source[slash..]
        .rfind('.')
        .map(|index| &source[..slash + index])
        .unwrap_or(source);
    (!stem.is_empty()).then(|| format!("{stem}.webp"))
}

fn rewrite_references(
    root: &Path,
    resources: &[CapturedResource],
    mapping: &BTreeMap<String, String>,
) -> Result<(), String> {
    let mapping = Arc::new(mapping.clone());
    for resource in resources {
        if !is_textual_resource(resource) {
            continue;
        }
        let path = mirror_file(root, &resource.local_path)?;
        let input = String::from_utf8(crate::mirror::read_bytes(root, &resource.local_path)?)
            .map_err(|error| {
                format!(
                    "read finalization reference file {}: {error}",
                    path.display()
                )
            })?;
        let directory = urlx::dir(&resource.local_path);
        let output = if is_html_resource(resource) {
            html::anchor_custom_property_urls(
                &rewrite_html(&input, root, &resource.local_path, Arc::clone(&mapping))?,
                &directory,
            )
        } else {
            css::anchor_custom_property_urls(
                &css::map_references(&input, |raw| {
                    mapped_reference(root, &resource.local_path, raw, &mapping)
                }),
                &directory,
            )
        };
        if output != input {
            atomic_write(root, &resource.local_path, output.as_bytes())?;
        }
    }
    Ok(())
}

fn rewrite_html(
    input: &str,
    root: &Path,
    file: &str,
    mapping: Arc<BTreeMap<String, String>>,
) -> Result<String, String> {
    let mut handlers = Vec::new();
    let root_href = root.to_path_buf();
    let file_href = file.to_string();
    let mapping_href = Arc::clone(&mapping);
    handlers.push(element!(
        "a[href], area[href], link[href], image[href], feImage[href], use[href]",
        move |el| {
            rewrite_attribute(el, "href", &root_href, &file_href, &mapping_href);
            Ok(())
        }
    ));
    let root_src = root.to_path_buf();
    let file_src = file.to_string();
    let mapping_src = Arc::clone(&mapping);
    handlers.push(element!("img[src], source[src], iframe[src], frame[src], video[src], audio[src], track[src], embed[src]", move |el| {
        rewrite_attribute(el, "src", &root_src, &file_src, &mapping_src);
        Ok(())
    }));
    let root_poster = root.to_path_buf();
    let file_poster = file.to_string();
    let mapping_poster = Arc::clone(&mapping);
    handlers.push(element!("video[poster]", move |el| {
        rewrite_attribute(el, "poster", &root_poster, &file_poster, &mapping_poster);
        Ok(())
    }));
    let root_data = root.to_path_buf();
    let file_data = file.to_string();
    let mapping_data = Arc::clone(&mapping);
    handlers.push(element!("object[data]", move |el| {
        rewrite_attribute(el, "data", &root_data, &file_data, &mapping_data);
        Ok(())
    }));
    let root_background = root.to_path_buf();
    let file_background = file.to_string();
    let mapping_background = Arc::clone(&mapping);
    handlers.push(element!("*[background]", move |el| {
        rewrite_attribute(
            el,
            "background",
            &root_background,
            &file_background,
            &mapping_background,
        );
        Ok(())
    }));
    let root_srcset = root.to_path_buf();
    let file_srcset = file.to_string();
    let mapping_srcset = Arc::clone(&mapping);
    handlers.push(element!("img[srcset], source[srcset]", move |el| {
        if let Some(value) = el.get_attribute("srcset") {
            let rewritten = html::rewrite_srcset_urls(&value, |raw| {
                mapped_reference(&root_srcset, &file_srcset, raw, &mapping_srcset)
            });
            if rewritten != value {
                el.set_attribute("srcset", &rewritten).ok();
            }
        }
        Ok(())
    }));
    let root_style = root.to_path_buf();
    let file_style = file.to_string();
    let mapping_style = Arc::clone(&mapping);
    handlers.push(element!("*[style]", move |el| {
        if let Some(value) = el.get_attribute("style") {
            let decoded = decode_html_attribute(&value);
            let rewritten = css::map_references(&decoded, |raw| {
                mapped_reference(&root_style, &file_style, raw, &mapping_style)
            });
            if rewritten != decoded {
                el.set_attribute("style", &rewritten).ok();
            }
        }
        Ok(())
    }));
    let settings = handlers
        .into_iter()
        .fold(RewriteStrSettings::new(), |settings, handler| {
            settings.append_element_content_handler(handler)
        });
    let output = rewrite_str(input, settings)
        .map_err(|error| format!("rewrite final HTML {file}: {error}"))?;
    let root_style_blocks = root.to_path_buf();
    let file_style_blocks = file.to_string();
    Ok(html::map_style_blocks(&output, |inner| {
        css::map_references(inner, |raw| {
            mapped_reference(&root_style_blocks, &file_style_blocks, raw, &mapping)
        })
    }))
}

fn rewrite_attribute(
    el: &mut Element,
    attribute: &str,
    root: &Path,
    file: &str,
    mapping: &BTreeMap<String, String>,
) {
    if let Some(value) = el.get_attribute(attribute)
        && let Some(rewritten) = mapped_reference(root, file, &value, mapping)
    {
        el.set_attribute(attribute, &rewritten).ok();
    }
}

fn mapped_reference(
    root: &Path,
    file: &str,
    raw: &str,
    mapping: &BTreeMap<String, String>,
) -> Option<String> {
    #[cfg(test)]
    if REFUSE_PHOTO_MAPPING.with(|flag| flag.get()) && raw.contains("photo.jpg") {
        return None;
    }
    let check::ResolvedReference::Local { path, suffix } = check::resolve_reference(file, raw)
    else {
        return None;
    };
    let destination = mapping.get(&path)?;
    let destination_path = mirror_file(root, destination).ok()?;
    if !destination_path.is_file() {
        return None;
    }
    let from_dir = file.rsplit_once('/').map(|(dir, _)| dir).unwrap_or("");
    Some(format!("{}{}", urlx::rel(from_dir, destination), suffix))
}

fn is_html_resource(resource: &CapturedResource) -> bool {
    resource.kind == "page"
        || resource.content_type.starts_with("text/html")
        || resource.local_path.ends_with(".html")
        || resource.local_path.ends_with(".htm")
}

fn is_textual_resource(resource: &CapturedResource) -> bool {
    is_html_resource(resource)
        || resource.content_type.starts_with("text/css")
        || resource.local_path.to_ascii_lowercase().ends_with(".css")
}

fn decode_html_attribute(value: &str) -> String {
    value
        .replace("&quot;", "\"")
        .replace("&#34;", "\"")
        .replace("&#x22;", "\"")
        .replace("&#X22;", "\"")
        .replace("&amp;", "&")
        .replace("&#38;", "&")
        .replace("&#x26;", "&")
        .replace("&#X26;", "&")
}

fn mirror_file(root: &Path, local: &str) -> Result<PathBuf, String> {
    if local.is_empty() || local.starts_with('/') {
        return Err(format!("unsafe mirror-local path {local}"));
    }
    let mut output = root.to_path_buf();
    for part in local.split('/') {
        if part.is_empty() || matches!(part, "." | "..") {
            return Err(format!("unsafe mirror-local path {local}"));
        }
        output.push(part);
    }
    Ok(output)
}

fn atomic_write(root: &Path, relative: &str, bytes: &[u8]) -> Result<(), String> {
    crate::mirror::atomic_write(root, relative, bytes)
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn write_report(
    root: &Path,
    summary: &FinalizationSummary,
    inventory: &check::ReferenceInventory,
) -> Result<(), String> {
    let mut violations = inventory.broken.clone();
    violations.extend(inventory.remote_resources.clone());
    violations.sort_by(|left, right| {
        (
            &left.containing_file,
            left.reference_class,
            &left.raw_reference,
        )
            .cmp(&(
                &right.containing_file,
                right.reference_class,
                &right.raw_reference,
            ))
    });
    let body = integrity_json(summary, &violations);
    atomic_write(root, "_grab/diagnostics/integrity.json", body.as_bytes())
}

fn integrity_json(summary: &FinalizationSummary, violations: &[check::Violation]) -> String {
    let violations = violations
        .iter()
        .map(|violation| {
            format!(
                "{{\"containing_file\":\"{}\",\"reference_class\":\"{}\",\"raw_reference\":\"{}\",\"resolved_target\":{},\"reason\":\"{}\"}}",
                json_escape(&violation.containing_file),
                json_escape(violation.reference_class),
                json_escape(&violation.raw_reference),
                violation.resolved_target.as_deref().map(|target| format!("\"{}\"", json_escape(target))).unwrap_or_else(|| "null".to_string()),
                violation.reason,
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        concat!(
            "{{\n\"schema_version\":1,",
            "\"image_candidates\":{},\"images_converted\":{},\"images_kept_original\":{},\"images_skipped\":{},",
            "\"bytes_before\":{},\"bytes_after\":{},\"bytes_saved\":{},",
            "\"broken_local_references\":{},\"remote_resource_dependencies\":{},\"external_navigation_count\":{},",
            "\"policy_excluded_references\":{},\"integrity_clean\":{},\"violations\":[{}]\n}}"
        ),
        summary.image_candidates,
        summary.images_converted,
        summary.images_kept_original,
        summary.images_skipped,
        summary.bytes_before,
        summary.bytes_after,
        summary.bytes_saved,
        summary.broken_local_references,
        summary.remote_resource_dependencies,
        summary.external_navigation_count,
        summary.policy_excluded_references,
        summary.integrity_clean,
        violations,
    )
}

fn json_escape(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '\u{08}' => escaped.push_str("\\b"),
            '\u{0c}' => escaped.push_str("\\f"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            character if character <= '\u{1f}' => {
                use std::fmt::Write as _;
                let _ = write!(escaped, "\\u{:04x}", character as u32);
            }
            character => escaped.push(character),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seen::ResourceMeta;
    use std::sync::atomic::Ordering;

    fn temporary_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "grab-finalize-{name}-{}-{}",
            std::process::id(),
            TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    const DEFAULT_JPEG: &[u8] = include_bytes!(
        "../tests/fixtures/golden/sitemap-small/origin/hosts/sitemap.golden.localhost/images/normal.jpg"
    );
    const SOLID_WEBP: &[u8] = include_bytes!("../tests/fixtures/one-by-one.webp");

    fn mirror_html(name: &str) -> String {
        format!(
            "<html><head><link rel=\"stylesheet\" href=\"_grab/cdn.test/style.css\"><style>.hero{{background:url(_grab/cdn.test/{name})}}</style></head><body><a href=\"_grab/cdn.test/{name}\"><img src=\"_grab/cdn.test/{name}\" srcset=\"_grab/cdn.test/{name} 1x\"></a><div style=\"background:url(_grab/cdn.test/{name}#hero)\"></div></body></html>"
        )
    }

    fn tracked_mirror_with(
        root: &Path,
        name: &str,
        content_type: &str,
        payload: &[u8],
    ) -> Seen {
        fs::create_dir_all(root.join("_grab/cdn.test")).unwrap();
        fs::write(root.join("index.html"), mirror_html(name)).unwrap();
        fs::write(
            root.join("_grab/cdn.test/style.css"),
            format!(".card{{background:url({name})}}"),
        )
        .unwrap();
        fs::write(root.join("_grab/cdn.test").join(name), payload).unwrap();
        let seen = Seen::new(0);
        seen.offer_page("https://site.test/", "https://site.test/", 0, "", "seed");
        seen.mark_visited_meta(
            "https://site.test/",
            "https://site.test/",
            ResourceMeta {
                local_path: "index.html",
                content_type: "text/html",
                content_length: None,
                content_hash: "page",
                etag: None,
                last_modified: None,
            },
        )
        .unwrap();
        seen.offer_asset_url(
            "https://cdn.test/style.css",
            "https://cdn.test/style.css",
            "",
            "html",
        );
        seen.mark_asset_done_meta(
            "https://cdn.test/style.css",
            ResourceMeta {
                local_path: "_grab/cdn.test/style.css",
                content_type: "text/css",
                content_length: None,
                content_hash: "css",
                etag: None,
                last_modified: None,
            },
        )
        .unwrap();
        let key = format!("https://cdn.test/{name}");
        seen.offer_asset_url(&key, &key, "", "html");
        seen.mark_asset_done_meta(
            &key,
            ResourceMeta {
                local_path: &format!("_grab/cdn.test/{name}"),
                content_type,
                content_length: None,
                content_hash: "image",
                etag: None,
                last_modified: None,
            },
        )
        .unwrap();
        seen
    }

    fn tracked_mirror(root: &Path) -> Seen {
        tracked_mirror_with(root, "photo.jpg", "image/jpeg", DEFAULT_JPEG)
    }

    fn text(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    fn temporary_files(directory: &Path) -> Vec<String> {
        fs::read_dir(directory)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .filter(|name| name.starts_with('.'))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn captured_resource(key: &str, local_path: &str, content_type: &str) -> CapturedResource {
        CapturedResource {
            kind: "asset".to_string(),
            key: key.to_string(),
            local_path: local_path.to_string(),
            content_type: content_type.to_string(),
        }
    }

    fn noise_png() -> Vec<u8> {
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut pixels = Vec::with_capacity(16 * 16 * 3);
        for _ in 0..(16 * 16 * 3) {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            pixels.push((seed >> 24) as u8);
        }
        let mut png_bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut png_bytes, 16, 16);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&pixels).unwrap();
        writer.finish().unwrap();
        png_bytes
    }

    fn animated_png() -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
        bytes.extend_from_slice(&0_u32.to_be_bytes());
        bytes.extend_from_slice(b"acTL");
        bytes.extend_from_slice(&0_u32.to_be_bytes());
        bytes
    }

    fn oriented_jpeg(orientation: u16) -> Vec<u8> {
        let mut exif = vec![
            b'I', b'I', 42, 0, 8, 0, 0, 0, 1, 0, 0x12, 0x01, 3, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0,
        ];
        assert_eq!(exif.len(), 26);
        exif[18] = (orientation & 0xff) as u8;
        exif[19] = (orientation >> 8) as u8;
        let mut app1 = vec![0xff, 0xe1, 0, 0];
        let length = (2 + 6 + exif.len()) as u16;
        app1[2] = (length >> 8) as u8;
        app1[3] = (length & 0xff) as u8;
        app1.extend_from_slice(b"Exif\0\0");
        app1.extend_from_slice(&exif);
        let mut insertion = 2;
        let mut offset = 2;
        while offset + 4 <= DEFAULT_JPEG.len() && DEFAULT_JPEG[offset] == 0xff {
            let marker = DEFAULT_JPEG[offset + 1];
            if marker == 0xda {
                break;
            }
            if marker == 0xd8 || marker == 0xd9 {
                offset += 2;
                continue;
            }
            let length =
                u16::from_be_bytes([DEFAULT_JPEG[offset + 2], DEFAULT_JPEG[offset + 3]]) as usize;
            let end = offset + 2 + length;
            if marker == 0xe1 || (marker == 0xe0 && insertion == 2) {
                insertion = end;
            }
            offset = end;
        }
        let mut bytes = Vec::with_capacity(DEFAULT_JPEG.len() + app1.len());
        bytes.extend_from_slice(&DEFAULT_JPEG[..insertion]);
        bytes.extend_from_slice(&app1);
        bytes.extend_from_slice(&DEFAULT_JPEG[insertion..]);
        bytes
    }

    #[test]
    fn destination_disambiguates_extension_collisions_and_keeps_query_paths_distinct() {
        let resources = vec![
            CapturedResource {
                kind: "asset".into(),
                key: "a".into(),
                local_path: "_grab/a/foo.jpg".into(),
                content_type: "image/jpeg".into(),
            },
            CapturedResource {
                kind: "asset".into(),
                key: "b".into(),
                local_path: "_grab/a/foo.png".into(),
                content_type: "image/png".into(),
            },
            CapturedResource {
                kind: "asset".into(),
                key: "c".into(),
                local_path: "_grab/a/foo__q-one.jpg".into(),
                content_type: "image/jpeg".into(),
            },
        ];
        let counts = preferred_destination_counts(&resources);
        let occupied = BTreeSet::new();
        assert!(
            destination_for(&resources[0].local_path, "a", &counts, &occupied)
                .unwrap()
                .contains("__src-")
        );
        assert!(
            destination_for(&resources[1].local_path, "b", &counts, &occupied)
                .unwrap()
                .contains("__src-")
        );
        assert_eq!(
            destination_for(&resources[2].local_path, "c", &counts, &occupied).unwrap(),
            "_grab/a/foo__q-one.webp"
        );
        assert_eq!(
            preferred_destination("_grab/a/content-addressed-image").as_deref(),
            Some("_grab/a/content-addressed-image.webp")
        );
    }

    #[test]
    fn report_is_machine_readable_and_stable() {
        let summary = FinalizationSummary {
            integrity_clean: true,
            ..Default::default()
        };
        let json = integrity_json(&summary, &[]);
        assert_eq!(json.matches('{').count(), json.matches('}').count());
        assert!(json.trim_end().ends_with('}'));
        assert!(json.contains("\"schema_version\":1"));
        assert!(json.contains("\"integrity_clean\":true"));
        assert!(json.starts_with("{\n\"schema_version\":1,"));
        for key in [
            "image_candidates",
            "images_converted",
            "images_kept_original",
            "images_skipped",
            "bytes_before",
            "bytes_after",
            "bytes_saved",
            "broken_local_references",
            "remote_resource_dependencies",
            "external_navigation_count",
            "policy_excluded_references",
            "violations",
        ] {
            assert!(json.contains(&format!("\"{key}\":")), "{key}");
        }
        assert!(!json.contains(": "));
        assert_eq!(
            json_escape("quote\" slash\\\u{08}\u{0c}\n\r\t\u{1f}"),
            "quote\\\" slash\\\\\\b\\f\\n\\r\\t\\u001f"
        );
    }

    #[test]
    fn candidate_selection_accepts_uppercase_extension_when_bytes_are_an_image() {
        let root = temporary_root("uppercase");
        fs::create_dir_all(root.join("_grab/cdn.test")).unwrap();
        fs::write(
            root.join("_grab/cdn.test/PHOTO.JPG"),
            include_bytes!("../tests/fixtures/golden/sitemap-small/origin/hosts/sitemap.golden.localhost/images/normal.jpg"),
        )
        .unwrap();
        fs::copy(
            root.join("_grab/cdn.test/PHOTO.JPG"),
            root.join("_grab/cdn.test/content-addressed-image"),
        )
        .unwrap();
        let resources = vec![
            CapturedResource {
                kind: "asset".to_string(),
                key: "https://cdn.test/PHOTO.JPG".to_string(),
                local_path: "_grab/cdn.test/PHOTO.JPG".to_string(),
                content_type: "image/jpeg".to_string(),
            },
            CapturedResource {
                kind: "asset".to_string(),
                key: "https://cdn.test/content-addressed-image".to_string(),
                local_path: "_grab/cdn.test/content-addressed-image".to_string(),
                content_type: "image/jpeg".to_string(),
            },
        ];
        let referenced = BTreeSet::from([
            "_grab/cdn.test/PHOTO.JPG".to_string(),
            "_grab/cdn.test/content-addressed-image".to_string(),
        ]);
        assert_eq!(
            image_candidates(&root, &resources, &referenced).unwrap(),
            resources
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rewrite_html_covers_localized_image_reference_forms_without_touching_unmapped_urls() {
        let root = temporary_root("reference-forms");
        let destination = root.join("_grab/cdn.test/photo.webp");
        fs::create_dir_all(destination.parent().unwrap()).unwrap();
        fs::write(
            &destination,
            include_bytes!("../tests/fixtures/one-by-one.webp"),
        )
        .unwrap();
        let mapping = Arc::new(BTreeMap::from([(
            "_grab/cdn.test/photo.jpg".to_string(),
            "_grab/cdn.test/photo.webp".to_string(),
        )]));
        let input = r#"<html><head><link rel="icon" href="../_grab/cdn.test/photo.jpg?icon=1"><style>.x{background:url(../_grab/cdn.test/photo.jpg#style)}</style></head><body><a href="../_grab/cdn.test/photo.jpg#link"><img src="../_grab/cdn.test/photo.jpg" srcset="../_grab/cdn.test/photo.jpg 400w, ../_grab/cdn.test/other.jpg 800w"></a><source src="../_grab/cdn.test/photo.jpg" srcset="../_grab/cdn.test/photo.jpg 2x"><video poster="../_grab/cdn.test/photo.jpg#poster"></video><object data="../_grab/cdn.test/photo.jpg"></object><svg><image href="../_grab/cdn.test/photo.jpg"></image></svg><div style="background:url(../_grab/cdn.test/photo.jpg#inline)"></div></body></html>"#;
        let output = rewrite_html(input, &root, "nested/index.html", mapping).unwrap();
        assert!(output.contains("../_grab/cdn.test/photo.webp?icon=1"));
        assert!(output.contains("../_grab/cdn.test/photo.webp#link"));
        assert!(
            output.contains("../_grab/cdn.test/photo.webp 400w, ../_grab/cdn.test/other.jpg 800w")
        );
        assert!(output.contains("../_grab/cdn.test/photo.webp 2x"));
        assert!(output.contains("../_grab/cdn.test/photo.webp#poster"));
        assert!(output.contains("../_grab/cdn.test/photo.webp#style"));
        assert!(output.contains("../_grab/cdn.test/photo.webp#inline"));
        assert!(output.contains("../_grab/cdn.test/other.jpg 800w"));
        assert!(
            output.contains(
                "<style>.x{background:url(\"../_grab/cdn.test/photo.webp#style\")}</style>"
            ),
            "{output}"
        );
        assert!(
            output.contains(
                "style=\"background:url(&quot;../_grab/cdn.test/photo.webp#inline&quot;)\""
            ),
            "{output}"
        );
        assert!(output.starts_with("<html><head><link rel=\"icon\" href="));
        assert!(output.contains("<video poster="));
        assert!(output.contains("</video>"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_a_reference_holding_a_bare_ampersand_is_rewritten_as_written() {
        let root = temporary_root("bare-ampersand");
        let destination = root.join("_grab/cdn.test/x.webp");
        fs::create_dir_all(destination.parent().unwrap()).unwrap();
        fs::write(&destination, SOLID_WEBP).unwrap();
        let mapping = Arc::new(BTreeMap::from([(
            "_grab/cdn.test/x&copy".to_string(),
            "_grab/cdn.test/x.webp".to_string(),
        )]));
        let input = "<img src=\"_grab/cdn.test/x&copy\" alt=\"&copy; 2026\"><a href='_grab/cdn.test/x&copy?q=1&copy'>x</a><IMG SRC=_grab/cdn.test/x&copy>";
        let output = rewrite_html(input, &root, "index.html", mapping).unwrap();
        assert!(
            output.contains("<img src=\"_grab/cdn.test/x.webp\" alt=\"&copy; 2026\">"),
            "{output}"
        );
        assert!(
            output.contains("<a href=\"_grab/cdn.test/x.webp?q=1&copy\">x</a>"),
            "{output}"
        );
        assert!(
            output.contains("<IMG SRC=\"_grab/cdn.test/x.webp\">"),
            "{output}"
        );
        assert_eq!(output.matches("x.webp").count(), 3);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn corrupt_jpeg_is_retained_without_moving_its_references() {
        let root = temporary_root("corrupt-jpeg");
        let seen = tracked_mirror(&root);
        fs::write(
            root.join("_grab/cdn.test/photo.jpg"),
            b"\xff\xd8\xff\xe0not-a-real-jpeg",
        )
        .unwrap();
        let summary = run(&root, &seen).unwrap();
        assert_eq!(summary.images_converted, 0);
        assert_eq!(summary.images_skipped, 1);
        assert!(root.join("_grab/cdn.test/photo.jpg").is_file());
        assert!(!root.join("_grab/cdn.test/photo.webp").exists());
        assert!(
            fs::read_to_string(root.join("index.html"))
                .unwrap()
                .contains("photo.jpg")
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn mislabeled_webp_is_normalized_without_reencoding() {
        let root = temporary_root("mislabeled-webp");
        let seen = tracked_mirror(&root);
        let original = include_bytes!("../tests/fixtures/one-by-one.webp");
        fs::write(root.join("_grab/cdn.test/photo.jpg"), original).unwrap();
        let summary = run(&root, &seen).unwrap();
        assert_eq!(summary.images_converted, 1);
        assert_eq!(summary.bytes_saved, 0);
        assert_eq!(
            fs::read(root.join("_grab/cdn.test/photo.webp")).unwrap(),
            original
        );
        assert!(!root.join("_grab/cdn.test/photo.jpg").exists());
        assert_eq!(
            seen.asset_local_path("https://cdn.test/photo.jpg")
                .as_deref(),
            Some("_grab/cdn.test/photo.webp")
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_unproven_webp_does_not_take_ownership_of_original() {
        let root = temporary_root("unproven-webp");
        let seen = tracked_mirror(&root);
        let source = fs::read(root.join("_grab/cdn.test/photo.jpg")).unwrap();
        let webp::OptimizeResult::Encoded(encoded) = webp::encode_webp(&source) else {
            panic!("fixture JPEG should encode")
        };
        fs::write(root.join("_grab/cdn.test/photo.webp"), &encoded.bytes).unwrap();
        for path in [
            root.join("index.html"),
            root.join("_grab/cdn.test/style.css"),
        ] {
            let input = fs::read_to_string(&path).unwrap();
            fs::write(path, input.replace("photo.jpg", "photo.webp")).unwrap();
        }
        let summary = run(&root, &seen).unwrap();
        assert_eq!(summary.images_converted, 0);
        assert!(!summary.integrity_clean);
        assert_eq!(
            fs::read(root.join("_grab/cdn.test/photo.jpg")).unwrap(),
            source
        );
        assert_eq!(
            seen.asset_local_path("https://cdn.test/photo.jpg")
                .as_deref(),
            Some("_grab/cdn.test/photo.jpg")
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn finalization_rewrites_exact_local_references_and_is_idempotent() {
        let root = temporary_root("idempotent");
        let seen = tracked_mirror(&root);
        let source_size = fs::metadata(root.join("_grab/cdn.test/photo.jpg"))
            .unwrap()
            .len();
        let first = run(&root, &seen).unwrap();
        assert_eq!(first.images_converted, 1);
        assert!(first.integrity_clean);
        assert_eq!(first.bytes_before, source_size);
        assert!(first.bytes_saved > 0);
        assert_eq!(
            seen.asset_local_path("https://cdn.test/photo.jpg")
                .as_deref(),
            Some("_grab/cdn.test/photo.webp")
        );
        assert!(root.join("_grab/cdn.test/photo.webp").is_file());
        assert!(!root.join("_grab/cdn.test/photo.jpg").exists());
        let html = fs::read_to_string(root.join("index.html")).unwrap();
        let css = fs::read_to_string(root.join("_grab/cdn.test/style.css")).unwrap();
        assert!(!html.contains("photo.jpg"));
        assert!(html.contains("photo.webp 1x"));
        assert!(html.contains("photo.webp#hero"));
        assert!(css.contains("photo.webp"));
        assert!(root.join("_grab/diagnostics/integrity.json").is_file());
        let before = fs::read(root.join("index.html")).unwrap();
        let second = run(&root, &seen).unwrap();
        assert_eq!(second.images_converted, 0);
        assert!(second.integrity_clean);
        assert_eq!(before, fs::read(root.join("index.html")).unwrap());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_non_beneficial_conversion_keeps_the_original_bytes_and_references() {
        let root = temporary_root("non-beneficial");
        let payload = noise_png();
        let webp::OptimizeResult::Encoded(encoded) = webp::encode_webp(&payload) else {
            panic!("noise PNG should encode")
        };
        assert!(!webp::is_smaller(&encoded.bytes, &payload));
        let seen = tracked_mirror_with(&root, "photo.png", "image/png", &payload);
        let summary = run(&root, &seen).unwrap();
        assert_eq!(summary.images_converted, 0);
        assert_eq!(summary.images_skipped, 0);
        assert_eq!(summary.images_kept_original, 1);
        assert_eq!(
            fs::read(root.join("_grab/cdn.test/photo.png")).unwrap(),
            payload
        );
        assert!(!root.join("_grab/cdn.test/photo.webp").exists());
        assert!(text(&root.join("index.html")).contains("photo.png"));
        assert!(text(&root.join("_grab/cdn.test/style.css")).contains("photo.png"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_animated_png_is_retained_without_touching_its_references() {
        let root = temporary_root("animated-png");
        let seen = tracked_mirror_with(&root, "photo.png", "image/png", &animated_png());
        let summary = run(&root, &seen).unwrap();
        assert_eq!(summary.images_converted, 0);
        assert_eq!(summary.images_skipped, 1);
        assert!(root.join("_grab/cdn.test/photo.png").is_file());
        assert!(!root.join("_grab/cdn.test/photo.webp").exists());
        assert!(text(&root.join("index.html")).contains("photo.png"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_exif_oriented_jpeg_is_retained_but_a_default_orientation_converts() {
        let root = temporary_root("exif");
        let oriented_payload = oriented_jpeg(6);
        let oriented_seen = tracked_mirror_with(
            &root.join("oriented"),
            "photo.jpg",
            "image/jpeg",
            &oriented_payload,
        );
        let summary = run(&root.join("oriented"), &oriented_seen).unwrap();
        assert_eq!(summary.images_converted, 0);
        assert_eq!(summary.images_skipped, 1);
        assert!(root.join("oriented/_grab/cdn.test/photo.jpg").is_file());
        let upright_payload = oriented_jpeg(1);
        let upright_seen = tracked_mirror_with(
            &root.join("upright"),
            "photo.jpg",
            "image/jpeg",
            &upright_payload,
        );
        assert_eq!(
            run(&root.join("upright"), &upright_seen)
                .unwrap()
                .images_converted,
            1
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_source_survives_when_a_reference_cannot_be_moved() {
        let root = temporary_root("refuse-mapping");
        let seen = tracked_mirror(&root);
        REFUSE_PHOTO_MAPPING.with(|flag| flag.set(true));
        let result = run(&root, &seen);
        REFUSE_PHOTO_MAPPING.with(|flag| flag.set(false));
        let summary = result.unwrap();
        assert_eq!(summary.images_converted, 0);
        assert_eq!(summary.images_kept_original, 1);
        assert!(root.join("_grab/cdn.test/photo.jpg").is_file());
        assert_eq!(
            seen.asset_local_path("https://cdn.test/photo.jpg")
                .as_deref(),
            Some("_grab/cdn.test/photo.jpg")
        );
        assert!(text(&root.join("index.html")).contains("photo.jpg"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_a_failed_publish_does_not_move_any_reference() {
        use std::os::unix::fs::PermissionsExt;
        let root = temporary_root("failed-publish");
        let seen = tracked_mirror(&root);
        let html_before = fs::read(root.join("index.html")).unwrap();
        let css_before = fs::read(root.join("_grab/cdn.test/style.css")).unwrap();
        let directory = root.join("_grab/cdn.test");
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o555)).unwrap();
        let result = run(&root, &seen);
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(result.is_err());
        assert_eq!(fs::read(root.join("index.html")).unwrap(), html_before);
        assert_eq!(
            fs::read(root.join("_grab/cdn.test/style.css")).unwrap(),
            css_before
        );
        assert!(!root.join("_grab/cdn.test/photo.webp").exists());
        assert!(root.join("_grab/cdn.test/photo.jpg").is_file());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_references_move_only_after_the_artifact_is_durable() {
        let root = temporary_root("durable");
        let seen = tracked_mirror(&root);
        let summary = run(&root, &seen).unwrap();
        assert_eq!(summary.images_converted, 1);
        assert!(root.join("_grab/cdn.test/photo.webp").is_file());
        assert!(!text(&root.join("index.html")).contains("photo.jpg"));
        assert_eq!(
            seen.asset_local_path("https://cdn.test/photo.jpg")
                .as_deref(),
            Some("_grab/cdn.test/photo.webp")
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_publish_is_atomic_and_leaves_no_temporary_files() {
        let root = temporary_root("atomic-temp");
        let seen = tracked_mirror(&root);
        let summary = run(&root, &seen).unwrap();
        assert_eq!(summary.images_converted, 1);
        assert!(temporary_files(&root).is_empty());
        assert!(temporary_files(&root.join("_grab/cdn.test")).is_empty());
        assert!(temporary_files(&root.join("_grab/diagnostics")).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_atomic_write_keeps_the_previous_artifact_when_the_rename_fails() {
        let root = temporary_root("rename-fails");
        let target = root.join("photo.webp");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("old"), b"old").unwrap();
        let error = atomic_write(&root, "photo.webp", b"new").unwrap_err();
        assert!(error.contains("rename"), "{error}");
        assert_eq!(fs::read(target.join("old")).unwrap(), b"old");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_atomic_write_refuses_an_unwritable_destination() {
        let root = temporary_root("unwritable");
        let blocker = root.join("photo.webp");
        fs::write(&blocker, b"old").unwrap();
        let error = atomic_write(&root, "photo.webp/nested.webp", b"new").unwrap_err();
        assert!(error.contains("open parent"), "{error}");
        assert_eq!(fs::read(&blocker).unwrap(), b"old");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_integrity_report_rejects_a_symlink_parent() {
        let root = temporary_root("symlink");
        let outside = root.with_file_name(format!(
            "{}-outside",
            root.file_name().unwrap().to_string_lossy()
        ));
        let _ = fs::remove_dir_all(&outside);
        fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join("_grab")).unwrap();
        let result = write_report(
            &root,
            &FinalizationSummary::default(),
            &check::ReferenceInventory::default(),
        );
        assert!(result.is_err());
        assert!(fs::read_dir(&outside).unwrap().next().is_none());
        fs::remove_file(root.join("_grab")).unwrap();
        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn test_already_finalized_documents_are_byte_preserved() {
        let expected = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/golden/finalization/expected");
        let index = fs::read_to_string(expected.join("index.html")).unwrap();
        assert_eq!(
            rewrite_html(
                &index,
                &expected,
                "index.html",
                Arc::new(BTreeMap::new())
            )
            .unwrap(),
            index
        );
        let stylesheet = fs::read_to_string(
            expected.join("_grab/finalization.golden.localhost/style.css"),
        )
        .unwrap();
        assert_eq!(
            css::map_references(&stylesheet, |_| None),
            stylesheet
        );
    }

    #[test]
    fn test_integrity_report_is_valid_json_carrying_the_audit() {
        let root = temporary_root("integrity-json");
        let seen = tracked_mirror(&root);
        fs::write(
            root.join("index.html"),
            format!(
                "{}<a href=\"missing%22quoted.html\">x</a>",
                mirror_html("photo.jpg")
            ),
        )
        .unwrap();
        let summary = run(&root, &seen).unwrap();
        assert_eq!(summary.images_converted, 1);
        assert_eq!(summary.broken_local_references, 1);
        assert_eq!(summary.remote_resource_dependencies, 0);
        assert!(!summary.integrity_clean);
        assert_eq!(summary.report_path, "_grab/diagnostics/integrity.json");
        let parsed = crate::json::parse(&text(&root.join(&summary.report_path))).unwrap();
        assert_eq!(parsed.get("schema_version").unwrap().as_f64(), Some(1.0));
        assert_eq!(parsed.get("images_converted").unwrap().as_f64(), Some(1.0));
        assert_eq!(
            parsed.get("broken_local_references").unwrap().as_f64(),
            Some(1.0)
        );
        assert_eq!(
            parsed.get("integrity_clean").unwrap().as_bool(),
            Some(false)
        );
        let violations = parsed.get("violations").unwrap().as_array().unwrap();
        assert_eq!(violations.len(), 1);
        let violation = &violations[0];
        assert_eq!(
            violation.get("containing_file").unwrap().as_str(),
            Some("index.html")
        );
        assert_eq!(
            violation.get("reference_class").unwrap().as_str(),
            Some("navigation")
        );
        assert_eq!(
            violation.get("raw_reference").unwrap().as_str(),
            Some("missing%22quoted.html")
        );
        assert_eq!(
            violation.get("resolved_target").unwrap().as_str(),
            Some("missing\"quoted.html")
        );
        assert_eq!(
            violation.get("reason").unwrap().as_str(),
            Some("missing-or-untracked-local-target")
        );
        let reported =
            crate::status::load_finalization_status(&root.join(&summary.report_path))
                .unwrap()
                .unwrap();
        assert_eq!(reported.images_converted, summary.images_converted);
        assert_eq!(
            reported.broken_local_references,
            summary.broken_local_references
        );
        assert_eq!(reported.bytes_saved, summary.bytes_saved);
        assert!(!reported.integrity_clean);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_failed_summary_records_the_infrastructure_error() {
        let summary = FinalizationSummary::failed("boom");
        assert_eq!(summary.infrastructure_error.as_deref(), Some("boom"));
        assert!(!summary.integrity_clean);
        assert_eq!(summary.report_path, "");
        assert_eq!(FinalizationSummary::default().percent_saved(), 0.0);
        let saved = FinalizationSummary {
            bytes_before: 4,
            bytes_saved: 1,
            ..Default::default()
        };
        assert_eq!(saved.percent_saved(), 25.0);
    }

    #[test]
    fn test_independent_webp_cannot_replace_same_basename_png() {
        let root = temporary_root("independent-webp");
        let original = noise_png();
        let seen = tracked_mirror_with(&root, "photo.png", "image/png", &original);
        let independent = SOLID_WEBP.to_vec();
        fs::write(root.join("_grab/cdn.test/photo.webp"), &independent).unwrap();
        let other = "https://cdn.test/photo.webp";
        seen.offer_asset_url(other, other, "", "html");
        seen.mark_asset_done_meta(
            other,
            ResourceMeta {
                local_path: "_grab/cdn.test/photo.webp",
                content_type: "image/webp",
                content_length: None,
                content_hash: "webp",
                etag: None,
                last_modified: None,
            },
        )
        .unwrap();
        for path in [
            root.join("index.html"),
            root.join("_grab/cdn.test/style.css"),
        ] {
            let input = fs::read_to_string(&path).unwrap();
            fs::write(path, input.replace("photo.png", "photo.webp")).unwrap();
        }
        let summary = run(&root, &seen).unwrap();
        assert!(summary.integrity_clean);
        assert_eq!(
            fs::read(root.join("_grab/cdn.test/photo.png")).unwrap(),
            original
        );
        assert_eq!(
            fs::read(root.join("_grab/cdn.test/photo.webp")).unwrap(),
            independent
        );
        assert_eq!(
            seen.asset_local_path("https://cdn.test/photo.png")
                .as_deref(),
            Some("_grab/cdn.test/photo.png")
        );
        let _ = fs::remove_dir_all(&root);
    }
}
