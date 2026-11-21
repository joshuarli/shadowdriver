"""Package-namespace, version, metadata, and stub-parity tests.

The public package is ``shadowdriver``; the Rust extension is the private
``shadowdriver._native`` submodule. These tests pin that split using only the
standard library (plus pytest): an AST pass over ``_native.pyi`` keeps the
stub and the runtime from drifting apart without adding another dependency.
"""

import ast
import importlib.metadata
import inspect
from pathlib import Path
from typing import ClassVar

import pytest

import shadowdriver
import shadowdriver._native as native


class TestNamespace:
    """`import shadowdriver` exports exactly the intended API."""

    EXPECTED_ALL: ClassVar[set[str]] = {
        "UBLOCK_ORIGIN_VERSION",
        "ProtocolError",
        "BrowserInUseError",
        "BackendError",
        "UblockError",
        "BrowserCrashedError",
        "Browser",
        "Tab",
        "BrowserSessionContext",
        "BrowserIdentityMode",
        "BrowserInstrumentation",
        "NativeCompatibilityMode",
        "JSONScalar",
        "JSONValue",
        "__version__",
        "ensure_browser",
        "connect_browser",
        "browser_session",
        "ensure_ublock_origin",
        "chromium_startup_environment",
        "navigate",
        "fetch_bytes",
        "human_click",
        "human_scroll",
        "think",
        "sleep",
        "default_chromium_binary",
        "default_profile_dir",
        "profile_process_commands",
        "browser_log_tail",
        "kill",
        "launch_browser_window",
        "wait_browser_window_exit",
        # Pool/capture surface: enums, input mirrors, output mirrors, errors.
        "ActiveNetworkSnapshot",
        "CdpCommandTimeout",
        "CdpStats",
        "ChromiumLiveStats",
        "ChromiumProcessStats",
        "ChromiumStats",
        "ChromiumTabStartupStats",
        "ChromiumTabStats",
        "HiddenContentBounds",
        "HookFailurePolicy",
        "HookPhase",
        "NetworkAccessPolicy",
        "ReadinessReason",
        "RenderRequest",
        "RenderStage",
        "StylesheetSnapshot",
        "VisualStabilityMode",
        "BodyOmission",
        "BodyOmissionReason",
        "BrowserCommonOptions",
        "ChromiumBackendOptions",
        "ChromiumStartupEnvironment",
        "BrowserOptions",
        "ScriptHook",
        "RenderPolicy",
        "Pool",
        "BrowserError",
        "RenderError",
        "CollectedResponse",
        "HookResult",
        "NetworkObservation",
        "PageFingerprint",
        "ReadinessSnapshot",
        "RenderDiagnostics",
        "RenderResult",
        "ResponseHeader",
        "ResponseMetadata",
        "StageTiming",
    }

    # Type-bearing classes the pool surface adds on top of the session API.
    POOL_TYPES: ClassVar[tuple[str, ...]] = (
        "ActiveNetworkSnapshot",
        "BodyOmission",
        "BodyOmissionReason",
        "BrowserCommonOptions",
        "BrowserError",
        "BrowserOptions",
        "CdpCommandTimeout",
        "CdpStats",
        "ChromiumBackendOptions",
        "ChromiumLiveStats",
        "ChromiumProcessStats",
        "ChromiumStartupEnvironment",
        "ChromiumStats",
        "ChromiumTabStartupStats",
        "ChromiumTabStats",
        "CollectedResponse",
        "HiddenContentBounds",
        "HookFailurePolicy",
        "HookPhase",
        "HookResult",
        "NetworkAccessPolicy",
        "NetworkObservation",
        "PageFingerprint",
        "Pool",
        "ReadinessReason",
        "ReadinessSnapshot",
        "RenderDiagnostics",
        "RenderError",
        "RenderPolicy",
        "RenderRequest",
        "RenderResult",
        "RenderStage",
        "ResponseHeader",
        "ResponseMetadata",
        "ScriptHook",
        "StageTiming",
        "StylesheetSnapshot",
        "VisualStabilityMode",
    )

    def test_all_is_explicit_and_exact(self) -> None:
        assert set(shadowdriver.__all__) == self.EXPECTED_ALL

    def test_every_all_name_resolves(self) -> None:
        for name in shadowdriver.__all__:
            assert getattr(shadowdriver, name) is not None, name

    def test_no_private_names_leak(self) -> None:
        assert all(not name.startswith("_") or name == "__version__" for name in shadowdriver.__all__)

    def test_native_module_is_private_but_importable(self) -> None:
        assert native.__name__ == "shadowdriver._native"

    def test_every_native_public_symbol_is_reexported(self) -> None:
        native_public = {name for name in dir(native) if not name.startswith("_")}
        assert native_public <= set(shadowdriver.__all__), native_public - set(shadowdriver.__all__)

    def test_public_objects_claim_public_module(self) -> None:
        for name in ("Browser", "Tab", "BrowserSessionContext", *self.POOL_TYPES):
            assert getattr(shadowdriver, name).__module__ == "shadowdriver", name
        for name in (
            "ProtocolError",
            "BrowserInUseError",
            "BackendError",
            "UblockError",
            "BrowserCrashedError",
        ):
            assert getattr(shadowdriver, name).__module__ == "shadowdriver", name

    def test_exceptions_are_catchable_by_public_name(self) -> None:
        for name in (
            "ProtocolError",
            "BrowserInUseError",
            "BackendError",
            "UblockError",
            "BrowserCrashedError",
        ):
            exc = getattr(shadowdriver, name)
            assert issubclass(exc, Exception)
            with pytest.raises(exc, match="probe"):
                raise exc("probe")

    def test_pool_errors_are_exceptions_with_distinct_roles(self) -> None:
        for name in ("BrowserError", "RenderError"):
            assert issubclass(getattr(shadowdriver, name), Exception), name
        # A render failure carries a BrowserError but is not one: callers that
        # want the diagnostics must catch RenderError, and `except BrowserError`
        # alone would let it through.
        assert not issubclass(shadowdriver.RenderError, shadowdriver.BrowserError)
        # The pool's `BrowserError` is the core's typed enum, not the session
        # API's per-class errors, so catching one never catches the other.
        assert not issubclass(shadowdriver.BrowserError, shadowdriver.ProtocolError)
        assert not issubclass(shadowdriver.ProtocolError, shadowdriver.BrowserError)


class TestVersion:
    def test_version_matches_distribution_metadata(self) -> None:
        assert shadowdriver.__version__ == importlib.metadata.version("shadowdriver")

    def test_version_is_nonempty(self) -> None:
        assert isinstance(shadowdriver.__version__, str)
        assert shadowdriver.__version__


class TestDistributionMetadata:
    def test_no_runtime_dependencies(self) -> None:
        assert not importlib.metadata.requires("shadowdriver")

    def test_abi3_extension_suffix(self) -> None:
        assert native.__file__ is not None
        assert "abi3" in Path(native.__file__).name


def _declared_names(nodes: list[ast.stmt]) -> set[str]:
    names: set[str] = set()
    for node in nodes:
        if isinstance(node, (ast.ClassDef, ast.FunctionDef, ast.AsyncFunctionDef)):
            names.add(node.name)
        elif isinstance(node, ast.TypeAlias):
            names.add(node.name.id)
        elif isinstance(node, ast.AnnAssign) and isinstance(node.target, ast.Name):
            names.add(node.target.id)
        elif isinstance(node, ast.Assign):
            names.update(target.id for target in node.targets if isinstance(target, ast.Name))
    return names


def _stub_top_level_names() -> set[str]:
    stub = Path(shadowdriver.__file__).parent / "_native.pyi"
    tree = ast.parse(stub.read_text(), filename=str(stub))
    return _declared_names(tree.body)


def _stub_class_members(node: ast.ClassDef) -> set[str]:
    return _declared_names(node.body)


class TestStubParity:
    """The stub must describe the runtime: every native symbol is typed, and
    the stub adds no phantom API beyond typing-only helpers."""

    # Names that exist only for static typing (no runtime counterpart).
    TYPING_ONLY: ClassVar[set[str]] = {
        "JSONScalar",
        "JSONValue",
        "ExtensionProvenance",
        "CaptureComponentProvenance",
        "BrowserProvenance",
    }

    def test_stub_file_ships_beside_package(self) -> None:
        package_dir = Path(shadowdriver.__file__).parent
        assert (package_dir / "_native.pyi").is_file()
        assert (package_dir / "py.typed").is_file()

    def test_runtime_symbols_all_typed(self) -> None:
        native_public = {name for name in dir(native) if not name.startswith("_")}
        assert native_public <= _stub_top_level_names()

    def test_stub_has_no_phantom_api(self) -> None:
        native_public = {name for name in dir(native) if not name.startswith("_")}
        phantom = _stub_top_level_names() - native_public - self.TYPING_ONLY - {"__version__"}
        assert not phantom, phantom

    def test_stub_declares_every_class_member(self) -> None:
        """A typed member the stub omits is invisible to type checkers.

        Only public (non-underscore) members are compared: dunders such as
        `__init__` are part of the language, not of this API, and exception
        classes inherit theirs from `BaseException`.
        """
        stub = Path(shadowdriver.__file__).parent / "_native.pyi"
        tree = ast.parse(stub.read_text(), filename=str(stub))
        compared = 0
        for node in tree.body:
            if not isinstance(node, ast.ClassDef):
                continue
            runtime_object = getattr(shadowdriver, node.name, None)
            if runtime_object is None or issubclass(runtime_object, BaseException):
                continue
            compared += 1
            runtime_members = {name for name in dir(runtime_object) if not name.startswith("_")}
            stub_members = {member for member in _stub_class_members(node) if not member.startswith("_")}
            assert runtime_members <= stub_members, (
                node.name,
                sorted(runtime_members - stub_members),
            )
        assert compared > 30  # the pool surface is the bulk of it


class TestApiSignatures:
    """Spot-check runtime signatures exposed by PyO3 against the documented
    contract. String defaults render as ``...`` in PyO3 text signatures, so
    only names, kinds, and non-string defaults are asserted here."""

    def test_ensure_browser_is_keyword_only(self) -> None:
        params = inspect.signature(shadowdriver.ensure_browser).parameters
        assert params
        assert all(p.kind is inspect.Parameter.KEYWORD_ONLY for p in params.values())
        assert params["headless"].default is True
        assert params["persistent"].default is True
        assert params["stealth"].default is True
        assert params["binary"].default is None
        assert params["extensions"].default is None
        assert params["identity_mode"].default is None

    def test_browser_identity_mode_defaults_and_native_selection(self) -> None:
        mode = shadowdriver.BrowserIdentityMode
        common = shadowdriver.BrowserCommonOptions(
            headless=True,
            workers=1,
            settle=0.0,
            render_timeout=1.0,
            scroll=False,
            locale="en-US",
            timezone_id="UTC",
            load_deferred_before_frames=False,
            document_start_hooks=[],
            pre_capture_hooks=[],
            http_only=False,
            collect_assets=False,
            body_concurrency_per_tab=1,
            ignored_target_url_prefixes=[],
            tab_jitter=0.0,
            visual_stability=shadowdriver.VisualStabilityMode.LAYOUT_ONLY,
            visual_stability_tolerance_bytes=0,
        )
        assert common.instrumentation == shadowdriver.BrowserInstrumentation.INSTRUMENTED_CAPTURE
        assert common.native_compatibility == shadowdriver.NativeCompatibilityMode.DISABLED
        common.instrumentation = shadowdriver.BrowserInstrumentation.PASSIVE
        common.native_compatibility = shadowdriver.NativeCompatibilityMode.ENABLED
        assert common.instrumentation == shadowdriver.BrowserInstrumentation.PASSIVE
        assert common.native_compatibility == shadowdriver.NativeCompatibilityMode.ENABLED
        assert common.identity_mode == mode.EMULATED
        common.identity_mode = mode.BROWSER_NATIVE
        assert common.identity_mode == mode.BROWSER_NATIVE

        environment = shadowdriver.ChromiumStartupEnvironment(
            binary=Path("chromium"),
            profile_dir=Path("profile"),
            port=0,
            headless=True,
            http_only=False,
            extensions=[],
            args=[],
            identity_mode=mode.BROWSER_NATIVE,
        )
        assert environment.identity_mode == mode.BROWSER_NATIVE

    def test_browser_session_terminate_defaults_true(self) -> None:
        params = inspect.signature(shadowdriver.browser_session).parameters
        assert params["terminate"].default is True

    def test_think_and_sleep(self) -> None:
        think = inspect.signature(shadowdriver.think).parameters
        assert think["min_s"].default is None
        assert think["max_s"].default is None
        assert "ms" in inspect.signature(shadowdriver.sleep).parameters

    def test_log_tail_and_window_exit_defaults(self) -> None:
        assert inspect.signature(shadowdriver.browser_log_tail).parameters["lines"].default == 40
        exit_params = inspect.signature(shadowdriver.wait_browser_window_exit).parameters
        assert exit_params["poll_interval"].default == 1.0
        assert exit_params["startup_timeout"].default == 20.0

    def test_tab_navigate_shape(self) -> None:
        params = inspect.signature(shadowdriver.Tab.navigate).parameters
        assert list(params) == ["self", "url", "wait", "timeout"]
        assert params["timeout"].default == 15.0

    def test_startup_environment_defaults(self) -> None:
        params = inspect.signature(shadowdriver.chromium_startup_environment).parameters
        assert params["headless"].default is True
        assert params["http_only"].default is False
        assert params["ublock"].default is True
        assert params["keep_browser_extensions"].default is False
