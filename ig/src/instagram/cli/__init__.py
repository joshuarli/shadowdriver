"""Unified ig entry point."""

from __future__ import annotations

import argparse
import logging
import sys
from urllib.parse import urlsplit

import uvloop

from instagram import bctl
from instagram.browser import (
    BrowserCrashedError,
    BrowserInUseError,
    set_network_verbose,
)
from instagram.errors import RateLimitError
from instagram.media import MEDIA_DIR

from .build import _build_site
from .doctor import _doctor
from .fingerprint import _fingerprint, _fingerprint_warnings, _host_fingerprint
from .follow import _follow
from .following import _get_following
from .get import _get
from .get_post import _get_post
from .import_db import ImportDbConflictError, ImportDbError, _import_db
from .info import _info, _info_usernames
from .kill import _kill
from .login import _login
from .remove import _remove
from .scan import _scan
from .update import _update

__all__ = [
    "_fingerprint",
    "_fingerprint_warnings",
    "_get",
    "_get_following",
    "_get_post",
    "_host_fingerprint",
    "main",
    "run",
]


def _positive_int(raw: str) -> int:
    value = int(raw)
    if value < 1:
        raise argparse.ArgumentTypeError("must be at least 1")
    return value


def _cdp_url(value: str) -> str:
    try:
        parts = urlsplit(value)
        if parts.scheme not in {"http", "https", "ws", "wss"} or not parts.hostname or parts.username or parts.password:
            raise ValueError
        _ = parts.port
    except ValueError:
        raise argparse.ArgumentTypeError("expected an HTTP or WebSocket CDP URL without credentials") from None
    return value


def _build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="ig")
    parser.add_argument("--backend", choices=list(bctl.Backend), default=bctl.Backend.BCTL,
                        help="browser backend (default: bctl; native uses a host profile)")
    parser.add_argument("--cdp-url", type=_cdp_url, default="http://127.0.0.1:9222", help="existing browser CDP endpoint")
    parser.add_argument(
        "--extension",
        action="append",
        default=[],
        metavar="PATH",
        help="load an unpacked Chrome extension (repeatable, Chromium only)",
    )
    parser.add_argument(
        "--no-ublock",
        action="store_false",
        dest="ublock",
        default=True,
        help="disable uBlock Origin (Chromium only)",
    )
    parser.add_argument(
        "-v",
        "--verbose",
        action="store_true",
        default=False,
        help="show per-URL uBlock block notices and other network noise",
    )
    sub = parser.add_subparsers(dest="cmd", required=True)
    sub.add_parser("login", help="open a browser window to log in to Instagram")
    sub.add_parser("kill", help="stop the background browser process")
    sub.add_parser("doctor", help="print browser profile, process, port, and log diagnostics")
    fingerprint_cmd = sub.add_parser("fingerprint", help="print the browser fingerprint used by the scraper")
    fingerprint_cmd.add_argument("--live", action="store_true", help="show the browser while probing the fingerprint")
    get_cmd = sub.add_parser("get", help="download pending scanned profile or saved posts")
    get_post_cmd = sub.add_parser("get-post", help="download one post by shortid or URL (debug/direct path)")
    get_post_cmd.add_argument("target", help="post shortid or /p/<shortid>/ or /reel/<shortid>/ URL")
    get_post_cmd.add_argument("--live", action="store_true", help="show the browser window while scraping")
    get_post_cmd.add_argument("--media-dir", default=str(MEDIA_DIR), help="directory for downloaded media files")
    get_post_cmd.add_argument(
        "--pace",
        choices=["fast"],
        default="fast",
        help="scraping aggressiveness (default: fast)",
    )
    following_cmd = sub.add_parser("get-following", help="print or refresh a profile's following list")
    follow_cmd = sub.add_parser("follow", help="follow one or more Instagram accounts")
    follow_cmd.add_argument("urls", nargs="+", help="@account(s) to follow")
    follow_cmd.add_argument("--live", action="store_true", help="show the browser window")
    update_cmd = sub.add_parser(
        "update", help="rescan all known profiles and saved posts, then download new or incomplete posts"
    )
    update_cmd.add_argument("--live", action="store_true", help="show the browser window while scraping")
    update_cmd.add_argument(
        "--full", action="store_true", help="rescan whole profiles instead of stopping at known posts"
    )
    update_cmd.add_argument("--media-dir", default=str(MEDIA_DIR), help="directory for downloaded media files")
    update_cmd.add_argument("-j", "--jobs", type=_positive_int, default=1, help="number of concurrent post downloads")
    update_cmd.add_argument(
        "--pace",
        choices=["fast"],
        default="fast",
        help="scraping aggressiveness (default: fast)",
    )
    scan_cmd = sub.add_parser("scan", help="scan a profile timeline or saved-post collection")
    info_cmd = sub.add_parser("info", help="print database summary of scanned profiles")
    import_cmd = sub.add_parser("import-db", help="import data from another instagram.db")
    import_cmd.add_argument("source", help="path to the source instagram.db")
    info_cmd.add_argument("--media-dir", default=str(MEDIA_DIR), help="directory containing downloaded media files")
    info_cmd.add_argument(
        "-i", "--images", action="store_true", help="scan filesystem to check which posts have downloaded images"
    )
    info_cmd.add_argument(
        "--usernames", action="store_true", help="dump only scanned usernames (no saved accounts), space-delimited"
    )
    rm_cmd = sub.add_parser("remove", help="remove a profile's scanned posts and files")
    rm_cmd.add_argument("username", help="username to remove (with or without @)")
    rm_cmd.add_argument("--dry-run", action="store_true", help="list what would be removed without deleting")
    rm_cmd.add_argument("--media-dir", default=str(MEDIA_DIR), help="directory containing downloaded media files")
    rm_cmd.add_argument("--saved", action="store_true", help="remove saved-post membership for this profile")
    get_cmd.add_argument("url", nargs="*", help="@profile")
    get_cmd.add_argument("--live", action="store_true", help="show the browser window while scraping")
    get_cmd.add_argument("--saved", action="store_true", help="download pending saved posts for a profile")
    get_cmd.add_argument("--media-dir", default=str(MEDIA_DIR), help="directory for downloaded media files")
    get_cmd.add_argument("-j", "--jobs", type=_positive_int, default=1, help="number of concurrent post downloads")
    get_cmd.add_argument(
        "--pace",
        choices=["fast"],
        default="fast",
        help="scraping aggressiveness (default: fast)",
    )
    following_cmd.add_argument(
        "url", nargs="*", default=[], help="@username (omit with --refresh to fetch all profiles)"
    )
    following_cmd.add_argument("--live", action="store_true", help="show the browser window while fetching cookies")
    following_cmd.add_argument("--refresh", action="store_true", help="force a fresh fetch from Instagram")
    scan_cmd.add_argument("url", nargs="*", help="@profile")
    scan_cmd.add_argument("--live", action="store_true", help="show the browser window while scanning")
    scan_cmd.add_argument("--saved", action="store_true", help="scan a profile's saved posts")
    scan_cmd.add_argument(
        "--full", action="store_true", help="rescan the whole profile instead of stopping at known posts"
    )
    build_cmd = sub.add_parser("build", help="build a static archive site from the database")
    build_cmd.add_argument("--media-dir", default=str(MEDIA_DIR), help="directory containing downloaded media files")
    return parser


async def main() -> None:
    parser = _build_parser()
    args = parser.parse_args()
    bctl.backend.set(bctl.Backend(args.backend))
    bctl.cdp_url.set(args.cdp_url)
    if bctl.backend.get() == bctl.Backend.CDP and args.cmd in {"login", "kill", "doctor"}:
        parser.error(f"{args.cmd} is unavailable for the attach-only CDP backend")
    extensions = args.extension or None
    if bctl.backend.get() != bctl.Backend.NATIVE and (extensions or not args.ublock):
        parser.error("--extension and --no-ublock require --backend native; configure the guest profile instead")
    ublock = args.ublock
    set_network_verbose(args.verbose)
    if args.cmd == "login":
        await _login(ublock=ublock)
    elif args.cmd == "kill":
        await _kill()
    elif args.cmd == "doctor":
        await _doctor()
    elif args.cmd == "fingerprint":
        await _fingerprint(live=args.live, extensions=extensions, ublock=ublock)
    elif args.cmd == "remove":
        username = args.username.lstrip("@")
        _remove(username, dry_run=args.dry_run, media_dir=args.media_dir, saved=args.saved)
    elif args.cmd == "info":
        if args.usernames:
            _info_usernames()
        else:
            _info(media_dir=args.media_dir, images=args.images)
    elif args.cmd == "import-db":
        try:
            _import_db(args.source)
        except ImportDbConflictError as exc:
            parser.error("import-db preflight failed:\n  " + "\n  ".join(exc.conflicts))
        except ImportDbError as exc:
            parser.error(str(exc))
    elif args.cmd == "scan":
        await _scan(args.url, live=args.live, full=args.full, saved=args.saved, extensions=extensions, ublock=ublock)
    elif args.cmd == "get-post":
        await _get_post(
            args.target,
            live=args.live,
            pace=args.pace,
            media_dir=args.media_dir,
            extensions=extensions,
            ublock=ublock,
        )
    elif args.cmd == "follow":
        await _follow(
            args.urls,
            live=args.live,
            extensions=extensions,
            ublock=ublock,
        )
    elif args.cmd == "get-following":
        await _get_following(
            args.url,
            live=args.live,
            refresh=args.refresh,
            refresh_all=args.refresh and not args.url,
            extensions=extensions,
            ublock=ublock,
        )
    elif args.cmd == "build":
        _build_site(media_dir=args.media_dir)
    elif args.cmd == "update":
        await _update(
            live=args.live,
            full=args.full,
            pace=args.pace,
            media_dir=args.media_dir,
            jobs=args.jobs,
            extensions=extensions,
            ublock=ublock,
        )
    elif args.cmd == "get":
        await _get(
            args.url,
            live=args.live,
            pace=args.pace,
            media_dir=args.media_dir,
            saved=args.saved,
            jobs=args.jobs,
            extensions=extensions,
            ublock=ublock,
        )


def run() -> None:
    logging.basicConfig(level=logging.INFO, format="%(message)s", handlers=[logging.StreamHandler()])
    try:
        uvloop.run(main())
    except bctl.BctlError as exc:
        print(str(exc), file=sys.stderr)
        raise SystemExit(1) from exc
    except BrowserInUseError as exc:
        print(str(exc), file=sys.stderr)
        raise SystemExit(1) from exc
    except BrowserCrashedError as exc:
        print(str(exc), file=sys.stderr)
        raise SystemExit(1) from exc
    except RateLimitError as exc:
        target = f"fetching {exc.shortid}" if exc.shortid else "by Instagram"
        print(
            f"rate-limited {target} (retry after {exc.backoff_seconds() / 60:.1f} minutes)",
            file=sys.stderr,
        )
        raise SystemExit(1) from exc
    except KeyboardInterrupt:
        pass
