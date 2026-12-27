//! The narrow, automatic final mirror stage.
//!
//! Capture continues to use `urlx` as the URL-to-filesystem contract. Only
//! after all crawl work has drained do we inspect manifest-backed artifacts,
//! convert useful images, update exact local references, and audit the result.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use lol_html::html_content::Element;
use lol_html::{RewriteStrSettings, element, rewrite_str};
use sha2::{Digest, Sha256};

use crate::asset::{css, html, webp};
use crate::check;
use crate::seen::{CapturedResource, ResourceMeta, Seen};
use crate::urlx;

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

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
    // A prior process may have published a WebP and rewritten one or more
    // files before it reached the manifest update. Recognize that safe staged
    // state first so resume converges instead of treating the WebP as an
    // untracked broken reference.
    let mut conversions =
        recover_interrupted_conversions(root, &resources, &initial.local_targets)?;
    let recovered_sources: BTreeSet<String> = conversions
        .iter()
        .map(|conversion| conversion.source.clone())
        .collect();
    for conversion in &conversions {
        summary.image_candidates += 1;
        summary.bytes_before += fs::metadata(mirror_file(root, &conversion.source)?)
            .map(|metadata| metadata.len())
            .unwrap_or_default();
    }
    let candidates = image_candidates(root, &resources, &initial.local_targets)?
        .into_iter()
        .filter(|resource| !recovered_sources.contains(&resource.local_path))
        .collect::<Vec<_>>();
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
                crate::mirror::atomic_write(root, &destination, &encoded.bytes)?;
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
                crate::mirror::atomic_write(root, &destination, &source_bytes)?;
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
        );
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

fn recover_interrupted_conversions(
    root: &Path,
    resources: &[CapturedResource],
    referenced: &BTreeSet<String>,
) -> Result<Vec<Conversion>, String> {
    let mut recovered = Vec::new();
    for resource in resources {
        if resource.kind != "asset"
            || referenced.contains(&resource.local_path)
            || !nominal_image_resource(resource)
        {
            continue;
        }
        let source_path = mirror_file(root, &resource.local_path)?;
        let source_bytes = match fs::read(&source_path) {
            Ok(bytes) => bytes,
            Err(_) => continue,
        };
        let source_format = webp::sniff(&source_bytes);
        if !matches!(
            source_format,
            webp::ImageFormat::Jpeg | webp::ImageFormat::Png | webp::ImageFormat::Webp
        ) {
            continue;
        }
        for destination in recovery_destinations(&resource.local_path, &resource.key) {
            if !referenced.contains(&destination) {
                continue;
            }
            let destination_path = mirror_file(root, &destination)?;
            let bytes = match fs::read(&destination_path) {
                Ok(bytes) if webp::sniff(&bytes) == webp::ImageFormat::Webp => bytes,
                _ => continue,
            };
            recovered.push(Conversion {
                key: resource.key.clone(),
                source: resource.local_path.clone(),
                destination,
                bytes,
                // A JPEG/PNG source plus a durable, referenced WebP is the
                // exact state left by an interrupted successful conversion.
                // A mislabelled WebP remains a normalization, not a saving.
                was_encoded: source_format != webp::ImageFormat::Webp,
            });
            break;
        }
    }
    Ok(recovered)
}

fn recovery_destinations(source: &str, key: &str) -> Vec<String> {
    let Some(preferred) = preferred_destination(source) else {
        return Vec::new();
    };
    let stem = preferred
        .strip_suffix(".webp")
        .unwrap_or(&preferred)
        .to_string();
    vec![
        preferred,
        format!("{stem}__src-{}.webp", &sha256_hex(key.as_bytes())[..12]),
    ]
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
            crate::mirror::atomic_write(root, &resource.local_path, output.as_bytes())?;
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

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| format!("no parent for {}", path.display()))?;
    fs::create_dir_all(parent).map_err(|error| format!("create {}: {error}", parent.display()))?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| format!("invalid filename {}", path.display()))?;
    let serial = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temporary = parent.join(format!(
        ".{name}.grab-finalize-{}-{serial}.tmp",
        std::process::id()
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .map_err(|error| format!("create {}: {error}", temporary.display()))?;
    file.write_all(bytes)
        .map_err(|error| format!("write {}: {error}", temporary.display()))?;
    file.sync_all()
        .map_err(|error| format!("sync {}: {error}", temporary.display()))?;
    drop(file);
    fs::rename(&temporary, path).map_err(|error| format!("rename {}: {error}", path.display()))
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
    let path = root.join("_grab/diagnostics/integrity.json");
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
    let _ = path;
    crate::mirror::atomic_write(root, "_grab/diagnostics/integrity.json", body.as_bytes())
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

    fn tracked_mirror(root: &Path) -> Seen {
        fs::create_dir_all(root.join("_grab/cdn.test")).unwrap();
        fs::write(
            root.join("index.html"),
            r#"<html><head><link rel="stylesheet" href="_grab/cdn.test/style.css"><style>.hero{background:url(_grab/cdn.test/photo.jpg)}</style></head><body><a href="_grab/cdn.test/photo.jpg"><img src="_grab/cdn.test/photo.jpg" srcset="_grab/cdn.test/photo.jpg 1x"></a><div style="background:url(_grab/cdn.test/photo.jpg#hero)"></div></body></html>"#,
        )
        .unwrap();
        fs::write(
            root.join("_grab/cdn.test/style.css"),
            ".card{background:url(photo.jpg)}",
        )
        .unwrap();
        fs::write(
            root.join("_grab/cdn.test/photo.jpg"),
            include_bytes!("../tests/fixtures/golden/sitemap-small/origin/hosts/sitemap.golden.localhost/images/normal.jpg"),
        )
        .unwrap();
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
        );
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
        );
        seen.offer_asset_url(
            "https://cdn.test/photo.jpg",
            "https://cdn.test/photo.jpg",
            "",
            "html",
        );
        seen.mark_asset_done_meta(
            "https://cdn.test/photo.jpg",
            ResourceMeta {
                local_path: "_grab/cdn.test/photo.jpg",
                content_type: "image/jpeg",
                content_length: None,
                content_hash: "jpeg",
                etag: None,
                last_modified: None,
            },
        );
        seen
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
    fn interrupted_reference_rewrite_converges_to_the_existing_webp_manifest_path() {
        let root = temporary_root("interrupted-rewrite");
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
        assert_eq!(summary.images_converted, 1);
        assert!(summary.integrity_clean);
        assert!(!root.join("_grab/cdn.test/photo.jpg").exists());
        assert_eq!(
            seen.asset_local_path("https://cdn.test/photo.jpg")
                .as_deref(),
            Some("_grab/cdn.test/photo.webp")
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn finalization_rewrites_exact_local_references_and_is_idempotent() {
        let root = temporary_root("idempotent");
        let seen = tracked_mirror(&root);
        let first = run(&root, &seen).unwrap();
        assert_eq!(first.images_converted, 1);
        assert!(first.integrity_clean);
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
}
