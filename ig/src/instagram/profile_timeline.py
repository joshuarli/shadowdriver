"""Profile timeline metadata through Instagram's current GraphQL endpoint.

Instagram retired the web v1 username feed that this module used to page. The
web app now loads profile posts with its ``PolarisProfilePostsQuery`` persisted
query on ``/api/graphql``. The query is issued from the profile page context so
the request carries the browser's cookies, TLS fingerprint, and page tokens,
then subsequent pages reuse the captured document id and variables with the
``after`` cursor. Responses keep the per-item shape (``code``, ``media_type``,
``caption``, ``image_versions2``, ``video_versions``, ``carousel_media``,
``user``) that ``post_from_timeline_node`` already understands.
"""

from __future__ import annotations

import asyncio
import json
import re
import urllib.parse
from dataclasses import dataclass
from typing import Any

from instagram.browser import navigate
from instagram.browser_types import TabLike
from instagram.hq_video import parse_retry_after
from instagram.scraper import read_js, wait_ready
from instagram.types import ScrapedPost

FEED_PAGE_SIZE = 12

_QUERY_REQUEST_NAME = "PolarisProfilePostsQuery"
_QUERY_CAPTURE_TIMEOUT = 20.0
_DELETED_PAGE_MARKER = "Sorry, this page isn't available"
_PAGE_TEXT_JS = read_js("page_text.js")
_PROFILE_POSTS_QUERY_JS = read_js("profile_posts_query.js")

_TIMELINE_API_ATTEMPTS = 4
_TIMELINE_RETRY_DELAY = 0.5
_TIMELINE_RETRYABLE_STATUSES = frozenset({400, 408, 425, 500, 502, 503, 504})

_PLACEHOLDER_URL_RE = re.compile(r"(?:rsrc\.php|/null\.(?:jpg|png|gif|webp))(?:$|[?#])")


class ProfileTimelineUnavailableError(RuntimeError):
    """Profile timeline API could not serve metadata; callers may fall back."""

    def __init__(
        self,
        message: str,
        *,
        status: int = 0,
        retry_after: float | None = None,
        url: str = "",
    ) -> None:
        self.status = status
        self.retry_after = retry_after
        self.url = url
        super().__init__(message)


class ProfileTimelineDriftError(ProfileTimelineUnavailableError):
    """Profile timeline response violates the expected pagination or item shape."""


class ProfileDeletedError(RuntimeError):
    """Instagram no longer serves the profile page."""


def profile_page_is_deleted(text: object) -> bool:
    return isinstance(text, str) and _DELETED_PAGE_MARKER in text


@dataclass(frozen=True)
class ProfilePostsQuery:
    doc_id: str
    variables: dict[str, Any]


@dataclass(frozen=True)
class ProfileTimelineSession:
    username: str
    tab: TabLike
    query: ProfilePostsQuery


@dataclass(frozen=True)
class ProfilePostsPage:
    posts: list[ScrapedPost]
    end_cursor: str | None
    has_next_page: bool


class _QueryCapture:
    def __init__(self, tab: TabLike) -> None:
        self._loop = asyncio.get_running_loop()
        self._body: str | None = None
        self._waiter: asyncio.Future[str] | None = None
        tab.add_handler("Network.requestWillBeSent", self._on_request)

    def reset(self) -> None:
        self._body = None

    def _on_request(self, params: dict[str, Any]) -> None:
        request = params.get("request") or {}
        body = request.get("postData") or ""
        if _QUERY_REQUEST_NAME not in body:
            return
        self._body = body
        waiter = self._waiter
        if waiter is not None and not waiter.done():
            self._loop.call_soon_threadsafe(_set_result_if_pending, waiter, body)

    async def wait(self, timeout: float) -> str:
        if self._body is not None:
            return self._body
        waiter = self._loop.create_future()
        self._waiter = waiter
        try:
            return await asyncio.wait_for(waiter, timeout)
        finally:
            self._waiter = None


def _set_result_if_pending(waiter: asyncio.Future[str], value: str) -> None:
    if not waiter.done():
        waiter.set_result(value)


_query_cache: dict[str, ProfilePostsQuery] = {}
_query_captures: dict[str, _QueryCapture] = {}


def _tab_key(tab: TabLike) -> str:
    return str(tab.context)


def _capture_for_tab(tab: TabLike) -> _QueryCapture:
    key = _tab_key(tab)
    capture = _query_captures.get(key)
    if capture is None:
        capture = _QueryCapture(tab)
        _query_captures[key] = capture
    return capture


def _invalidate_query(session: ProfileTimelineSession) -> None:
    _query_cache.pop(_tab_key(session.tab), None)
    capture = _query_captures.get(_tab_key(session.tab))
    if capture is not None:
        capture.reset()


async def open_profile_timeline(tab: TabLike, username: str) -> ProfileTimelineSession:
    key = _tab_key(tab)
    query = _query_cache.get(key)
    if query is None:
        query = await _capture_profile_posts_query(tab, username)
        _query_cache[key] = query
    return ProfileTimelineSession(username=username, tab=tab, query=query)


async def _wait_for_profile_posts_query(tab: TabLike, capture: _QueryCapture) -> str:
    loop = asyncio.get_running_loop()
    deadline = loop.time() + _QUERY_CAPTURE_TIMEOUT
    while True:
        remaining = deadline - loop.time()
        if remaining <= 0:
            raise ProfileTimelineUnavailableError(
                "profile page did not issue the profile posts query"
            )
        try:
            return await capture.wait(min(remaining, 1.0))
        except asyncio.TimeoutError:
            pass
        if profile_page_is_deleted(await tab.evaluate(_PAGE_TEXT_JS)):
            raise ProfileDeletedError("profile page is unavailable (deleted or removed)")


async def _capture_profile_posts_query(tab: TabLike, username: str) -> ProfilePostsQuery:
    await tab.command("Network.enable")
    capture = _capture_for_tab(tab)
    capture.reset()
    await navigate(tab, f"https://www.instagram.com/{username}/")
    await wait_ready(tab, timeout=5.0)
    body = await _wait_for_profile_posts_query(tab, capture)

    form = urllib.parse.parse_qs(body, keep_blank_values=True)
    doc_id = (form.get("doc_id") or [""])[0]
    raw_variables = (form.get("variables") or [""])[0]
    if not doc_id or not raw_variables:
        raise ProfileTimelineUnavailableError("profile posts query was missing its document or variables")
    try:
        variables = json.loads(raw_variables)
    except json.JSONDecodeError as exc:
        raise ProfileTimelineUnavailableError("profile posts query had invalid variables") from exc
    if not isinstance(variables, dict):
        raise ProfileTimelineUnavailableError("profile posts query variables were not an object")
    variables.pop("after", None)
    variables.pop("before", None)
    return ProfilePostsQuery(doc_id=doc_id, variables=variables)


def _query_script(session: ProfileTimelineSession, *, after: str | None) -> str:
    variables = dict(session.query.variables)
    variables["username"] = session.username
    variables.pop("after", None)
    variables.pop("before", None)
    if after:
        variables["after"] = after
    return (
        f"({_PROFILE_POSTS_QUERY_JS})"
        f"({json.dumps(session.query.doc_id)}, {json.dumps(variables, separators=(',', ':'))})"
    )


def _error_detail(result: dict[str, Any]) -> str:
    errors = result.get("errors")
    if isinstance(errors, list):
        messages = [
            str(error.get("message"))
            for error in errors
            if isinstance(error, dict) and error.get("message")
        ]
        if messages:
            return "; ".join(messages[:2])
    return str(result.get("error") or result.get("errorSummary") or "unknown error")


async def fetch_profile_posts_page(
    session: ProfileTimelineSession,
    *,
    after: str | None = None,
) -> ProfilePostsPage:
    for attempt in range(_TIMELINE_API_ATTEMPTS):
        result = await session.tab.evaluate(_query_script(session, after=after))
        if not isinstance(result, dict):
            raise ProfileTimelineUnavailableError("profile timeline returned an invalid response")
        status = int(result.get("status") or 0)
        if status == 429:
            raise ProfileTimelineUnavailableError(
                "profile timeline HTTP 429",
                status=429,
                retry_after=parse_retry_after(result.get("retryAfter")),
                url=f"https://www.instagram.com/{session.username}/",
            )
        if status in _TIMELINE_RETRYABLE_STATUSES and attempt < _TIMELINE_API_ATTEMPTS - 1:
            await asyncio.sleep(_TIMELINE_RETRY_DELAY * (2**attempt))
            continue
        if status != 200:
            detail = _error_detail(result) if status else str(result.get("error") or "request failed")
            raise ProfileTimelineUnavailableError(
                f"profile timeline {detail}",
                status=status,
                url=f"https://www.instagram.com/{session.username}/",
            )

        data = result.get("data")
        if not isinstance(data, dict):
            detail = _error_detail(result)
            _invalidate_query(session)
            raise ProfileTimelineUnavailableError(f"profile timeline response did not include data ({detail})")
        connection = data.get("xdt_api__v1__feed__user_timeline_graphql_connection")
        if not isinstance(connection, dict):
            detail = _error_detail(result)
            _invalidate_query(session)
            raise ProfileTimelineUnavailableError(
                f"profile timeline response did not include a timeline connection ({detail})"
            )

        edges = connection.get("edges")
        if not isinstance(edges, list):
            _invalidate_query(session)
            raise ProfileTimelineDriftError("profile timeline response did not include edges")

        page_info = connection.get("page_info")
        if not isinstance(page_info, dict):
            _invalidate_query(session)
            raise ProfileTimelineDriftError("profile timeline response has invalid page_info")
        has_next = page_info.get("has_next_page")
        end_cursor = page_info.get("end_cursor")
        if (not isinstance(has_next, bool) or "end_cursor" not in page_info
                or (end_cursor is not None and not isinstance(end_cursor, str))
                or (has_next and (not end_cursor or not edges or end_cursor == after))):
            _invalidate_query(session)
            raise ProfileTimelineDriftError("profile timeline response has invalid pagination")

        posts: list[ScrapedPost] = []
        for edge in edges:
            node = edge.get("node") if isinstance(edge, dict) else None
            post = post_from_timeline_node(node, username_hint=session.username) if isinstance(node, dict) else None
            if post is None:
                _invalidate_query(session)
                raise ProfileTimelineDriftError("profile timeline response has an unrecognized edge")
            posts.append(post)

        return ProfilePostsPage(posts=posts, end_cursor=end_cursor, has_next_page=has_next)

    raise ProfileTimelineUnavailableError("profile timeline retries exhausted")


def post_from_timeline_node(node: dict[str, Any], *, username_hint: str | None = None) -> ScrapedPost | None:
    shortid = node.get("code")
    if not isinstance(shortid, str) or not shortid:
        return None

    caption = _caption_text(node)
    owner_raw = node.get("user")
    owner = owner_raw if isinstance(owner_raw, dict) else {}
    username = owner.get("username") if isinstance(owner.get("username"), str) else username_hint
    media_type = node.get("media_type")
    carousel_raw = node.get("carousel_media")
    carousel = carousel_raw if isinstance(carousel_raw, list) else []

    if media_type == 8 or carousel:
        urls: list[str] = []
        for child in carousel:
            if not isinstance(child, dict):
                continue
            url = _best_video_url(child) if child.get("media_type") == 2 else _best_image_url(child)
            if url:
                urls.append(url)
        return ScrapedPost(shortid, "carousel", urls, username=username, caption=caption) if urls else None

    if media_type == 2 or node.get("product_type") in {"clips", "igtv"}:
        url = _best_video_url(node)
        return ScrapedPost(shortid, "video", [url], username=username, caption=caption) if url else None

    url = _best_image_url(node)
    return ScrapedPost(shortid, "image", [url], username=username, caption=caption) if url else None


def _caption_text(node: dict[str, Any]) -> str | None:
    caption = node.get("caption")
    if isinstance(caption, dict) and isinstance(caption.get("text"), str):
        return caption["text"]
    edges = node.get("edge_media_to_caption")
    if isinstance(edges, dict):
        items = edges.get("edges")
        if isinstance(items, list) and items:
            first = items[0].get("node") if isinstance(items[0], dict) else None
            if isinstance(first, dict) and isinstance(first.get("text"), str):
                return first["text"]
    return None


def _best_image_url(node: dict[str, Any]) -> str | None:
    versions = node.get("image_versions2")
    candidates = versions.get("candidates") if isinstance(versions, dict) else None
    if not isinstance(candidates, list):
        return None
    best = max(
        (
            candidate
            for candidate in candidates
            if isinstance(candidate, dict)
            and isinstance(candidate.get("url"), str)
            and not _PLACEHOLDER_URL_RE.search(str(candidate["url"]))
        ),
        key=lambda candidate: int(candidate.get("width") or 0) * int(candidate.get("height") or 0),
        default=None,
    )
    return best.get("url") if best else None


def _best_video_url(node: dict[str, Any]) -> str | None:
    versions = node.get("video_versions")
    if not isinstance(versions, list):
        return None
    best = max(
        (
            candidate
            for candidate in versions
            if isinstance(candidate, dict)
            and isinstance(candidate.get("url"), str)
            and not _PLACEHOLDER_URL_RE.search(str(candidate["url"]))
        ),
        key=lambda candidate: int(candidate.get("width") or 0) * int(candidate.get("height") or 0),
        default=None,
    )
    return best.get("url") if best else None
