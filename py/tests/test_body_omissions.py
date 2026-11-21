"""The body-omission types a render reports. No browser is launched."""

import shadowdriver


def test_omission_reasons_have_stable_evidence_strings() -> None:
    assert {
        shadowdriver.BodyOmissionReason.READ_FAILED.as_str(),
        shadowdriver.BodyOmissionReason.INVALID_PAYLOAD.as_str(),
        shadowdriver.BodyOmissionReason.BACKLOG_SATURATED.as_str(),
    } == {"read_failed", "invalid_payload", "backlog_saturated"}


def test_render_diagnostics_expose_the_bounded_omission_list() -> None:
    fields = dir(shadowdriver.RenderDiagnostics)
    for name in ("body_omissions", "body_omissions_truncated", "total_body_omission_count"):
        assert name in fields
    assert {"url", "resource_type", "reason", "detail"} <= set(dir(shadowdriver.BodyOmission))
