"""Unit tests for instagram.profile_timeline — GraphQL profile feed scraping.

All tests are fully offline: no browser, no network.
"""

from __future__ import annotations

import json
import urllib.parse

import pytest
from unittest.mock import AsyncMock

from instagram import profile_timeline
from instagram.profile_timeline import (
    ProfileDeletedError,
    ProfilePostsQuery,
    ProfileTimelineSession,
    ProfileTimelineUnavailableError,
    _query_cache,
    _query_captures,
    fetch_profile_posts_page,
    open_profile_timeline,
    post_from_timeline_node,
    profile_page_is_deleted,
)


@pytest.fixture(autouse=True)
def _clear_query_cache():
    _query_cache.clear()
    _query_captures.clear()
    yield
    _query_cache.clear()
    _query_captures.clear()


def _session(tab=None, username: str = "alice") -> ProfileTimelineSession:
    return ProfileTimelineSession(
        username,
        tab or AsyncMock(),
        ProfilePostsQuery("DOC", {"data": {"count": 12}, "username": "template"}),
    )


def _page(nodes, *, cursor=None, has_next=False):
    return {
        "status": 200,
        "data": {
            "xdt_api__v1__feed__user_timeline_graphql_connection": {
                "edges": [{"node": node} for node in nodes],
                "page_info": {"end_cursor": cursor, "has_next_page": has_next},
            }
        },
    }


def _script(tab) -> str:
    return tab.evaluate.call_args.args[0]


@pytest.mark.asyncio
async def test_fetch_profile_posts_page_uses_username_and_cursor():
    tab = AsyncMock()
    tab.evaluate.return_value = _page([])

    await fetch_profile_posts_page(_session(tab), after="CURSOR")

    script = _script(tab)
    assert '"DOC"' in script
    assert '"username":"alice"' in script
    assert '"after":"CURSOR"' in script


@pytest.mark.asyncio
async def test_fetch_profile_posts_page_parses_edges():
    tab = AsyncMock()
    tab.evaluate.return_value = _page(
        [
            {
                "code": "ABC123",
                "media_type": 1,
                "user": {"username": "owner"},
                "caption": {"text": "caption"},
                "image_versions2": {
                    "candidates": [
                        {"url": "https://cdn/small.jpg", "width": 320, "height": 320},
                        {"url": "https://cdn/large.jpg", "width": 1440, "height": 1800},
                    ]
                },
            }
        ],
        cursor="NEXT",
        has_next=True,
    )

    page = await fetch_profile_posts_page(_session(tab))

    assert page.posts[0].shortid == "ABC123"
    assert page.posts[0].post_type == "image"
    assert page.posts[0].username == "owner"
    assert page.posts[0].caption == "caption"
    assert page.posts[0].media_urls == ["https://cdn/large.jpg"]
    assert page.end_cursor == "NEXT"
    assert page.has_next_page is True


@pytest.mark.asyncio
async def test_fetch_profile_posts_page_uses_username_hint_for_missing_owner():
    tab = AsyncMock()
    tab.evaluate.return_value = _page(
        [
            {
                "code": "X1",
                "media_type": 1,
                "image_versions2": {"candidates": [{"url": "https://cdn/a.jpg", "width": 1, "height": 1}]},
            }
        ]
    )

    page = await fetch_profile_posts_page(_session(tab))

    assert page.posts[0].username == "alice"
    assert page.end_cursor is None
    assert page.has_next_page is False


@pytest.mark.asyncio
async def test_fetch_profile_posts_page_raises_when_data_is_missing():
    tab = AsyncMock()
    tab.evaluate.return_value = {
        "status": 200,
        "errors": [{"message": "missing_required_variable_value"}],
    }

    with pytest.raises(ProfileTimelineUnavailableError, match="did not include data.*missing_required"):
        await fetch_profile_posts_page(_session(tab))


@pytest.mark.asyncio
async def test_fetch_profile_posts_page_raises_when_connection_is_missing():
    tab = AsyncMock()
    tab.evaluate.return_value = {"status": 200, "data": {"user": {}}}

    with pytest.raises(ProfileTimelineUnavailableError, match="timeline connection"):
        await fetch_profile_posts_page(_session(tab))


@pytest.mark.asyncio
async def test_fetch_profile_posts_page_retries_transient_status(monkeypatch):
    tab = AsyncMock()
    tab.evaluate.side_effect = [{"status": 500, "error": "temporary"}, _page([])]

    async def no_sleep(_delay):
        pass

    monkeypatch.setattr(profile_timeline.asyncio, "sleep", no_sleep)

    page = await fetch_profile_posts_page(_session(tab))

    assert tab.evaluate.await_count == 2
    assert page.posts == []


@pytest.mark.asyncio
async def test_fetch_profile_posts_page_does_not_retry_429():
    tab = AsyncMock()
    tab.evaluate.return_value = {"status": 429, "retryAfter": "120"}

    with pytest.raises(ProfileTimelineUnavailableError) as exc_info:
        await fetch_profile_posts_page(_session(tab))

    assert exc_info.value.status == 429
    assert exc_info.value.retry_after == 120
    assert tab.evaluate.await_count == 1


class _Tab:
    context = "tab-1"

    def __init__(self, page_text: str = "") -> None:
        self.page_text = page_text
        self.handlers = {}
        self.commands = []

    def add_handler(self, method, callback) -> None:
        self.handlers[method] = callback

    async def command(self, method, params=None, timeout=30.0):
        self.commands.append(method)
        return {}

    async def evaluate(self, _js):
        return self.page_text


@pytest.mark.asyncio
async def test_open_profile_timeline_captures_and_caches_query(monkeypatch):
    tab = _Tab()
    navigated = []
    variables = {"data": {"count": 12}, "username": "alice", "after": "OLD", "before": "OLD"}
    body = urllib.parse.urlencode(
        {
            "doc_id": "DOC",
            "variables": json.dumps(variables),
            "fb_api_req_friendly_name": "PolarisProfilePostsQuery",
        }
    )

    async def fake_navigate(tab_arg, url):
        navigated.append(url)
        tab_arg.handlers["Network.requestWillBeSent"]({"request": {"postData": body}})

    async def noop(*_args, **_kwargs):
        pass

    monkeypatch.setattr(profile_timeline, "navigate", fake_navigate)
    monkeypatch.setattr(profile_timeline, "wait_ready", noop)

    session = await open_profile_timeline(tab, "alice")
    cached = await open_profile_timeline(tab, "bob")

    assert navigated == ["https://www.instagram.com/alice/"]
    assert session.username == "alice"
    assert session.query.doc_id == "DOC"
    assert session.query.variables == {"data": {"count": 12}, "username": "alice"}
    assert cached.query is session.query
    assert tab.commands == ["Network.enable"]


@pytest.mark.asyncio
async def test_open_profile_timeline_raises_when_page_never_queries(monkeypatch):
    tab = _Tab()

    async def fake_navigate(_tab, _url):
        pass

    async def noop(*_args, **_kwargs):
        pass

    monkeypatch.setattr(profile_timeline, "navigate", fake_navigate)
    monkeypatch.setattr(profile_timeline, "wait_ready", noop)
    monkeypatch.setattr(profile_timeline, "_QUERY_CAPTURE_TIMEOUT", 0.01)

    with pytest.raises(ProfileTimelineUnavailableError, match="did not issue"):
        await open_profile_timeline(tab, "alice")


@pytest.mark.asyncio
async def test_open_profile_timeline_raises_for_deleted_page(monkeypatch):
    tab = _Tab("Sorry, this page isn't available. The link you followed may be broken.")

    async def fake_navigate(_tab, _url):
        pass

    async def noop(*_args, **_kwargs):
        pass

    monkeypatch.setattr(profile_timeline, "navigate", fake_navigate)
    monkeypatch.setattr(profile_timeline, "wait_ready", noop)

    with pytest.raises(ProfileDeletedError, match="deleted or removed"):
        await open_profile_timeline(tab, "alice")


def test_deleted_page_marker():
    assert profile_page_is_deleted("Sorry, this page isn't available.")
    assert not profile_page_is_deleted("This account is private")


def test_timeline_node_to_mixed_carousel_post():
    post = post_from_timeline_node(
        {
            "code": "ABC123",
            "media_type": 8,
            "caption": {"text": "caption"},
            "user": {"username": "owner"},
            "carousel_media": [
                {
                    "media_type": 1,
                    "image_versions2": {
                        "candidates": [
                            {"url": "https://cdn/small.jpg", "width": 320, "height": 320},
                            {"url": "https://cdn/large.jpg", "width": 1440, "height": 1800},
                        ]
                    },
                },
                {
                    "media_type": 2,
                    "video_versions": [
                        {"url": "https://cdn/low.mp4", "width": 480, "height": 480},
                        {"url": "https://cdn/high.mp4", "width": 1080, "height": 1920},
                    ],
                },
            ],
        }
    )

    assert post is not None
    assert post.shortid == "ABC123"
    assert post.post_type == "carousel"
    assert post.username == "owner"
    assert post.caption == "caption"
    assert post.media_urls == ["https://cdn/large.jpg", "https://cdn/high.mp4"]


def test_timeline_node_to_video_post():
    post = post_from_timeline_node(
        {
            "code": "VID123",
            "media_type": 2,
            "video_versions": [
                {"url": "https://cdn/low.mp4", "width": 480, "height": 480},
                {"url": "https://cdn/high.mp4", "width": 1080, "height": 1920},
            ],
        },
        username_hint="alice",
    )

    assert post is not None
    assert post.post_type == "video"
    assert post.username == "alice"
    assert post.media_urls == ["https://cdn/high.mp4"]


@pytest.mark.asyncio
@pytest.mark.parametrize("page_info", [None, {}, [], {"has_next_page": False}, {"has_next_page": "false", "end_cursor": None}, {"has_next_page": False, "end_cursor": 3}, {"has_next_page": True, "end_cursor": None}, {"has_next_page": True, "end_cursor": ""}])
async def test_malformed_pagination_fails(page_info):
    tab = AsyncMock()
    response = _page([])
    response["data"]["xdt_api__v1__feed__user_timeline_graphql_connection"]["page_info"] = page_info
    tab.evaluate.return_value = response
    with pytest.raises(ProfileTimelineUnavailableError):
        await fetch_profile_posts_page(_session(tab))


@pytest.mark.asyncio
@pytest.mark.parametrize("edge", [None, {}, {"node": {}}, {"node": {"code": "X"}}])
async def test_unrecognized_edge_fails(edge):
    tab = AsyncMock()
    response = _page([])
    response["data"]["xdt_api__v1__feed__user_timeline_graphql_connection"]["edges"] = [edge]
    tab.evaluate.return_value = response
    with pytest.raises(ProfileTimelineUnavailableError):
        await fetch_profile_posts_page(_session(tab))


@pytest.mark.asyncio
async def test_empty_nonterminal_page_fails():
    tab = AsyncMock()
    tab.evaluate.return_value = _page([], cursor="NEXT", has_next=True)
    with pytest.raises(ProfileTimelineUnavailableError):
        await fetch_profile_posts_page(_session(tab))


@pytest.mark.asyncio
async def test_empty_terminal_page_succeeds():
    tab = AsyncMock()
    tab.evaluate.return_value = _page([])
    page = await fetch_profile_posts_page(_session(tab))
    assert page.posts == [] and page.has_next_page is False
