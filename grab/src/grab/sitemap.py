"""Sitemap discovery, fetching and parsing.

Port of ``src/sitemap.rs``, which is the behavioral spec. Sitemaps are seeded
from ``robots.txt`` ``Sitemap:`` lines plus a probe of `COMMON_SITEMAP_PATHS`
against the seed host; index files are followed level by level, and each level
is fetched concurrently in chunks of `SITEMAP_FETCH_CHUNK`.

XML is parsed with the standard library (``xml.etree.ElementTree``), streaming
with `iterparse` exactly as the Rust streams with ``quick-xml``. ElementTree
uses expat and registers no external-entity loader, so external entities are
never resolved or fetched -- an external entity reference is a parse error.
The transport caps each sitemap body at `MAX_SITEMAP_BODY_BYTES` before this
parser receives it.

Two seams keep this module free of dependencies owned by other ports:

* `SitemapFetcher` -- "fetch bytes for a URL". The Rust threads
  ``&HttpClient``, ``ua`` and a per-request ``timeout`` through every function
  in this file. The Python seam is one method that takes only the URL and the
  HTTP method, because the fetch implementation is constructed with its own
  user agent and client-level timeout (the Rust ``HttpClient`` is likewise
  constructed with a timeout at ``cloner.rs:4716``). Every call is additionally
  bounded by `asyncio.timeout`, mirroring ``runtime::time::timeout`` around
  each ``client.request``; a failure of any kind is reported as ``None``,
  mirroring ``Result::ok()``. Returning the whole body (status + bytes) is what
  lets the timeout-fallback logic below stay faithful: a ``HEAD`` probe that
  answers 405 or 501 falls back to a full ``GET``.

* `SitemapUrlPolicy` -- the ``urlx`` operations the Rust uses. ``urlx`` owns
  URL canonicalization, scope and page classification, so this module must not
  reimplement them; the caller supplies an object with the two calls the Rust
  makes (``canonical_sitemap_url`` at ``sitemap.rs:470`` and the ``filter``
  closure at ``sitemap.rs:377``), configured the same way the Rust configures
  them: ``scope_prefix=""`` and ``exclude_paths=[]``, with the ``subdomains``,
  ``sort_query`` and ``strip_www`` settings baked in.

Parsed URLs are `urllib.parse.SplitResult`, the stdlib analogue of ``url::Url``
(same attributes the crawler needs: ``scheme``, ``hostname``, ``port``,
``path``). If ``grab.urlx`` settles on a different URL representation, that is
the one place to adapt: `SitemapEntry.url` and `SitemapUrlPolicy.resolve_page`.
"""

from __future__ import annotations

import asyncio
import contextlib
import io
import logging
import time
import xml.etree.ElementTree as ET
from collections.abc import Callable, Sequence
from dataclasses import dataclass
from typing import Protocol
from urllib.parse import SplitResult

from grab import whitespace

__all__ = [
    "COMMON_SITEMAP_PATHS",
    "MAX_SITEMAP_BODY_BYTES",
    "MAX_SITEMAP_FETCHES",
    "SITEMAP_FETCH_ATTEMPTS",
    "SITEMAP_FETCH_CHUNK",
    "SitemapEntry",
    "SitemapFetcher",
    "SitemapResponse",
    "SitemapUrlPolicy",
    "collect_sitemaps",
    "fetch_sitemap",
    "parse_sitemap_xml",
    "probe_sitemaps",
    "seed_from_sitemaps",
    "sitemap_hosts",
    "stream_sitemaps",
]

logger = logging.getLogger(__name__)

#: Paths probed against a scheme+host when no sitemap is known (sitemap.rs:16).
COMMON_SITEMAP_PATHS: tuple[str, ...] = (
    "/sitemap.xml",
    "/sitemap_index.xml",
    "/sitemap-index.xml",
    "/wp-sitemap.xml",
    "/sitemap.php",
    "/sitemap.txt",
    "/sitemap.xml.gz",
)

#: Per-sitemap fetch attempts, including the first (sitemap.rs:26).
SITEMAP_FETCH_ATTEMPTS = 3

#: Concurrent sitemap fetches per batch (config.rs:528).
SITEMAP_FETCH_CHUNK = 8

#: Hard cap on sitemap fetches per walk (sitemap.rs:310, sitemap.rs:390).
MAX_SITEMAP_FETCHES = 100

# Sitemaps larger than this are rejected before XML parsing. This follows the
# protocol's per-document byte ceiling and bounds both streamed and buffered
# response data.
MAX_SITEMAP_BODY_BYTES = 50 * 1024 * 1024


@dataclass(frozen=True, slots=True)
class SitemapResponse:
    """A completed HTTP response: status line plus the entire decoded body.

    ``body`` is the raw byte stream. The Rust does no content decoding --
    there is no gzip handling anywhere in ``sitemap.rs`` -- so the bytes are
    handed to `parse_sitemap_xml` as UTF-8 and a body that is not valid UTF-8
    (for instance a real gzip stream from ``/sitemap.xml.gz``) yields ``None``.
    """

    status: int
    body: bytes = b""


class SitemapFetcher(Protocol):
    """Fetches bytes for a URL. Satisfied by any object with this method.

    ``method`` is ``"HEAD"`` for probes and ``"GET"`` for sitemap bodies.

    Implementations must:

    * return ``None`` for every failure -- transport error, timeout, DNS,
      TLS, cancellation by the surrounding `asyncio.timeout` -- rather than
      raising, matching ``Result::ok()``;
    * carry their own user agent and client-level timeout, like the Rust
      ``HttpClient``;
    * be cancellation-safe, and bound their own body reads, since the caller
      cancels the whole call on timeout.

    A typical adapter wraps an async HTTP client, e.g.
    ``async def fetch(self, url, method="GET"): ...`` delegating to
    ``httpx2.AsyncClient.request`` and mapping the response to `SitemapResponse`.
    """

    async def fetch(self, url: str, method: str = "GET") -> SitemapResponse | None: ...


class SitemapUrlPolicy(Protocol):
    """The ``urlx`` operations sitemap walking needs, with config baked in.

    An implementation over ``grab.urlx`` is roughly::

        class UrlxPolicy:
            def __init__(self, seed, subdomains, sort_query, strip_www):
                self.seed = seed
                self.scope = ScopeConfig(subdomains=subdomains, scope_prefix="", exclude_paths=[])
                self.sort_query, self.strip_www = sort_query, strip_www

            def canonicalize(self, raw):
                try:
                    u = Url.parse(raw)
                except UrlxError:
                    return raw
                return str(canonicalize(u, self.sort_query, self.strip_www))

            def resolve_page(self, raw):
                try:
                    u = Url.parse(raw)
                except UrlxError:
                    return None
                return u if in_scope(self.seed, u, self.scope) and likely_page(u) else None
    """

    def canonicalize(self, raw: str) -> str:
        """Canonicalize a sitemap URL string, or return it unchanged if unparseable.

        Mirrors ``canonical_sitemap_url`` (``sitemap.rs:470``), which falls back
        to the raw string when ``Url::parse`` fails.
        """
        ...

    def resolve_page(self, raw: str) -> SplitResult | None:
        """Parse a raw ``<loc>`` and return it if it is an in-scope page.

        Mirrors the ``filter`` closure (``sitemap.rs:377``): parse, then
        ``urlx.in_scope(seed, u, scope)`` and ``urlx.likely_page(u)``; ``None``
        when any step fails. The returned URL is the parsed URL, not a
        canonicalized one -- the Rust returns exactly ``Url::parse(&raw)``.
        """
        ...


@dataclass(frozen=True, slots=True)
class SitemapEntry:
    """A page URL discovered from a sitemap, and the sitemap it came from."""

    url: SplitResult
    sitemap: str


def sitemap_hosts(host: str, strip_www: bool) -> list[str]:
    """Hosts to probe for sitemaps, including the ``www`` variant (sitemap.rs:114).

    With ``strip_www``, a two-label host also probes ``www.<host>`` and a
    ``www.``-prefixed three-label host also probes the bare host. Anything else
    (bare IPs, four-plus labels, three labels without ``www``) probes only the
    host itself.
    """
    hosts = [host]
    if not strip_www:
        return hosts
    labels = host.split(".")
    if len(labels) == 2:
        hosts.append(f"www.{host}")
    elif len(labels) == 3 and labels[0].lower() == "www":
        hosts.append(".".join(labels[1:]))
    # sort_unstable + dedup (sitemap.rs:126)
    return sorted(set(hosts))


async def probe_sitemaps(
    fetcher: SitemapFetcher,
    scheme: str,
    host: str,
    port: int | None,
    timeout: float,
    strip_www: bool,
) -> list[str]:
    """Probe common sitemap paths against a scheme+host.

    All candidates are probed concurrently so one slow or non-responding path
    does not delay the others. Results keep candidate order, which is
    host-major and then `COMMON_SITEMAP_PATHS` order.
    """
    candidates: list[str] = []
    for probe_host in sitemap_hosts(host, strip_www):
        if port is None:
            authority = probe_host
        elif ":" in probe_host:
            authority = f"[{probe_host}]:{port}"
        else:
            authority = f"{probe_host}:{port}"
        candidates.extend(f"{scheme}://{authority}{path}" for path in COMMON_SITEMAP_PATHS)

    started = time.monotonic()
    results = await asyncio.gather(*(_is_valid_sitemap(fetcher, url, timeout) for url in candidates))
    found = [url for url, ok in zip(candidates, results, strict=True) if ok]
    logger.info(
        "sitemap: probed %d candidate URLs in %.3fs (%d valid)",
        len(candidates),
        time.monotonic() - started,
        len(found),
    )
    for url in found:
        logger.info("sitemap: valid: %s", url)
    return found


async def _is_valid_sitemap(fetcher: SitemapFetcher, url: str, timeout: float) -> bool:
    """HEAD the URL; a 405 or 501 falls back to a full fetch (sitemap.rs:90)."""
    response = await _request(fetcher, url, "HEAD", timeout)
    if response is None:
        return False
    if 200 <= response.status < 300:
        return True
    if response.status in (405, 501):
        return await fetch_sitemap(fetcher, url, timeout) is not None
    return False


async def fetch_sitemap(fetcher: SitemapFetcher, url: str, timeout: float) -> tuple[list[str], list[str]] | None:
    """Download and parse one sitemap.

    Returns its page locations and child sitemap URLs, or ``None`` when the
    request fails, the status is not 200, or the body is not valid UTF-8.
    """
    response = await _request(fetcher, url, "GET", timeout)
    if response is None or response.status != 200:
        return None
    try:
        text = response.body.decode("utf-8")
    except UnicodeDecodeError:
        return None
    return parse_sitemap_xml(text)


async def _fetch_sitemap_with_retries(fetcher: SitemapFetcher, url: str, timeout: float) -> tuple[list[str], list[str]] | None:
    """Fetch one sitemap, retrying up to `SITEMAP_FETCH_ATTEMPTS` times.

    Retries are spaced 200ms, then 400ms (``sitemap.rs:142``).
    """
    for attempt in range(SITEMAP_FETCH_ATTEMPTS):
        started = time.monotonic()
        result = await fetch_sitemap(fetcher, url, timeout)
        if result is not None:
            return result
        elapsed = time.monotonic() - started
        if attempt + 1 < SITEMAP_FETCH_ATTEMPTS:
            retry_delay = 0.2 * (attempt + 1)
            logger.warning(
                "sitemap fetch failed; retrying (sitemap=%s attempt=%d elapsed=%.3fs retry_delay=%.3fs)",
                url,
                attempt + 1,
                elapsed,
                retry_delay,
            )
            await asyncio.sleep(retry_delay)
        else:
            logger.warning(
                "sitemap fetch failed; no retries remaining (sitemap=%s attempt=%d elapsed=%.3fs)",
                url,
                attempt + 1,
                elapsed,
            )
    return None


async def _request(fetcher: SitemapFetcher, url: str, method: str, timeout: float) -> SitemapResponse | None:
    """One request bounded by ``timeout``; any failure is ``None``.

    Mirrors ``Result::ok()``: transport errors, timeouts and anything the
    fetcher raises become ``None``. ``CancelledError`` is a ``BaseException``
    and still propagates, so cancellation is never swallowed.
    """
    try:
        async with asyncio.timeout(timeout):
            return await fetcher.fetch(url, method)
    except Exception:
        return None


def parse_sitemap_xml(text: str) -> tuple[list[str], list[str]] | None:
    """Parse sitemap XML into ``(page locations, child sitemap URLs)``.

    Handles both the ``<urlset>`` and ``<sitemapindex>`` forms; element names
    are matched on their local name, so any namespace (or none) is accepted.
    ``<loc>`` is the only value read -- ``lastmod`` and friends are ignored --
    and its text is trimmed, with empty locations dropped. Locations are not
    deduplicated here; duplicates are preserved, as in the Rust.

    Returns ``None`` when the document yields neither locations nor child
    sitemaps, which is also what an empty or unrelated XML body produces.

    Malformed input keeps whatever parsed before the error (``sitemap.rs:263``:
    ``Err(_) => break``), so a truncated sitemap still contributes the entries
    that were complete. One deliberate divergence: the Rust ignores
    ``Event::CData`` (``sitemap.rs:246-254`` handles only Text and GeneralRef),
    dropping ``<loc><![CDATA[...]]></loc>`` entries entirely; this port reads
    the element's text, so CDATA locations are kept.
    """
    locs: list[str] = []
    children: list[str] = []
    in_url = False
    in_sitemap = False
    in_loc = False
    current_loc: str | None = None

    with contextlib.suppress(ET.ParseError):
        for event, elem in ET.iterparse(io.StringIO(text), events=("start", "end")):
            name = _local_name(elem.tag)
            if event == "start":
                if name == "url":
                    in_url = True
                    current_loc = None
                elif name == "sitemap":
                    in_sitemap = True
                    current_loc = None
                elif name == "loc" and (in_url or in_sitemap):
                    in_loc = True
            else:
                if name == "loc" and in_loc:
                    in_loc = False
                    loc = whitespace.trim(elem.text or "")
                    if loc:
                        current_loc = loc
                elif name == "url":
                    if current_loc is not None:
                        locs.append(current_loc)
                    in_url = False
                    current_loc = None
                elif name == "sitemap":
                    if current_loc is not None:
                        children.append(current_loc)
                    in_sitemap = False
                    current_loc = None
                elem.clear()

    if not locs and not children:
        return None
    return locs, children


async def collect_sitemaps(
    fetcher: SitemapFetcher,
    seeds: Sequence[str],
    timeout: float,
    policy: SitemapUrlPolicy,
) -> list[str]:
    """Walk sitemap seeds and return all discovered page locations."""
    return [url for url, _ in await _collect_sitemaps_with_sources(fetcher, seeds, timeout, policy)]


async def _collect_sitemaps_with_sources(
    fetcher: SitemapFetcher,
    seeds: Sequence[str],
    timeout: float,
    policy: SitemapUrlPolicy,
) -> list[tuple[str, str]]:
    """Walk sitemaps level by level, pairing each page URL with its sitemap.

    Each level is fetched in chunks of `SITEMAP_FETCH_CHUNK`; the walk stops
    after `MAX_SITEMAP_FETCHES` fetches or when no new sitemap URL appears.
    """
    out: list[tuple[str, str]] = []
    seen: set[str] = set()
    current = [policy.canonicalize(seed) for seed in seeds]
    total = 0

    while current and total < MAX_SITEMAP_FETCHES:
        current = _dedupe(current, seen)
        if not current:
            break
        current = current[: MAX_SITEMAP_FETCHES - total]

        level_count = len(current)
        next_level: list[str] = []
        level_started = time.monotonic()
        for chunk in _chunks(current, SITEMAP_FETCH_CHUNK):
            results = await asyncio.gather(
                *(_fetch_sitemap_with_retries(fetcher, sitemap, timeout) for sitemap in chunk)
            )
            for sitemap, result in zip(chunk, results, strict=True):
                total += 1
                if result is None:
                    continue
                locs, children = result
                out.extend((loc, sitemap) for loc in locs)
                next_level.extend(policy.canonicalize(child) for child in children if child not in seen)
        logger.info(
            "sitemap: fetched %d files in %.3fs; found %d page URLs and %d child sitemaps",
            level_count,
            time.monotonic() - level_started,
            len(out),
            len(next_level),
        )
        current = next_level

    return out


async def stream_sitemaps(
    fetcher: SitemapFetcher,
    seed: SplitResult,
    robots_sitemaps: Sequence[str],
    timeout: float,
    policy: SitemapUrlPolicy,
    enqueue: Callable[[SplitResult], None],
) -> None:
    """Walk sitemaps and call ``enqueue`` for each page URL as it is found.

    This lets workers start on sitemap URLs while deeper sitemap levels are
    still being fetched. ``robots_sitemaps`` seed the walk alongside a probe of
    the seed host -- the probe always covers the ``www`` variant here
    (``sitemap.rs:369``), unlike `seed_from_sitemaps`.
    """
    scheme = seed.scheme
    host = seed.hostname or ""

    seeds: list[str] = list(robots_sitemaps)
    seeds.extend(await probe_sitemaps(fetcher, scheme, host, _url_port(seed), timeout, True))

    seen: set[str] = set()
    current = seeds
    total = 0

    while current and total < MAX_SITEMAP_FETCHES:
        current = _dedupe(current, seen)
        if not current:
            break
        current = current[: MAX_SITEMAP_FETCHES - total]

        next_level: list[str] = []
        for chunk in _chunks(current, SITEMAP_FETCH_CHUNK):
            results = await asyncio.gather(
                *(_fetch_sitemap_with_retries(fetcher, sitemap, timeout) for sitemap in chunk)
            )
            for sitemap, result in zip(chunk, results, strict=True):
                total += 1
                if result is None:
                    logger.debug("sitemap fetch failed or empty (sitemap=%s)", sitemap)
                    continue
                locs, children = result
                for raw in locs:
                    url = policy.resolve_page(raw)
                    if url is not None:
                        enqueue(url)
                # Not canonicalized here (sitemap.rs:415), unlike
                # _collect_sitemaps_with_sources.
                next_level.extend(child for child in children if child not in seen)
        current = next_level


async def seed_from_sitemaps(
    fetcher: SitemapFetcher,
    seed: SplitResult,
    robots_sitemaps: Sequence[str],
    timeout: float,
    policy: SitemapUrlPolicy,
    strip_www: bool,
) -> list[SitemapEntry]:
    """Enqueue URLs discovered from sitemaps into the crawl.

    ``robots_sitemaps`` and every probed candidate are walked, and each
    discovered page URL that `SitemapUrlPolicy.resolve_page` accepts is
    returned with the sitemap it came from. ``strip_www`` governs the host
    probe; ``policy.canonicalize`` must bake the same setting, since the Rust
    threads one ``strip_www`` into both ``canonical_sitemap_url`` and
    ``probe_sitemaps``.
    """
    scheme = seed.scheme
    host = seed.hostname or ""

    seeds = [policy.canonicalize(sitemap) for sitemap in robots_sitemaps]
    seeds.extend(await probe_sitemaps(fetcher, scheme, host, _url_port(seed), timeout, strip_www))

    entries: list[SitemapEntry] = []
    for raw, sitemap in await _collect_sitemaps_with_sources(fetcher, seeds, timeout, policy):
        url = policy.resolve_page(raw)
        if url is not None:
            entries.append(SitemapEntry(url=url, sitemap=sitemap))
    return entries


def _url_port(url: SplitResult) -> int | None:
    """The URL's port, or None when it is absent or the scheme's default.

    ``url::Url::port()`` never reports a default port, because parsing strips
    it (``sitemap.rs:369`` passes ``seed.port()`` straight to the probe).
    """
    port = url.port
    if port is None:
        return None
    return None if port == {"http": 80, "https": 443}.get(url.scheme) else port


def _local_name(tag: object) -> str:
    """The element's local name, ignoring any namespace (``{ns}loc`` -> ``loc``)."""
    if not isinstance(tag, str):
        return ""
    return tag.rpartition("}")[2]


def _dedupe(items: list[str], seen: set[str]) -> list[str]:
    """Keep the first occurrence of each item, recording it in ``seen``."""
    fresh: list[str] = []
    for item in items:
        if item not in seen:
            seen.add(item)
            fresh.append(item)
    return fresh


def _chunks(items: list[str], size: int) -> list[list[str]]:
    return [items[start : start + size] for start in range(0, len(items), size)]
