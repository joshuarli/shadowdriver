"""Pool and capture bindings: construction, policy identity, error contract.

Hermetic: no browser process, no network. The real Chromium round trip lives in
``test_pool_render.py`` behind the ``SHADOWDRIVER_POOL_BROWSER`` gate.

The load-bearing identity here is ``RenderPolicy.stable_hash()``. It is
computed in Rust over the *effective* policy, so these tests pin the two
properties callers depend on (the same policy hashes the same, one changed
field hashes differently) and the one deliberate asymmetry: the order of URL
prefix lists is not part of the identity, while hook order is, because hooks run
in sequence.
"""

from pathlib import Path
from typing import Any

import pytest

import shadowdriver


def script_hook(
    hook_id: str = "hook",
    phase: Any = shadowdriver.HookPhase.DOCUMENT_START,
    source: str = "() => {}",
    failure_policy: Any = shadowdriver.HookFailurePolicy.CONTINUE,
) -> shadowdriver.ScriptHook:
    return shadowdriver.ScriptHook(
        id=hook_id, phase=phase, source=source, failure_policy=failure_policy
    )


def network_access(
    block_unmatched_http: bool = False,
    allowed_http_origins: list[str] | None = None,
    blocked_http_url_prefixes: list[str] | None = None,
) -> shadowdriver.NetworkAccessPolicy:
    return shadowdriver.NetworkAccessPolicy(
        block_unmatched_http=block_unmatched_http,
        allowed_http_origins=allowed_http_origins or [],
        blocked_http_url_prefixes=blocked_http_url_prefixes or [],
    )


def policy(**overrides: Any) -> shadowdriver.RenderPolicy:
    """A complete policy; overrides are applied on top of the same seed.

    Every field is required, mirroring the Rust struct, so defaults live here
    rather than in the binding.
    """
    fields: dict[str, Any] = {
        "settle": 0.5,
        "render_timeout": 30.0,
        "scroll": True,
        "load_deferred_before_frames": True,
        "collect_assets": False,
        "ignored_target_url_prefixes": [],
        "network_access": network_access(),
        "visual_stability": shadowdriver.VisualStabilityMode.DISABLED,
        "visual_stability_tolerance_bytes": 0,
        "hooks": [],
    }
    fields.update(overrides)
    return shadowdriver.RenderPolicy(**fields)


def common_options(**overrides: Any) -> shadowdriver.BrowserCommonOptions:
    fields: dict[str, Any] = {
        "headless": True,
        "workers": 2,
        "settle": 0.5,
        "render_timeout": 30.0,
        "scroll": True,
        "locale": "en-US",
        "timezone_id": "UTC",
        "load_deferred_before_frames": True,
        "document_start_hooks": [],
        "pre_capture_hooks": [],
        "http_only": True,
        "collect_assets": False,
        "body_concurrency_per_tab": 2,
        "ignored_target_url_prefixes": [],
        "tab_jitter": 0.0,
        "visual_stability": shadowdriver.VisualStabilityMode.DISABLED,
        "visual_stability_tolerance_bytes": 0,
    }
    fields.update(overrides)
    return shadowdriver.BrowserCommonOptions(**fields)


def backend_options(
    profile_dir: str | Path, **overrides: Any
) -> shadowdriver.ChromiumBackendOptions:
    fields: dict[str, Any] = {
        "binary": Path("/usr/bin/false"),
        "profile_dir": profile_dir,
        "control_url": None,
        "fresh_browser": True,
        "extensions": [],
        "stealth": False,
        "debug_trace_dir": None,
        "user_agent": "shadowdriver-tests/1.0",
        "startup_environment": None,
    }
    fields.update(overrides)
    return shadowdriver.ChromiumBackendOptions(**fields)


class TestEnums:
    """Enums cross as named constants, not as `enum.Enum` members."""

    def test_members_are_instances_with_stable_names(self) -> None:
        assert isinstance(
            shadowdriver.VisualStabilityMode.STRICT_SCREENSHOT,
            shadowdriver.VisualStabilityMode,
        )
        assert isinstance(shadowdriver.HookPhase.BEFORE_CAPTURE, shadowdriver.HookPhase)
        assert isinstance(
            shadowdriver.HookFailurePolicy.FAIL_RENDER, shadowdriver.HookFailurePolicy
        )
        assert isinstance(shadowdriver.RenderStage.TARGET_TEARDOWN, shadowdriver.RenderStage)
        assert isinstance(
            shadowdriver.ReadinessReason.DEADLINE, shadowdriver.ReadinessReason
        )
        assert (
            shadowdriver.VisualStabilityMode.DISABLED
            is not shadowdriver.VisualStabilityMode.LAYOUT_ONLY
        )

    def test_render_stage_covers_every_stage_the_core_reports(self) -> None:
        stages = {
            name
            for name in dir(shadowdriver.RenderStage)
            if not name.startswith("_") and name != "as_str"
        }
        assert len(stages) == 19
        assert {"BROWSER_ACQUISITION", "TARGET_CREATION", "NAVIGATION"} <= stages

    def test_evidence_strings_match_the_rust_spelling(self) -> None:
        assert shadowdriver.HookPhase.DOCUMENT_START.as_str() == "document_start"
        assert shadowdriver.HookPhase.AFTER_INITIAL_SETTLE.as_str() == "after_initial_settle"
        assert shadowdriver.HookPhase.BEFORE_CAPTURE.as_str() == "before_capture"
        assert shadowdriver.HookFailurePolicy.CONTINUE.as_str() == "continue"
        assert shadowdriver.HookFailurePolicy.FAIL_RENDER.as_str() == "fail_render"
        assert shadowdriver.RenderStage.BROWSER_ACQUISITION.as_str() == "browser_acquisition"
        assert shadowdriver.ReadinessReason.DEADLINE.as_str() == "deadline"

    def test_readiness_reason_parses_evidence_strings(self) -> None:
        parsed = shadowdriver.ReadinessReason.parse("deadline")
        assert parsed == shadowdriver.ReadinessReason.DEADLINE
        assert shadowdriver.ReadinessReason.parse("network") == shadowdriver.ReadinessReason.NETWORK
        assert shadowdriver.ReadinessReason.parse("not-a-reason") == shadowdriver.ReadinessReason.UNKNOWN


class TestInputMirrors:
    """Option objects round-trip the field set the Rust structs declare."""

    def test_policy_fields_round_trip(self) -> None:
        hooks = [script_hook(hook_id="a"), script_hook(hook_id="b")]
        built = policy(
            settle=0.25,
            render_timeout=12.0,
            scroll=False,
            load_deferred_before_frames=False,
            collect_assets=True,
            ignored_target_url_prefixes=["https://ads.example/"],
            network_access=network_access(
                block_unmatched_http=True,
                allowed_http_origins=["https://example.com"],
                blocked_http_url_prefixes=["https://tracker.example/"],
            ),
            visual_stability=shadowdriver.VisualStabilityMode.LAYOUT_ONLY,
            visual_stability_tolerance_bytes=17,
            hooks=hooks,
        )
        assert built.settle == 0.25
        assert built.render_timeout == 12.0
        assert built.scroll is False
        assert built.load_deferred_before_frames is False
        assert built.collect_assets is True
        assert built.ignored_target_url_prefixes == ["https://ads.example/"]
        assert built.network_access.block_unmatched_http is True
        assert built.network_access.allowed_http_origins == ["https://example.com"]
        assert built.network_access.blocked_http_url_prefixes == ["https://tracker.example/"]
        assert built.visual_stability == shadowdriver.VisualStabilityMode.LAYOUT_ONLY
        assert built.visual_stability_tolerance_bytes == 17
        assert [hook.id for hook in built.hooks] == ["a", "b"]
        assert built.hooks[0].source == "() => {}"

    def test_policy_fields_are_settable(self) -> None:
        built = policy()
        built.settle = 1.5
        built.scroll = False
        built.ignored_target_url_prefixes = ["https://one.example/"]
        built.hooks = [script_hook(hook_id="late")]
        assert built.settle == 1.5
        assert built.scroll is False
        assert built.ignored_target_url_prefixes == ["https://one.example/"]
        assert [hook.id for hook in built.hooks] == ["late"]

    def test_hook_fields_round_trip(self) -> None:
        hook = script_hook(
            hook_id="document-start",
            phase=shadowdriver.HookPhase.AFTER_INITIAL_SETTLE,
            source="window.__probe = 1",
            failure_policy=shadowdriver.HookFailurePolicy.FAIL_RENDER,
        )
        assert hook.id == "document-start"
        assert hook.phase == shadowdriver.HookPhase.AFTER_INITIAL_SETTLE
        assert hook.source == "window.__probe = 1"
        assert hook.failure_policy == shadowdriver.HookFailurePolicy.FAIL_RENDER

    def test_list_fields_are_copies_not_aliases(self) -> None:
        """Replacing a list is the supported mutation, so reads must not alias
        the Python list the caller passed in."""
        prefixes = ["https://ads.example/"]
        hooks = [script_hook(hook_id="a")]
        built = policy(ignored_target_url_prefixes=prefixes, hooks=hooks)
        prefixes.append("https://later.example/")
        hooks.append(script_hook(hook_id="b"))
        assert built.ignored_target_url_prefixes == ["https://ads.example/"]
        assert [hook.id for hook in built.hooks] == ["a"]

    def test_common_options_round_trip(self) -> None:
        built = common_options(
            workers=3,
            locale="en-GB",
            timezone_id="Europe/London",
            http_only=False,
            body_concurrency_per_tab=4,
            tab_jitter=0.125,
            document_start_hooks=["window.__start = 1"],
            pre_capture_hooks=["window.__capture = 1"],
            visual_stability_tolerance_bytes=5,
        )
        assert built.headless is True
        assert built.workers == 3
        assert built.locale == "en-GB"
        assert built.timezone_id == "Europe/London"
        assert built.http_only is False
        assert built.body_concurrency_per_tab == 4
        assert built.tab_jitter == 0.125
        assert built.visual_stability_tolerance_bytes == 5
        # Common-option hooks are JavaScript sources; typed hook objects belong
        # to RenderPolicy, where they carry an id, a phase, and a failure policy.
        assert built.document_start_hooks == ["window.__start = 1"]
        assert built.pre_capture_hooks == ["window.__capture = 1"]

    def test_backend_options_round_trip(self, tmp_path: Path) -> None:
        built = backend_options(
            tmp_path / "profile",
            extensions=[tmp_path / "ext"],
            stealth=True,
            debug_trace_dir=tmp_path / "trace",
            control_url="http://127.0.0.1:9222",
        )
        assert built.binary == Path("/usr/bin/false")
        assert built.profile_dir == tmp_path / "profile"
        assert built.extensions == [tmp_path / "ext"]
        assert built.stealth is True
        assert built.debug_trace_dir == tmp_path / "trace"
        assert built.control_url == "http://127.0.0.1:9222"
        assert built.fresh_browser is True
        assert built.startup_environment is None

    def test_path_fields_accept_str_and_read_as_path(self, tmp_path: Path) -> None:
        built = backend_options(str(tmp_path / "profile"))
        assert built.profile_dir == tmp_path / "profile"
        assert isinstance(built.profile_dir, Path)
        built.debug_trace_dir = str(tmp_path / "trace")
        assert built.debug_trace_dir == tmp_path / "trace"
        assert isinstance(built.debug_trace_dir, Path)

    def test_browser_options_and_request_compose(self, tmp_path: Path) -> None:
        options = shadowdriver.BrowserOptions(
            common=common_options(), backend=backend_options(tmp_path / "profile")
        )
        assert options.common.workers == 2
        assert options.backend.user_agent == "shadowdriver-tests/1.0"
        request = shadowdriver.RenderRequest(
            url="http://127.0.0.1/", policy=policy(collect_assets=True)
        )
        assert request.url == "http://127.0.0.1/"
        assert request.policy.collect_assets is True


class TestStableHash:
    """`stable_hash()` is Rust's identity for one effective policy."""

    def test_hash_is_sha256_hex(self) -> None:
        digest = policy().stable_hash()
        assert len(digest) == 64
        assert all(character in "0123456789abcdef" for character in digest)

    def test_equal_policies_hash_equal_and_repeat(self) -> None:
        first, second = policy(), policy()
        assert first.stable_hash() == second.stable_hash()
        assert first.stable_hash() == first.stable_hash()
        assert first == second or first.stable_hash() == second.stable_hash()

    @pytest.mark.parametrize(
        ("field", "value"),
        [
            ("settle", 0.75),
            ("render_timeout", 45.0),
            ("scroll", False),
            ("load_deferred_before_frames", False),
            ("collect_assets", True),
            ("ignored_target_url_prefixes", ["https://ads.example/"]),
            ("visual_stability", shadowdriver.VisualStabilityMode.LAYOUT_ONLY),
            ("visual_stability_tolerance_bytes", 9),
            ("hooks", [script_hook()]),
        ],
    )
    def test_every_changed_field_changes_the_hash(self, field: str, value: Any) -> None:
        seed = policy()
        changed = policy()
        setattr(changed, field, value)
        assert changed.stable_hash() != seed.stable_hash(), field

    def test_changed_network_access_changes_the_hash(self) -> None:
        seed = policy()
        changed = policy(network_access=network_access(block_unmatched_http=True))
        assert changed.stable_hash() != seed.stable_hash()
        blocked = policy(
            network_access=network_access(blocked_http_url_prefixes=["https://ads.example/"])
        )
        assert blocked.stable_hash() != seed.stable_hash()

    def test_hook_source_change_changes_the_hash(self) -> None:
        seed = policy(hooks=[script_hook(source="() => 1")])
        changed = policy(hooks=[script_hook(source="() => 2")])
        assert changed.stable_hash() != seed.stable_hash()

    def test_hook_phase_and_policy_change_the_hash(self) -> None:
        seed = policy(hooks=[script_hook()])
        other_phase = policy(hooks=[script_hook(phase=shadowdriver.HookPhase.BEFORE_CAPTURE)])
        other_policy = policy(
            hooks=[script_hook(failure_policy=shadowdriver.HookFailurePolicy.FAIL_RENDER)]
        )
        assert other_phase.stable_hash() != seed.stable_hash()
        assert other_policy.stable_hash() != seed.stable_hash()

    def test_url_prefix_order_is_not_part_of_the_identity(self) -> None:
        """The core sorts origin and prefix lists before hashing: the same set
        of prefixes must describe the same policy regardless of order."""
        forward = policy(
            ignored_target_url_prefixes=["https://a.example/", "https://b.example/"],
            network_access=network_access(
                allowed_http_origins=["https://a.example", "https://b.example"],
                blocked_http_url_prefixes=["https://a.example/", "https://b.example/"],
            ),
        )
        reversed_ = policy(
            ignored_target_url_prefixes=["https://b.example/", "https://a.example/"],
            network_access=network_access(
                allowed_http_origins=["https://b.example", "https://a.example"],
                blocked_http_url_prefixes=["https://b.example/", "https://a.example/"],
            ),
        )
        assert forward.stable_hash() == reversed_.stable_hash()

    def test_hook_order_is_part_of_the_identity(self) -> None:
        """Hooks run in sequence, so reordering them is a different policy."""
        forward = policy(hooks=[script_hook(hook_id="a"), script_hook(hook_id="b")])
        reversed_ = policy(hooks=[script_hook(hook_id="b"), script_hook(hook_id="a")])
        assert forward.stable_hash() != reversed_.stable_hash()


class TestPoolErrors:
    """`BrowserError` payload and the two independent classifiers."""

    @pytest.mark.asyncio
    async def test_unusable_binary_raises_typed_browser_error(self, tmp_path: Path) -> None:
        options = shadowdriver.BrowserOptions(
            common=common_options(),
            backend=backend_options(
                tmp_path / "profile",
                binary=Path("/nonexistent/path/to/chromium"),
            ),
        )
        with pytest.raises(shadowdriver.BrowserError) as excinfo:
            await shadowdriver.Pool.create(options)
        error = excinfo.value
        assert isinstance(error, Exception)
        assert error.kind == "backend"
        assert error.message
        assert "chromium" in error.message.lower()
        assert error.backend == "chromium"
        assert error.status is None
        assert error.response is None
        assert str(error)

    @pytest.mark.asyncio
    async def test_infrastructure_and_transient_classifiers_are_separate(
        self, tmp_path: Path
    ) -> None:
        """Both classifiers delegate to Rust and are deliberately not the same
        predicate: a launch failure is infrastructure, and it is also worth
        retrying, while a 404 is neither and a 500 is only transient."""
        options = shadowdriver.BrowserOptions(
            common=common_options(),
            backend=backend_options(tmp_path / "profile", binary=Path("/nonexistent/chromium")),
        )
        with pytest.raises(shadowdriver.BrowserError) as excinfo:
            await shadowdriver.Pool.create(options)
        error = excinfo.value
        assert isinstance(error.is_infrastructure(), bool)
        assert isinstance(error.is_transient_render_error(), bool)
        assert error.is_infrastructure() is True
        assert error.is_transient_render_error() is True

    def test_render_error_is_a_distinct_exception_type(self) -> None:
        assert issubclass(shadowdriver.RenderError, Exception)
        assert not issubclass(shadowdriver.RenderError, shadowdriver.BrowserError)
        assert "browser_generation" in dir(shadowdriver.RenderError)
        assert "diagnostics" in dir(shadowdriver.RenderError)
        assert "error" in dir(shadowdriver.RenderError)


class TestStartupEnvironmentHandoff:
    """`chromium_startup_environment()` produces what
    `ChromiumBackendOptions.startup_environment` consumes."""

    @pytest.mark.asyncio
    async def test_resolved_environment_is_accepted_by_backend_options(
        self, tmp_path: Path
    ) -> None:
        environment = await shadowdriver.chromium_startup_environment(
            profile_root=tmp_path,
            ublock=False,
            http_only=True,
        )
        assert isinstance(environment, shadowdriver.ChromiumStartupEnvironment)
        assert isinstance(environment.binary, Path)
        # The core keeps one stable profile directory under the caller's root so
        # cookies survive across runs.
        assert environment.profile_dir == tmp_path / "profile"
        assert environment.http_only is True
        assert environment.headless is True
        assert environment.extensions == []
        assert environment.control_url.startswith("http://127.0.0.1:")
        assert environment.control_url.endswith(str(environment.port))

        options = backend_options(
            environment.profile_dir,
            binary=environment.binary,
            extensions=environment.extensions,
            startup_environment=environment,
        )
        assert options.startup_environment is environment
        assert options.startup_environment.binary == environment.binary

    @pytest.mark.asyncio
    async def test_environment_accepts_its_own_fields(self, tmp_path: Path) -> None:
        """The environment is directly constructible with the field set the
        stub lists, so callers can describe a browser they launched."""
        built = shadowdriver.ChromiumStartupEnvironment(
            binary=Path("/opt/chromium"),
            profile_dir=tmp_path / "profile",
            port=9222,
            headless=False,
            http_only=True,
            extensions=[tmp_path / "ext"],
            args=["--no-first-run"],
        )
        assert built.binary == Path("/opt/chromium")
        assert built.port == 9222
        assert built.headless is False
        assert built.http_only is True
        assert built.extensions == [tmp_path / "ext"]
        assert built.args == ["--no-first-run"]
        assert built.control_url == "http://127.0.0.1:9222"


class TestPoolSurface:
    """The sync/async split of the pool API."""

    def test_render_policy_lookup_is_synchronous(self) -> None:
        assert not hasattr(shadowdriver.Pool.default_render_policy, "__await__")
        assert not hasattr(shadowdriver.Pool.provenance_for_generation, "__await__")

    def test_force_terminate_is_synchronous(self) -> None:
        """Signal handlers cannot await, so emergency termination must not be a
        coroutine."""
        assert callable(shadowdriver.Pool.force_terminate)
        assert not hasattr(shadowdriver.Pool.force_terminate, "__await__")

    def test_render_is_keyword_only_for_policy(self) -> None:
        import inspect

        parameters = inspect.signature(shadowdriver.Pool.render).parameters
        assert list(parameters) == ["self", "url", "policy"]
        assert parameters["policy"].kind is inspect.Parameter.KEYWORD_ONLY
        assert parameters["policy"].default is None
