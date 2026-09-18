from collections.abc import Awaitable, Callable, Sequence
from pathlib import Path
from typing import TypedDict

__version__: str

type JSONScalar = bool | int | float | str | None
type JSONValue = JSONScalar | list[JSONValue] | dict[str, JSONValue]

class ProtocolError(Exception): ...
class BrowserInUseError(Exception): ...
class BackendError(Exception): ...
class UblockError(Exception): ...
class BrowserCrashedError(Exception): ...

class ExtensionProvenance(TypedDict):
    manifest_version: int
    name: str
    version: str
    content_hash: str

class CaptureComponentProvenance(TypedDict):
    name: str
    content_hash: str

class BrowserProvenance(TypedDict):
    generation: int
    product: str
    revision: str
    protocol_version: str
    user_agent: str
    js_version: str
    headless: bool
    viewport_width: int
    viewport_height: int
    locale: str | None
    timezone: str | None
    launch_policy_hash: str
    capture_build_hash: str
    observed_extension_ids: list[str]
    extensions: list[ExtensionProvenance]
    capture_components: list[CaptureComponentProvenance]

class Browser:
    @property
    def profile_dir(self) -> Path: ...
    def provenance(self) -> Awaitable[BrowserProvenance]: ...
    def new_tab(self, preload_script: str | None = None, apply_stealth: bool | None = None) -> Awaitable[Tab]: ...
    def command(
        self,
        method: str,
        params: dict[str, JSONValue] | None = None,
        timeout: float = 30.0,
    ) -> Awaitable[JSONValue]: ...
    def close(self, terminate: bool | None = None) -> Awaitable[None]: ...

class Tab:
    @property
    def context(self) -> str: ...
    def command(
        self,
        method: str,
        params: dict[str, JSONValue] | None = None,
        timeout: float = 30.0,
    ) -> Awaitable[JSONValue]: ...
    def navigate(self, url: str, wait: str = "none", timeout: float = 15.0) -> Awaitable[None]: ...
    def ready(self, timeout: float | None = None) -> Awaitable[None]: ...
    def evaluate(self, js: str) -> Awaitable[JSONValue]: ...
    def activate(self) -> Awaitable[None]: ...
    def close(self) -> Awaitable[None]: ...
    def fetch_bytes(self, url: str) -> Awaitable[bytes]: ...
    def get_cookies(self) -> Awaitable[list[dict[str, JSONValue]]]: ...
    def add_handler(self, method: str, callback: Callable[[JSONValue], object]) -> None: ...
    def clear_handlers(self) -> None: ...
    def block_requests(self, patterns: list[dict[str, str]]) -> Awaitable[None]: ...
    def human_click(self, x: float, y: float) -> Awaitable[None]: ...
    def human_scroll(self, target_y: float) -> Awaitable[None]: ...

class BrowserSessionContext:
    def __aenter__(self) -> Awaitable[tuple[Browser, Tab]]: ...
    def __aexit__(
        self,
        exc_type: type[BaseException] | None,
        exc: BaseException | None,
        tb: object,
    ) -> Awaitable[bool]: ...

def ensure_browser(
    *,
    binary: str | Path | None = None,
    profile_dir: str | Path | None = None,
    headless: bool = True,
    persistent: bool = True,
    stealth: bool = True,
    extensions: Sequence[str | Path] | None = None,
) -> Awaitable[tuple[Browser, Tab]]: ...
def browser_session(
    *,
    binary: str | Path | None = None,
    profile_dir: str | Path | None = None,
    headless: bool = True,
    persistent: bool = True,
    stealth: bool = True,
    terminate: bool = True,
    extensions: Sequence[str | Path] | None = None,
) -> BrowserSessionContext: ...
def navigate(tab: Tab, url: str, timeout: float | None = None) -> Awaitable[None]: ...
def fetch_bytes(tab: Tab, url: str) -> Awaitable[bytes]: ...
def human_click(tab: Tab, x: float, y: float) -> Awaitable[None]: ...
def human_scroll(tab: Tab, target_y: float) -> Awaitable[None]: ...
def think(
    min_s: float | None = None,
    max_s: float | None = None,
) -> Awaitable[None]: ...
def sleep(ms: float) -> Awaitable[None]: ...
def default_chromium_binary() -> Awaitable[Path]: ...
def default_profile_dir() -> Awaitable[Path]: ...
def profile_process_commands(
    profile_dir: str | Path | None = None,
) -> Awaitable[list[str]]: ...
def browser_log_tail(
    lines: int = 40,
    profile_dir: str | Path | None = None,
) -> Awaitable[str]: ...
def kill(
    profile_dir: str | Path | None = None,
) -> Awaitable[None]: ...
def launch_browser_window(
    profile_dir: str | Path | None = None,
    binary: str | Path | None = None,
    url: str = "about:blank",
    extra_args: Sequence[str] | None = None,
    activate: bool = True,
) -> Awaitable[None]: ...
def wait_browser_window_exit(
    profile_dir: str | Path | None = None,
    poll_interval: float = 1.0,
    startup_timeout: float = 20.0,
) -> Awaitable[None]: ...
def ensure_ublock_origin() -> Awaitable[Path]: ...
def chromium_startup_environment(
    profile_root: str | Path | None = None,
    binary: str | Path | None = None,
    headless: bool = True,
    http_only: bool = False,
    ublock: bool = True,
    extensions: Sequence[str | Path] | None = None,
) -> Awaitable[dict[str, JSONValue]]: ...

UBLOCK_ORIGIN_VERSION: str
