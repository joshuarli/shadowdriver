##! The XSH bindings read and write the same messages as the Rust bindings.
##!
##! crates/shadowdriver-cdp-protocol/tests/wire.rs holds the Rust side to the same fixture.

use cdp

type Received = {message: Any, field: Str, kept: Any}
type Messages = {calls: Map[Any], received: Map[Received]}

proc messages(ctx: TestContext) -> Result[Messages, Error] {
  json.read(ctx.core_dir / "tests/fixtures/messages.json")?.require(Messages)
}

pure matches(value: Any, kept: Any) -> Bool {
  let fields = value.require(Map[Any]) ?? {}
  let expected = kept.require(Map[Any]) ?? {}
  expected.keys() |> all { |key| (fields.get(key) ?? null) == (expected.get(key) ?? null) }
}

test calls_omit_unset_parameters_at_every_depth { |ctx|
  let expected = messages(ctx)?.calls
  let calls = [
    cdp.page_navigate("https://example.com/", referrer: "https://example.org/"),
    cdp.network_set_cookies([
      cdp.network_cookie_param("a", "1", url: "https://example.com/", secure: true),
      cdp.network_cookie_param("b", "", domain: "example.com", path: "/"),
    ]),
    cdp.target_set_auto_attach(
      autoAttach: true,
      waitForDebuggerOnStart: true,
      flatten: true,
      filter: [cdp.target_filter_entry(type_: "worker", exclude: true), cdp.target_filter_entry()],
    ),
  ]
  assert calls.len() == expected.keys().len()
  for call in calls { assert json.encode(call.params)? == json.encode(expected.get(call.method)?)? }
}

test received_messages_keep_known_fields { |ctx|
  let received = messages(ctx)?.received
  let evaluated = received.get("Runtime.evaluate")?
  assert matches(cdp.runtime_evaluate_result(evaluated.message)?.result, evaluated.kept)
  let navigated = received.get(cdp.PAGE_FRAME_NAVIGATED)?
  assert matches(cdp.page_frame_navigated_event(navigated.message)?.frame, navigated.kept)
  let attached = received.get(cdp.TARGET_ATTACHED_TO_TARGET)?
  assert matches(cdp.target_attached_to_target_event(attached.message)?.targetInfo, attached.kept)
}

test received_numbers_may_be_whole {
  assert cdp.page_load_event_fired_event({timestamp: 12})?.timestamp == 12.0
  let layout: Any = {clientWidth: 1, clientHeight: 1, pageX: 0, pageY: 0}
  let visual: Any = {offsetX: 0, offsetY: 0.5, pageX: 0, pageY: 0, clientWidth: 1, clientHeight: 1, scale: 1}
  let size: Any = {x: 0, y: 0, width: 800, height: 600}
  let metrics = cdp.page_get_layout_metrics_result({
    layoutViewport: layout,
    visualViewport: visual,
    contentSize: size,
    cssLayoutViewport: layout,
    cssVisualViewport: visual,
    cssContentSize: size,
  })?
  assert metrics.cssContentSize.width == 800.0 and metrics.visualViewport.offsetY == 0.5 and metrics.layoutViewport.clientWidth == 1
}

test received_messages_are_checked {
  assert cdp.page_load_event_fired_event({timestamp: "12"}) is Err(_)
  assert cdp.page_load_event_fired_event({}) is Err(_)
}
