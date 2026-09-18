"""shadowdriver: headless Chromium automation via CDP.

The public package namespace. The native implementation lives in the private
:mod:`shadowdriver._native` Rust extension; this module re-exports the
supported API, defines :data:`__all__`, and owns runtime type aliases.
"""

from ._native import (
    UBLOCK_ORIGIN_VERSION as UBLOCK_ORIGIN_VERSION,
    BackendError as BackendError,
    Browser as Browser,
    BrowserCrashedError as BrowserCrashedError,
    BrowserInUseError as BrowserInUseError,
    BrowserSessionContext as BrowserSessionContext,
    ProtocolError as ProtocolError,
    Tab as Tab,
    UblockError as UblockError,
    __version__ as __version__,
    browser_log_tail as browser_log_tail,
    browser_session as browser_session,
    chromium_startup_environment as chromium_startup_environment,
    default_chromium_binary as default_chromium_binary,
    default_profile_dir as default_profile_dir,
    ensure_browser as ensure_browser,
    ensure_ublock_origin as ensure_ublock_origin,
    fetch_bytes as fetch_bytes,
    human_click as human_click,
    human_scroll as human_scroll,
    kill as kill,
    launch_browser_window as launch_browser_window,
    navigate as navigate,
    profile_process_commands as profile_process_commands,
    sleep as sleep,
    think as think,
    wait_browser_window_exit as wait_browser_window_exit,
)

type JSONScalar = bool | int | float | str | None
type JSONValue = JSONScalar | list[JSONValue] | dict[str, JSONValue]

__all__ = (
    "UBLOCK_ORIGIN_VERSION",
    "BackendError",
    "Browser",
    "BrowserCrashedError",
    "BrowserInUseError",
    "BrowserSessionContext",
    "JSONScalar",
    "JSONValue",
    "ProtocolError",
    "Tab",
    "UblockError",
    "__version__",
    "browser_log_tail",
    "browser_session",
    "chromium_startup_environment",
    "default_chromium_binary",
    "default_profile_dir",
    "ensure_browser",
    "ensure_ublock_origin",
    "fetch_bytes",
    "human_click",
    "human_scroll",
    "kill",
    "launch_browser_window",
    "navigate",
    "profile_process_commands",
    "sleep",
    "think",
    "wait_browser_window_exit",
)
