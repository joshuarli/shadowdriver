use deser::Serialize;
use deser::de::DeserializeOwned;
use shadowdriver_cdp_protocol::{network, page, runtime, target};

fn decode<T: DeserializeOwned>(json: &str) -> T {
    deser_json::from_str(json).unwrap_or_else(|error| panic!("{error}: {json}"))
}

fn encode<T: Serialize>(value: &T) -> String {
    deser_json::to_string(value).expect("value must serialize")
}

const TARGET_INFO: &str = r#"{"targetId":"T1","type":"page","title":"Example","url":"https://example.com/","attached":true,"canAccessOpener":false,"browserContextId":"C1","futureField":{"ignored":[1,2]}}"#;

#[test]
fn structs_decode_camel_case_names_and_rename_the_type_field() {
    let info: target::types::TargetInfo = decode(TARGET_INFO);
    assert_eq!(info.target_id.as_str(), "T1");
    assert_eq!(info.type_, "page");
    assert!(info.attached);
    assert!(!info.can_access_opener);
    assert_eq!(info.browser_context_id.as_ref().map(AsRef::as_ref), Some("C1"));
    assert!(info.opener_id.is_none());
    assert!(info.subtype.is_none());
}

#[test]
fn structs_encode_camel_case_and_omit_unset_optionals() {
    let info: target::types::TargetInfo = decode(TARGET_INFO);
    assert_eq!(
        encode(&info),
        r#"{"targetId":"T1","type":"page","title":"Example","url":"https://example.com/","attached":true,"canAccessOpener":false,"browserContextId":"C1"}"#
    );
}

#[test]
fn a_missing_required_field_is_rejected() {
    let error = deser_json::from_str::<target::types::TargetInfo>(r#"{"targetId":"T1"}"#);
    assert!(error.is_err());
}

#[test]
fn a_wrongly_typed_field_is_rejected() {
    let json = TARGET_INFO.replace(r#""attached":true"#, r#""attached":"yes""#);
    assert!(deser_json::from_str::<target::types::TargetInfo>(&json).is_err());
}

#[test]
fn newtype_identifiers_are_bare_strings() {
    let id: target::types::TargetID = decode(r#""abc""#);
    assert_eq!(id.as_str(), "abc");
    assert_eq!(encode(&id), r#""abc""#);
}

#[test]
fn closed_enums_use_their_wire_names() {
    let state: target::types::WindowState = decode(r#""fullscreen""#);
    assert_eq!(state, target::types::WindowState::Fullscreen);
    assert_eq!(encode(&state), r#""fullscreen""#);
    assert!(deser_json::from_str::<target::types::WindowState>(r#""sideways""#).is_err());
}

#[test]
fn open_enums_keep_unknown_values_and_write_them_back() {
    let known: runtime::types::RemoteObjectType = decode(r#""bigint""#);
    assert_eq!(known, runtime::types::RemoteObjectType::Bigint);
    assert_eq!(encode(&known), r#""bigint""#);

    let unknown: runtime::types::RemoteObjectType = decode(r#""hologram""#);
    assert_eq!(
        unknown,
        runtime::types::RemoteObjectType::UnknownValue("hologram".to_string())
    );
    assert_eq!(encode(&unknown), r#""hologram""#);
}

#[test]
fn arbitrary_json_values_survive_decode_and_encode() {
    let json = r#"{"type":"object","value":{"a":[1,-2,3.5,"x",null,true],"b":{"c":{}}},"objectId":"O1"}"#;
    let object: runtime::types::RemoteObject = decode(json);
    let value = object.value.as_ref().expect("value present");
    assert_eq!(value["a"][0].as_i64(), Some(1));
    assert_eq!(value["a"][1].as_i64(), Some(-2));
    assert_eq!(value["a"][2].as_f64(), Some(3.5));
    assert_eq!(value["a"][3].as_str(), Some("x"));
    assert!(value["a"][4].is_null());
    assert_eq!(value["a"][5].as_bool(), Some(true));
    assert!(value["b"]["c"].as_map().is_some_and(|map| map.is_empty()));

    let reparsed: deser_value::Value =
        deser_json::from_str(&encode(&object)).expect("encoded object is JSON");
    let original: deser_value::Value = deser_json::from_str(json).expect("fixture is JSON");
    assert_eq!(reparsed, original);
}

#[test]
fn a_null_optional_value_is_none() {
    let object: runtime::types::RemoteObject = decode(r#"{"type":"undefined","value":null}"#);
    assert!(object.value.is_none());
    assert_eq!(encode(&object), r#"{"type":"undefined"}"#);
}

#[test]
fn command_parameters_encode_only_set_fields() {
    let navigate = page::methods::Navigate::new("https://example.com/");
    assert_eq!(encode(&navigate), r#"{"url":"https://example.com/"}"#);

    let navigate = navigate
        .with_referrer("https://ref.example/")
        .with_transition_type(page::types::TransitionType::AddressBar);
    assert_eq!(
        encode(&navigate),
        r#"{"url":"https://example.com/","referrer":"https://ref.example/","transitionType":"address_bar"}"#
    );
}

#[test]
fn renamed_command_fields_keep_their_exact_wire_spelling() {
    let evaluate = runtime::methods::Evaluate::new("1 + 1").with_include_command_line_api(true);
    assert_eq!(
        encode(&evaluate),
        r#"{"expression":"1 + 1","includeCommandLineAPI":true}"#
    );
}

#[test]
fn responses_treat_absent_optionals_as_none() {
    let response: page::responses::NavigateResponse = decode(r#"{"frameId":"F1"}"#);
    assert_eq!(response.frame_id.as_ref(), "F1");
    assert!(response.loader_id.is_none());
    assert!(response.error_text.is_none());
    assert!(response.is_download.is_none());

    let failed: page::responses::NavigateResponse =
        decode(r#"{"frameId":"F1","loaderId":"L1","errorText":"net::ERR_FAILED","isDownload":false}"#);
    assert_eq!(failed.error_text.as_deref(), Some("net::ERR_FAILED"));
    assert_eq!(failed.is_download, Some(false));
}

#[test]
fn events_decode_integers_into_floats() {
    let from_float: page::events::LoadEventFired = decode(r#"{"timestamp":12.5}"#);
    let from_integer: page::events::LoadEventFired = decode(r#"{"timestamp":12}"#);
    assert_eq!(encode(&from_float.timestamp), "12.5");
    assert_eq!(encode(&from_integer.timestamp), "12.0");
}

#[test]
fn numeric_fields_keep_their_integer_or_float_kind() {
    let cookie = r#"{"name":"n","value":"v","domain":".example.com","path":"/","expires":-1,"size":3,"httpOnly":true,"secure":false,"session":true,"priority":"Medium","sourceScheme":"Secure","sourcePort":443}"#;
    let cookies: network::responses::GetAllCookiesResponse =
        decode(&format!(r#"{{"cookies":[{cookie}]}}"#));
    assert_eq!(cookies.cookies.len(), 1);
    let cookie = &cookies.cookies[0];
    assert_eq!(cookie.expires, -1.0);
    assert_eq!(cookie.size, 3);
    assert_eq!(cookie.source_port, 443);
    assert!(cookie.http_only);
    assert!(cookie.same_site.is_none());
    assert!(
        encode(cookie).starts_with(
            r#"{"name":"n","value":"v","domain":".example.com","path":"/","expires":-1.0,"size":3,"httpOnly":true,"#
        )
    );

    let fractional_size = cookies_json_with(r#""size":3.5"#);
    assert!(deser_json::from_str::<network::types::Cookie>(&fractional_size).is_err());
}

fn cookies_json_with(size: &str) -> String {
    format!(
        r#"{{"name":"n","value":"v","domain":"d","path":"/","expires":1,{size},"httpOnly":false,"secure":false,"session":false,"priority":"Low","sourceScheme":"Unset","sourcePort":-1}}"#
    )
}

#[test]
fn unicode_and_escapes_round_trip_in_strings() {
    let json = r#"{"result":{"type":"string","value":"line\nbreak \"quoted\" é 😀 \\"}}"#;
    let response: runtime::responses::EvaluateResponse = decode(json);
    let value = response.result.value.expect("value present");
    assert_eq!(value.as_str(), Some("line\nbreak \"quoted\" \u{e9} \u{1f600} \\"));
}

/// `xsh/tests/messages.xsh` holds the XSH bindings to the same fixture.
#[test]
fn messages_shared_with_the_xsh_bindings_read_and_write_the_same() {
    let shared: deser_value::Value =
        decode(include_str!("../../../xsh/tests/fixtures/messages.json"));
    let written = |json: String| decode::<deser_value::Value>(&json);
    let calls = &shared["calls"];
    let navigate =
        page::methods::Navigate::new("https://example.com/").with_referrer("https://example.org/");
    assert_eq!(written(encode(&navigate)), calls["Page.navigate"]);
    let cookies = network::methods::SetCookies::new(decode(&encode(
        &calls["Network.setCookies"]["cookies"],
    )));
    assert_eq!(written(encode(&cookies)), calls["Network.setCookies"]);
    let attach = target::methods::SetAutoAttach::new(true, true)
        .with_flatten(true)
        .with_filter(decode(&encode(&calls["Target.setAutoAttach"]["filter"])));
    assert_eq!(written(encode(&attach)), calls["Target.setAutoAttach"]);

    let message = |name: &str| encode(&shared["received"][name]["message"]);
    let kept = |name: &str| shared["received"][name]["kept"].clone();
    let evaluated: runtime::responses::EvaluateResponse = decode(&message("Runtime.evaluate"));
    assert_eq!(written(encode(&evaluated.result)), kept("Runtime.evaluate"));
    let navigated: page::events::FrameNavigated = decode(&message("Page.frameNavigated"));
    assert_eq!(written(encode(&navigated.frame)), kept("Page.frameNavigated"));
    let attached: target::events::AttachedToTarget = decode(&message("Target.attachedToTarget"));
    assert_eq!(written(encode(&attached.target_info)), kept("Target.attachedToTarget"));
}
