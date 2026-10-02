// Generated CDP contracts and payload schemas. Changes belong in the protocol generator.
import { Schema as S } from "effect";
import { cdpCommand, cdpEvent, decodeProtocol } from "./protocol.ts";
import type { CdpCommand } from "./protocol.ts";
import type { JSONValue } from "./types.ts";
export namespace Accessibility {
  export type AXNodeId = string;
  export const AXNodeIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseAXNodeId(value: unknown): AXNodeId { return decodeProtocol<AXNodeId>("Accessibility.AXNodeId", AXNodeIdSchema, value); }
  export type AXValueType = "boolean" | "tristate" | "booleanOrUndefined" | "idref" | "idrefList" | "integer" | "node" | "nodeList" | "number" | "string" | "computedString" | "token" | "tokenList" | "domRelation" | "role" | "internalRole" | "valueUndefined";
  export const AXValueTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["boolean","tristate","booleanOrUndefined","idref","idrefList","integer","node","nodeList","number","string","computedString","token","tokenList","domRelation","role","internalRole","valueUndefined"]);
  export function parseAXValueType(value: unknown): AXValueType { return decodeProtocol<AXValueType>("Accessibility.AXValueType", AXValueTypeSchema, value); }
  export type AXValueSourceType = "attribute" | "implicit" | "style" | "contents" | "placeholder" | "relatedElement";
  export const AXValueSourceTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["attribute","implicit","style","contents","placeholder","relatedElement"]);
  export function parseAXValueSourceType(value: unknown): AXValueSourceType { return decodeProtocol<AXValueSourceType>("Accessibility.AXValueSourceType", AXValueSourceTypeSchema, value); }
  export type AXValueNativeSourceType = "description" | "figcaption" | "label" | "labelfor" | "labelwrapped" | "legend" | "rubyannotation" | "tablecaption" | "title" | "other";
  export const AXValueNativeSourceTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["description","figcaption","label","labelfor","labelwrapped","legend","rubyannotation","tablecaption","title","other"]);
  export function parseAXValueNativeSourceType(value: unknown): AXValueNativeSourceType { return decodeProtocol<AXValueNativeSourceType>("Accessibility.AXValueNativeSourceType", AXValueNativeSourceTypeSchema, value); }
  export type AXValueSource = { "type": Accessibility.AXValueSourceType; "value"?: Accessibility.AXValue; "attribute"?: string; "attributeValue"?: Accessibility.AXValue; "superseded"?: boolean; "nativeSource"?: Accessibility.AXValueNativeSourceType; "nativeSourceValue"?: Accessibility.AXValue; "invalid"?: boolean; "invalidReason"?: string };
  export const AXValueSourceSchema: S.ConstraintDecoder<unknown> = S.Struct({ "type": S.suspend(() => Accessibility.AXValueSourceTypeSchema), "value": S.optionalKey(S.suspend(() => Accessibility.AXValueSchema)), "attribute": S.optionalKey(S.String), "attributeValue": S.optionalKey(S.suspend(() => Accessibility.AXValueSchema)), "superseded": S.optionalKey(S.Boolean), "nativeSource": S.optionalKey(S.suspend(() => Accessibility.AXValueNativeSourceTypeSchema)), "nativeSourceValue": S.optionalKey(S.suspend(() => Accessibility.AXValueSchema)), "invalid": S.optionalKey(S.Boolean), "invalidReason": S.optionalKey(S.String) });
  export function parseAXValueSource(value: unknown): AXValueSource { return decodeProtocol<AXValueSource>("Accessibility.AXValueSource", AXValueSourceSchema, value); }
  export type AXRelatedNode = { "backendDOMNodeId": DOM.BackendNodeId; "idref"?: string; "text"?: string };
  export const AXRelatedNodeSchema: S.ConstraintDecoder<unknown> = S.Struct({ "backendDOMNodeId": S.suspend(() => DOM.BackendNodeIdSchema), "idref": S.optionalKey(S.String), "text": S.optionalKey(S.String) });
  export function parseAXRelatedNode(value: unknown): AXRelatedNode { return decodeProtocol<AXRelatedNode>("Accessibility.AXRelatedNode", AXRelatedNodeSchema, value); }
  export type AXProperty = { "name": Accessibility.AXPropertyName; "value": Accessibility.AXValue };
  export const AXPropertySchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.suspend(() => Accessibility.AXPropertyNameSchema), "value": S.suspend(() => Accessibility.AXValueSchema) });
  export function parseAXProperty(value: unknown): AXProperty { return decodeProtocol<AXProperty>("Accessibility.AXProperty", AXPropertySchema, value); }
  export type AXValue = { "type": Accessibility.AXValueType; "value"?: JSONValue; "relatedNodes"?: Array<Accessibility.AXRelatedNode>; "sources"?: Array<Accessibility.AXValueSource> };
  export const AXValueSchema: S.ConstraintDecoder<unknown> = S.Struct({ "type": S.suspend(() => Accessibility.AXValueTypeSchema), "value": S.optionalKey(S.MutableJson), "relatedNodes": S.optionalKey(S.Array(S.suspend(() => Accessibility.AXRelatedNodeSchema))), "sources": S.optionalKey(S.Array(S.suspend(() => Accessibility.AXValueSourceSchema))) });
  export function parseAXValue(value: unknown): AXValue { return decodeProtocol<AXValue>("Accessibility.AXValue", AXValueSchema, value); }
  export type AXPropertyName = "actions" | "busy" | "disabled" | "editable" | "focusable" | "focused" | "hidden" | "hiddenRoot" | "invalid" | "keyshortcuts" | "settable" | "roledescription" | "live" | "atomic" | "relevant" | "root" | "autocomplete" | "hasPopup" | "level" | "multiselectable" | "orientation" | "multiline" | "readonly" | "required" | "valuemin" | "valuemax" | "valuetext" | "checked" | "expanded" | "modal" | "pressed" | "selected" | "activedescendant" | "controls" | "describedby" | "details" | "errormessage" | "flowto" | "labelledby" | "owns" | "url" | "activeFullscreenElement" | "activeModalDialog" | "activeAriaModalDialog" | "ariaHiddenElement" | "ariaHiddenSubtree" | "emptyAlt" | "emptyText" | "inertElement" | "inertSubtree" | "labelContainer" | "labelFor" | "notRendered" | "notVisible" | "presentationalRole" | "probablyPresentational" | "inactiveCarouselTabContent" | "uninteresting";
  export const AXPropertyNameSchema: S.ConstraintDecoder<unknown> = S.Literals(["actions","busy","disabled","editable","focusable","focused","hidden","hiddenRoot","invalid","keyshortcuts","settable","roledescription","live","atomic","relevant","root","autocomplete","hasPopup","level","multiselectable","orientation","multiline","readonly","required","valuemin","valuemax","valuetext","checked","expanded","modal","pressed","selected","activedescendant","controls","describedby","details","errormessage","flowto","labelledby","owns","url","activeFullscreenElement","activeModalDialog","activeAriaModalDialog","ariaHiddenElement","ariaHiddenSubtree","emptyAlt","emptyText","inertElement","inertSubtree","labelContainer","labelFor","notRendered","notVisible","presentationalRole","probablyPresentational","inactiveCarouselTabContent","uninteresting"]);
  export function parseAXPropertyName(value: unknown): AXPropertyName { return decodeProtocol<AXPropertyName>("Accessibility.AXPropertyName", AXPropertyNameSchema, value); }
  export type AXNode = { "nodeId": Accessibility.AXNodeId; "ignored": boolean; "ignoredReasons"?: Array<Accessibility.AXProperty>; "role"?: Accessibility.AXValue; "chromeRole"?: Accessibility.AXValue; "name"?: Accessibility.AXValue; "description"?: Accessibility.AXValue; "value"?: Accessibility.AXValue; "properties"?: Array<Accessibility.AXProperty>; "parentId"?: Accessibility.AXNodeId; "childIds"?: Array<Accessibility.AXNodeId>; "backendDOMNodeId"?: DOM.BackendNodeId; "frameId"?: Page.FrameId };
  export const AXNodeSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodeId": S.suspend(() => Accessibility.AXNodeIdSchema), "ignored": S.Boolean, "ignoredReasons": S.optionalKey(S.Array(S.suspend(() => Accessibility.AXPropertySchema))), "role": S.optionalKey(S.suspend(() => Accessibility.AXValueSchema)), "chromeRole": S.optionalKey(S.suspend(() => Accessibility.AXValueSchema)), "name": S.optionalKey(S.suspend(() => Accessibility.AXValueSchema)), "description": S.optionalKey(S.suspend(() => Accessibility.AXValueSchema)), "value": S.optionalKey(S.suspend(() => Accessibility.AXValueSchema)), "properties": S.optionalKey(S.Array(S.suspend(() => Accessibility.AXPropertySchema))), "parentId": S.optionalKey(S.suspend(() => Accessibility.AXNodeIdSchema)), "childIds": S.optionalKey(S.Array(S.suspend(() => Accessibility.AXNodeIdSchema))), "backendDOMNodeId": S.optionalKey(S.suspend(() => DOM.BackendNodeIdSchema)), "frameId": S.optionalKey(S.suspend(() => Page.FrameIdSchema)) });
  export function parseAXNode(value: unknown): AXNode { return decodeProtocol<AXNode>("Accessibility.AXNode", AXNodeSchema, value); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("Accessibility.disable", params, DisableResultSchema); }
  export type EnableParams = {  };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("Accessibility.enable", params, EnableResultSchema); }
  export type GetPartialAXTreeParams = { "nodeId"?: DOM.NodeId; "backendNodeId"?: DOM.BackendNodeId; "objectId"?: Runtime.RemoteObjectId; "fetchRelatives"?: boolean };
  export type GetPartialAXTreeResult = { "nodes": Array<Accessibility.AXNode> };
  const GetPartialAXTreeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodes": S.Array(S.suspend(() => Accessibility.AXNodeSchema)) });
  export function getPartialAXTree(params: GetPartialAXTreeParams = {}): CdpCommand<GetPartialAXTreeResult> { return cdpCommand<GetPartialAXTreeResult>("Accessibility.getPartialAXTree", params, GetPartialAXTreeResultSchema); }
  export type GetFullAXTreeParams = { "depth"?: number; "frameId"?: Page.FrameId };
  export type GetFullAXTreeResult = { "nodes": Array<Accessibility.AXNode> };
  const GetFullAXTreeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodes": S.Array(S.suspend(() => Accessibility.AXNodeSchema)) });
  export function getFullAXTree(params: GetFullAXTreeParams = {}): CdpCommand<GetFullAXTreeResult> { return cdpCommand<GetFullAXTreeResult>("Accessibility.getFullAXTree", params, GetFullAXTreeResultSchema); }
  export type GetRootAXNodeParams = { "frameId"?: Page.FrameId };
  export type GetRootAXNodeResult = { "node": Accessibility.AXNode };
  const GetRootAXNodeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "node": S.suspend(() => Accessibility.AXNodeSchema) });
  export function getRootAXNode(params: GetRootAXNodeParams = {}): CdpCommand<GetRootAXNodeResult> { return cdpCommand<GetRootAXNodeResult>("Accessibility.getRootAXNode", params, GetRootAXNodeResultSchema); }
  export type GetAXNodeAndAncestorsParams = { "nodeId"?: DOM.NodeId; "backendNodeId"?: DOM.BackendNodeId; "objectId"?: Runtime.RemoteObjectId };
  export type GetAXNodeAndAncestorsResult = { "nodes": Array<Accessibility.AXNode> };
  const GetAXNodeAndAncestorsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodes": S.Array(S.suspend(() => Accessibility.AXNodeSchema)) });
  export function getAXNodeAndAncestors(params: GetAXNodeAndAncestorsParams = {}): CdpCommand<GetAXNodeAndAncestorsResult> { return cdpCommand<GetAXNodeAndAncestorsResult>("Accessibility.getAXNodeAndAncestors", params, GetAXNodeAndAncestorsResultSchema); }
  export type GetChildAXNodesParams = { "id": Accessibility.AXNodeId; "frameId"?: Page.FrameId };
  export type GetChildAXNodesResult = { "nodes": Array<Accessibility.AXNode> };
  const GetChildAXNodesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodes": S.Array(S.suspend(() => Accessibility.AXNodeSchema)) });
  export function getChildAXNodes(params: GetChildAXNodesParams): CdpCommand<GetChildAXNodesResult> { return cdpCommand<GetChildAXNodesResult>("Accessibility.getChildAXNodes", params, GetChildAXNodesResultSchema); }
  export type QueryAXTreeParams = { "nodeId"?: DOM.NodeId; "backendNodeId"?: DOM.BackendNodeId; "objectId"?: Runtime.RemoteObjectId; "accessibleName"?: string; "role"?: string };
  export type QueryAXTreeResult = { "nodes": Array<Accessibility.AXNode> };
  const QueryAXTreeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodes": S.Array(S.suspend(() => Accessibility.AXNodeSchema)) });
  export function queryAXTree(params: QueryAXTreeParams = {}): CdpCommand<QueryAXTreeResult> { return cdpCommand<QueryAXTreeResult>("Accessibility.queryAXTree", params, QueryAXTreeResultSchema); }
  export const events = {
    loadComplete: cdpEvent<{ "root": Accessibility.AXNode }>("Accessibility.loadComplete", S.Struct({ "root": S.suspend(() => Accessibility.AXNodeSchema) })),
    nodesUpdated: cdpEvent<{ "nodes": Array<Accessibility.AXNode> }>("Accessibility.nodesUpdated", S.Struct({ "nodes": S.Array(S.suspend(() => Accessibility.AXNodeSchema)) })),
  };
}
export namespace Animation {
  export type Animation = { "id": string; "name": string; "pausedState": boolean; "playState": string; "playbackRate": number; "startTime": number; "currentTime": number; "type": "CSSTransition" | "CSSAnimation" | "WebAnimation"; "source"?: Animation.AnimationEffect; "cssId"?: string; "viewOrScrollTimeline"?: Animation.ViewOrScrollTimeline };
  export const AnimationSchema: S.ConstraintDecoder<unknown> = S.Struct({ "id": S.String, "name": S.String, "pausedState": S.Boolean, "playState": S.String, "playbackRate": S.Finite, "startTime": S.Finite, "currentTime": S.Finite, "type": S.Literals(["CSSTransition","CSSAnimation","WebAnimation"]), "source": S.optionalKey(S.suspend(() => Animation.AnimationEffectSchema)), "cssId": S.optionalKey(S.String), "viewOrScrollTimeline": S.optionalKey(S.suspend(() => Animation.ViewOrScrollTimelineSchema)) });
  export function parseAnimation(value: unknown): Animation { return decodeProtocol<Animation>("Animation.Animation", AnimationSchema, value); }
  export type ViewOrScrollTimeline = { "sourceNodeId"?: DOM.BackendNodeId; "startOffset"?: number; "endOffset"?: number; "subjectNodeId"?: DOM.BackendNodeId; "axis": DOM.ScrollOrientation };
  export const ViewOrScrollTimelineSchema: S.ConstraintDecoder<unknown> = S.Struct({ "sourceNodeId": S.optionalKey(S.suspend(() => DOM.BackendNodeIdSchema)), "startOffset": S.optionalKey(S.Finite), "endOffset": S.optionalKey(S.Finite), "subjectNodeId": S.optionalKey(S.suspend(() => DOM.BackendNodeIdSchema)), "axis": S.suspend(() => DOM.ScrollOrientationSchema) });
  export function parseViewOrScrollTimeline(value: unknown): ViewOrScrollTimeline { return decodeProtocol<ViewOrScrollTimeline>("Animation.ViewOrScrollTimeline", ViewOrScrollTimelineSchema, value); }
  export type AnimationEffect = { "delay": number; "endDelay": number; "iterationStart": number; "iterations"?: number; "duration": number; "direction": string; "fill": string; "backendNodeId"?: DOM.BackendNodeId; "keyframesRule"?: Animation.KeyframesRule; "easing": string };
  export const AnimationEffectSchema: S.ConstraintDecoder<unknown> = S.Struct({ "delay": S.Finite, "endDelay": S.Finite, "iterationStart": S.Finite, "iterations": S.optionalKey(S.Finite), "duration": S.Finite, "direction": S.String, "fill": S.String, "backendNodeId": S.optionalKey(S.suspend(() => DOM.BackendNodeIdSchema)), "keyframesRule": S.optionalKey(S.suspend(() => Animation.KeyframesRuleSchema)), "easing": S.String });
  export function parseAnimationEffect(value: unknown): AnimationEffect { return decodeProtocol<AnimationEffect>("Animation.AnimationEffect", AnimationEffectSchema, value); }
  export type KeyframesRule = { "name"?: string; "keyframes": Array<Animation.KeyframeStyle> };
  export const KeyframesRuleSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.optionalKey(S.String), "keyframes": S.Array(S.suspend(() => Animation.KeyframeStyleSchema)) });
  export function parseKeyframesRule(value: unknown): KeyframesRule { return decodeProtocol<KeyframesRule>("Animation.KeyframesRule", KeyframesRuleSchema, value); }
  export type KeyframeStyle = { "offset": string; "easing": string };
  export const KeyframeStyleSchema: S.ConstraintDecoder<unknown> = S.Struct({ "offset": S.String, "easing": S.String });
  export function parseKeyframeStyle(value: unknown): KeyframeStyle { return decodeProtocol<KeyframeStyle>("Animation.KeyframeStyle", KeyframeStyleSchema, value); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("Animation.disable", params, DisableResultSchema); }
  export type EnableParams = {  };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("Animation.enable", params, EnableResultSchema); }
  export type GetCurrentTimeParams = { "id": string };
  export type GetCurrentTimeResult = { "currentTime": number };
  const GetCurrentTimeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "currentTime": S.Finite });
  export function getCurrentTime(params: GetCurrentTimeParams): CdpCommand<GetCurrentTimeResult> { return cdpCommand<GetCurrentTimeResult>("Animation.getCurrentTime", params, GetCurrentTimeResultSchema); }
  export type GetPlaybackRateParams = {  };
  export type GetPlaybackRateResult = { "playbackRate": number };
  const GetPlaybackRateResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "playbackRate": S.Finite });
  export function getPlaybackRate(params: GetPlaybackRateParams = {}): CdpCommand<GetPlaybackRateResult> { return cdpCommand<GetPlaybackRateResult>("Animation.getPlaybackRate", params, GetPlaybackRateResultSchema); }
  export type ReleaseAnimationsParams = { "animations": Array<string> };
  export type ReleaseAnimationsResult = {  };
  const ReleaseAnimationsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function releaseAnimations(params: ReleaseAnimationsParams): CdpCommand<ReleaseAnimationsResult> { return cdpCommand<ReleaseAnimationsResult>("Animation.releaseAnimations", params, ReleaseAnimationsResultSchema); }
  export type ResolveAnimationParams = { "animationId": string };
  export type ResolveAnimationResult = { "remoteObject": Runtime.RemoteObject };
  const ResolveAnimationResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "remoteObject": S.suspend(() => Runtime.RemoteObjectSchema) });
  export function resolveAnimation(params: ResolveAnimationParams): CdpCommand<ResolveAnimationResult> { return cdpCommand<ResolveAnimationResult>("Animation.resolveAnimation", params, ResolveAnimationResultSchema); }
  export type SeekAnimationsParams = { "animations": Array<string>; "currentTime": number };
  export type SeekAnimationsResult = {  };
  const SeekAnimationsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function seekAnimations(params: SeekAnimationsParams): CdpCommand<SeekAnimationsResult> { return cdpCommand<SeekAnimationsResult>("Animation.seekAnimations", params, SeekAnimationsResultSchema); }
  export type SetPausedParams = { "animations": Array<string>; "paused": boolean };
  export type SetPausedResult = {  };
  const SetPausedResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setPaused(params: SetPausedParams): CdpCommand<SetPausedResult> { return cdpCommand<SetPausedResult>("Animation.setPaused", params, SetPausedResultSchema); }
  export type SetPlaybackRateParams = { "playbackRate": number };
  export type SetPlaybackRateResult = {  };
  const SetPlaybackRateResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setPlaybackRate(params: SetPlaybackRateParams): CdpCommand<SetPlaybackRateResult> { return cdpCommand<SetPlaybackRateResult>("Animation.setPlaybackRate", params, SetPlaybackRateResultSchema); }
  export type SetTimingParams = { "animationId": string; "duration": number; "delay": number };
  export type SetTimingResult = {  };
  const SetTimingResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setTiming(params: SetTimingParams): CdpCommand<SetTimingResult> { return cdpCommand<SetTimingResult>("Animation.setTiming", params, SetTimingResultSchema); }
  export const events = {
    animationCanceled: cdpEvent<{ "id": string }>("Animation.animationCanceled", S.Struct({ "id": S.String })),
    animationCreated: cdpEvent<{ "id": string }>("Animation.animationCreated", S.Struct({ "id": S.String })),
    animationStarted: cdpEvent<{ "animation": Animation.Animation }>("Animation.animationStarted", S.Struct({ "animation": S.suspend(() => Animation.AnimationSchema) })),
    animationUpdated: cdpEvent<{ "animation": Animation.Animation }>("Animation.animationUpdated", S.Struct({ "animation": S.suspend(() => Animation.AnimationSchema) })),
  };
}
export namespace Audits {
  export type AffectedCookie = { "name": string; "path": string; "domain": string };
  export const AffectedCookieSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "path": S.String, "domain": S.String });
  export function parseAffectedCookie(value: unknown): AffectedCookie { return decodeProtocol<AffectedCookie>("Audits.AffectedCookie", AffectedCookieSchema, value); }
  export type AffectedRequest = { "requestId"?: Network.RequestId; "url": string };
  export const AffectedRequestSchema: S.ConstraintDecoder<unknown> = S.Struct({ "requestId": S.optionalKey(S.suspend(() => Network.RequestIdSchema)), "url": S.String });
  export function parseAffectedRequest(value: unknown): AffectedRequest { return decodeProtocol<AffectedRequest>("Audits.AffectedRequest", AffectedRequestSchema, value); }
  export type AffectedFrame = { "frameId": Page.FrameId };
  export const AffectedFrameSchema: S.ConstraintDecoder<unknown> = S.Struct({ "frameId": S.suspend(() => Page.FrameIdSchema) });
  export function parseAffectedFrame(value: unknown): AffectedFrame { return decodeProtocol<AffectedFrame>("Audits.AffectedFrame", AffectedFrameSchema, value); }
  export type CookieExclusionReason = "ExcludeSameSiteUnspecifiedTreatedAsLax" | "ExcludeSameSiteNoneInsecure" | "ExcludeSameSiteLax" | "ExcludeSameSiteStrict" | "ExcludeDomainNonASCII" | "ExcludeThirdPartyCookieBlockedInFirstPartySet" | "ExcludeThirdPartyPhaseout" | "ExcludePortMismatch" | "ExcludeSchemeMismatch";
  export const CookieExclusionReasonSchema: S.ConstraintDecoder<unknown> = S.Literals(["ExcludeSameSiteUnspecifiedTreatedAsLax","ExcludeSameSiteNoneInsecure","ExcludeSameSiteLax","ExcludeSameSiteStrict","ExcludeDomainNonASCII","ExcludeThirdPartyCookieBlockedInFirstPartySet","ExcludeThirdPartyPhaseout","ExcludePortMismatch","ExcludeSchemeMismatch"]);
  export function parseCookieExclusionReason(value: unknown): CookieExclusionReason { return decodeProtocol<CookieExclusionReason>("Audits.CookieExclusionReason", CookieExclusionReasonSchema, value); }
  export type CookieWarningReason = "WarnSameSiteUnspecifiedCrossSiteContext" | "WarnSameSiteNoneInsecure" | "WarnSameSiteUnspecifiedLaxAllowUnsafe" | "WarnSameSiteStrictLaxDowngradeStrict" | "WarnSameSiteStrictCrossDowngradeStrict" | "WarnSameSiteStrictCrossDowngradeLax" | "WarnSameSiteLaxCrossDowngradeStrict" | "WarnSameSiteLaxCrossDowngradeLax" | "WarnAttributeValueExceedsMaxSize" | "WarnDomainNonASCII" | "WarnThirdPartyPhaseout" | "WarnCrossSiteRedirectDowngradeChangesInclusion" | "WarnDeprecationTrialMetadata" | "WarnThirdPartyCookieHeuristic";
  export const CookieWarningReasonSchema: S.ConstraintDecoder<unknown> = S.Literals(["WarnSameSiteUnspecifiedCrossSiteContext","WarnSameSiteNoneInsecure","WarnSameSiteUnspecifiedLaxAllowUnsafe","WarnSameSiteStrictLaxDowngradeStrict","WarnSameSiteStrictCrossDowngradeStrict","WarnSameSiteStrictCrossDowngradeLax","WarnSameSiteLaxCrossDowngradeStrict","WarnSameSiteLaxCrossDowngradeLax","WarnAttributeValueExceedsMaxSize","WarnDomainNonASCII","WarnThirdPartyPhaseout","WarnCrossSiteRedirectDowngradeChangesInclusion","WarnDeprecationTrialMetadata","WarnThirdPartyCookieHeuristic"]);
  export function parseCookieWarningReason(value: unknown): CookieWarningReason { return decodeProtocol<CookieWarningReason>("Audits.CookieWarningReason", CookieWarningReasonSchema, value); }
  export type CookieOperation = "SetCookie" | "ReadCookie";
  export const CookieOperationSchema: S.ConstraintDecoder<unknown> = S.Literals(["SetCookie","ReadCookie"]);
  export function parseCookieOperation(value: unknown): CookieOperation { return decodeProtocol<CookieOperation>("Audits.CookieOperation", CookieOperationSchema, value); }
  export type InsightType = "GitHubResource" | "GracePeriod" | "Heuristics";
  export const InsightTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["GitHubResource","GracePeriod","Heuristics"]);
  export function parseInsightType(value: unknown): InsightType { return decodeProtocol<InsightType>("Audits.InsightType", InsightTypeSchema, value); }
  export type CookieIssueInsight = { "type": Audits.InsightType; "tableEntryUrl"?: string };
  export const CookieIssueInsightSchema: S.ConstraintDecoder<unknown> = S.Struct({ "type": S.suspend(() => Audits.InsightTypeSchema), "tableEntryUrl": S.optionalKey(S.String) });
  export function parseCookieIssueInsight(value: unknown): CookieIssueInsight { return decodeProtocol<CookieIssueInsight>("Audits.CookieIssueInsight", CookieIssueInsightSchema, value); }
  export type CookieIssueDetails = { "cookie"?: Audits.AffectedCookie; "rawCookieLine"?: string; "cookieWarningReasons": Array<Audits.CookieWarningReason>; "cookieExclusionReasons": Array<Audits.CookieExclusionReason>; "operation": Audits.CookieOperation; "siteForCookies"?: string; "cookieUrl"?: string; "request"?: Audits.AffectedRequest; "insight"?: Audits.CookieIssueInsight };
  export const CookieIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "cookie": S.optionalKey(S.suspend(() => Audits.AffectedCookieSchema)), "rawCookieLine": S.optionalKey(S.String), "cookieWarningReasons": S.Array(S.suspend(() => Audits.CookieWarningReasonSchema)), "cookieExclusionReasons": S.Array(S.suspend(() => Audits.CookieExclusionReasonSchema)), "operation": S.suspend(() => Audits.CookieOperationSchema), "siteForCookies": S.optionalKey(S.String), "cookieUrl": S.optionalKey(S.String), "request": S.optionalKey(S.suspend(() => Audits.AffectedRequestSchema)), "insight": S.optionalKey(S.suspend(() => Audits.CookieIssueInsightSchema)) });
  export function parseCookieIssueDetails(value: unknown): CookieIssueDetails { return decodeProtocol<CookieIssueDetails>("Audits.CookieIssueDetails", CookieIssueDetailsSchema, value); }
  export type MixedContentResolutionStatus = "MixedContentBlocked" | "MixedContentAutomaticallyUpgraded" | "MixedContentWarning";
  export const MixedContentResolutionStatusSchema: S.ConstraintDecoder<unknown> = S.Literals(["MixedContentBlocked","MixedContentAutomaticallyUpgraded","MixedContentWarning"]);
  export function parseMixedContentResolutionStatus(value: unknown): MixedContentResolutionStatus { return decodeProtocol<MixedContentResolutionStatus>("Audits.MixedContentResolutionStatus", MixedContentResolutionStatusSchema, value); }
  export type MixedContentResourceType = "AttributionSrc" | "Audio" | "Beacon" | "CSPReport" | "Download" | "EventSource" | "Favicon" | "Font" | "Form" | "Frame" | "Image" | "Import" | "JSON" | "Manifest" | "Ping" | "PluginData" | "PluginResource" | "Prefetch" | "Resource" | "Script" | "ServiceWorker" | "SharedWorker" | "SpeculationRules" | "Stylesheet" | "Track" | "Video" | "Worker" | "XMLHttpRequest" | "XSLT";
  export const MixedContentResourceTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["AttributionSrc","Audio","Beacon","CSPReport","Download","EventSource","Favicon","Font","Form","Frame","Image","Import","JSON","Manifest","Ping","PluginData","PluginResource","Prefetch","Resource","Script","ServiceWorker","SharedWorker","SpeculationRules","Stylesheet","Track","Video","Worker","XMLHttpRequest","XSLT"]);
  export function parseMixedContentResourceType(value: unknown): MixedContentResourceType { return decodeProtocol<MixedContentResourceType>("Audits.MixedContentResourceType", MixedContentResourceTypeSchema, value); }
  export type MixedContentIssueDetails = { "resourceType"?: Audits.MixedContentResourceType; "resolutionStatus": Audits.MixedContentResolutionStatus; "insecureURL": string; "mainResourceURL": string; "request"?: Audits.AffectedRequest; "frame"?: Audits.AffectedFrame };
  export const MixedContentIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "resourceType": S.optionalKey(S.suspend(() => Audits.MixedContentResourceTypeSchema)), "resolutionStatus": S.suspend(() => Audits.MixedContentResolutionStatusSchema), "insecureURL": S.String, "mainResourceURL": S.String, "request": S.optionalKey(S.suspend(() => Audits.AffectedRequestSchema)), "frame": S.optionalKey(S.suspend(() => Audits.AffectedFrameSchema)) });
  export function parseMixedContentIssueDetails(value: unknown): MixedContentIssueDetails { return decodeProtocol<MixedContentIssueDetails>("Audits.MixedContentIssueDetails", MixedContentIssueDetailsSchema, value); }
  export type BlockedByResponseReason = "CoepFrameResourceNeedsCoepHeader" | "CoopSandboxedIFrameCannotNavigateToCoopPage" | "CorpNotSameOrigin" | "CorpNotSameOriginAfterDefaultedToSameOriginByCoep" | "CorpNotSameOriginAfterDefaultedToSameOriginByDip" | "CorpNotSameOriginAfterDefaultedToSameOriginByCoepAndDip" | "CorpNotSameSite" | "SRIMessageSignatureMismatch";
  export const BlockedByResponseReasonSchema: S.ConstraintDecoder<unknown> = S.Literals(["CoepFrameResourceNeedsCoepHeader","CoopSandboxedIFrameCannotNavigateToCoopPage","CorpNotSameOrigin","CorpNotSameOriginAfterDefaultedToSameOriginByCoep","CorpNotSameOriginAfterDefaultedToSameOriginByDip","CorpNotSameOriginAfterDefaultedToSameOriginByCoepAndDip","CorpNotSameSite","SRIMessageSignatureMismatch"]);
  export function parseBlockedByResponseReason(value: unknown): BlockedByResponseReason { return decodeProtocol<BlockedByResponseReason>("Audits.BlockedByResponseReason", BlockedByResponseReasonSchema, value); }
  export type BlockedByResponseIssueDetails = { "request": Audits.AffectedRequest; "parentFrame"?: Audits.AffectedFrame; "blockedFrame"?: Audits.AffectedFrame; "reason": Audits.BlockedByResponseReason };
  export const BlockedByResponseIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "request": S.suspend(() => Audits.AffectedRequestSchema), "parentFrame": S.optionalKey(S.suspend(() => Audits.AffectedFrameSchema)), "blockedFrame": S.optionalKey(S.suspend(() => Audits.AffectedFrameSchema)), "reason": S.suspend(() => Audits.BlockedByResponseReasonSchema) });
  export function parseBlockedByResponseIssueDetails(value: unknown): BlockedByResponseIssueDetails { return decodeProtocol<BlockedByResponseIssueDetails>("Audits.BlockedByResponseIssueDetails", BlockedByResponseIssueDetailsSchema, value); }
  export type HeavyAdResolutionStatus = "HeavyAdBlocked" | "HeavyAdWarning";
  export const HeavyAdResolutionStatusSchema: S.ConstraintDecoder<unknown> = S.Literals(["HeavyAdBlocked","HeavyAdWarning"]);
  export function parseHeavyAdResolutionStatus(value: unknown): HeavyAdResolutionStatus { return decodeProtocol<HeavyAdResolutionStatus>("Audits.HeavyAdResolutionStatus", HeavyAdResolutionStatusSchema, value); }
  export type HeavyAdReason = "NetworkTotalLimit" | "CpuTotalLimit" | "CpuPeakLimit";
  export const HeavyAdReasonSchema: S.ConstraintDecoder<unknown> = S.Literals(["NetworkTotalLimit","CpuTotalLimit","CpuPeakLimit"]);
  export function parseHeavyAdReason(value: unknown): HeavyAdReason { return decodeProtocol<HeavyAdReason>("Audits.HeavyAdReason", HeavyAdReasonSchema, value); }
  export type HeavyAdIssueDetails = { "resolution": Audits.HeavyAdResolutionStatus; "reason": Audits.HeavyAdReason; "frame": Audits.AffectedFrame };
  export const HeavyAdIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "resolution": S.suspend(() => Audits.HeavyAdResolutionStatusSchema), "reason": S.suspend(() => Audits.HeavyAdReasonSchema), "frame": S.suspend(() => Audits.AffectedFrameSchema) });
  export function parseHeavyAdIssueDetails(value: unknown): HeavyAdIssueDetails { return decodeProtocol<HeavyAdIssueDetails>("Audits.HeavyAdIssueDetails", HeavyAdIssueDetailsSchema, value); }
  export type ContentSecurityPolicyViolationType = "kInlineViolation" | "kEvalViolation" | "kURLViolation" | "kSRIViolation" | "kTrustedTypesSinkViolation" | "kTrustedTypesPolicyViolation" | "kWasmEvalViolation";
  export const ContentSecurityPolicyViolationTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["kInlineViolation","kEvalViolation","kURLViolation","kSRIViolation","kTrustedTypesSinkViolation","kTrustedTypesPolicyViolation","kWasmEvalViolation"]);
  export function parseContentSecurityPolicyViolationType(value: unknown): ContentSecurityPolicyViolationType { return decodeProtocol<ContentSecurityPolicyViolationType>("Audits.ContentSecurityPolicyViolationType", ContentSecurityPolicyViolationTypeSchema, value); }
  export type SourceCodeLocation = { "scriptId"?: Runtime.ScriptId; "url": string; "lineNumber": number; "columnNumber": number };
  export const SourceCodeLocationSchema: S.ConstraintDecoder<unknown> = S.Struct({ "scriptId": S.optionalKey(S.suspend(() => Runtime.ScriptIdSchema)), "url": S.String, "lineNumber": S.Int, "columnNumber": S.Int });
  export function parseSourceCodeLocation(value: unknown): SourceCodeLocation { return decodeProtocol<SourceCodeLocation>("Audits.SourceCodeLocation", SourceCodeLocationSchema, value); }
  export type ContentSecurityPolicyIssueDetails = { "blockedURL"?: string; "violatedDirective": string; "isReportOnly": boolean; "contentSecurityPolicyViolationType": Audits.ContentSecurityPolicyViolationType; "frameAncestor"?: Audits.AffectedFrame; "sourceCodeLocation"?: Audits.SourceCodeLocation; "violatingNodeId"?: DOM.BackendNodeId };
  export const ContentSecurityPolicyIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "blockedURL": S.optionalKey(S.String), "violatedDirective": S.String, "isReportOnly": S.Boolean, "contentSecurityPolicyViolationType": S.suspend(() => Audits.ContentSecurityPolicyViolationTypeSchema), "frameAncestor": S.optionalKey(S.suspend(() => Audits.AffectedFrameSchema)), "sourceCodeLocation": S.optionalKey(S.suspend(() => Audits.SourceCodeLocationSchema)), "violatingNodeId": S.optionalKey(S.suspend(() => DOM.BackendNodeIdSchema)) });
  export function parseContentSecurityPolicyIssueDetails(value: unknown): ContentSecurityPolicyIssueDetails { return decodeProtocol<ContentSecurityPolicyIssueDetails>("Audits.ContentSecurityPolicyIssueDetails", ContentSecurityPolicyIssueDetailsSchema, value); }
  export type SharedArrayBufferIssueType = "TransferIssue" | "CreationIssue";
  export const SharedArrayBufferIssueTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["TransferIssue","CreationIssue"]);
  export function parseSharedArrayBufferIssueType(value: unknown): SharedArrayBufferIssueType { return decodeProtocol<SharedArrayBufferIssueType>("Audits.SharedArrayBufferIssueType", SharedArrayBufferIssueTypeSchema, value); }
  export type SharedArrayBufferIssueDetails = { "sourceCodeLocation": Audits.SourceCodeLocation; "isWarning": boolean; "type": Audits.SharedArrayBufferIssueType };
  export const SharedArrayBufferIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "sourceCodeLocation": S.suspend(() => Audits.SourceCodeLocationSchema), "isWarning": S.Boolean, "type": S.suspend(() => Audits.SharedArrayBufferIssueTypeSchema) });
  export function parseSharedArrayBufferIssueDetails(value: unknown): SharedArrayBufferIssueDetails { return decodeProtocol<SharedArrayBufferIssueDetails>("Audits.SharedArrayBufferIssueDetails", SharedArrayBufferIssueDetailsSchema, value); }
  export type LowTextContrastIssueDetails = { "violatingNodeId": DOM.BackendNodeId; "violatingNodeSelector": string; "contrastRatio": number; "thresholdAA": number; "thresholdAAA": number; "fontSize": string; "fontWeight": string };
  export const LowTextContrastIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "violatingNodeId": S.suspend(() => DOM.BackendNodeIdSchema), "violatingNodeSelector": S.String, "contrastRatio": S.Finite, "thresholdAA": S.Finite, "thresholdAAA": S.Finite, "fontSize": S.String, "fontWeight": S.String });
  export function parseLowTextContrastIssueDetails(value: unknown): LowTextContrastIssueDetails { return decodeProtocol<LowTextContrastIssueDetails>("Audits.LowTextContrastIssueDetails", LowTextContrastIssueDetailsSchema, value); }
  export type CorsIssueDetails = { "corsErrorStatus": Network.CorsErrorStatus; "isWarning": boolean; "request": Audits.AffectedRequest; "location"?: Audits.SourceCodeLocation; "initiatorOrigin"?: string; "resourceIPAddressSpace"?: Network.IPAddressSpace; "clientSecurityState"?: Network.ClientSecurityState };
  export const CorsIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "corsErrorStatus": S.suspend(() => Network.CorsErrorStatusSchema), "isWarning": S.Boolean, "request": S.suspend(() => Audits.AffectedRequestSchema), "location": S.optionalKey(S.suspend(() => Audits.SourceCodeLocationSchema)), "initiatorOrigin": S.optionalKey(S.String), "resourceIPAddressSpace": S.optionalKey(S.suspend(() => Network.IPAddressSpaceSchema)), "clientSecurityState": S.optionalKey(S.suspend(() => Network.ClientSecurityStateSchema)) });
  export function parseCorsIssueDetails(value: unknown): CorsIssueDetails { return decodeProtocol<CorsIssueDetails>("Audits.CorsIssueDetails", CorsIssueDetailsSchema, value); }
  export type AttributionReportingIssueType = "PermissionPolicyDisabled" | "UntrustworthyReportingOrigin" | "InsecureContext" | "InvalidHeader" | "InvalidRegisterTriggerHeader" | "SourceAndTriggerHeaders" | "SourceIgnored" | "TriggerIgnored" | "OsSourceIgnored" | "OsTriggerIgnored" | "InvalidRegisterOsSourceHeader" | "InvalidRegisterOsTriggerHeader" | "WebAndOsHeaders" | "NoWebOrOsSupport" | "NavigationRegistrationWithoutTransientUserActivation" | "InvalidInfoHeader" | "NoRegisterSourceHeader" | "NoRegisterTriggerHeader" | "NoRegisterOsSourceHeader" | "NoRegisterOsTriggerHeader" | "NavigationRegistrationUniqueScopeAlreadySet";
  export const AttributionReportingIssueTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["PermissionPolicyDisabled","UntrustworthyReportingOrigin","InsecureContext","InvalidHeader","InvalidRegisterTriggerHeader","SourceAndTriggerHeaders","SourceIgnored","TriggerIgnored","OsSourceIgnored","OsTriggerIgnored","InvalidRegisterOsSourceHeader","InvalidRegisterOsTriggerHeader","WebAndOsHeaders","NoWebOrOsSupport","NavigationRegistrationWithoutTransientUserActivation","InvalidInfoHeader","NoRegisterSourceHeader","NoRegisterTriggerHeader","NoRegisterOsSourceHeader","NoRegisterOsTriggerHeader","NavigationRegistrationUniqueScopeAlreadySet"]);
  export function parseAttributionReportingIssueType(value: unknown): AttributionReportingIssueType { return decodeProtocol<AttributionReportingIssueType>("Audits.AttributionReportingIssueType", AttributionReportingIssueTypeSchema, value); }
  export type SharedDictionaryError = "UseErrorCrossOriginNoCorsRequest" | "UseErrorDictionaryLoadFailure" | "UseErrorMatchingDictionaryNotUsed" | "UseErrorUnexpectedContentDictionaryHeader" | "WriteErrorCossOriginNoCorsRequest" | "WriteErrorDisallowedBySettings" | "WriteErrorExpiredResponse" | "WriteErrorFeatureDisabled" | "WriteErrorInsufficientResources" | "WriteErrorInvalidMatchField" | "WriteErrorInvalidStructuredHeader" | "WriteErrorInvalidTTLField" | "WriteErrorNavigationRequest" | "WriteErrorNoMatchField" | "WriteErrorNonIntegerTTLField" | "WriteErrorNonListMatchDestField" | "WriteErrorNonSecureContext" | "WriteErrorNonStringIdField" | "WriteErrorNonStringInMatchDestList" | "WriteErrorNonStringMatchField" | "WriteErrorNonTokenTypeField" | "WriteErrorRequestAborted" | "WriteErrorShuttingDown" | "WriteErrorTooLongIdField" | "WriteErrorUnsupportedType";
  export const SharedDictionaryErrorSchema: S.ConstraintDecoder<unknown> = S.Literals(["UseErrorCrossOriginNoCorsRequest","UseErrorDictionaryLoadFailure","UseErrorMatchingDictionaryNotUsed","UseErrorUnexpectedContentDictionaryHeader","WriteErrorCossOriginNoCorsRequest","WriteErrorDisallowedBySettings","WriteErrorExpiredResponse","WriteErrorFeatureDisabled","WriteErrorInsufficientResources","WriteErrorInvalidMatchField","WriteErrorInvalidStructuredHeader","WriteErrorInvalidTTLField","WriteErrorNavigationRequest","WriteErrorNoMatchField","WriteErrorNonIntegerTTLField","WriteErrorNonListMatchDestField","WriteErrorNonSecureContext","WriteErrorNonStringIdField","WriteErrorNonStringInMatchDestList","WriteErrorNonStringMatchField","WriteErrorNonTokenTypeField","WriteErrorRequestAborted","WriteErrorShuttingDown","WriteErrorTooLongIdField","WriteErrorUnsupportedType"]);
  export function parseSharedDictionaryError(value: unknown): SharedDictionaryError { return decodeProtocol<SharedDictionaryError>("Audits.SharedDictionaryError", SharedDictionaryErrorSchema, value); }
  export type SRIMessageSignatureError = "MissingSignatureHeader" | "MissingSignatureInputHeader" | "InvalidSignatureHeader" | "InvalidSignatureInputHeader" | "SignatureHeaderValueIsNotByteSequence" | "SignatureHeaderValueIsParameterized" | "SignatureHeaderValueIsIncorrectLength" | "SignatureInputHeaderMissingLabel" | "SignatureInputHeaderValueNotInnerList" | "SignatureInputHeaderValueMissingComponents" | "SignatureInputHeaderInvalidComponentType" | "SignatureInputHeaderInvalidComponentName" | "SignatureInputHeaderInvalidHeaderComponentParameter" | "SignatureInputHeaderInvalidDerivedComponentParameter" | "SignatureInputHeaderKeyIdLength" | "SignatureInputHeaderInvalidParameter" | "SignatureInputHeaderMissingRequiredParameters" | "ValidationFailedSignatureExpired" | "ValidationFailedInvalidLength" | "ValidationFailedSignatureMismatch" | "ValidationFailedIntegrityMismatch";
  export const SRIMessageSignatureErrorSchema: S.ConstraintDecoder<unknown> = S.Literals(["MissingSignatureHeader","MissingSignatureInputHeader","InvalidSignatureHeader","InvalidSignatureInputHeader","SignatureHeaderValueIsNotByteSequence","SignatureHeaderValueIsParameterized","SignatureHeaderValueIsIncorrectLength","SignatureInputHeaderMissingLabel","SignatureInputHeaderValueNotInnerList","SignatureInputHeaderValueMissingComponents","SignatureInputHeaderInvalidComponentType","SignatureInputHeaderInvalidComponentName","SignatureInputHeaderInvalidHeaderComponentParameter","SignatureInputHeaderInvalidDerivedComponentParameter","SignatureInputHeaderKeyIdLength","SignatureInputHeaderInvalidParameter","SignatureInputHeaderMissingRequiredParameters","ValidationFailedSignatureExpired","ValidationFailedInvalidLength","ValidationFailedSignatureMismatch","ValidationFailedIntegrityMismatch"]);
  export function parseSRIMessageSignatureError(value: unknown): SRIMessageSignatureError { return decodeProtocol<SRIMessageSignatureError>("Audits.SRIMessageSignatureError", SRIMessageSignatureErrorSchema, value); }
  export type UnencodedDigestError = "MalformedDictionary" | "UnknownAlgorithm" | "IncorrectDigestType" | "IncorrectDigestLength";
  export const UnencodedDigestErrorSchema: S.ConstraintDecoder<unknown> = S.Literals(["MalformedDictionary","UnknownAlgorithm","IncorrectDigestType","IncorrectDigestLength"]);
  export function parseUnencodedDigestError(value: unknown): UnencodedDigestError { return decodeProtocol<UnencodedDigestError>("Audits.UnencodedDigestError", UnencodedDigestErrorSchema, value); }
  export type AttributionReportingIssueDetails = { "violationType": Audits.AttributionReportingIssueType; "request"?: Audits.AffectedRequest; "violatingNodeId"?: DOM.BackendNodeId; "invalidParameter"?: string };
  export const AttributionReportingIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "violationType": S.suspend(() => Audits.AttributionReportingIssueTypeSchema), "request": S.optionalKey(S.suspend(() => Audits.AffectedRequestSchema)), "violatingNodeId": S.optionalKey(S.suspend(() => DOM.BackendNodeIdSchema)), "invalidParameter": S.optionalKey(S.String) });
  export function parseAttributionReportingIssueDetails(value: unknown): AttributionReportingIssueDetails { return decodeProtocol<AttributionReportingIssueDetails>("Audits.AttributionReportingIssueDetails", AttributionReportingIssueDetailsSchema, value); }
  export type QuirksModeIssueDetails = { "isLimitedQuirksMode": boolean; "documentNodeId": DOM.BackendNodeId; "url": string; "frameId": Page.FrameId; "loaderId": Network.LoaderId };
  export const QuirksModeIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "isLimitedQuirksMode": S.Boolean, "documentNodeId": S.suspend(() => DOM.BackendNodeIdSchema), "url": S.String, "frameId": S.suspend(() => Page.FrameIdSchema), "loaderId": S.suspend(() => Network.LoaderIdSchema) });
  export function parseQuirksModeIssueDetails(value: unknown): QuirksModeIssueDetails { return decodeProtocol<QuirksModeIssueDetails>("Audits.QuirksModeIssueDetails", QuirksModeIssueDetailsSchema, value); }
  export type NavigatorUserAgentIssueDetails = { "url": string; "location"?: Audits.SourceCodeLocation };
  export const NavigatorUserAgentIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "url": S.String, "location": S.optionalKey(S.suspend(() => Audits.SourceCodeLocationSchema)) });
  export function parseNavigatorUserAgentIssueDetails(value: unknown): NavigatorUserAgentIssueDetails { return decodeProtocol<NavigatorUserAgentIssueDetails>("Audits.NavigatorUserAgentIssueDetails", NavigatorUserAgentIssueDetailsSchema, value); }
  export type SharedDictionaryIssueDetails = { "sharedDictionaryError": Audits.SharedDictionaryError; "request": Audits.AffectedRequest };
  export const SharedDictionaryIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "sharedDictionaryError": S.suspend(() => Audits.SharedDictionaryErrorSchema), "request": S.suspend(() => Audits.AffectedRequestSchema) });
  export function parseSharedDictionaryIssueDetails(value: unknown): SharedDictionaryIssueDetails { return decodeProtocol<SharedDictionaryIssueDetails>("Audits.SharedDictionaryIssueDetails", SharedDictionaryIssueDetailsSchema, value); }
  export type SRIMessageSignatureIssueDetails = { "error": Audits.SRIMessageSignatureError; "signatureBase": string; "integrityAssertions": Array<string>; "request": Audits.AffectedRequest };
  export const SRIMessageSignatureIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "error": S.suspend(() => Audits.SRIMessageSignatureErrorSchema), "signatureBase": S.String, "integrityAssertions": S.Array(S.String), "request": S.suspend(() => Audits.AffectedRequestSchema) });
  export function parseSRIMessageSignatureIssueDetails(value: unknown): SRIMessageSignatureIssueDetails { return decodeProtocol<SRIMessageSignatureIssueDetails>("Audits.SRIMessageSignatureIssueDetails", SRIMessageSignatureIssueDetailsSchema, value); }
  export type UnencodedDigestIssueDetails = { "error": Audits.UnencodedDigestError; "request": Audits.AffectedRequest };
  export const UnencodedDigestIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "error": S.suspend(() => Audits.UnencodedDigestErrorSchema), "request": S.suspend(() => Audits.AffectedRequestSchema) });
  export function parseUnencodedDigestIssueDetails(value: unknown): UnencodedDigestIssueDetails { return decodeProtocol<UnencodedDigestIssueDetails>("Audits.UnencodedDigestIssueDetails", UnencodedDigestIssueDetailsSchema, value); }
  export type GenericIssueErrorType = "FormLabelForNameError" | "FormDuplicateIdForInputError" | "FormInputWithNoLabelError" | "FormAutocompleteAttributeEmptyError" | "FormEmptyIdAndNameAttributesForInputError" | "FormAriaLabelledByToNonExistingIdError" | "FormInputAssignedAutocompleteValueToIdOrNameAttributeError" | "FormLabelHasNeitherForNorNestedInputError" | "FormLabelForMatchesNonExistingIdError" | "FormInputHasWrongButWellIntendedAutocompleteValueError" | "ResponseWasBlockedByORB" | "NavigationEntryMarkedSkippable" | "AutofillAndManualTextPolicyControlledFeaturesInfo" | "AutofillPolicyControlledFeatureInfo" | "ManualTextPolicyControlledFeatureInfo";
  export const GenericIssueErrorTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["FormLabelForNameError","FormDuplicateIdForInputError","FormInputWithNoLabelError","FormAutocompleteAttributeEmptyError","FormEmptyIdAndNameAttributesForInputError","FormAriaLabelledByToNonExistingIdError","FormInputAssignedAutocompleteValueToIdOrNameAttributeError","FormLabelHasNeitherForNorNestedInputError","FormLabelForMatchesNonExistingIdError","FormInputHasWrongButWellIntendedAutocompleteValueError","ResponseWasBlockedByORB","NavigationEntryMarkedSkippable","AutofillAndManualTextPolicyControlledFeaturesInfo","AutofillPolicyControlledFeatureInfo","ManualTextPolicyControlledFeatureInfo"]);
  export function parseGenericIssueErrorType(value: unknown): GenericIssueErrorType { return decodeProtocol<GenericIssueErrorType>("Audits.GenericIssueErrorType", GenericIssueErrorTypeSchema, value); }
  export type GenericIssueDetails = { "errorType": Audits.GenericIssueErrorType; "frameId"?: Page.FrameId; "violatingNodeId"?: DOM.BackendNodeId; "violatingNodeAttribute"?: string; "request"?: Audits.AffectedRequest };
  export const GenericIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "errorType": S.suspend(() => Audits.GenericIssueErrorTypeSchema), "frameId": S.optionalKey(S.suspend(() => Page.FrameIdSchema)), "violatingNodeId": S.optionalKey(S.suspend(() => DOM.BackendNodeIdSchema)), "violatingNodeAttribute": S.optionalKey(S.String), "request": S.optionalKey(S.suspend(() => Audits.AffectedRequestSchema)) });
  export function parseGenericIssueDetails(value: unknown): GenericIssueDetails { return decodeProtocol<GenericIssueDetails>("Audits.GenericIssueDetails", GenericIssueDetailsSchema, value); }
  export type DeprecationIssueDetails = { "affectedFrame"?: Audits.AffectedFrame; "sourceCodeLocation": Audits.SourceCodeLocation; "type": string };
  export const DeprecationIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "affectedFrame": S.optionalKey(S.suspend(() => Audits.AffectedFrameSchema)), "sourceCodeLocation": S.suspend(() => Audits.SourceCodeLocationSchema), "type": S.String });
  export function parseDeprecationIssueDetails(value: unknown): DeprecationIssueDetails { return decodeProtocol<DeprecationIssueDetails>("Audits.DeprecationIssueDetails", DeprecationIssueDetailsSchema, value); }
  export type BounceTrackingIssueDetails = { "trackingSites": Array<string> };
  export const BounceTrackingIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "trackingSites": S.Array(S.String) });
  export function parseBounceTrackingIssueDetails(value: unknown): BounceTrackingIssueDetails { return decodeProtocol<BounceTrackingIssueDetails>("Audits.BounceTrackingIssueDetails", BounceTrackingIssueDetailsSchema, value); }
  export type CookieDeprecationMetadataIssueDetails = { "allowedSites": Array<string>; "optOutPercentage": number; "isOptOutTopLevel": boolean; "operation": Audits.CookieOperation };
  export const CookieDeprecationMetadataIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "allowedSites": S.Array(S.String), "optOutPercentage": S.Finite, "isOptOutTopLevel": S.Boolean, "operation": S.suspend(() => Audits.CookieOperationSchema) });
  export function parseCookieDeprecationMetadataIssueDetails(value: unknown): CookieDeprecationMetadataIssueDetails { return decodeProtocol<CookieDeprecationMetadataIssueDetails>("Audits.CookieDeprecationMetadataIssueDetails", CookieDeprecationMetadataIssueDetailsSchema, value); }
  export type ClientHintIssueReason = "MetaTagAllowListInvalidOrigin" | "MetaTagModifiedHTML";
  export const ClientHintIssueReasonSchema: S.ConstraintDecoder<unknown> = S.Literals(["MetaTagAllowListInvalidOrigin","MetaTagModifiedHTML"]);
  export function parseClientHintIssueReason(value: unknown): ClientHintIssueReason { return decodeProtocol<ClientHintIssueReason>("Audits.ClientHintIssueReason", ClientHintIssueReasonSchema, value); }
  export type FederatedAuthRequestIssueDetails = { "federatedAuthRequestIssueReason": Audits.FederatedAuthRequestIssueReason };
  export const FederatedAuthRequestIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "federatedAuthRequestIssueReason": S.suspend(() => Audits.FederatedAuthRequestIssueReasonSchema) });
  export function parseFederatedAuthRequestIssueDetails(value: unknown): FederatedAuthRequestIssueDetails { return decodeProtocol<FederatedAuthRequestIssueDetails>("Audits.FederatedAuthRequestIssueDetails", FederatedAuthRequestIssueDetailsSchema, value); }
  export type FederatedAuthRequestIssueReason = "ShouldEmbargo" | "TooManyRequests" | "WellKnownHttpNotFound" | "WellKnownNoResponse" | "WellKnownInvalidResponse" | "WellKnownListEmpty" | "WellKnownInvalidContentType" | "ConfigNotInWellKnown" | "WellKnownTooBig" | "ConfigHttpNotFound" | "ConfigNoResponse" | "ConfigInvalidResponse" | "ConfigInvalidContentType" | "ClientMetadataHttpNotFound" | "ClientMetadataNoResponse" | "ClientMetadataInvalidResponse" | "ClientMetadataInvalidContentType" | "IdpNotPotentiallyTrustworthy" | "DisabledInSettings" | "DisabledInFlags" | "ErrorFetchingSignin" | "InvalidSigninResponse" | "AccountsHttpNotFound" | "AccountsNoResponse" | "AccountsInvalidResponse" | "AccountsListEmpty" | "AccountsInvalidContentType" | "IdTokenHttpNotFound" | "IdTokenNoResponse" | "IdTokenInvalidResponse" | "IdTokenIdpErrorResponse" | "IdTokenCrossSiteIdpErrorResponse" | "IdTokenInvalidRequest" | "IdTokenInvalidContentType" | "ErrorIdToken" | "Canceled" | "RpPageNotVisible" | "SilentMediationFailure" | "ThirdPartyCookiesBlocked" | "NotSignedInWithIdp" | "MissingTransientUserActivation" | "ReplacedByActiveMode" | "InvalidFieldsSpecified" | "RelyingPartyOriginIsOpaque" | "TypeNotMatching" | "UiDismissedNoEmbargo" | "CorsError" | "SuppressedBySegmentationPlatform";
  export const FederatedAuthRequestIssueReasonSchema: S.ConstraintDecoder<unknown> = S.Literals(["ShouldEmbargo","TooManyRequests","WellKnownHttpNotFound","WellKnownNoResponse","WellKnownInvalidResponse","WellKnownListEmpty","WellKnownInvalidContentType","ConfigNotInWellKnown","WellKnownTooBig","ConfigHttpNotFound","ConfigNoResponse","ConfigInvalidResponse","ConfigInvalidContentType","ClientMetadataHttpNotFound","ClientMetadataNoResponse","ClientMetadataInvalidResponse","ClientMetadataInvalidContentType","IdpNotPotentiallyTrustworthy","DisabledInSettings","DisabledInFlags","ErrorFetchingSignin","InvalidSigninResponse","AccountsHttpNotFound","AccountsNoResponse","AccountsInvalidResponse","AccountsListEmpty","AccountsInvalidContentType","IdTokenHttpNotFound","IdTokenNoResponse","IdTokenInvalidResponse","IdTokenIdpErrorResponse","IdTokenCrossSiteIdpErrorResponse","IdTokenInvalidRequest","IdTokenInvalidContentType","ErrorIdToken","Canceled","RpPageNotVisible","SilentMediationFailure","ThirdPartyCookiesBlocked","NotSignedInWithIdp","MissingTransientUserActivation","ReplacedByActiveMode","InvalidFieldsSpecified","RelyingPartyOriginIsOpaque","TypeNotMatching","UiDismissedNoEmbargo","CorsError","SuppressedBySegmentationPlatform"]);
  export function parseFederatedAuthRequestIssueReason(value: unknown): FederatedAuthRequestIssueReason { return decodeProtocol<FederatedAuthRequestIssueReason>("Audits.FederatedAuthRequestIssueReason", FederatedAuthRequestIssueReasonSchema, value); }
  export type FederatedAuthUserInfoRequestIssueDetails = { "federatedAuthUserInfoRequestIssueReason": Audits.FederatedAuthUserInfoRequestIssueReason };
  export const FederatedAuthUserInfoRequestIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "federatedAuthUserInfoRequestIssueReason": S.suspend(() => Audits.FederatedAuthUserInfoRequestIssueReasonSchema) });
  export function parseFederatedAuthUserInfoRequestIssueDetails(value: unknown): FederatedAuthUserInfoRequestIssueDetails { return decodeProtocol<FederatedAuthUserInfoRequestIssueDetails>("Audits.FederatedAuthUserInfoRequestIssueDetails", FederatedAuthUserInfoRequestIssueDetailsSchema, value); }
  export type FederatedAuthUserInfoRequestIssueReason = "NotSameOrigin" | "NotIframe" | "NotPotentiallyTrustworthy" | "NoApiPermission" | "NotSignedInWithIdp" | "NoAccountSharingPermission" | "InvalidConfigOrWellKnown" | "InvalidAccountsResponse" | "NoReturningUserFromFetchedAccounts";
  export const FederatedAuthUserInfoRequestIssueReasonSchema: S.ConstraintDecoder<unknown> = S.Literals(["NotSameOrigin","NotIframe","NotPotentiallyTrustworthy","NoApiPermission","NotSignedInWithIdp","NoAccountSharingPermission","InvalidConfigOrWellKnown","InvalidAccountsResponse","NoReturningUserFromFetchedAccounts"]);
  export function parseFederatedAuthUserInfoRequestIssueReason(value: unknown): FederatedAuthUserInfoRequestIssueReason { return decodeProtocol<FederatedAuthUserInfoRequestIssueReason>("Audits.FederatedAuthUserInfoRequestIssueReason", FederatedAuthUserInfoRequestIssueReasonSchema, value); }
  export type ClientHintIssueDetails = { "sourceCodeLocation": Audits.SourceCodeLocation; "clientHintIssueReason": Audits.ClientHintIssueReason };
  export const ClientHintIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "sourceCodeLocation": S.suspend(() => Audits.SourceCodeLocationSchema), "clientHintIssueReason": S.suspend(() => Audits.ClientHintIssueReasonSchema) });
  export function parseClientHintIssueDetails(value: unknown): ClientHintIssueDetails { return decodeProtocol<ClientHintIssueDetails>("Audits.ClientHintIssueDetails", ClientHintIssueDetailsSchema, value); }
  export type FailedRequestInfo = { "url": string; "failureMessage": string; "requestId"?: Network.RequestId };
  export const FailedRequestInfoSchema: S.ConstraintDecoder<unknown> = S.Struct({ "url": S.String, "failureMessage": S.String, "requestId": S.optionalKey(S.suspend(() => Network.RequestIdSchema)) });
  export function parseFailedRequestInfo(value: unknown): FailedRequestInfo { return decodeProtocol<FailedRequestInfo>("Audits.FailedRequestInfo", FailedRequestInfoSchema, value); }
  export type PartitioningBlobURLInfo = "BlockedCrossPartitionFetching" | "EnforceNoopenerForNavigation";
  export const PartitioningBlobURLInfoSchema: S.ConstraintDecoder<unknown> = S.Literals(["BlockedCrossPartitionFetching","EnforceNoopenerForNavigation"]);
  export function parsePartitioningBlobURLInfo(value: unknown): PartitioningBlobURLInfo { return decodeProtocol<PartitioningBlobURLInfo>("Audits.PartitioningBlobURLInfo", PartitioningBlobURLInfoSchema, value); }
  export type PartitioningBlobURLIssueDetails = { "url": string; "partitioningBlobURLInfo": Audits.PartitioningBlobURLInfo };
  export const PartitioningBlobURLIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "url": S.String, "partitioningBlobURLInfo": S.suspend(() => Audits.PartitioningBlobURLInfoSchema) });
  export function parsePartitioningBlobURLIssueDetails(value: unknown): PartitioningBlobURLIssueDetails { return decodeProtocol<PartitioningBlobURLIssueDetails>("Audits.PartitioningBlobURLIssueDetails", PartitioningBlobURLIssueDetailsSchema, value); }
  export type ElementAccessibilityIssueReason = "DisallowedSelectChild" | "DisallowedOptGroupChild" | "NonPhrasingContentOptionChild" | "InteractiveContentOptionChild" | "InteractiveContentLegendChild" | "InteractiveContentSummaryDescendant";
  export const ElementAccessibilityIssueReasonSchema: S.ConstraintDecoder<unknown> = S.Literals(["DisallowedSelectChild","DisallowedOptGroupChild","NonPhrasingContentOptionChild","InteractiveContentOptionChild","InteractiveContentLegendChild","InteractiveContentSummaryDescendant"]);
  export function parseElementAccessibilityIssueReason(value: unknown): ElementAccessibilityIssueReason { return decodeProtocol<ElementAccessibilityIssueReason>("Audits.ElementAccessibilityIssueReason", ElementAccessibilityIssueReasonSchema, value); }
  export type ElementAccessibilityIssueDetails = { "nodeId": DOM.BackendNodeId; "elementAccessibilityIssueReason": Audits.ElementAccessibilityIssueReason; "hasDisallowedAttributes": boolean };
  export const ElementAccessibilityIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodeId": S.suspend(() => DOM.BackendNodeIdSchema), "elementAccessibilityIssueReason": S.suspend(() => Audits.ElementAccessibilityIssueReasonSchema), "hasDisallowedAttributes": S.Boolean });
  export function parseElementAccessibilityIssueDetails(value: unknown): ElementAccessibilityIssueDetails { return decodeProtocol<ElementAccessibilityIssueDetails>("Audits.ElementAccessibilityIssueDetails", ElementAccessibilityIssueDetailsSchema, value); }
  export type StyleSheetLoadingIssueReason = "LateImportRule" | "RequestFailed";
  export const StyleSheetLoadingIssueReasonSchema: S.ConstraintDecoder<unknown> = S.Literals(["LateImportRule","RequestFailed"]);
  export function parseStyleSheetLoadingIssueReason(value: unknown): StyleSheetLoadingIssueReason { return decodeProtocol<StyleSheetLoadingIssueReason>("Audits.StyleSheetLoadingIssueReason", StyleSheetLoadingIssueReasonSchema, value); }
  export type StylesheetLoadingIssueDetails = { "sourceCodeLocation": Audits.SourceCodeLocation; "styleSheetLoadingIssueReason": Audits.StyleSheetLoadingIssueReason; "failedRequestInfo"?: Audits.FailedRequestInfo };
  export const StylesheetLoadingIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "sourceCodeLocation": S.suspend(() => Audits.SourceCodeLocationSchema), "styleSheetLoadingIssueReason": S.suspend(() => Audits.StyleSheetLoadingIssueReasonSchema), "failedRequestInfo": S.optionalKey(S.suspend(() => Audits.FailedRequestInfoSchema)) });
  export function parseStylesheetLoadingIssueDetails(value: unknown): StylesheetLoadingIssueDetails { return decodeProtocol<StylesheetLoadingIssueDetails>("Audits.StylesheetLoadingIssueDetails", StylesheetLoadingIssueDetailsSchema, value); }
  export type PropertyRuleIssueReason = "InvalidSyntax" | "InvalidInitialValue" | "InvalidInherits" | "InvalidName";
  export const PropertyRuleIssueReasonSchema: S.ConstraintDecoder<unknown> = S.Literals(["InvalidSyntax","InvalidInitialValue","InvalidInherits","InvalidName"]);
  export function parsePropertyRuleIssueReason(value: unknown): PropertyRuleIssueReason { return decodeProtocol<PropertyRuleIssueReason>("Audits.PropertyRuleIssueReason", PropertyRuleIssueReasonSchema, value); }
  export type PropertyRuleIssueDetails = { "sourceCodeLocation": Audits.SourceCodeLocation; "propertyRuleIssueReason": Audits.PropertyRuleIssueReason; "propertyValue"?: string };
  export const PropertyRuleIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "sourceCodeLocation": S.suspend(() => Audits.SourceCodeLocationSchema), "propertyRuleIssueReason": S.suspend(() => Audits.PropertyRuleIssueReasonSchema), "propertyValue": S.optionalKey(S.String) });
  export function parsePropertyRuleIssueDetails(value: unknown): PropertyRuleIssueDetails { return decodeProtocol<PropertyRuleIssueDetails>("Audits.PropertyRuleIssueDetails", PropertyRuleIssueDetailsSchema, value); }
  export type UserReidentificationIssueType = "BlockedFrameNavigation" | "BlockedSubresource" | "NoisedCanvasReadback";
  export const UserReidentificationIssueTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["BlockedFrameNavigation","BlockedSubresource","NoisedCanvasReadback"]);
  export function parseUserReidentificationIssueType(value: unknown): UserReidentificationIssueType { return decodeProtocol<UserReidentificationIssueType>("Audits.UserReidentificationIssueType", UserReidentificationIssueTypeSchema, value); }
  export type UserReidentificationIssueDetails = { "type": Audits.UserReidentificationIssueType; "request"?: Audits.AffectedRequest; "sourceCodeLocation"?: Audits.SourceCodeLocation };
  export const UserReidentificationIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "type": S.suspend(() => Audits.UserReidentificationIssueTypeSchema), "request": S.optionalKey(S.suspend(() => Audits.AffectedRequestSchema)), "sourceCodeLocation": S.optionalKey(S.suspend(() => Audits.SourceCodeLocationSchema)) });
  export function parseUserReidentificationIssueDetails(value: unknown): UserReidentificationIssueDetails { return decodeProtocol<UserReidentificationIssueDetails>("Audits.UserReidentificationIssueDetails", UserReidentificationIssueDetailsSchema, value); }
  export type PermissionElementIssueType = "InvalidType" | "FencedFrameDisallowed" | "CspFrameAncestorsMissing" | "PermissionsPolicyBlocked" | "PaddingRightUnsupported" | "PaddingBottomUnsupported" | "InsetBoxShadowUnsupported" | "RequestInProgress" | "UntrustedEvent" | "RegistrationFailed" | "TypeNotSupported" | "InvalidTypeActivation" | "SecurityChecksFailed" | "ActivationDisabled" | "GeolocationDeprecated" | "InvalidDisplayStyle" | "NonOpaqueColor" | "LowContrast" | "FontSizeTooSmall" | "FontSizeTooLarge" | "InvalidSizeValue";
  export const PermissionElementIssueTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["InvalidType","FencedFrameDisallowed","CspFrameAncestorsMissing","PermissionsPolicyBlocked","PaddingRightUnsupported","PaddingBottomUnsupported","InsetBoxShadowUnsupported","RequestInProgress","UntrustedEvent","RegistrationFailed","TypeNotSupported","InvalidTypeActivation","SecurityChecksFailed","ActivationDisabled","GeolocationDeprecated","InvalidDisplayStyle","NonOpaqueColor","LowContrast","FontSizeTooSmall","FontSizeTooLarge","InvalidSizeValue"]);
  export function parsePermissionElementIssueType(value: unknown): PermissionElementIssueType { return decodeProtocol<PermissionElementIssueType>("Audits.PermissionElementIssueType", PermissionElementIssueTypeSchema, value); }
  export type PermissionElementIssueDetails = { "issueType": Audits.PermissionElementIssueType; "type"?: string; "nodeId"?: DOM.BackendNodeId; "isWarning"?: boolean; "permissionName"?: string; "occluderNodeInfo"?: string; "occluderParentNodeInfo"?: string; "disableReason"?: string };
  export const PermissionElementIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "issueType": S.suspend(() => Audits.PermissionElementIssueTypeSchema), "type": S.optionalKey(S.String), "nodeId": S.optionalKey(S.suspend(() => DOM.BackendNodeIdSchema)), "isWarning": S.optionalKey(S.Boolean), "permissionName": S.optionalKey(S.String), "occluderNodeInfo": S.optionalKey(S.String), "occluderParentNodeInfo": S.optionalKey(S.String), "disableReason": S.optionalKey(S.String) });
  export function parsePermissionElementIssueDetails(value: unknown): PermissionElementIssueDetails { return decodeProtocol<PermissionElementIssueDetails>("Audits.PermissionElementIssueDetails", PermissionElementIssueDetailsSchema, value); }
  export type InspectorIssueCode = "CookieIssue" | "MixedContentIssue" | "BlockedByResponseIssue" | "HeavyAdIssue" | "ContentSecurityPolicyIssue" | "SharedArrayBufferIssue" | "LowTextContrastIssue" | "CorsIssue" | "AttributionReportingIssue" | "QuirksModeIssue" | "PartitioningBlobURLIssue" | "NavigatorUserAgentIssue" | "GenericIssue" | "DeprecationIssue" | "ClientHintIssue" | "FederatedAuthRequestIssue" | "BounceTrackingIssue" | "CookieDeprecationMetadataIssue" | "StylesheetLoadingIssue" | "FederatedAuthUserInfoRequestIssue" | "PropertyRuleIssue" | "SharedDictionaryIssue" | "ElementAccessibilityIssue" | "SRIMessageSignatureIssue" | "UnencodedDigestIssue" | "UserReidentificationIssue" | "PermissionElementIssue";
  export const InspectorIssueCodeSchema: S.ConstraintDecoder<unknown> = S.Literals(["CookieIssue","MixedContentIssue","BlockedByResponseIssue","HeavyAdIssue","ContentSecurityPolicyIssue","SharedArrayBufferIssue","LowTextContrastIssue","CorsIssue","AttributionReportingIssue","QuirksModeIssue","PartitioningBlobURLIssue","NavigatorUserAgentIssue","GenericIssue","DeprecationIssue","ClientHintIssue","FederatedAuthRequestIssue","BounceTrackingIssue","CookieDeprecationMetadataIssue","StylesheetLoadingIssue","FederatedAuthUserInfoRequestIssue","PropertyRuleIssue","SharedDictionaryIssue","ElementAccessibilityIssue","SRIMessageSignatureIssue","UnencodedDigestIssue","UserReidentificationIssue","PermissionElementIssue"]);
  export function parseInspectorIssueCode(value: unknown): InspectorIssueCode { return decodeProtocol<InspectorIssueCode>("Audits.InspectorIssueCode", InspectorIssueCodeSchema, value); }
  export type InspectorIssueDetails = { "cookieIssueDetails"?: Audits.CookieIssueDetails; "mixedContentIssueDetails"?: Audits.MixedContentIssueDetails; "blockedByResponseIssueDetails"?: Audits.BlockedByResponseIssueDetails; "heavyAdIssueDetails"?: Audits.HeavyAdIssueDetails; "contentSecurityPolicyIssueDetails"?: Audits.ContentSecurityPolicyIssueDetails; "sharedArrayBufferIssueDetails"?: Audits.SharedArrayBufferIssueDetails; "lowTextContrastIssueDetails"?: Audits.LowTextContrastIssueDetails; "corsIssueDetails"?: Audits.CorsIssueDetails; "attributionReportingIssueDetails"?: Audits.AttributionReportingIssueDetails; "quirksModeIssueDetails"?: Audits.QuirksModeIssueDetails; "partitioningBlobURLIssueDetails"?: Audits.PartitioningBlobURLIssueDetails; "navigatorUserAgentIssueDetails"?: Audits.NavigatorUserAgentIssueDetails; "genericIssueDetails"?: Audits.GenericIssueDetails; "deprecationIssueDetails"?: Audits.DeprecationIssueDetails; "clientHintIssueDetails"?: Audits.ClientHintIssueDetails; "federatedAuthRequestIssueDetails"?: Audits.FederatedAuthRequestIssueDetails; "bounceTrackingIssueDetails"?: Audits.BounceTrackingIssueDetails; "cookieDeprecationMetadataIssueDetails"?: Audits.CookieDeprecationMetadataIssueDetails; "stylesheetLoadingIssueDetails"?: Audits.StylesheetLoadingIssueDetails; "propertyRuleIssueDetails"?: Audits.PropertyRuleIssueDetails; "federatedAuthUserInfoRequestIssueDetails"?: Audits.FederatedAuthUserInfoRequestIssueDetails; "sharedDictionaryIssueDetails"?: Audits.SharedDictionaryIssueDetails; "elementAccessibilityIssueDetails"?: Audits.ElementAccessibilityIssueDetails; "sriMessageSignatureIssueDetails"?: Audits.SRIMessageSignatureIssueDetails; "unencodedDigestIssueDetails"?: Audits.UnencodedDigestIssueDetails; "userReidentificationIssueDetails"?: Audits.UserReidentificationIssueDetails; "permissionElementIssueDetails"?: Audits.PermissionElementIssueDetails };
  export const InspectorIssueDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "cookieIssueDetails": S.optionalKey(S.suspend(() => Audits.CookieIssueDetailsSchema)), "mixedContentIssueDetails": S.optionalKey(S.suspend(() => Audits.MixedContentIssueDetailsSchema)), "blockedByResponseIssueDetails": S.optionalKey(S.suspend(() => Audits.BlockedByResponseIssueDetailsSchema)), "heavyAdIssueDetails": S.optionalKey(S.suspend(() => Audits.HeavyAdIssueDetailsSchema)), "contentSecurityPolicyIssueDetails": S.optionalKey(S.suspend(() => Audits.ContentSecurityPolicyIssueDetailsSchema)), "sharedArrayBufferIssueDetails": S.optionalKey(S.suspend(() => Audits.SharedArrayBufferIssueDetailsSchema)), "lowTextContrastIssueDetails": S.optionalKey(S.suspend(() => Audits.LowTextContrastIssueDetailsSchema)), "corsIssueDetails": S.optionalKey(S.suspend(() => Audits.CorsIssueDetailsSchema)), "attributionReportingIssueDetails": S.optionalKey(S.suspend(() => Audits.AttributionReportingIssueDetailsSchema)), "quirksModeIssueDetails": S.optionalKey(S.suspend(() => Audits.QuirksModeIssueDetailsSchema)), "partitioningBlobURLIssueDetails": S.optionalKey(S.suspend(() => Audits.PartitioningBlobURLIssueDetailsSchema)), "navigatorUserAgentIssueDetails": S.optionalKey(S.suspend(() => Audits.NavigatorUserAgentIssueDetailsSchema)), "genericIssueDetails": S.optionalKey(S.suspend(() => Audits.GenericIssueDetailsSchema)), "deprecationIssueDetails": S.optionalKey(S.suspend(() => Audits.DeprecationIssueDetailsSchema)), "clientHintIssueDetails": S.optionalKey(S.suspend(() => Audits.ClientHintIssueDetailsSchema)), "federatedAuthRequestIssueDetails": S.optionalKey(S.suspend(() => Audits.FederatedAuthRequestIssueDetailsSchema)), "bounceTrackingIssueDetails": S.optionalKey(S.suspend(() => Audits.BounceTrackingIssueDetailsSchema)), "cookieDeprecationMetadataIssueDetails": S.optionalKey(S.suspend(() => Audits.CookieDeprecationMetadataIssueDetailsSchema)), "stylesheetLoadingIssueDetails": S.optionalKey(S.suspend(() => Audits.StylesheetLoadingIssueDetailsSchema)), "propertyRuleIssueDetails": S.optionalKey(S.suspend(() => Audits.PropertyRuleIssueDetailsSchema)), "federatedAuthUserInfoRequestIssueDetails": S.optionalKey(S.suspend(() => Audits.FederatedAuthUserInfoRequestIssueDetailsSchema)), "sharedDictionaryIssueDetails": S.optionalKey(S.suspend(() => Audits.SharedDictionaryIssueDetailsSchema)), "elementAccessibilityIssueDetails": S.optionalKey(S.suspend(() => Audits.ElementAccessibilityIssueDetailsSchema)), "sriMessageSignatureIssueDetails": S.optionalKey(S.suspend(() => Audits.SRIMessageSignatureIssueDetailsSchema)), "unencodedDigestIssueDetails": S.optionalKey(S.suspend(() => Audits.UnencodedDigestIssueDetailsSchema)), "userReidentificationIssueDetails": S.optionalKey(S.suspend(() => Audits.UserReidentificationIssueDetailsSchema)), "permissionElementIssueDetails": S.optionalKey(S.suspend(() => Audits.PermissionElementIssueDetailsSchema)) });
  export function parseInspectorIssueDetails(value: unknown): InspectorIssueDetails { return decodeProtocol<InspectorIssueDetails>("Audits.InspectorIssueDetails", InspectorIssueDetailsSchema, value); }
  export type IssueId = string;
  export const IssueIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseIssueId(value: unknown): IssueId { return decodeProtocol<IssueId>("Audits.IssueId", IssueIdSchema, value); }
  export type InspectorIssue = { "code": Audits.InspectorIssueCode; "details": Audits.InspectorIssueDetails; "issueId"?: Audits.IssueId };
  export const InspectorIssueSchema: S.ConstraintDecoder<unknown> = S.Struct({ "code": S.suspend(() => Audits.InspectorIssueCodeSchema), "details": S.suspend(() => Audits.InspectorIssueDetailsSchema), "issueId": S.optionalKey(S.suspend(() => Audits.IssueIdSchema)) });
  export function parseInspectorIssue(value: unknown): InspectorIssue { return decodeProtocol<InspectorIssue>("Audits.InspectorIssue", InspectorIssueSchema, value); }
  export type GetEncodedResponseParams = { "requestId": Network.RequestId; "encoding": "webp" | "jpeg" | "png"; "quality"?: number; "sizeOnly"?: boolean };
  export type GetEncodedResponseResult = { "body"?: string; "originalSize": number; "encodedSize": number };
  const GetEncodedResponseResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "body": S.optionalKey(S.String), "originalSize": S.Int, "encodedSize": S.Int });
  export function getEncodedResponse(params: GetEncodedResponseParams): CdpCommand<GetEncodedResponseResult> { return cdpCommand<GetEncodedResponseResult>("Audits.getEncodedResponse", params, GetEncodedResponseResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("Audits.disable", params, DisableResultSchema); }
  export type EnableParams = {  };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("Audits.enable", params, EnableResultSchema); }
  export type CheckContrastParams = { "reportAAA"?: boolean };
  export type CheckContrastResult = {  };
  const CheckContrastResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function checkContrast(params: CheckContrastParams = {}): CdpCommand<CheckContrastResult> { return cdpCommand<CheckContrastResult>("Audits.checkContrast", params, CheckContrastResultSchema); }
  export type CheckFormsIssuesParams = {  };
  export type CheckFormsIssuesResult = { "formIssues": Array<Audits.GenericIssueDetails> };
  const CheckFormsIssuesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "formIssues": S.Array(S.suspend(() => Audits.GenericIssueDetailsSchema)) });
  export function checkFormsIssues(params: CheckFormsIssuesParams = {}): CdpCommand<CheckFormsIssuesResult> { return cdpCommand<CheckFormsIssuesResult>("Audits.checkFormsIssues", params, CheckFormsIssuesResultSchema); }
  export const events = {
    issueAdded: cdpEvent<{ "issue": Audits.InspectorIssue }>("Audits.issueAdded", S.Struct({ "issue": S.suspend(() => Audits.InspectorIssueSchema) })),
  };
}
export namespace Autofill {
  export type CreditCard = { "number": string; "name": string; "expiryMonth": string; "expiryYear": string; "cvc": string };
  export const CreditCardSchema: S.ConstraintDecoder<unknown> = S.Struct({ "number": S.String, "name": S.String, "expiryMonth": S.String, "expiryYear": S.String, "cvc": S.String });
  export function parseCreditCard(value: unknown): CreditCard { return decodeProtocol<CreditCard>("Autofill.CreditCard", CreditCardSchema, value); }
  export type AddressField = { "name": string; "value": string };
  export const AddressFieldSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "value": S.String });
  export function parseAddressField(value: unknown): AddressField { return decodeProtocol<AddressField>("Autofill.AddressField", AddressFieldSchema, value); }
  export type AddressFields = { "fields": Array<Autofill.AddressField> };
  export const AddressFieldsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "fields": S.Array(S.suspend(() => Autofill.AddressFieldSchema)) });
  export function parseAddressFields(value: unknown): AddressFields { return decodeProtocol<AddressFields>("Autofill.AddressFields", AddressFieldsSchema, value); }
  export type Address = { "fields": Array<Autofill.AddressField> };
  export const AddressSchema: S.ConstraintDecoder<unknown> = S.Struct({ "fields": S.Array(S.suspend(() => Autofill.AddressFieldSchema)) });
  export function parseAddress(value: unknown): Address { return decodeProtocol<Address>("Autofill.Address", AddressSchema, value); }
  export type AddressUI = { "addressFields": Array<Autofill.AddressFields> };
  export const AddressUISchema: S.ConstraintDecoder<unknown> = S.Struct({ "addressFields": S.Array(S.suspend(() => Autofill.AddressFieldsSchema)) });
  export function parseAddressUI(value: unknown): AddressUI { return decodeProtocol<AddressUI>("Autofill.AddressUI", AddressUISchema, value); }
  export type FillingStrategy = "autocompleteAttribute" | "autofillInferred";
  export const FillingStrategySchema: S.ConstraintDecoder<unknown> = S.Literals(["autocompleteAttribute","autofillInferred"]);
  export function parseFillingStrategy(value: unknown): FillingStrategy { return decodeProtocol<FillingStrategy>("Autofill.FillingStrategy", FillingStrategySchema, value); }
  export type FilledField = { "htmlType": string; "id": string; "name": string; "value": string; "autofillType": string; "fillingStrategy": Autofill.FillingStrategy; "frameId": Page.FrameId; "fieldId": DOM.BackendNodeId };
  export const FilledFieldSchema: S.ConstraintDecoder<unknown> = S.Struct({ "htmlType": S.String, "id": S.String, "name": S.String, "value": S.String, "autofillType": S.String, "fillingStrategy": S.suspend(() => Autofill.FillingStrategySchema), "frameId": S.suspend(() => Page.FrameIdSchema), "fieldId": S.suspend(() => DOM.BackendNodeIdSchema) });
  export function parseFilledField(value: unknown): FilledField { return decodeProtocol<FilledField>("Autofill.FilledField", FilledFieldSchema, value); }
  export type TriggerParams = { "fieldId": DOM.BackendNodeId; "frameId"?: Page.FrameId; "card"?: Autofill.CreditCard; "address"?: Autofill.Address };
  export type TriggerResult = {  };
  const TriggerResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function trigger(params: TriggerParams): CdpCommand<TriggerResult> { return cdpCommand<TriggerResult>("Autofill.trigger", params, TriggerResultSchema); }
  export type SetAddressesParams = { "addresses": Array<Autofill.Address> };
  export type SetAddressesResult = {  };
  const SetAddressesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setAddresses(params: SetAddressesParams): CdpCommand<SetAddressesResult> { return cdpCommand<SetAddressesResult>("Autofill.setAddresses", params, SetAddressesResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("Autofill.disable", params, DisableResultSchema); }
  export type EnableParams = {  };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("Autofill.enable", params, EnableResultSchema); }
  export const events = {
    addressFormFilled: cdpEvent<{ "filledFields": Array<Autofill.FilledField>; "addressUi": Autofill.AddressUI }>("Autofill.addressFormFilled", S.Struct({ "filledFields": S.Array(S.suspend(() => Autofill.FilledFieldSchema)), "addressUi": S.suspend(() => Autofill.AddressUISchema) })),
  };
}
export namespace BackgroundService {
  export type ServiceName = "backgroundFetch" | "backgroundSync" | "pushMessaging" | "notifications" | "paymentHandler" | "periodicBackgroundSync";
  export const ServiceNameSchema: S.ConstraintDecoder<unknown> = S.Literals(["backgroundFetch","backgroundSync","pushMessaging","notifications","paymentHandler","periodicBackgroundSync"]);
  export function parseServiceName(value: unknown): ServiceName { return decodeProtocol<ServiceName>("BackgroundService.ServiceName", ServiceNameSchema, value); }
  export type EventMetadata = { "key": string; "value": string };
  export const EventMetadataSchema: S.ConstraintDecoder<unknown> = S.Struct({ "key": S.String, "value": S.String });
  export function parseEventMetadata(value: unknown): EventMetadata { return decodeProtocol<EventMetadata>("BackgroundService.EventMetadata", EventMetadataSchema, value); }
  export type BackgroundServiceEvent = { "timestamp": Network.TimeSinceEpoch; "origin": string; "serviceWorkerRegistrationId": ServiceWorker.RegistrationID; "service": BackgroundService.ServiceName; "eventName": string; "instanceId": string; "eventMetadata": Array<BackgroundService.EventMetadata>; "storageKey": string };
  export const BackgroundServiceEventSchema: S.ConstraintDecoder<unknown> = S.Struct({ "timestamp": S.suspend(() => Network.TimeSinceEpochSchema), "origin": S.String, "serviceWorkerRegistrationId": S.suspend(() => ServiceWorker.RegistrationIDSchema), "service": S.suspend(() => BackgroundService.ServiceNameSchema), "eventName": S.String, "instanceId": S.String, "eventMetadata": S.Array(S.suspend(() => BackgroundService.EventMetadataSchema)), "storageKey": S.String });
  export function parseBackgroundServiceEvent(value: unknown): BackgroundServiceEvent { return decodeProtocol<BackgroundServiceEvent>("BackgroundService.BackgroundServiceEvent", BackgroundServiceEventSchema, value); }
  export type StartObservingParams = { "service": BackgroundService.ServiceName };
  export type StartObservingResult = {  };
  const StartObservingResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function startObserving(params: StartObservingParams): CdpCommand<StartObservingResult> { return cdpCommand<StartObservingResult>("BackgroundService.startObserving", params, StartObservingResultSchema); }
  export type StopObservingParams = { "service": BackgroundService.ServiceName };
  export type StopObservingResult = {  };
  const StopObservingResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function stopObserving(params: StopObservingParams): CdpCommand<StopObservingResult> { return cdpCommand<StopObservingResult>("BackgroundService.stopObserving", params, StopObservingResultSchema); }
  export type SetRecordingParams = { "shouldRecord": boolean; "service": BackgroundService.ServiceName };
  export type SetRecordingResult = {  };
  const SetRecordingResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setRecording(params: SetRecordingParams): CdpCommand<SetRecordingResult> { return cdpCommand<SetRecordingResult>("BackgroundService.setRecording", params, SetRecordingResultSchema); }
  export type ClearEventsParams = { "service": BackgroundService.ServiceName };
  export type ClearEventsResult = {  };
  const ClearEventsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function clearEvents(params: ClearEventsParams): CdpCommand<ClearEventsResult> { return cdpCommand<ClearEventsResult>("BackgroundService.clearEvents", params, ClearEventsResultSchema); }
  export const events = {
    recordingStateChanged: cdpEvent<{ "isRecording": boolean; "service": BackgroundService.ServiceName }>("BackgroundService.recordingStateChanged", S.Struct({ "isRecording": S.Boolean, "service": S.suspend(() => BackgroundService.ServiceNameSchema) })),
    backgroundServiceEventReceived: cdpEvent<{ "backgroundServiceEvent": BackgroundService.BackgroundServiceEvent }>("BackgroundService.backgroundServiceEventReceived", S.Struct({ "backgroundServiceEvent": S.suspend(() => BackgroundService.BackgroundServiceEventSchema) })),
  };
}
export namespace BluetoothEmulation {
  export type CentralState = "absent" | "powered-off" | "powered-on";
  export const CentralStateSchema: S.ConstraintDecoder<unknown> = S.Literals(["absent","powered-off","powered-on"]);
  export function parseCentralState(value: unknown): CentralState { return decodeProtocol<CentralState>("BluetoothEmulation.CentralState", CentralStateSchema, value); }
  export type GATTOperationType = "connection" | "discovery";
  export const GATTOperationTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["connection","discovery"]);
  export function parseGATTOperationType(value: unknown): GATTOperationType { return decodeProtocol<GATTOperationType>("BluetoothEmulation.GATTOperationType", GATTOperationTypeSchema, value); }
  export type CharacteristicWriteType = "write-default-deprecated" | "write-with-response" | "write-without-response";
  export const CharacteristicWriteTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["write-default-deprecated","write-with-response","write-without-response"]);
  export function parseCharacteristicWriteType(value: unknown): CharacteristicWriteType { return decodeProtocol<CharacteristicWriteType>("BluetoothEmulation.CharacteristicWriteType", CharacteristicWriteTypeSchema, value); }
  export type CharacteristicOperationType = "read" | "write" | "subscribe-to-notifications" | "unsubscribe-from-notifications";
  export const CharacteristicOperationTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["read","write","subscribe-to-notifications","unsubscribe-from-notifications"]);
  export function parseCharacteristicOperationType(value: unknown): CharacteristicOperationType { return decodeProtocol<CharacteristicOperationType>("BluetoothEmulation.CharacteristicOperationType", CharacteristicOperationTypeSchema, value); }
  export type DescriptorOperationType = "read" | "write";
  export const DescriptorOperationTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["read","write"]);
  export function parseDescriptorOperationType(value: unknown): DescriptorOperationType { return decodeProtocol<DescriptorOperationType>("BluetoothEmulation.DescriptorOperationType", DescriptorOperationTypeSchema, value); }
  export type ManufacturerData = { "key": number; "data": string };
  export const ManufacturerDataSchema: S.ConstraintDecoder<unknown> = S.Struct({ "key": S.Int, "data": S.String });
  export function parseManufacturerData(value: unknown): ManufacturerData { return decodeProtocol<ManufacturerData>("BluetoothEmulation.ManufacturerData", ManufacturerDataSchema, value); }
  export type ScanRecord = { "name"?: string; "uuids"?: Array<string>; "appearance"?: number; "txPower"?: number; "manufacturerData"?: Array<BluetoothEmulation.ManufacturerData> };
  export const ScanRecordSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.optionalKey(S.String), "uuids": S.optionalKey(S.Array(S.String)), "appearance": S.optionalKey(S.Int), "txPower": S.optionalKey(S.Int), "manufacturerData": S.optionalKey(S.Array(S.suspend(() => BluetoothEmulation.ManufacturerDataSchema))) });
  export function parseScanRecord(value: unknown): ScanRecord { return decodeProtocol<ScanRecord>("BluetoothEmulation.ScanRecord", ScanRecordSchema, value); }
  export type ScanEntry = { "deviceAddress": string; "rssi": number; "scanRecord": BluetoothEmulation.ScanRecord };
  export const ScanEntrySchema: S.ConstraintDecoder<unknown> = S.Struct({ "deviceAddress": S.String, "rssi": S.Int, "scanRecord": S.suspend(() => BluetoothEmulation.ScanRecordSchema) });
  export function parseScanEntry(value: unknown): ScanEntry { return decodeProtocol<ScanEntry>("BluetoothEmulation.ScanEntry", ScanEntrySchema, value); }
  export type CharacteristicProperties = { "broadcast"?: boolean; "read"?: boolean; "writeWithoutResponse"?: boolean; "write"?: boolean; "notify"?: boolean; "indicate"?: boolean; "authenticatedSignedWrites"?: boolean; "extendedProperties"?: boolean };
  export const CharacteristicPropertiesSchema: S.ConstraintDecoder<unknown> = S.Struct({ "broadcast": S.optionalKey(S.Boolean), "read": S.optionalKey(S.Boolean), "writeWithoutResponse": S.optionalKey(S.Boolean), "write": S.optionalKey(S.Boolean), "notify": S.optionalKey(S.Boolean), "indicate": S.optionalKey(S.Boolean), "authenticatedSignedWrites": S.optionalKey(S.Boolean), "extendedProperties": S.optionalKey(S.Boolean) });
  export function parseCharacteristicProperties(value: unknown): CharacteristicProperties { return decodeProtocol<CharacteristicProperties>("BluetoothEmulation.CharacteristicProperties", CharacteristicPropertiesSchema, value); }
  export type EnableParams = { "state": BluetoothEmulation.CentralState; "leSupported": boolean };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("BluetoothEmulation.enable", params, EnableResultSchema); }
  export type SetSimulatedCentralStateParams = { "state": BluetoothEmulation.CentralState };
  export type SetSimulatedCentralStateResult = {  };
  const SetSimulatedCentralStateResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setSimulatedCentralState(params: SetSimulatedCentralStateParams): CdpCommand<SetSimulatedCentralStateResult> { return cdpCommand<SetSimulatedCentralStateResult>("BluetoothEmulation.setSimulatedCentralState", params, SetSimulatedCentralStateResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("BluetoothEmulation.disable", params, DisableResultSchema); }
  export type SimulatePreconnectedPeripheralParams = { "address": string; "name": string; "manufacturerData": Array<BluetoothEmulation.ManufacturerData>; "knownServiceUuids": Array<string> };
  export type SimulatePreconnectedPeripheralResult = {  };
  const SimulatePreconnectedPeripheralResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function simulatePreconnectedPeripheral(params: SimulatePreconnectedPeripheralParams): CdpCommand<SimulatePreconnectedPeripheralResult> { return cdpCommand<SimulatePreconnectedPeripheralResult>("BluetoothEmulation.simulatePreconnectedPeripheral", params, SimulatePreconnectedPeripheralResultSchema); }
  export type SimulateAdvertisementParams = { "entry": BluetoothEmulation.ScanEntry };
  export type SimulateAdvertisementResult = {  };
  const SimulateAdvertisementResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function simulateAdvertisement(params: SimulateAdvertisementParams): CdpCommand<SimulateAdvertisementResult> { return cdpCommand<SimulateAdvertisementResult>("BluetoothEmulation.simulateAdvertisement", params, SimulateAdvertisementResultSchema); }
  export type SimulateGATTOperationResponseParams = { "address": string; "type": BluetoothEmulation.GATTOperationType; "code": number };
  export type SimulateGATTOperationResponseResult = {  };
  const SimulateGATTOperationResponseResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function simulateGATTOperationResponse(params: SimulateGATTOperationResponseParams): CdpCommand<SimulateGATTOperationResponseResult> { return cdpCommand<SimulateGATTOperationResponseResult>("BluetoothEmulation.simulateGATTOperationResponse", params, SimulateGATTOperationResponseResultSchema); }
  export type SimulateCharacteristicOperationResponseParams = { "characteristicId": string; "type": BluetoothEmulation.CharacteristicOperationType; "code": number; "data"?: string };
  export type SimulateCharacteristicOperationResponseResult = {  };
  const SimulateCharacteristicOperationResponseResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function simulateCharacteristicOperationResponse(params: SimulateCharacteristicOperationResponseParams): CdpCommand<SimulateCharacteristicOperationResponseResult> { return cdpCommand<SimulateCharacteristicOperationResponseResult>("BluetoothEmulation.simulateCharacteristicOperationResponse", params, SimulateCharacteristicOperationResponseResultSchema); }
  export type SimulateDescriptorOperationResponseParams = { "descriptorId": string; "type": BluetoothEmulation.DescriptorOperationType; "code": number; "data"?: string };
  export type SimulateDescriptorOperationResponseResult = {  };
  const SimulateDescriptorOperationResponseResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function simulateDescriptorOperationResponse(params: SimulateDescriptorOperationResponseParams): CdpCommand<SimulateDescriptorOperationResponseResult> { return cdpCommand<SimulateDescriptorOperationResponseResult>("BluetoothEmulation.simulateDescriptorOperationResponse", params, SimulateDescriptorOperationResponseResultSchema); }
  export type AddServiceParams = { "address": string; "serviceUuid": string };
  export type AddServiceResult = { "serviceId": string };
  const AddServiceResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "serviceId": S.String });
  export function addService(params: AddServiceParams): CdpCommand<AddServiceResult> { return cdpCommand<AddServiceResult>("BluetoothEmulation.addService", params, AddServiceResultSchema); }
  export type RemoveServiceParams = { "serviceId": string };
  export type RemoveServiceResult = {  };
  const RemoveServiceResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function removeService(params: RemoveServiceParams): CdpCommand<RemoveServiceResult> { return cdpCommand<RemoveServiceResult>("BluetoothEmulation.removeService", params, RemoveServiceResultSchema); }
  export type AddCharacteristicParams = { "serviceId": string; "characteristicUuid": string; "properties": BluetoothEmulation.CharacteristicProperties };
  export type AddCharacteristicResult = { "characteristicId": string };
  const AddCharacteristicResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "characteristicId": S.String });
  export function addCharacteristic(params: AddCharacteristicParams): CdpCommand<AddCharacteristicResult> { return cdpCommand<AddCharacteristicResult>("BluetoothEmulation.addCharacteristic", params, AddCharacteristicResultSchema); }
  export type RemoveCharacteristicParams = { "characteristicId": string };
  export type RemoveCharacteristicResult = {  };
  const RemoveCharacteristicResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function removeCharacteristic(params: RemoveCharacteristicParams): CdpCommand<RemoveCharacteristicResult> { return cdpCommand<RemoveCharacteristicResult>("BluetoothEmulation.removeCharacteristic", params, RemoveCharacteristicResultSchema); }
  export type AddDescriptorParams = { "characteristicId": string; "descriptorUuid": string };
  export type AddDescriptorResult = { "descriptorId": string };
  const AddDescriptorResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "descriptorId": S.String });
  export function addDescriptor(params: AddDescriptorParams): CdpCommand<AddDescriptorResult> { return cdpCommand<AddDescriptorResult>("BluetoothEmulation.addDescriptor", params, AddDescriptorResultSchema); }
  export type RemoveDescriptorParams = { "descriptorId": string };
  export type RemoveDescriptorResult = {  };
  const RemoveDescriptorResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function removeDescriptor(params: RemoveDescriptorParams): CdpCommand<RemoveDescriptorResult> { return cdpCommand<RemoveDescriptorResult>("BluetoothEmulation.removeDescriptor", params, RemoveDescriptorResultSchema); }
  export type SimulateGATTDisconnectionParams = { "address": string };
  export type SimulateGATTDisconnectionResult = {  };
  const SimulateGATTDisconnectionResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function simulateGATTDisconnection(params: SimulateGATTDisconnectionParams): CdpCommand<SimulateGATTDisconnectionResult> { return cdpCommand<SimulateGATTDisconnectionResult>("BluetoothEmulation.simulateGATTDisconnection", params, SimulateGATTDisconnectionResultSchema); }
  export const events = {
    gattOperationReceived: cdpEvent<{ "address": string; "type": BluetoothEmulation.GATTOperationType }>("BluetoothEmulation.gattOperationReceived", S.Struct({ "address": S.String, "type": S.suspend(() => BluetoothEmulation.GATTOperationTypeSchema) })),
    characteristicOperationReceived: cdpEvent<{ "characteristicId": string; "type": BluetoothEmulation.CharacteristicOperationType; "data"?: string; "writeType"?: BluetoothEmulation.CharacteristicWriteType }>("BluetoothEmulation.characteristicOperationReceived", S.Struct({ "characteristicId": S.String, "type": S.suspend(() => BluetoothEmulation.CharacteristicOperationTypeSchema), "data": S.optionalKey(S.String), "writeType": S.optionalKey(S.suspend(() => BluetoothEmulation.CharacteristicWriteTypeSchema)) })),
    descriptorOperationReceived: cdpEvent<{ "descriptorId": string; "type": BluetoothEmulation.DescriptorOperationType; "data"?: string }>("BluetoothEmulation.descriptorOperationReceived", S.Struct({ "descriptorId": S.String, "type": S.suspend(() => BluetoothEmulation.DescriptorOperationTypeSchema), "data": S.optionalKey(S.String) })),
  };
}
export namespace Browser {
  export type BrowserContextID = string;
  export const BrowserContextIDSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseBrowserContextID(value: unknown): BrowserContextID { return decodeProtocol<BrowserContextID>("Browser.BrowserContextID", BrowserContextIDSchema, value); }
  export type WindowID = number;
  export const WindowIDSchema: S.ConstraintDecoder<unknown> = S.Int;
  export function parseWindowID(value: unknown): WindowID { return decodeProtocol<WindowID>("Browser.WindowID", WindowIDSchema, value); }
  export type WindowState = "normal" | "minimized" | "maximized" | "fullscreen";
  export const WindowStateSchema: S.ConstraintDecoder<unknown> = S.Literals(["normal","minimized","maximized","fullscreen"]);
  export function parseWindowState(value: unknown): WindowState { return decodeProtocol<WindowState>("Browser.WindowState", WindowStateSchema, value); }
  export type Bounds = { "left"?: number; "top"?: number; "width"?: number; "height"?: number; "windowState"?: Browser.WindowState };
  export const BoundsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "left": S.optionalKey(S.Int), "top": S.optionalKey(S.Int), "width": S.optionalKey(S.Int), "height": S.optionalKey(S.Int), "windowState": S.optionalKey(S.suspend(() => Browser.WindowStateSchema)) });
  export function parseBounds(value: unknown): Bounds { return decodeProtocol<Bounds>("Browser.Bounds", BoundsSchema, value); }
  export type PermissionType = "ar" | "audioCapture" | "automaticFullscreen" | "backgroundFetch" | "backgroundSync" | "cameraPanTiltZoom" | "capturedSurfaceControl" | "clipboardReadWrite" | "clipboardSanitizedWrite" | "displayCapture" | "durableStorage" | "geolocation" | "handTracking" | "idleDetection" | "keyboardLock" | "localFonts" | "localNetwork" | "localNetworkAccess" | "loopbackNetwork" | "midi" | "midiSysex" | "nfc" | "notifications" | "paymentHandler" | "periodicBackgroundSync" | "pointerLock" | "protectedMediaIdentifier" | "sensors" | "smartCard" | "speakerSelection" | "storageAccess" | "topLevelStorageAccess" | "videoCapture" | "vr" | "wakeLockScreen" | "wakeLockSystem" | "webAppInstallation" | "webPrinting" | "windowManagement";
  export const PermissionTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["ar","audioCapture","automaticFullscreen","backgroundFetch","backgroundSync","cameraPanTiltZoom","capturedSurfaceControl","clipboardReadWrite","clipboardSanitizedWrite","displayCapture","durableStorage","geolocation","handTracking","idleDetection","keyboardLock","localFonts","localNetwork","localNetworkAccess","loopbackNetwork","midi","midiSysex","nfc","notifications","paymentHandler","periodicBackgroundSync","pointerLock","protectedMediaIdentifier","sensors","smartCard","speakerSelection","storageAccess","topLevelStorageAccess","videoCapture","vr","wakeLockScreen","wakeLockSystem","webAppInstallation","webPrinting","windowManagement"]);
  export function parsePermissionType(value: unknown): PermissionType { return decodeProtocol<PermissionType>("Browser.PermissionType", PermissionTypeSchema, value); }
  export type PermissionSetting = "granted" | "denied" | "prompt";
  export const PermissionSettingSchema: S.ConstraintDecoder<unknown> = S.Literals(["granted","denied","prompt"]);
  export function parsePermissionSetting(value: unknown): PermissionSetting { return decodeProtocol<PermissionSetting>("Browser.PermissionSetting", PermissionSettingSchema, value); }
  export type PermissionDescriptor = { "name": string; "sysex"?: boolean; "userVisibleOnly"?: boolean; "allowWithoutSanitization"?: boolean; "allowWithoutGesture"?: boolean; "panTiltZoom"?: boolean };
  export const PermissionDescriptorSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "sysex": S.optionalKey(S.Boolean), "userVisibleOnly": S.optionalKey(S.Boolean), "allowWithoutSanitization": S.optionalKey(S.Boolean), "allowWithoutGesture": S.optionalKey(S.Boolean), "panTiltZoom": S.optionalKey(S.Boolean) });
  export function parsePermissionDescriptor(value: unknown): PermissionDescriptor { return decodeProtocol<PermissionDescriptor>("Browser.PermissionDescriptor", PermissionDescriptorSchema, value); }
  export type BrowserCommandId = "openTabSearch" | "closeTabSearch" | "openGlic";
  export const BrowserCommandIdSchema: S.ConstraintDecoder<unknown> = S.Literals(["openTabSearch","closeTabSearch","openGlic"]);
  export function parseBrowserCommandId(value: unknown): BrowserCommandId { return decodeProtocol<BrowserCommandId>("Browser.BrowserCommandId", BrowserCommandIdSchema, value); }
  export type Bucket = { "low": number; "high": number; "count": number };
  export const BucketSchema: S.ConstraintDecoder<unknown> = S.Struct({ "low": S.Int, "high": S.Int, "count": S.Int });
  export function parseBucket(value: unknown): Bucket { return decodeProtocol<Bucket>("Browser.Bucket", BucketSchema, value); }
  export type Histogram = { "name": string; "sum": number; "count": number; "buckets": Array<Browser.Bucket> };
  export const HistogramSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "sum": S.Int, "count": S.Int, "buckets": S.Array(S.suspend(() => Browser.BucketSchema)) });
  export function parseHistogram(value: unknown): Histogram { return decodeProtocol<Histogram>("Browser.Histogram", HistogramSchema, value); }
  export type PrivacySandboxAPI = "BiddingAndAuctionServices" | "TrustedKeyValue";
  export const PrivacySandboxAPISchema: S.ConstraintDecoder<unknown> = S.Literals(["BiddingAndAuctionServices","TrustedKeyValue"]);
  export function parsePrivacySandboxAPI(value: unknown): PrivacySandboxAPI { return decodeProtocol<PrivacySandboxAPI>("Browser.PrivacySandboxAPI", PrivacySandboxAPISchema, value); }
  export type SetPermissionParams = { "permission": Browser.PermissionDescriptor; "setting": Browser.PermissionSetting; "origin"?: string; "embeddedOrigin"?: string; "browserContextId"?: Browser.BrowserContextID };
  export type SetPermissionResult = {  };
  const SetPermissionResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setPermission(params: SetPermissionParams): CdpCommand<SetPermissionResult> { return cdpCommand<SetPermissionResult>("Browser.setPermission", params, SetPermissionResultSchema); }
  export type GrantPermissionsParams = { "permissions": Array<Browser.PermissionType>; "origin"?: string; "browserContextId"?: Browser.BrowserContextID };
  export type GrantPermissionsResult = {  };
  const GrantPermissionsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function grantPermissions(params: GrantPermissionsParams): CdpCommand<GrantPermissionsResult> { return cdpCommand<GrantPermissionsResult>("Browser.grantPermissions", params, GrantPermissionsResultSchema); }
  export type ResetPermissionsParams = { "browserContextId"?: Browser.BrowserContextID };
  export type ResetPermissionsResult = {  };
  const ResetPermissionsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function resetPermissions(params: ResetPermissionsParams = {}): CdpCommand<ResetPermissionsResult> { return cdpCommand<ResetPermissionsResult>("Browser.resetPermissions", params, ResetPermissionsResultSchema); }
  export type SetDownloadBehaviorParams = { "behavior": "deny" | "allow" | "allowAndName" | "default"; "browserContextId"?: Browser.BrowserContextID; "downloadPath"?: string; "eventsEnabled"?: boolean };
  export type SetDownloadBehaviorResult = {  };
  const SetDownloadBehaviorResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setDownloadBehavior(params: SetDownloadBehaviorParams): CdpCommand<SetDownloadBehaviorResult> { return cdpCommand<SetDownloadBehaviorResult>("Browser.setDownloadBehavior", params, SetDownloadBehaviorResultSchema); }
  export type CancelDownloadParams = { "guid": string; "browserContextId"?: Browser.BrowserContextID };
  export type CancelDownloadResult = {  };
  const CancelDownloadResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function cancelDownload(params: CancelDownloadParams): CdpCommand<CancelDownloadResult> { return cdpCommand<CancelDownloadResult>("Browser.cancelDownload", params, CancelDownloadResultSchema); }
  export type CloseParams = {  };
  export type CloseResult = {  };
  const CloseResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function close(params: CloseParams = {}): CdpCommand<CloseResult> { return cdpCommand<CloseResult>("Browser.close", params, CloseResultSchema); }
  export type CrashParams = {  };
  export type CrashResult = {  };
  const CrashResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function crash(params: CrashParams = {}): CdpCommand<CrashResult> { return cdpCommand<CrashResult>("Browser.crash", params, CrashResultSchema); }
  export type CrashGpuProcessParams = {  };
  export type CrashGpuProcessResult = {  };
  const CrashGpuProcessResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function crashGpuProcess(params: CrashGpuProcessParams = {}): CdpCommand<CrashGpuProcessResult> { return cdpCommand<CrashGpuProcessResult>("Browser.crashGpuProcess", params, CrashGpuProcessResultSchema); }
  export type GetVersionParams = {  };
  export type GetVersionResult = { "protocolVersion": string; "product": string; "revision": string; "userAgent": string; "jsVersion": string };
  const GetVersionResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "protocolVersion": S.String, "product": S.String, "revision": S.String, "userAgent": S.String, "jsVersion": S.String });
  export function getVersion(params: GetVersionParams = {}): CdpCommand<GetVersionResult> { return cdpCommand<GetVersionResult>("Browser.getVersion", params, GetVersionResultSchema); }
  export type GetBrowserCommandLineParams = {  };
  export type GetBrowserCommandLineResult = { "arguments": Array<string> };
  const GetBrowserCommandLineResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "arguments": S.Array(S.String) });
  export function getBrowserCommandLine(params: GetBrowserCommandLineParams = {}): CdpCommand<GetBrowserCommandLineResult> { return cdpCommand<GetBrowserCommandLineResult>("Browser.getBrowserCommandLine", params, GetBrowserCommandLineResultSchema); }
  export type GetHistogramsParams = { "query"?: string; "delta"?: boolean };
  export type GetHistogramsResult = { "histograms": Array<Browser.Histogram> };
  const GetHistogramsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "histograms": S.Array(S.suspend(() => Browser.HistogramSchema)) });
  export function getHistograms(params: GetHistogramsParams = {}): CdpCommand<GetHistogramsResult> { return cdpCommand<GetHistogramsResult>("Browser.getHistograms", params, GetHistogramsResultSchema); }
  export type GetHistogramParams = { "name": string; "delta"?: boolean };
  export type GetHistogramResult = { "histogram": Browser.Histogram };
  const GetHistogramResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "histogram": S.suspend(() => Browser.HistogramSchema) });
  export function getHistogram(params: GetHistogramParams): CdpCommand<GetHistogramResult> { return cdpCommand<GetHistogramResult>("Browser.getHistogram", params, GetHistogramResultSchema); }
  export type GetWindowBoundsParams = { "windowId": Browser.WindowID };
  export type GetWindowBoundsResult = { "bounds": Browser.Bounds };
  const GetWindowBoundsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "bounds": S.suspend(() => Browser.BoundsSchema) });
  export function getWindowBounds(params: GetWindowBoundsParams): CdpCommand<GetWindowBoundsResult> { return cdpCommand<GetWindowBoundsResult>("Browser.getWindowBounds", params, GetWindowBoundsResultSchema); }
  export type GetWindowForTargetParams = { "targetId"?: Target.TargetID };
  export type GetWindowForTargetResult = { "windowId": Browser.WindowID; "bounds": Browser.Bounds };
  const GetWindowForTargetResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "windowId": S.suspend(() => Browser.WindowIDSchema), "bounds": S.suspend(() => Browser.BoundsSchema) });
  export function getWindowForTarget(params: GetWindowForTargetParams = {}): CdpCommand<GetWindowForTargetResult> { return cdpCommand<GetWindowForTargetResult>("Browser.getWindowForTarget", params, GetWindowForTargetResultSchema); }
  export type SetWindowBoundsParams = { "windowId": Browser.WindowID; "bounds": Browser.Bounds };
  export type SetWindowBoundsResult = {  };
  const SetWindowBoundsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setWindowBounds(params: SetWindowBoundsParams): CdpCommand<SetWindowBoundsResult> { return cdpCommand<SetWindowBoundsResult>("Browser.setWindowBounds", params, SetWindowBoundsResultSchema); }
  export type SetContentsSizeParams = { "windowId": Browser.WindowID; "width"?: number; "height"?: number };
  export type SetContentsSizeResult = {  };
  const SetContentsSizeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setContentsSize(params: SetContentsSizeParams): CdpCommand<SetContentsSizeResult> { return cdpCommand<SetContentsSizeResult>("Browser.setContentsSize", params, SetContentsSizeResultSchema); }
  export type SetDockTileParams = { "badgeLabel"?: string; "image"?: string };
  export type SetDockTileResult = {  };
  const SetDockTileResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setDockTile(params: SetDockTileParams = {}): CdpCommand<SetDockTileResult> { return cdpCommand<SetDockTileResult>("Browser.setDockTile", params, SetDockTileResultSchema); }
  export type ExecuteBrowserCommandParams = { "commandId": Browser.BrowserCommandId };
  export type ExecuteBrowserCommandResult = {  };
  const ExecuteBrowserCommandResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function executeBrowserCommand(params: ExecuteBrowserCommandParams): CdpCommand<ExecuteBrowserCommandResult> { return cdpCommand<ExecuteBrowserCommandResult>("Browser.executeBrowserCommand", params, ExecuteBrowserCommandResultSchema); }
  export type AddPrivacySandboxEnrollmentOverrideParams = { "url": string };
  export type AddPrivacySandboxEnrollmentOverrideResult = {  };
  const AddPrivacySandboxEnrollmentOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function addPrivacySandboxEnrollmentOverride(params: AddPrivacySandboxEnrollmentOverrideParams): CdpCommand<AddPrivacySandboxEnrollmentOverrideResult> { return cdpCommand<AddPrivacySandboxEnrollmentOverrideResult>("Browser.addPrivacySandboxEnrollmentOverride", params, AddPrivacySandboxEnrollmentOverrideResultSchema); }
  export type AddPrivacySandboxCoordinatorKeyConfigParams = { "api": Browser.PrivacySandboxAPI; "coordinatorOrigin": string; "keyConfig": string; "browserContextId"?: Browser.BrowserContextID };
  export type AddPrivacySandboxCoordinatorKeyConfigResult = {  };
  const AddPrivacySandboxCoordinatorKeyConfigResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function addPrivacySandboxCoordinatorKeyConfig(params: AddPrivacySandboxCoordinatorKeyConfigParams): CdpCommand<AddPrivacySandboxCoordinatorKeyConfigResult> { return cdpCommand<AddPrivacySandboxCoordinatorKeyConfigResult>("Browser.addPrivacySandboxCoordinatorKeyConfig", params, AddPrivacySandboxCoordinatorKeyConfigResultSchema); }
  export const events = {
    downloadWillBegin: cdpEvent<{ "frameId": Page.FrameId; "guid": string; "url": string; "suggestedFilename": string }>("Browser.downloadWillBegin", S.Struct({ "frameId": S.suspend(() => Page.FrameIdSchema), "guid": S.String, "url": S.String, "suggestedFilename": S.String })),
    downloadProgress: cdpEvent<{ "guid": string; "totalBytes": number; "receivedBytes": number; "state": "inProgress" | "completed" | "canceled"; "filePath"?: string }>("Browser.downloadProgress", S.Struct({ "guid": S.String, "totalBytes": S.Finite, "receivedBytes": S.Finite, "state": S.Literals(["inProgress","completed","canceled"]), "filePath": S.optionalKey(S.String) })),
  };
}
export namespace CSS {
  export type StyleSheetOrigin = "injected" | "user-agent" | "inspector" | "regular";
  export const StyleSheetOriginSchema: S.ConstraintDecoder<unknown> = S.Literals(["injected","user-agent","inspector","regular"]);
  export function parseStyleSheetOrigin(value: unknown): StyleSheetOrigin { return decodeProtocol<StyleSheetOrigin>("CSS.StyleSheetOrigin", StyleSheetOriginSchema, value); }
  export type PseudoElementMatches = { "pseudoType": DOM.PseudoType; "pseudoIdentifier"?: string; "matches": Array<CSS.RuleMatch> };
  export const PseudoElementMatchesSchema: S.ConstraintDecoder<unknown> = S.Struct({ "pseudoType": S.suspend(() => DOM.PseudoTypeSchema), "pseudoIdentifier": S.optionalKey(S.String), "matches": S.Array(S.suspend(() => CSS.RuleMatchSchema)) });
  export function parsePseudoElementMatches(value: unknown): PseudoElementMatches { return decodeProtocol<PseudoElementMatches>("CSS.PseudoElementMatches", PseudoElementMatchesSchema, value); }
  export type CSSAnimationStyle = { "name"?: string; "style": CSS.CSSStyle };
  export const CSSAnimationStyleSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.optionalKey(S.String), "style": S.suspend(() => CSS.CSSStyleSchema) });
  export function parseCSSAnimationStyle(value: unknown): CSSAnimationStyle { return decodeProtocol<CSSAnimationStyle>("CSS.CSSAnimationStyle", CSSAnimationStyleSchema, value); }
  export type InheritedStyleEntry = { "inlineStyle"?: CSS.CSSStyle; "matchedCSSRules": Array<CSS.RuleMatch> };
  export const InheritedStyleEntrySchema: S.ConstraintDecoder<unknown> = S.Struct({ "inlineStyle": S.optionalKey(S.suspend(() => CSS.CSSStyleSchema)), "matchedCSSRules": S.Array(S.suspend(() => CSS.RuleMatchSchema)) });
  export function parseInheritedStyleEntry(value: unknown): InheritedStyleEntry { return decodeProtocol<InheritedStyleEntry>("CSS.InheritedStyleEntry", InheritedStyleEntrySchema, value); }
  export type InheritedAnimatedStyleEntry = { "animationStyles"?: Array<CSS.CSSAnimationStyle>; "transitionsStyle"?: CSS.CSSStyle };
  export const InheritedAnimatedStyleEntrySchema: S.ConstraintDecoder<unknown> = S.Struct({ "animationStyles": S.optionalKey(S.Array(S.suspend(() => CSS.CSSAnimationStyleSchema))), "transitionsStyle": S.optionalKey(S.suspend(() => CSS.CSSStyleSchema)) });
  export function parseInheritedAnimatedStyleEntry(value: unknown): InheritedAnimatedStyleEntry { return decodeProtocol<InheritedAnimatedStyleEntry>("CSS.InheritedAnimatedStyleEntry", InheritedAnimatedStyleEntrySchema, value); }
  export type InheritedPseudoElementMatches = { "pseudoElements": Array<CSS.PseudoElementMatches> };
  export const InheritedPseudoElementMatchesSchema: S.ConstraintDecoder<unknown> = S.Struct({ "pseudoElements": S.Array(S.suspend(() => CSS.PseudoElementMatchesSchema)) });
  export function parseInheritedPseudoElementMatches(value: unknown): InheritedPseudoElementMatches { return decodeProtocol<InheritedPseudoElementMatches>("CSS.InheritedPseudoElementMatches", InheritedPseudoElementMatchesSchema, value); }
  export type RuleMatch = { "rule": CSS.CSSRule; "matchingSelectors": Array<number> };
  export const RuleMatchSchema: S.ConstraintDecoder<unknown> = S.Struct({ "rule": S.suspend(() => CSS.CSSRuleSchema), "matchingSelectors": S.Array(S.Int) });
  export function parseRuleMatch(value: unknown): RuleMatch { return decodeProtocol<RuleMatch>("CSS.RuleMatch", RuleMatchSchema, value); }
  export type Value = { "text": string; "range"?: CSS.SourceRange; "specificity"?: CSS.Specificity };
  export const ValueSchema: S.ConstraintDecoder<unknown> = S.Struct({ "text": S.String, "range": S.optionalKey(S.suspend(() => CSS.SourceRangeSchema)), "specificity": S.optionalKey(S.suspend(() => CSS.SpecificitySchema)) });
  export function parseValue(value: unknown): Value { return decodeProtocol<Value>("CSS.Value", ValueSchema, value); }
  export type Specificity = { "a": number; "b": number; "c": number };
  export const SpecificitySchema: S.ConstraintDecoder<unknown> = S.Struct({ "a": S.Int, "b": S.Int, "c": S.Int });
  export function parseSpecificity(value: unknown): Specificity { return decodeProtocol<Specificity>("CSS.Specificity", SpecificitySchema, value); }
  export type SelectorList = { "selectors": Array<CSS.Value>; "text": string };
  export const SelectorListSchema: S.ConstraintDecoder<unknown> = S.Struct({ "selectors": S.Array(S.suspend(() => CSS.ValueSchema)), "text": S.String });
  export function parseSelectorList(value: unknown): SelectorList { return decodeProtocol<SelectorList>("CSS.SelectorList", SelectorListSchema, value); }
  export type CSSStyleSheetHeader = { "styleSheetId": DOM.StyleSheetId; "frameId": Page.FrameId; "sourceURL": string; "sourceMapURL"?: string; "origin": CSS.StyleSheetOrigin; "title": string; "ownerNode"?: DOM.BackendNodeId; "disabled": boolean; "hasSourceURL"?: boolean; "isInline": boolean; "isMutable": boolean; "isConstructed": boolean; "startLine": number; "startColumn": number; "length": number; "endLine": number; "endColumn": number; "loadingFailed"?: boolean };
  export const CSSStyleSheetHeaderSchema: S.ConstraintDecoder<unknown> = S.Struct({ "styleSheetId": S.suspend(() => DOM.StyleSheetIdSchema), "frameId": S.suspend(() => Page.FrameIdSchema), "sourceURL": S.String, "sourceMapURL": S.optionalKey(S.String), "origin": S.suspend(() => CSS.StyleSheetOriginSchema), "title": S.String, "ownerNode": S.optionalKey(S.suspend(() => DOM.BackendNodeIdSchema)), "disabled": S.Boolean, "hasSourceURL": S.optionalKey(S.Boolean), "isInline": S.Boolean, "isMutable": S.Boolean, "isConstructed": S.Boolean, "startLine": S.Finite, "startColumn": S.Finite, "length": S.Finite, "endLine": S.Finite, "endColumn": S.Finite, "loadingFailed": S.optionalKey(S.Boolean) });
  export function parseCSSStyleSheetHeader(value: unknown): CSSStyleSheetHeader { return decodeProtocol<CSSStyleSheetHeader>("CSS.CSSStyleSheetHeader", CSSStyleSheetHeaderSchema, value); }
  export type CSSRule = { "styleSheetId"?: DOM.StyleSheetId; "selectorList": CSS.SelectorList; "nestingSelectors"?: Array<string>; "origin": CSS.StyleSheetOrigin; "style": CSS.CSSStyle; "originTreeScopeNodeId"?: DOM.BackendNodeId; "media"?: Array<CSS.CSSMedia>; "containerQueries"?: Array<CSS.CSSContainerQuery>; "supports"?: Array<CSS.CSSSupports>; "layers"?: Array<CSS.CSSLayer>; "scopes"?: Array<CSS.CSSScope>; "ruleTypes"?: Array<CSS.CSSRuleType>; "startingStyles"?: Array<CSS.CSSStartingStyle> };
  export const CSSRuleSchema: S.ConstraintDecoder<unknown> = S.Struct({ "styleSheetId": S.optionalKey(S.suspend(() => DOM.StyleSheetIdSchema)), "selectorList": S.suspend(() => CSS.SelectorListSchema), "nestingSelectors": S.optionalKey(S.Array(S.String)), "origin": S.suspend(() => CSS.StyleSheetOriginSchema), "style": S.suspend(() => CSS.CSSStyleSchema), "originTreeScopeNodeId": S.optionalKey(S.suspend(() => DOM.BackendNodeIdSchema)), "media": S.optionalKey(S.Array(S.suspend(() => CSS.CSSMediaSchema))), "containerQueries": S.optionalKey(S.Array(S.suspend(() => CSS.CSSContainerQuerySchema))), "supports": S.optionalKey(S.Array(S.suspend(() => CSS.CSSSupportsSchema))), "layers": S.optionalKey(S.Array(S.suspend(() => CSS.CSSLayerSchema))), "scopes": S.optionalKey(S.Array(S.suspend(() => CSS.CSSScopeSchema))), "ruleTypes": S.optionalKey(S.Array(S.suspend(() => CSS.CSSRuleTypeSchema))), "startingStyles": S.optionalKey(S.Array(S.suspend(() => CSS.CSSStartingStyleSchema))) });
  export function parseCSSRule(value: unknown): CSSRule { return decodeProtocol<CSSRule>("CSS.CSSRule", CSSRuleSchema, value); }
  export type CSSRuleType = "MediaRule" | "SupportsRule" | "ContainerRule" | "LayerRule" | "ScopeRule" | "StyleRule" | "StartingStyleRule";
  export const CSSRuleTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["MediaRule","SupportsRule","ContainerRule","LayerRule","ScopeRule","StyleRule","StartingStyleRule"]);
  export function parseCSSRuleType(value: unknown): CSSRuleType { return decodeProtocol<CSSRuleType>("CSS.CSSRuleType", CSSRuleTypeSchema, value); }
  export type RuleUsage = { "styleSheetId": DOM.StyleSheetId; "startOffset": number; "endOffset": number; "used": boolean };
  export const RuleUsageSchema: S.ConstraintDecoder<unknown> = S.Struct({ "styleSheetId": S.suspend(() => DOM.StyleSheetIdSchema), "startOffset": S.Finite, "endOffset": S.Finite, "used": S.Boolean });
  export function parseRuleUsage(value: unknown): RuleUsage { return decodeProtocol<RuleUsage>("CSS.RuleUsage", RuleUsageSchema, value); }
  export type SourceRange = { "startLine": number; "startColumn": number; "endLine": number; "endColumn": number };
  export const SourceRangeSchema: S.ConstraintDecoder<unknown> = S.Struct({ "startLine": S.Int, "startColumn": S.Int, "endLine": S.Int, "endColumn": S.Int });
  export function parseSourceRange(value: unknown): SourceRange { return decodeProtocol<SourceRange>("CSS.SourceRange", SourceRangeSchema, value); }
  export type ShorthandEntry = { "name": string; "value": string; "important"?: boolean };
  export const ShorthandEntrySchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "value": S.String, "important": S.optionalKey(S.Boolean) });
  export function parseShorthandEntry(value: unknown): ShorthandEntry { return decodeProtocol<ShorthandEntry>("CSS.ShorthandEntry", ShorthandEntrySchema, value); }
  export type CSSComputedStyleProperty = { "name": string; "value": string };
  export const CSSComputedStylePropertySchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "value": S.String });
  export function parseCSSComputedStyleProperty(value: unknown): CSSComputedStyleProperty { return decodeProtocol<CSSComputedStyleProperty>("CSS.CSSComputedStyleProperty", CSSComputedStylePropertySchema, value); }
  export type ComputedStyleExtraFields = { "isAppearanceBase": boolean };
  export const ComputedStyleExtraFieldsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "isAppearanceBase": S.Boolean });
  export function parseComputedStyleExtraFields(value: unknown): ComputedStyleExtraFields { return decodeProtocol<ComputedStyleExtraFields>("CSS.ComputedStyleExtraFields", ComputedStyleExtraFieldsSchema, value); }
  export type CSSStyle = { "styleSheetId"?: DOM.StyleSheetId; "cssProperties": Array<CSS.CSSProperty>; "shorthandEntries": Array<CSS.ShorthandEntry>; "cssText"?: string; "range"?: CSS.SourceRange };
  export const CSSStyleSchema: S.ConstraintDecoder<unknown> = S.Struct({ "styleSheetId": S.optionalKey(S.suspend(() => DOM.StyleSheetIdSchema)), "cssProperties": S.Array(S.suspend(() => CSS.CSSPropertySchema)), "shorthandEntries": S.Array(S.suspend(() => CSS.ShorthandEntrySchema)), "cssText": S.optionalKey(S.String), "range": S.optionalKey(S.suspend(() => CSS.SourceRangeSchema)) });
  export function parseCSSStyle(value: unknown): CSSStyle { return decodeProtocol<CSSStyle>("CSS.CSSStyle", CSSStyleSchema, value); }
  export type CSSProperty = { "name": string; "value": string; "important"?: boolean; "implicit"?: boolean; "text"?: string; "parsedOk"?: boolean; "disabled"?: boolean; "range"?: CSS.SourceRange; "longhandProperties"?: Array<CSS.CSSProperty> };
  export const CSSPropertySchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "value": S.String, "important": S.optionalKey(S.Boolean), "implicit": S.optionalKey(S.Boolean), "text": S.optionalKey(S.String), "parsedOk": S.optionalKey(S.Boolean), "disabled": S.optionalKey(S.Boolean), "range": S.optionalKey(S.suspend(() => CSS.SourceRangeSchema)), "longhandProperties": S.optionalKey(S.Array(S.suspend(() => CSS.CSSPropertySchema))) });
  export function parseCSSProperty(value: unknown): CSSProperty { return decodeProtocol<CSSProperty>("CSS.CSSProperty", CSSPropertySchema, value); }
  export type CSSMedia = { "text": string; "source": "mediaRule" | "importRule" | "linkedSheet" | "inlineSheet"; "sourceURL"?: string; "range"?: CSS.SourceRange; "styleSheetId"?: DOM.StyleSheetId; "mediaList"?: Array<CSS.MediaQuery> };
  export const CSSMediaSchema: S.ConstraintDecoder<unknown> = S.Struct({ "text": S.String, "source": S.Literals(["mediaRule","importRule","linkedSheet","inlineSheet"]), "sourceURL": S.optionalKey(S.String), "range": S.optionalKey(S.suspend(() => CSS.SourceRangeSchema)), "styleSheetId": S.optionalKey(S.suspend(() => DOM.StyleSheetIdSchema)), "mediaList": S.optionalKey(S.Array(S.suspend(() => CSS.MediaQuerySchema))) });
  export function parseCSSMedia(value: unknown): CSSMedia { return decodeProtocol<CSSMedia>("CSS.CSSMedia", CSSMediaSchema, value); }
  export type MediaQuery = { "expressions": Array<CSS.MediaQueryExpression>; "active": boolean };
  export const MediaQuerySchema: S.ConstraintDecoder<unknown> = S.Struct({ "expressions": S.Array(S.suspend(() => CSS.MediaQueryExpressionSchema)), "active": S.Boolean });
  export function parseMediaQuery(value: unknown): MediaQuery { return decodeProtocol<MediaQuery>("CSS.MediaQuery", MediaQuerySchema, value); }
  export type MediaQueryExpression = { "value": number; "unit": string; "feature": string; "valueRange"?: CSS.SourceRange; "computedLength"?: number };
  export const MediaQueryExpressionSchema: S.ConstraintDecoder<unknown> = S.Struct({ "value": S.Finite, "unit": S.String, "feature": S.String, "valueRange": S.optionalKey(S.suspend(() => CSS.SourceRangeSchema)), "computedLength": S.optionalKey(S.Finite) });
  export function parseMediaQueryExpression(value: unknown): MediaQueryExpression { return decodeProtocol<MediaQueryExpression>("CSS.MediaQueryExpression", MediaQueryExpressionSchema, value); }
  export type CSSContainerQuery = { "text": string; "range"?: CSS.SourceRange; "styleSheetId"?: DOM.StyleSheetId; "name"?: string; "physicalAxes"?: DOM.PhysicalAxes; "logicalAxes"?: DOM.LogicalAxes; "queriesScrollState"?: boolean; "queriesAnchored"?: boolean };
  export const CSSContainerQuerySchema: S.ConstraintDecoder<unknown> = S.Struct({ "text": S.String, "range": S.optionalKey(S.suspend(() => CSS.SourceRangeSchema)), "styleSheetId": S.optionalKey(S.suspend(() => DOM.StyleSheetIdSchema)), "name": S.optionalKey(S.String), "physicalAxes": S.optionalKey(S.suspend(() => DOM.PhysicalAxesSchema)), "logicalAxes": S.optionalKey(S.suspend(() => DOM.LogicalAxesSchema)), "queriesScrollState": S.optionalKey(S.Boolean), "queriesAnchored": S.optionalKey(S.Boolean) });
  export function parseCSSContainerQuery(value: unknown): CSSContainerQuery { return decodeProtocol<CSSContainerQuery>("CSS.CSSContainerQuery", CSSContainerQuerySchema, value); }
  export type CSSSupports = { "text": string; "active": boolean; "range"?: CSS.SourceRange; "styleSheetId"?: DOM.StyleSheetId };
  export const CSSSupportsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "text": S.String, "active": S.Boolean, "range": S.optionalKey(S.suspend(() => CSS.SourceRangeSchema)), "styleSheetId": S.optionalKey(S.suspend(() => DOM.StyleSheetIdSchema)) });
  export function parseCSSSupports(value: unknown): CSSSupports { return decodeProtocol<CSSSupports>("CSS.CSSSupports", CSSSupportsSchema, value); }
  export type CSSScope = { "text": string; "range"?: CSS.SourceRange; "styleSheetId"?: DOM.StyleSheetId };
  export const CSSScopeSchema: S.ConstraintDecoder<unknown> = S.Struct({ "text": S.String, "range": S.optionalKey(S.suspend(() => CSS.SourceRangeSchema)), "styleSheetId": S.optionalKey(S.suspend(() => DOM.StyleSheetIdSchema)) });
  export function parseCSSScope(value: unknown): CSSScope { return decodeProtocol<CSSScope>("CSS.CSSScope", CSSScopeSchema, value); }
  export type CSSLayer = { "text": string; "range"?: CSS.SourceRange; "styleSheetId"?: DOM.StyleSheetId };
  export const CSSLayerSchema: S.ConstraintDecoder<unknown> = S.Struct({ "text": S.String, "range": S.optionalKey(S.suspend(() => CSS.SourceRangeSchema)), "styleSheetId": S.optionalKey(S.suspend(() => DOM.StyleSheetIdSchema)) });
  export function parseCSSLayer(value: unknown): CSSLayer { return decodeProtocol<CSSLayer>("CSS.CSSLayer", CSSLayerSchema, value); }
  export type CSSStartingStyle = { "range"?: CSS.SourceRange; "styleSheetId"?: DOM.StyleSheetId };
  export const CSSStartingStyleSchema: S.ConstraintDecoder<unknown> = S.Struct({ "range": S.optionalKey(S.suspend(() => CSS.SourceRangeSchema)), "styleSheetId": S.optionalKey(S.suspend(() => DOM.StyleSheetIdSchema)) });
  export function parseCSSStartingStyle(value: unknown): CSSStartingStyle { return decodeProtocol<CSSStartingStyle>("CSS.CSSStartingStyle", CSSStartingStyleSchema, value); }
  export type CSSLayerData = { "name": string; "subLayers"?: Array<CSS.CSSLayerData>; "order": number };
  export const CSSLayerDataSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "subLayers": S.optionalKey(S.Array(S.suspend(() => CSS.CSSLayerDataSchema))), "order": S.Finite });
  export function parseCSSLayerData(value: unknown): CSSLayerData { return decodeProtocol<CSSLayerData>("CSS.CSSLayerData", CSSLayerDataSchema, value); }
  export type PlatformFontUsage = { "familyName": string; "postScriptName": string; "isCustomFont": boolean; "glyphCount": number };
  export const PlatformFontUsageSchema: S.ConstraintDecoder<unknown> = S.Struct({ "familyName": S.String, "postScriptName": S.String, "isCustomFont": S.Boolean, "glyphCount": S.Finite });
  export function parsePlatformFontUsage(value: unknown): PlatformFontUsage { return decodeProtocol<PlatformFontUsage>("CSS.PlatformFontUsage", PlatformFontUsageSchema, value); }
  export type FontVariationAxis = { "tag": string; "name": string; "minValue": number; "maxValue": number; "defaultValue": number };
  export const FontVariationAxisSchema: S.ConstraintDecoder<unknown> = S.Struct({ "tag": S.String, "name": S.String, "minValue": S.Finite, "maxValue": S.Finite, "defaultValue": S.Finite });
  export function parseFontVariationAxis(value: unknown): FontVariationAxis { return decodeProtocol<FontVariationAxis>("CSS.FontVariationAxis", FontVariationAxisSchema, value); }
  export type FontFace = { "fontFamily": string; "fontStyle": string; "fontVariant": string; "fontWeight": string; "fontStretch": string; "fontDisplay": string; "unicodeRange": string; "src": string; "platformFontFamily": string; "fontVariationAxes"?: Array<CSS.FontVariationAxis> };
  export const FontFaceSchema: S.ConstraintDecoder<unknown> = S.Struct({ "fontFamily": S.String, "fontStyle": S.String, "fontVariant": S.String, "fontWeight": S.String, "fontStretch": S.String, "fontDisplay": S.String, "unicodeRange": S.String, "src": S.String, "platformFontFamily": S.String, "fontVariationAxes": S.optionalKey(S.Array(S.suspend(() => CSS.FontVariationAxisSchema))) });
  export function parseFontFace(value: unknown): FontFace { return decodeProtocol<FontFace>("CSS.FontFace", FontFaceSchema, value); }
  export type CSSTryRule = { "styleSheetId"?: DOM.StyleSheetId; "origin": CSS.StyleSheetOrigin; "style": CSS.CSSStyle };
  export const CSSTryRuleSchema: S.ConstraintDecoder<unknown> = S.Struct({ "styleSheetId": S.optionalKey(S.suspend(() => DOM.StyleSheetIdSchema)), "origin": S.suspend(() => CSS.StyleSheetOriginSchema), "style": S.suspend(() => CSS.CSSStyleSchema) });
  export function parseCSSTryRule(value: unknown): CSSTryRule { return decodeProtocol<CSSTryRule>("CSS.CSSTryRule", CSSTryRuleSchema, value); }
  export type CSSPositionTryRule = { "name": CSS.Value; "styleSheetId"?: DOM.StyleSheetId; "origin": CSS.StyleSheetOrigin; "style": CSS.CSSStyle; "active": boolean };
  export const CSSPositionTryRuleSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.suspend(() => CSS.ValueSchema), "styleSheetId": S.optionalKey(S.suspend(() => DOM.StyleSheetIdSchema)), "origin": S.suspend(() => CSS.StyleSheetOriginSchema), "style": S.suspend(() => CSS.CSSStyleSchema), "active": S.Boolean });
  export function parseCSSPositionTryRule(value: unknown): CSSPositionTryRule { return decodeProtocol<CSSPositionTryRule>("CSS.CSSPositionTryRule", CSSPositionTryRuleSchema, value); }
  export type CSSKeyframesRule = { "animationName": CSS.Value; "keyframes": Array<CSS.CSSKeyframeRule> };
  export const CSSKeyframesRuleSchema: S.ConstraintDecoder<unknown> = S.Struct({ "animationName": S.suspend(() => CSS.ValueSchema), "keyframes": S.Array(S.suspend(() => CSS.CSSKeyframeRuleSchema)) });
  export function parseCSSKeyframesRule(value: unknown): CSSKeyframesRule { return decodeProtocol<CSSKeyframesRule>("CSS.CSSKeyframesRule", CSSKeyframesRuleSchema, value); }
  export type CSSPropertyRegistration = { "propertyName": string; "initialValue"?: CSS.Value; "inherits": boolean; "syntax": string };
  export const CSSPropertyRegistrationSchema: S.ConstraintDecoder<unknown> = S.Struct({ "propertyName": S.String, "initialValue": S.optionalKey(S.suspend(() => CSS.ValueSchema)), "inherits": S.Boolean, "syntax": S.String });
  export function parseCSSPropertyRegistration(value: unknown): CSSPropertyRegistration { return decodeProtocol<CSSPropertyRegistration>("CSS.CSSPropertyRegistration", CSSPropertyRegistrationSchema, value); }
  export type CSSAtRule = { "type": "font-face" | "font-feature-values" | "font-palette-values"; "subsection"?: "swash" | "annotation" | "ornaments" | "stylistic" | "styleset" | "character-variant"; "name"?: CSS.Value; "styleSheetId"?: DOM.StyleSheetId; "origin": CSS.StyleSheetOrigin; "style": CSS.CSSStyle };
  export const CSSAtRuleSchema: S.ConstraintDecoder<unknown> = S.Struct({ "type": S.Literals(["font-face","font-feature-values","font-palette-values"]), "subsection": S.optionalKey(S.Literals(["swash","annotation","ornaments","stylistic","styleset","character-variant"])), "name": S.optionalKey(S.suspend(() => CSS.ValueSchema)), "styleSheetId": S.optionalKey(S.suspend(() => DOM.StyleSheetIdSchema)), "origin": S.suspend(() => CSS.StyleSheetOriginSchema), "style": S.suspend(() => CSS.CSSStyleSchema) });
  export function parseCSSAtRule(value: unknown): CSSAtRule { return decodeProtocol<CSSAtRule>("CSS.CSSAtRule", CSSAtRuleSchema, value); }
  export type CSSPropertyRule = { "styleSheetId"?: DOM.StyleSheetId; "origin": CSS.StyleSheetOrigin; "propertyName": CSS.Value; "style": CSS.CSSStyle };
  export const CSSPropertyRuleSchema: S.ConstraintDecoder<unknown> = S.Struct({ "styleSheetId": S.optionalKey(S.suspend(() => DOM.StyleSheetIdSchema)), "origin": S.suspend(() => CSS.StyleSheetOriginSchema), "propertyName": S.suspend(() => CSS.ValueSchema), "style": S.suspend(() => CSS.CSSStyleSchema) });
  export function parseCSSPropertyRule(value: unknown): CSSPropertyRule { return decodeProtocol<CSSPropertyRule>("CSS.CSSPropertyRule", CSSPropertyRuleSchema, value); }
  export type CSSFunctionParameter = { "name": string; "type": string };
  export const CSSFunctionParameterSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "type": S.String });
  export function parseCSSFunctionParameter(value: unknown): CSSFunctionParameter { return decodeProtocol<CSSFunctionParameter>("CSS.CSSFunctionParameter", CSSFunctionParameterSchema, value); }
  export type CSSFunctionConditionNode = { "media"?: CSS.CSSMedia; "containerQueries"?: CSS.CSSContainerQuery; "supports"?: CSS.CSSSupports; "children": Array<CSS.CSSFunctionNode>; "conditionText": string };
  export const CSSFunctionConditionNodeSchema: S.ConstraintDecoder<unknown> = S.Struct({ "media": S.optionalKey(S.suspend(() => CSS.CSSMediaSchema)), "containerQueries": S.optionalKey(S.suspend(() => CSS.CSSContainerQuerySchema)), "supports": S.optionalKey(S.suspend(() => CSS.CSSSupportsSchema)), "children": S.Array(S.suspend(() => CSS.CSSFunctionNodeSchema)), "conditionText": S.String });
  export function parseCSSFunctionConditionNode(value: unknown): CSSFunctionConditionNode { return decodeProtocol<CSSFunctionConditionNode>("CSS.CSSFunctionConditionNode", CSSFunctionConditionNodeSchema, value); }
  export type CSSFunctionNode = { "condition"?: CSS.CSSFunctionConditionNode; "style"?: CSS.CSSStyle };
  export const CSSFunctionNodeSchema: S.ConstraintDecoder<unknown> = S.Struct({ "condition": S.optionalKey(S.suspend(() => CSS.CSSFunctionConditionNodeSchema)), "style": S.optionalKey(S.suspend(() => CSS.CSSStyleSchema)) });
  export function parseCSSFunctionNode(value: unknown): CSSFunctionNode { return decodeProtocol<CSSFunctionNode>("CSS.CSSFunctionNode", CSSFunctionNodeSchema, value); }
  export type CSSFunctionRule = { "name": CSS.Value; "styleSheetId"?: DOM.StyleSheetId; "origin": CSS.StyleSheetOrigin; "parameters": Array<CSS.CSSFunctionParameter>; "children": Array<CSS.CSSFunctionNode> };
  export const CSSFunctionRuleSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.suspend(() => CSS.ValueSchema), "styleSheetId": S.optionalKey(S.suspend(() => DOM.StyleSheetIdSchema)), "origin": S.suspend(() => CSS.StyleSheetOriginSchema), "parameters": S.Array(S.suspend(() => CSS.CSSFunctionParameterSchema)), "children": S.Array(S.suspend(() => CSS.CSSFunctionNodeSchema)) });
  export function parseCSSFunctionRule(value: unknown): CSSFunctionRule { return decodeProtocol<CSSFunctionRule>("CSS.CSSFunctionRule", CSSFunctionRuleSchema, value); }
  export type CSSKeyframeRule = { "styleSheetId"?: DOM.StyleSheetId; "origin": CSS.StyleSheetOrigin; "keyText": CSS.Value; "style": CSS.CSSStyle };
  export const CSSKeyframeRuleSchema: S.ConstraintDecoder<unknown> = S.Struct({ "styleSheetId": S.optionalKey(S.suspend(() => DOM.StyleSheetIdSchema)), "origin": S.suspend(() => CSS.StyleSheetOriginSchema), "keyText": S.suspend(() => CSS.ValueSchema), "style": S.suspend(() => CSS.CSSStyleSchema) });
  export function parseCSSKeyframeRule(value: unknown): CSSKeyframeRule { return decodeProtocol<CSSKeyframeRule>("CSS.CSSKeyframeRule", CSSKeyframeRuleSchema, value); }
  export type StyleDeclarationEdit = { "styleSheetId": DOM.StyleSheetId; "range": CSS.SourceRange; "text": string };
  export const StyleDeclarationEditSchema: S.ConstraintDecoder<unknown> = S.Struct({ "styleSheetId": S.suspend(() => DOM.StyleSheetIdSchema), "range": S.suspend(() => CSS.SourceRangeSchema), "text": S.String });
  export function parseStyleDeclarationEdit(value: unknown): StyleDeclarationEdit { return decodeProtocol<StyleDeclarationEdit>("CSS.StyleDeclarationEdit", StyleDeclarationEditSchema, value); }
  export type AddRuleParams = { "styleSheetId": DOM.StyleSheetId; "ruleText": string; "location": CSS.SourceRange; "nodeForPropertySyntaxValidation"?: DOM.NodeId };
  export type AddRuleResult = { "rule": CSS.CSSRule };
  const AddRuleResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "rule": S.suspend(() => CSS.CSSRuleSchema) });
  export function addRule(params: AddRuleParams): CdpCommand<AddRuleResult> { return cdpCommand<AddRuleResult>("CSS.addRule", params, AddRuleResultSchema); }
  export type CollectClassNamesParams = { "styleSheetId": DOM.StyleSheetId };
  export type CollectClassNamesResult = { "classNames": Array<string> };
  const CollectClassNamesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "classNames": S.Array(S.String) });
  export function collectClassNames(params: CollectClassNamesParams): CdpCommand<CollectClassNamesResult> { return cdpCommand<CollectClassNamesResult>("CSS.collectClassNames", params, CollectClassNamesResultSchema); }
  export type CreateStyleSheetParams = { "frameId": Page.FrameId; "force"?: boolean };
  export type CreateStyleSheetResult = { "styleSheetId": DOM.StyleSheetId };
  const CreateStyleSheetResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "styleSheetId": S.suspend(() => DOM.StyleSheetIdSchema) });
  export function createStyleSheet(params: CreateStyleSheetParams): CdpCommand<CreateStyleSheetResult> { return cdpCommand<CreateStyleSheetResult>("CSS.createStyleSheet", params, CreateStyleSheetResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("CSS.disable", params, DisableResultSchema); }
  export type EnableParams = {  };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("CSS.enable", params, EnableResultSchema); }
  export type ForcePseudoStateParams = { "nodeId": DOM.NodeId; "forcedPseudoClasses": Array<string> };
  export type ForcePseudoStateResult = {  };
  const ForcePseudoStateResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function forcePseudoState(params: ForcePseudoStateParams): CdpCommand<ForcePseudoStateResult> { return cdpCommand<ForcePseudoStateResult>("CSS.forcePseudoState", params, ForcePseudoStateResultSchema); }
  export type ForceStartingStyleParams = { "nodeId": DOM.NodeId; "forced": boolean };
  export type ForceStartingStyleResult = {  };
  const ForceStartingStyleResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function forceStartingStyle(params: ForceStartingStyleParams): CdpCommand<ForceStartingStyleResult> { return cdpCommand<ForceStartingStyleResult>("CSS.forceStartingStyle", params, ForceStartingStyleResultSchema); }
  export type GetBackgroundColorsParams = { "nodeId": DOM.NodeId };
  export type GetBackgroundColorsResult = { "backgroundColors"?: Array<string>; "computedFontSize"?: string; "computedFontWeight"?: string };
  const GetBackgroundColorsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "backgroundColors": S.optionalKey(S.Array(S.String)), "computedFontSize": S.optionalKey(S.String), "computedFontWeight": S.optionalKey(S.String) });
  export function getBackgroundColors(params: GetBackgroundColorsParams): CdpCommand<GetBackgroundColorsResult> { return cdpCommand<GetBackgroundColorsResult>("CSS.getBackgroundColors", params, GetBackgroundColorsResultSchema); }
  export type GetComputedStyleForNodeParams = { "nodeId": DOM.NodeId };
  export type GetComputedStyleForNodeResult = { "computedStyle": Array<CSS.CSSComputedStyleProperty>; "extraFields": CSS.ComputedStyleExtraFields };
  const GetComputedStyleForNodeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "computedStyle": S.Array(S.suspend(() => CSS.CSSComputedStylePropertySchema)), "extraFields": S.suspend(() => CSS.ComputedStyleExtraFieldsSchema) });
  export function getComputedStyleForNode(params: GetComputedStyleForNodeParams): CdpCommand<GetComputedStyleForNodeResult> { return cdpCommand<GetComputedStyleForNodeResult>("CSS.getComputedStyleForNode", params, GetComputedStyleForNodeResultSchema); }
  export type ResolveValuesParams = { "values": Array<string>; "nodeId": DOM.NodeId; "propertyName"?: string; "pseudoType"?: DOM.PseudoType; "pseudoIdentifier"?: string };
  export type ResolveValuesResult = { "results": Array<string> };
  const ResolveValuesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "results": S.Array(S.String) });
  export function resolveValues(params: ResolveValuesParams): CdpCommand<ResolveValuesResult> { return cdpCommand<ResolveValuesResult>("CSS.resolveValues", params, ResolveValuesResultSchema); }
  export type GetLonghandPropertiesParams = { "shorthandName": string; "value": string };
  export type GetLonghandPropertiesResult = { "longhandProperties": Array<CSS.CSSProperty> };
  const GetLonghandPropertiesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "longhandProperties": S.Array(S.suspend(() => CSS.CSSPropertySchema)) });
  export function getLonghandProperties(params: GetLonghandPropertiesParams): CdpCommand<GetLonghandPropertiesResult> { return cdpCommand<GetLonghandPropertiesResult>("CSS.getLonghandProperties", params, GetLonghandPropertiesResultSchema); }
  export type GetInlineStylesForNodeParams = { "nodeId": DOM.NodeId };
  export type GetInlineStylesForNodeResult = { "inlineStyle"?: CSS.CSSStyle; "attributesStyle"?: CSS.CSSStyle };
  const GetInlineStylesForNodeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "inlineStyle": S.optionalKey(S.suspend(() => CSS.CSSStyleSchema)), "attributesStyle": S.optionalKey(S.suspend(() => CSS.CSSStyleSchema)) });
  export function getInlineStylesForNode(params: GetInlineStylesForNodeParams): CdpCommand<GetInlineStylesForNodeResult> { return cdpCommand<GetInlineStylesForNodeResult>("CSS.getInlineStylesForNode", params, GetInlineStylesForNodeResultSchema); }
  export type GetAnimatedStylesForNodeParams = { "nodeId": DOM.NodeId };
  export type GetAnimatedStylesForNodeResult = { "animationStyles"?: Array<CSS.CSSAnimationStyle>; "transitionsStyle"?: CSS.CSSStyle; "inherited"?: Array<CSS.InheritedAnimatedStyleEntry> };
  const GetAnimatedStylesForNodeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "animationStyles": S.optionalKey(S.Array(S.suspend(() => CSS.CSSAnimationStyleSchema))), "transitionsStyle": S.optionalKey(S.suspend(() => CSS.CSSStyleSchema)), "inherited": S.optionalKey(S.Array(S.suspend(() => CSS.InheritedAnimatedStyleEntrySchema))) });
  export function getAnimatedStylesForNode(params: GetAnimatedStylesForNodeParams): CdpCommand<GetAnimatedStylesForNodeResult> { return cdpCommand<GetAnimatedStylesForNodeResult>("CSS.getAnimatedStylesForNode", params, GetAnimatedStylesForNodeResultSchema); }
  export type GetMatchedStylesForNodeParams = { "nodeId": DOM.NodeId };
  export type GetMatchedStylesForNodeResult = { "inlineStyle"?: CSS.CSSStyle; "attributesStyle"?: CSS.CSSStyle; "matchedCSSRules"?: Array<CSS.RuleMatch>; "pseudoElements"?: Array<CSS.PseudoElementMatches>; "inherited"?: Array<CSS.InheritedStyleEntry>; "inheritedPseudoElements"?: Array<CSS.InheritedPseudoElementMatches>; "cssKeyframesRules"?: Array<CSS.CSSKeyframesRule>; "cssPositionTryRules"?: Array<CSS.CSSPositionTryRule>; "activePositionFallbackIndex"?: number; "cssPropertyRules"?: Array<CSS.CSSPropertyRule>; "cssPropertyRegistrations"?: Array<CSS.CSSPropertyRegistration>; "cssAtRules"?: Array<CSS.CSSAtRule>; "parentLayoutNodeId"?: DOM.NodeId; "cssFunctionRules"?: Array<CSS.CSSFunctionRule> };
  const GetMatchedStylesForNodeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "inlineStyle": S.optionalKey(S.suspend(() => CSS.CSSStyleSchema)), "attributesStyle": S.optionalKey(S.suspend(() => CSS.CSSStyleSchema)), "matchedCSSRules": S.optionalKey(S.Array(S.suspend(() => CSS.RuleMatchSchema))), "pseudoElements": S.optionalKey(S.Array(S.suspend(() => CSS.PseudoElementMatchesSchema))), "inherited": S.optionalKey(S.Array(S.suspend(() => CSS.InheritedStyleEntrySchema))), "inheritedPseudoElements": S.optionalKey(S.Array(S.suspend(() => CSS.InheritedPseudoElementMatchesSchema))), "cssKeyframesRules": S.optionalKey(S.Array(S.suspend(() => CSS.CSSKeyframesRuleSchema))), "cssPositionTryRules": S.optionalKey(S.Array(S.suspend(() => CSS.CSSPositionTryRuleSchema))), "activePositionFallbackIndex": S.optionalKey(S.Int), "cssPropertyRules": S.optionalKey(S.Array(S.suspend(() => CSS.CSSPropertyRuleSchema))), "cssPropertyRegistrations": S.optionalKey(S.Array(S.suspend(() => CSS.CSSPropertyRegistrationSchema))), "cssAtRules": S.optionalKey(S.Array(S.suspend(() => CSS.CSSAtRuleSchema))), "parentLayoutNodeId": S.optionalKey(S.suspend(() => DOM.NodeIdSchema)), "cssFunctionRules": S.optionalKey(S.Array(S.suspend(() => CSS.CSSFunctionRuleSchema))) });
  export function getMatchedStylesForNode(params: GetMatchedStylesForNodeParams): CdpCommand<GetMatchedStylesForNodeResult> { return cdpCommand<GetMatchedStylesForNodeResult>("CSS.getMatchedStylesForNode", params, GetMatchedStylesForNodeResultSchema); }
  export type GetEnvironmentVariablesParams = {  };
  export type GetEnvironmentVariablesResult = { "environmentVariables": Record<string, JSONValue> };
  const GetEnvironmentVariablesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "environmentVariables": S.Record(S.String, S.MutableJson) });
  export function getEnvironmentVariables(params: GetEnvironmentVariablesParams = {}): CdpCommand<GetEnvironmentVariablesResult> { return cdpCommand<GetEnvironmentVariablesResult>("CSS.getEnvironmentVariables", params, GetEnvironmentVariablesResultSchema); }
  export type GetMediaQueriesParams = {  };
  export type GetMediaQueriesResult = { "medias": Array<CSS.CSSMedia> };
  const GetMediaQueriesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "medias": S.Array(S.suspend(() => CSS.CSSMediaSchema)) });
  export function getMediaQueries(params: GetMediaQueriesParams = {}): CdpCommand<GetMediaQueriesResult> { return cdpCommand<GetMediaQueriesResult>("CSS.getMediaQueries", params, GetMediaQueriesResultSchema); }
  export type GetPlatformFontsForNodeParams = { "nodeId": DOM.NodeId };
  export type GetPlatformFontsForNodeResult = { "fonts": Array<CSS.PlatformFontUsage> };
  const GetPlatformFontsForNodeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "fonts": S.Array(S.suspend(() => CSS.PlatformFontUsageSchema)) });
  export function getPlatformFontsForNode(params: GetPlatformFontsForNodeParams): CdpCommand<GetPlatformFontsForNodeResult> { return cdpCommand<GetPlatformFontsForNodeResult>("CSS.getPlatformFontsForNode", params, GetPlatformFontsForNodeResultSchema); }
  export type GetStyleSheetTextParams = { "styleSheetId": DOM.StyleSheetId };
  export type GetStyleSheetTextResult = { "text": string };
  const GetStyleSheetTextResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "text": S.String });
  export function getStyleSheetText(params: GetStyleSheetTextParams): CdpCommand<GetStyleSheetTextResult> { return cdpCommand<GetStyleSheetTextResult>("CSS.getStyleSheetText", params, GetStyleSheetTextResultSchema); }
  export type GetLayersForNodeParams = { "nodeId": DOM.NodeId };
  export type GetLayersForNodeResult = { "rootLayer": CSS.CSSLayerData };
  const GetLayersForNodeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "rootLayer": S.suspend(() => CSS.CSSLayerDataSchema) });
  export function getLayersForNode(params: GetLayersForNodeParams): CdpCommand<GetLayersForNodeResult> { return cdpCommand<GetLayersForNodeResult>("CSS.getLayersForNode", params, GetLayersForNodeResultSchema); }
  export type GetLocationForSelectorParams = { "styleSheetId": DOM.StyleSheetId; "selectorText": string };
  export type GetLocationForSelectorResult = { "ranges": Array<CSS.SourceRange> };
  const GetLocationForSelectorResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "ranges": S.Array(S.suspend(() => CSS.SourceRangeSchema)) });
  export function getLocationForSelector(params: GetLocationForSelectorParams): CdpCommand<GetLocationForSelectorResult> { return cdpCommand<GetLocationForSelectorResult>("CSS.getLocationForSelector", params, GetLocationForSelectorResultSchema); }
  export type TrackComputedStyleUpdatesForNodeParams = { "nodeId"?: DOM.NodeId };
  export type TrackComputedStyleUpdatesForNodeResult = {  };
  const TrackComputedStyleUpdatesForNodeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function trackComputedStyleUpdatesForNode(params: TrackComputedStyleUpdatesForNodeParams = {}): CdpCommand<TrackComputedStyleUpdatesForNodeResult> { return cdpCommand<TrackComputedStyleUpdatesForNodeResult>("CSS.trackComputedStyleUpdatesForNode", params, TrackComputedStyleUpdatesForNodeResultSchema); }
  export type TrackComputedStyleUpdatesParams = { "propertiesToTrack": Array<CSS.CSSComputedStyleProperty> };
  export type TrackComputedStyleUpdatesResult = {  };
  const TrackComputedStyleUpdatesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function trackComputedStyleUpdates(params: TrackComputedStyleUpdatesParams): CdpCommand<TrackComputedStyleUpdatesResult> { return cdpCommand<TrackComputedStyleUpdatesResult>("CSS.trackComputedStyleUpdates", params, TrackComputedStyleUpdatesResultSchema); }
  export type TakeComputedStyleUpdatesParams = {  };
  export type TakeComputedStyleUpdatesResult = { "nodeIds": Array<DOM.NodeId> };
  const TakeComputedStyleUpdatesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodeIds": S.Array(S.suspend(() => DOM.NodeIdSchema)) });
  export function takeComputedStyleUpdates(params: TakeComputedStyleUpdatesParams = {}): CdpCommand<TakeComputedStyleUpdatesResult> { return cdpCommand<TakeComputedStyleUpdatesResult>("CSS.takeComputedStyleUpdates", params, TakeComputedStyleUpdatesResultSchema); }
  export type SetEffectivePropertyValueForNodeParams = { "nodeId": DOM.NodeId; "propertyName": string; "value": string };
  export type SetEffectivePropertyValueForNodeResult = {  };
  const SetEffectivePropertyValueForNodeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setEffectivePropertyValueForNode(params: SetEffectivePropertyValueForNodeParams): CdpCommand<SetEffectivePropertyValueForNodeResult> { return cdpCommand<SetEffectivePropertyValueForNodeResult>("CSS.setEffectivePropertyValueForNode", params, SetEffectivePropertyValueForNodeResultSchema); }
  export type SetPropertyRulePropertyNameParams = { "styleSheetId": DOM.StyleSheetId; "range": CSS.SourceRange; "propertyName": string };
  export type SetPropertyRulePropertyNameResult = { "propertyName": CSS.Value };
  const SetPropertyRulePropertyNameResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "propertyName": S.suspend(() => CSS.ValueSchema) });
  export function setPropertyRulePropertyName(params: SetPropertyRulePropertyNameParams): CdpCommand<SetPropertyRulePropertyNameResult> { return cdpCommand<SetPropertyRulePropertyNameResult>("CSS.setPropertyRulePropertyName", params, SetPropertyRulePropertyNameResultSchema); }
  export type SetKeyframeKeyParams = { "styleSheetId": DOM.StyleSheetId; "range": CSS.SourceRange; "keyText": string };
  export type SetKeyframeKeyResult = { "keyText": CSS.Value };
  const SetKeyframeKeyResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "keyText": S.suspend(() => CSS.ValueSchema) });
  export function setKeyframeKey(params: SetKeyframeKeyParams): CdpCommand<SetKeyframeKeyResult> { return cdpCommand<SetKeyframeKeyResult>("CSS.setKeyframeKey", params, SetKeyframeKeyResultSchema); }
  export type SetMediaTextParams = { "styleSheetId": DOM.StyleSheetId; "range": CSS.SourceRange; "text": string };
  export type SetMediaTextResult = { "media": CSS.CSSMedia };
  const SetMediaTextResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "media": S.suspend(() => CSS.CSSMediaSchema) });
  export function setMediaText(params: SetMediaTextParams): CdpCommand<SetMediaTextResult> { return cdpCommand<SetMediaTextResult>("CSS.setMediaText", params, SetMediaTextResultSchema); }
  export type SetContainerQueryTextParams = { "styleSheetId": DOM.StyleSheetId; "range": CSS.SourceRange; "text": string };
  export type SetContainerQueryTextResult = { "containerQuery": CSS.CSSContainerQuery };
  const SetContainerQueryTextResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "containerQuery": S.suspend(() => CSS.CSSContainerQuerySchema) });
  export function setContainerQueryText(params: SetContainerQueryTextParams): CdpCommand<SetContainerQueryTextResult> { return cdpCommand<SetContainerQueryTextResult>("CSS.setContainerQueryText", params, SetContainerQueryTextResultSchema); }
  export type SetSupportsTextParams = { "styleSheetId": DOM.StyleSheetId; "range": CSS.SourceRange; "text": string };
  export type SetSupportsTextResult = { "supports": CSS.CSSSupports };
  const SetSupportsTextResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "supports": S.suspend(() => CSS.CSSSupportsSchema) });
  export function setSupportsText(params: SetSupportsTextParams): CdpCommand<SetSupportsTextResult> { return cdpCommand<SetSupportsTextResult>("CSS.setSupportsText", params, SetSupportsTextResultSchema); }
  export type SetScopeTextParams = { "styleSheetId": DOM.StyleSheetId; "range": CSS.SourceRange; "text": string };
  export type SetScopeTextResult = { "scope": CSS.CSSScope };
  const SetScopeTextResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "scope": S.suspend(() => CSS.CSSScopeSchema) });
  export function setScopeText(params: SetScopeTextParams): CdpCommand<SetScopeTextResult> { return cdpCommand<SetScopeTextResult>("CSS.setScopeText", params, SetScopeTextResultSchema); }
  export type SetRuleSelectorParams = { "styleSheetId": DOM.StyleSheetId; "range": CSS.SourceRange; "selector": string };
  export type SetRuleSelectorResult = { "selectorList": CSS.SelectorList };
  const SetRuleSelectorResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "selectorList": S.suspend(() => CSS.SelectorListSchema) });
  export function setRuleSelector(params: SetRuleSelectorParams): CdpCommand<SetRuleSelectorResult> { return cdpCommand<SetRuleSelectorResult>("CSS.setRuleSelector", params, SetRuleSelectorResultSchema); }
  export type SetStyleSheetTextParams = { "styleSheetId": DOM.StyleSheetId; "text": string };
  export type SetStyleSheetTextResult = { "sourceMapURL"?: string };
  const SetStyleSheetTextResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "sourceMapURL": S.optionalKey(S.String) });
  export function setStyleSheetText(params: SetStyleSheetTextParams): CdpCommand<SetStyleSheetTextResult> { return cdpCommand<SetStyleSheetTextResult>("CSS.setStyleSheetText", params, SetStyleSheetTextResultSchema); }
  export type SetStyleTextsParams = { "edits": Array<CSS.StyleDeclarationEdit>; "nodeForPropertySyntaxValidation"?: DOM.NodeId };
  export type SetStyleTextsResult = { "styles": Array<CSS.CSSStyle> };
  const SetStyleTextsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "styles": S.Array(S.suspend(() => CSS.CSSStyleSchema)) });
  export function setStyleTexts(params: SetStyleTextsParams): CdpCommand<SetStyleTextsResult> { return cdpCommand<SetStyleTextsResult>("CSS.setStyleTexts", params, SetStyleTextsResultSchema); }
  export type StartRuleUsageTrackingParams = {  };
  export type StartRuleUsageTrackingResult = {  };
  const StartRuleUsageTrackingResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function startRuleUsageTracking(params: StartRuleUsageTrackingParams = {}): CdpCommand<StartRuleUsageTrackingResult> { return cdpCommand<StartRuleUsageTrackingResult>("CSS.startRuleUsageTracking", params, StartRuleUsageTrackingResultSchema); }
  export type StopRuleUsageTrackingParams = {  };
  export type StopRuleUsageTrackingResult = { "ruleUsage": Array<CSS.RuleUsage> };
  const StopRuleUsageTrackingResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "ruleUsage": S.Array(S.suspend(() => CSS.RuleUsageSchema)) });
  export function stopRuleUsageTracking(params: StopRuleUsageTrackingParams = {}): CdpCommand<StopRuleUsageTrackingResult> { return cdpCommand<StopRuleUsageTrackingResult>("CSS.stopRuleUsageTracking", params, StopRuleUsageTrackingResultSchema); }
  export type TakeCoverageDeltaParams = {  };
  export type TakeCoverageDeltaResult = { "coverage": Array<CSS.RuleUsage>; "timestamp": number };
  const TakeCoverageDeltaResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "coverage": S.Array(S.suspend(() => CSS.RuleUsageSchema)), "timestamp": S.Finite });
  export function takeCoverageDelta(params: TakeCoverageDeltaParams = {}): CdpCommand<TakeCoverageDeltaResult> { return cdpCommand<TakeCoverageDeltaResult>("CSS.takeCoverageDelta", params, TakeCoverageDeltaResultSchema); }
  export type SetLocalFontsEnabledParams = { "enabled": boolean };
  export type SetLocalFontsEnabledResult = {  };
  const SetLocalFontsEnabledResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setLocalFontsEnabled(params: SetLocalFontsEnabledParams): CdpCommand<SetLocalFontsEnabledResult> { return cdpCommand<SetLocalFontsEnabledResult>("CSS.setLocalFontsEnabled", params, SetLocalFontsEnabledResultSchema); }
  export const events = {
    fontsUpdated: cdpEvent<{ "font"?: CSS.FontFace }>("CSS.fontsUpdated", S.Struct({ "font": S.optionalKey(S.suspend(() => CSS.FontFaceSchema)) })),
    mediaQueryResultChanged: cdpEvent<{  }>("CSS.mediaQueryResultChanged", S.Struct({  })),
    styleSheetAdded: cdpEvent<{ "header": CSS.CSSStyleSheetHeader }>("CSS.styleSheetAdded", S.Struct({ "header": S.suspend(() => CSS.CSSStyleSheetHeaderSchema) })),
    styleSheetChanged: cdpEvent<{ "styleSheetId": DOM.StyleSheetId }>("CSS.styleSheetChanged", S.Struct({ "styleSheetId": S.suspend(() => DOM.StyleSheetIdSchema) })),
    styleSheetRemoved: cdpEvent<{ "styleSheetId": DOM.StyleSheetId }>("CSS.styleSheetRemoved", S.Struct({ "styleSheetId": S.suspend(() => DOM.StyleSheetIdSchema) })),
    computedStyleUpdated: cdpEvent<{ "nodeId": DOM.NodeId }>("CSS.computedStyleUpdated", S.Struct({ "nodeId": S.suspend(() => DOM.NodeIdSchema) })),
  };
}
export namespace CacheStorage {
  export type CacheId = string;
  export const CacheIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseCacheId(value: unknown): CacheId { return decodeProtocol<CacheId>("CacheStorage.CacheId", CacheIdSchema, value); }
  export type CachedResponseType = "basic" | "cors" | "default" | "error" | "opaqueResponse" | "opaqueRedirect";
  export const CachedResponseTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["basic","cors","default","error","opaqueResponse","opaqueRedirect"]);
  export function parseCachedResponseType(value: unknown): CachedResponseType { return decodeProtocol<CachedResponseType>("CacheStorage.CachedResponseType", CachedResponseTypeSchema, value); }
  export type DataEntry = { "requestURL": string; "requestMethod": string; "requestHeaders": Array<CacheStorage.Header>; "responseTime": number; "responseStatus": number; "responseStatusText": string; "responseType": CacheStorage.CachedResponseType; "responseHeaders": Array<CacheStorage.Header> };
  export const DataEntrySchema: S.ConstraintDecoder<unknown> = S.Struct({ "requestURL": S.String, "requestMethod": S.String, "requestHeaders": S.Array(S.suspend(() => CacheStorage.HeaderSchema)), "responseTime": S.Finite, "responseStatus": S.Int, "responseStatusText": S.String, "responseType": S.suspend(() => CacheStorage.CachedResponseTypeSchema), "responseHeaders": S.Array(S.suspend(() => CacheStorage.HeaderSchema)) });
  export function parseDataEntry(value: unknown): DataEntry { return decodeProtocol<DataEntry>("CacheStorage.DataEntry", DataEntrySchema, value); }
  export type Cache = { "cacheId": CacheStorage.CacheId; "securityOrigin": string; "storageKey": string; "storageBucket"?: Storage.StorageBucket; "cacheName": string };
  export const CacheSchema: S.ConstraintDecoder<unknown> = S.Struct({ "cacheId": S.suspend(() => CacheStorage.CacheIdSchema), "securityOrigin": S.String, "storageKey": S.String, "storageBucket": S.optionalKey(S.suspend(() => Storage.StorageBucketSchema)), "cacheName": S.String });
  export function parseCache(value: unknown): Cache { return decodeProtocol<Cache>("CacheStorage.Cache", CacheSchema, value); }
  export type Header = { "name": string; "value": string };
  export const HeaderSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "value": S.String });
  export function parseHeader(value: unknown): Header { return decodeProtocol<Header>("CacheStorage.Header", HeaderSchema, value); }
  export type CachedResponse = { "body": string };
  export const CachedResponseSchema: S.ConstraintDecoder<unknown> = S.Struct({ "body": S.String });
  export function parseCachedResponse(value: unknown): CachedResponse { return decodeProtocol<CachedResponse>("CacheStorage.CachedResponse", CachedResponseSchema, value); }
  export type DeleteCacheParams = { "cacheId": CacheStorage.CacheId };
  export type DeleteCacheResult = {  };
  const DeleteCacheResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function deleteCache(params: DeleteCacheParams): CdpCommand<DeleteCacheResult> { return cdpCommand<DeleteCacheResult>("CacheStorage.deleteCache", params, DeleteCacheResultSchema); }
  export type DeleteEntryParams = { "cacheId": CacheStorage.CacheId; "request": string };
  export type DeleteEntryResult = {  };
  const DeleteEntryResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function deleteEntry(params: DeleteEntryParams): CdpCommand<DeleteEntryResult> { return cdpCommand<DeleteEntryResult>("CacheStorage.deleteEntry", params, DeleteEntryResultSchema); }
  export type RequestCacheNamesParams = { "securityOrigin"?: string; "storageKey"?: string; "storageBucket"?: Storage.StorageBucket };
  export type RequestCacheNamesResult = { "caches": Array<CacheStorage.Cache> };
  const RequestCacheNamesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "caches": S.Array(S.suspend(() => CacheStorage.CacheSchema)) });
  export function requestCacheNames(params: RequestCacheNamesParams = {}): CdpCommand<RequestCacheNamesResult> { return cdpCommand<RequestCacheNamesResult>("CacheStorage.requestCacheNames", params, RequestCacheNamesResultSchema); }
  export type RequestCachedResponseParams = { "cacheId": CacheStorage.CacheId; "requestURL": string; "requestHeaders": Array<CacheStorage.Header> };
  export type RequestCachedResponseResult = { "response": CacheStorage.CachedResponse };
  const RequestCachedResponseResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "response": S.suspend(() => CacheStorage.CachedResponseSchema) });
  export function requestCachedResponse(params: RequestCachedResponseParams): CdpCommand<RequestCachedResponseResult> { return cdpCommand<RequestCachedResponseResult>("CacheStorage.requestCachedResponse", params, RequestCachedResponseResultSchema); }
  export type RequestEntriesParams = { "cacheId": CacheStorage.CacheId; "skipCount"?: number; "pageSize"?: number; "pathFilter"?: string };
  export type RequestEntriesResult = { "cacheDataEntries": Array<CacheStorage.DataEntry>; "returnCount": number };
  const RequestEntriesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "cacheDataEntries": S.Array(S.suspend(() => CacheStorage.DataEntrySchema)), "returnCount": S.Finite });
  export function requestEntries(params: RequestEntriesParams): CdpCommand<RequestEntriesResult> { return cdpCommand<RequestEntriesResult>("CacheStorage.requestEntries", params, RequestEntriesResultSchema); }
  export const events = {
  };
}
export namespace Cast {
  export type Sink = { "name": string; "id": string; "session"?: string };
  export const SinkSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "id": S.String, "session": S.optionalKey(S.String) });
  export function parseSink(value: unknown): Sink { return decodeProtocol<Sink>("Cast.Sink", SinkSchema, value); }
  export type EnableParams = { "presentationUrl"?: string };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("Cast.enable", params, EnableResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("Cast.disable", params, DisableResultSchema); }
  export type SetSinkToUseParams = { "sinkName": string };
  export type SetSinkToUseResult = {  };
  const SetSinkToUseResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setSinkToUse(params: SetSinkToUseParams): CdpCommand<SetSinkToUseResult> { return cdpCommand<SetSinkToUseResult>("Cast.setSinkToUse", params, SetSinkToUseResultSchema); }
  export type StartDesktopMirroringParams = { "sinkName": string };
  export type StartDesktopMirroringResult = {  };
  const StartDesktopMirroringResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function startDesktopMirroring(params: StartDesktopMirroringParams): CdpCommand<StartDesktopMirroringResult> { return cdpCommand<StartDesktopMirroringResult>("Cast.startDesktopMirroring", params, StartDesktopMirroringResultSchema); }
  export type StartTabMirroringParams = { "sinkName": string };
  export type StartTabMirroringResult = {  };
  const StartTabMirroringResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function startTabMirroring(params: StartTabMirroringParams): CdpCommand<StartTabMirroringResult> { return cdpCommand<StartTabMirroringResult>("Cast.startTabMirroring", params, StartTabMirroringResultSchema); }
  export type StopCastingParams = { "sinkName": string };
  export type StopCastingResult = {  };
  const StopCastingResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function stopCasting(params: StopCastingParams): CdpCommand<StopCastingResult> { return cdpCommand<StopCastingResult>("Cast.stopCasting", params, StopCastingResultSchema); }
  export const events = {
    sinksUpdated: cdpEvent<{ "sinks": Array<Cast.Sink> }>("Cast.sinksUpdated", S.Struct({ "sinks": S.Array(S.suspend(() => Cast.SinkSchema)) })),
    issueUpdated: cdpEvent<{ "issueMessage": string }>("Cast.issueUpdated", S.Struct({ "issueMessage": S.String })),
  };
}
export namespace DOM {
  export type NodeId = number;
  export const NodeIdSchema: S.ConstraintDecoder<unknown> = S.Int;
  export function parseNodeId(value: unknown): NodeId { return decodeProtocol<NodeId>("DOM.NodeId", NodeIdSchema, value); }
  export type BackendNodeId = number;
  export const BackendNodeIdSchema: S.ConstraintDecoder<unknown> = S.Int;
  export function parseBackendNodeId(value: unknown): BackendNodeId { return decodeProtocol<BackendNodeId>("DOM.BackendNodeId", BackendNodeIdSchema, value); }
  export type StyleSheetId = string;
  export const StyleSheetIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseStyleSheetId(value: unknown): StyleSheetId { return decodeProtocol<StyleSheetId>("DOM.StyleSheetId", StyleSheetIdSchema, value); }
  export type BackendNode = { "nodeType": number; "nodeName": string; "backendNodeId": DOM.BackendNodeId };
  export const BackendNodeSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodeType": S.Int, "nodeName": S.String, "backendNodeId": S.suspend(() => DOM.BackendNodeIdSchema) });
  export function parseBackendNode(value: unknown): BackendNode { return decodeProtocol<BackendNode>("DOM.BackendNode", BackendNodeSchema, value); }
  export type PseudoType = "first-line" | "first-letter" | "checkmark" | "before" | "after" | "picker-icon" | "interest-hint" | "marker" | "backdrop" | "column" | "selection" | "search-text" | "target-text" | "spelling-error" | "grammar-error" | "highlight" | "first-line-inherited" | "scroll-marker" | "scroll-marker-group" | "scroll-button" | "scrollbar" | "scrollbar-thumb" | "scrollbar-button" | "scrollbar-track" | "scrollbar-track-piece" | "scrollbar-corner" | "resizer" | "input-list-button" | "view-transition" | "view-transition-group" | "view-transition-image-pair" | "view-transition-group-children" | "view-transition-old" | "view-transition-new" | "placeholder" | "file-selector-button" | "details-content" | "picker" | "permission-icon" | "overscroll-area-parent";
  export const PseudoTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["first-line","first-letter","checkmark","before","after","picker-icon","interest-hint","marker","backdrop","column","selection","search-text","target-text","spelling-error","grammar-error","highlight","first-line-inherited","scroll-marker","scroll-marker-group","scroll-button","scrollbar","scrollbar-thumb","scrollbar-button","scrollbar-track","scrollbar-track-piece","scrollbar-corner","resizer","input-list-button","view-transition","view-transition-group","view-transition-image-pair","view-transition-group-children","view-transition-old","view-transition-new","placeholder","file-selector-button","details-content","picker","permission-icon","overscroll-area-parent"]);
  export function parsePseudoType(value: unknown): PseudoType { return decodeProtocol<PseudoType>("DOM.PseudoType", PseudoTypeSchema, value); }
  export type ShadowRootType = "user-agent" | "open" | "closed";
  export const ShadowRootTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["user-agent","open","closed"]);
  export function parseShadowRootType(value: unknown): ShadowRootType { return decodeProtocol<ShadowRootType>("DOM.ShadowRootType", ShadowRootTypeSchema, value); }
  export type CompatibilityMode = "QuirksMode" | "LimitedQuirksMode" | "NoQuirksMode";
  export const CompatibilityModeSchema: S.ConstraintDecoder<unknown> = S.Literals(["QuirksMode","LimitedQuirksMode","NoQuirksMode"]);
  export function parseCompatibilityMode(value: unknown): CompatibilityMode { return decodeProtocol<CompatibilityMode>("DOM.CompatibilityMode", CompatibilityModeSchema, value); }
  export type PhysicalAxes = "Horizontal" | "Vertical" | "Both";
  export const PhysicalAxesSchema: S.ConstraintDecoder<unknown> = S.Literals(["Horizontal","Vertical","Both"]);
  export function parsePhysicalAxes(value: unknown): PhysicalAxes { return decodeProtocol<PhysicalAxes>("DOM.PhysicalAxes", PhysicalAxesSchema, value); }
  export type LogicalAxes = "Inline" | "Block" | "Both";
  export const LogicalAxesSchema: S.ConstraintDecoder<unknown> = S.Literals(["Inline","Block","Both"]);
  export function parseLogicalAxes(value: unknown): LogicalAxes { return decodeProtocol<LogicalAxes>("DOM.LogicalAxes", LogicalAxesSchema, value); }
  export type ScrollOrientation = "horizontal" | "vertical";
  export const ScrollOrientationSchema: S.ConstraintDecoder<unknown> = S.Literals(["horizontal","vertical"]);
  export function parseScrollOrientation(value: unknown): ScrollOrientation { return decodeProtocol<ScrollOrientation>("DOM.ScrollOrientation", ScrollOrientationSchema, value); }
  export type Node = { "nodeId": DOM.NodeId; "parentId"?: DOM.NodeId; "backendNodeId": DOM.BackendNodeId; "nodeType": number; "nodeName": string; "localName": string; "nodeValue": string; "childNodeCount"?: number; "children"?: Array<DOM.Node>; "attributes"?: Array<string>; "documentURL"?: string; "baseURL"?: string; "publicId"?: string; "systemId"?: string; "internalSubset"?: string; "xmlVersion"?: string; "name"?: string; "value"?: string; "pseudoType"?: DOM.PseudoType; "pseudoIdentifier"?: string; "shadowRootType"?: DOM.ShadowRootType; "frameId"?: Page.FrameId; "contentDocument"?: DOM.Node; "shadowRoots"?: Array<DOM.Node>; "templateContent"?: DOM.Node; "pseudoElements"?: Array<DOM.Node>; "importedDocument"?: DOM.Node; "distributedNodes"?: Array<DOM.BackendNode>; "isSVG"?: boolean; "compatibilityMode"?: DOM.CompatibilityMode; "assignedSlot"?: DOM.BackendNode; "isScrollable"?: boolean; "affectedByStartingStyles"?: boolean; "adoptedStyleSheets"?: Array<DOM.StyleSheetId> };
  export const NodeSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodeId": S.suspend(() => DOM.NodeIdSchema), "parentId": S.optionalKey(S.suspend(() => DOM.NodeIdSchema)), "backendNodeId": S.suspend(() => DOM.BackendNodeIdSchema), "nodeType": S.Int, "nodeName": S.String, "localName": S.String, "nodeValue": S.String, "childNodeCount": S.optionalKey(S.Int), "children": S.optionalKey(S.Array(S.suspend(() => DOM.NodeSchema))), "attributes": S.optionalKey(S.Array(S.String)), "documentURL": S.optionalKey(S.String), "baseURL": S.optionalKey(S.String), "publicId": S.optionalKey(S.String), "systemId": S.optionalKey(S.String), "internalSubset": S.optionalKey(S.String), "xmlVersion": S.optionalKey(S.String), "name": S.optionalKey(S.String), "value": S.optionalKey(S.String), "pseudoType": S.optionalKey(S.suspend(() => DOM.PseudoTypeSchema)), "pseudoIdentifier": S.optionalKey(S.String), "shadowRootType": S.optionalKey(S.suspend(() => DOM.ShadowRootTypeSchema)), "frameId": S.optionalKey(S.suspend(() => Page.FrameIdSchema)), "contentDocument": S.optionalKey(S.suspend(() => DOM.NodeSchema)), "shadowRoots": S.optionalKey(S.Array(S.suspend(() => DOM.NodeSchema))), "templateContent": S.optionalKey(S.suspend(() => DOM.NodeSchema)), "pseudoElements": S.optionalKey(S.Array(S.suspend(() => DOM.NodeSchema))), "importedDocument": S.optionalKey(S.suspend(() => DOM.NodeSchema)), "distributedNodes": S.optionalKey(S.Array(S.suspend(() => DOM.BackendNodeSchema))), "isSVG": S.optionalKey(S.Boolean), "compatibilityMode": S.optionalKey(S.suspend(() => DOM.CompatibilityModeSchema)), "assignedSlot": S.optionalKey(S.suspend(() => DOM.BackendNodeSchema)), "isScrollable": S.optionalKey(S.Boolean), "affectedByStartingStyles": S.optionalKey(S.Boolean), "adoptedStyleSheets": S.optionalKey(S.Array(S.suspend(() => DOM.StyleSheetIdSchema))) });
  export function parseNode(value: unknown): Node { return decodeProtocol<Node>("DOM.Node", NodeSchema, value); }
  export type DetachedElementInfo = { "treeNode": DOM.Node; "retainedNodeIds": Array<DOM.NodeId> };
  export const DetachedElementInfoSchema: S.ConstraintDecoder<unknown> = S.Struct({ "treeNode": S.suspend(() => DOM.NodeSchema), "retainedNodeIds": S.Array(S.suspend(() => DOM.NodeIdSchema)) });
  export function parseDetachedElementInfo(value: unknown): DetachedElementInfo { return decodeProtocol<DetachedElementInfo>("DOM.DetachedElementInfo", DetachedElementInfoSchema, value); }
  export type RGBA = { "r": number; "g": number; "b": number; "a"?: number };
  export const RGBASchema: S.ConstraintDecoder<unknown> = S.Struct({ "r": S.Int, "g": S.Int, "b": S.Int, "a": S.optionalKey(S.Finite) });
  export function parseRGBA(value: unknown): RGBA { return decodeProtocol<RGBA>("DOM.RGBA", RGBASchema, value); }
  export type Quad = Array<number>;
  export const QuadSchema: S.ConstraintDecoder<unknown> = S.Array(S.Finite);
  export function parseQuad(value: unknown): Quad { return decodeProtocol<Quad>("DOM.Quad", QuadSchema, value); }
  export type BoxModel = { "content": DOM.Quad; "padding": DOM.Quad; "border": DOM.Quad; "margin": DOM.Quad; "width": number; "height": number; "shapeOutside"?: DOM.ShapeOutsideInfo };
  export const BoxModelSchema: S.ConstraintDecoder<unknown> = S.Struct({ "content": S.suspend(() => DOM.QuadSchema), "padding": S.suspend(() => DOM.QuadSchema), "border": S.suspend(() => DOM.QuadSchema), "margin": S.suspend(() => DOM.QuadSchema), "width": S.Int, "height": S.Int, "shapeOutside": S.optionalKey(S.suspend(() => DOM.ShapeOutsideInfoSchema)) });
  export function parseBoxModel(value: unknown): BoxModel { return decodeProtocol<BoxModel>("DOM.BoxModel", BoxModelSchema, value); }
  export type ShapeOutsideInfo = { "bounds": DOM.Quad; "shape": Array<JSONValue>; "marginShape": Array<JSONValue> };
  export const ShapeOutsideInfoSchema: S.ConstraintDecoder<unknown> = S.Struct({ "bounds": S.suspend(() => DOM.QuadSchema), "shape": S.Array(S.MutableJson), "marginShape": S.Array(S.MutableJson) });
  export function parseShapeOutsideInfo(value: unknown): ShapeOutsideInfo { return decodeProtocol<ShapeOutsideInfo>("DOM.ShapeOutsideInfo", ShapeOutsideInfoSchema, value); }
  export type Rect = { "x": number; "y": number; "width": number; "height": number };
  export const RectSchema: S.ConstraintDecoder<unknown> = S.Struct({ "x": S.Finite, "y": S.Finite, "width": S.Finite, "height": S.Finite });
  export function parseRect(value: unknown): Rect { return decodeProtocol<Rect>("DOM.Rect", RectSchema, value); }
  export type CSSComputedStyleProperty = { "name": string; "value": string };
  export const CSSComputedStylePropertySchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "value": S.String });
  export function parseCSSComputedStyleProperty(value: unknown): CSSComputedStyleProperty { return decodeProtocol<CSSComputedStyleProperty>("DOM.CSSComputedStyleProperty", CSSComputedStylePropertySchema, value); }
  export type CollectClassNamesFromSubtreeParams = { "nodeId": DOM.NodeId };
  export type CollectClassNamesFromSubtreeResult = { "classNames": Array<string> };
  const CollectClassNamesFromSubtreeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "classNames": S.Array(S.String) });
  export function collectClassNamesFromSubtree(params: CollectClassNamesFromSubtreeParams): CdpCommand<CollectClassNamesFromSubtreeResult> { return cdpCommand<CollectClassNamesFromSubtreeResult>("DOM.collectClassNamesFromSubtree", params, CollectClassNamesFromSubtreeResultSchema); }
  export type CopyToParams = { "nodeId": DOM.NodeId; "targetNodeId": DOM.NodeId; "insertBeforeNodeId"?: DOM.NodeId };
  export type CopyToResult = { "nodeId": DOM.NodeId };
  const CopyToResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodeId": S.suspend(() => DOM.NodeIdSchema) });
  export function copyTo(params: CopyToParams): CdpCommand<CopyToResult> { return cdpCommand<CopyToResult>("DOM.copyTo", params, CopyToResultSchema); }
  export type DescribeNodeParams = { "nodeId"?: DOM.NodeId; "backendNodeId"?: DOM.BackendNodeId; "objectId"?: Runtime.RemoteObjectId; "depth"?: number; "pierce"?: boolean };
  export type DescribeNodeResult = { "node": DOM.Node };
  const DescribeNodeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "node": S.suspend(() => DOM.NodeSchema) });
  export function describeNode(params: DescribeNodeParams = {}): CdpCommand<DescribeNodeResult> { return cdpCommand<DescribeNodeResult>("DOM.describeNode", params, DescribeNodeResultSchema); }
  export type ScrollIntoViewIfNeededParams = { "nodeId"?: DOM.NodeId; "backendNodeId"?: DOM.BackendNodeId; "objectId"?: Runtime.RemoteObjectId; "rect"?: DOM.Rect };
  export type ScrollIntoViewIfNeededResult = {  };
  const ScrollIntoViewIfNeededResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function scrollIntoViewIfNeeded(params: ScrollIntoViewIfNeededParams = {}): CdpCommand<ScrollIntoViewIfNeededResult> { return cdpCommand<ScrollIntoViewIfNeededResult>("DOM.scrollIntoViewIfNeeded", params, ScrollIntoViewIfNeededResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("DOM.disable", params, DisableResultSchema); }
  export type DiscardSearchResultsParams = { "searchId": string };
  export type DiscardSearchResultsResult = {  };
  const DiscardSearchResultsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function discardSearchResults(params: DiscardSearchResultsParams): CdpCommand<DiscardSearchResultsResult> { return cdpCommand<DiscardSearchResultsResult>("DOM.discardSearchResults", params, DiscardSearchResultsResultSchema); }
  export type EnableParams = { "includeWhitespace"?: "none" | "all" };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("DOM.enable", params, EnableResultSchema); }
  export type FocusParams = { "nodeId"?: DOM.NodeId; "backendNodeId"?: DOM.BackendNodeId; "objectId"?: Runtime.RemoteObjectId };
  export type FocusResult = {  };
  const FocusResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function focus(params: FocusParams = {}): CdpCommand<FocusResult> { return cdpCommand<FocusResult>("DOM.focus", params, FocusResultSchema); }
  export type GetAttributesParams = { "nodeId": DOM.NodeId };
  export type GetAttributesResult = { "attributes": Array<string> };
  const GetAttributesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "attributes": S.Array(S.String) });
  export function getAttributes(params: GetAttributesParams): CdpCommand<GetAttributesResult> { return cdpCommand<GetAttributesResult>("DOM.getAttributes", params, GetAttributesResultSchema); }
  export type GetBoxModelParams = { "nodeId"?: DOM.NodeId; "backendNodeId"?: DOM.BackendNodeId; "objectId"?: Runtime.RemoteObjectId };
  export type GetBoxModelResult = { "model": DOM.BoxModel };
  const GetBoxModelResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "model": S.suspend(() => DOM.BoxModelSchema) });
  export function getBoxModel(params: GetBoxModelParams = {}): CdpCommand<GetBoxModelResult> { return cdpCommand<GetBoxModelResult>("DOM.getBoxModel", params, GetBoxModelResultSchema); }
  export type GetContentQuadsParams = { "nodeId"?: DOM.NodeId; "backendNodeId"?: DOM.BackendNodeId; "objectId"?: Runtime.RemoteObjectId };
  export type GetContentQuadsResult = { "quads": Array<DOM.Quad> };
  const GetContentQuadsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "quads": S.Array(S.suspend(() => DOM.QuadSchema)) });
  export function getContentQuads(params: GetContentQuadsParams = {}): CdpCommand<GetContentQuadsResult> { return cdpCommand<GetContentQuadsResult>("DOM.getContentQuads", params, GetContentQuadsResultSchema); }
  export type GetDocumentParams = { "depth"?: number; "pierce"?: boolean };
  export type GetDocumentResult = { "root": DOM.Node };
  const GetDocumentResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "root": S.suspend(() => DOM.NodeSchema) });
  export function getDocument(params: GetDocumentParams = {}): CdpCommand<GetDocumentResult> { return cdpCommand<GetDocumentResult>("DOM.getDocument", params, GetDocumentResultSchema); }
  export type GetFlattenedDocumentParams = { "depth"?: number; "pierce"?: boolean };
  export type GetFlattenedDocumentResult = { "nodes": Array<DOM.Node> };
  const GetFlattenedDocumentResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodes": S.Array(S.suspend(() => DOM.NodeSchema)) });
  export function getFlattenedDocument(params: GetFlattenedDocumentParams = {}): CdpCommand<GetFlattenedDocumentResult> { return cdpCommand<GetFlattenedDocumentResult>("DOM.getFlattenedDocument", params, GetFlattenedDocumentResultSchema); }
  export type GetNodesForSubtreeByStyleParams = { "nodeId": DOM.NodeId; "computedStyles": Array<DOM.CSSComputedStyleProperty>; "pierce"?: boolean };
  export type GetNodesForSubtreeByStyleResult = { "nodeIds": Array<DOM.NodeId> };
  const GetNodesForSubtreeByStyleResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodeIds": S.Array(S.suspend(() => DOM.NodeIdSchema)) });
  export function getNodesForSubtreeByStyle(params: GetNodesForSubtreeByStyleParams): CdpCommand<GetNodesForSubtreeByStyleResult> { return cdpCommand<GetNodesForSubtreeByStyleResult>("DOM.getNodesForSubtreeByStyle", params, GetNodesForSubtreeByStyleResultSchema); }
  export type GetNodeForLocationParams = { "x": number; "y": number; "includeUserAgentShadowDOM"?: boolean; "ignorePointerEventsNone"?: boolean };
  export type GetNodeForLocationResult = { "backendNodeId": DOM.BackendNodeId; "frameId": Page.FrameId; "nodeId"?: DOM.NodeId };
  const GetNodeForLocationResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "backendNodeId": S.suspend(() => DOM.BackendNodeIdSchema), "frameId": S.suspend(() => Page.FrameIdSchema), "nodeId": S.optionalKey(S.suspend(() => DOM.NodeIdSchema)) });
  export function getNodeForLocation(params: GetNodeForLocationParams): CdpCommand<GetNodeForLocationResult> { return cdpCommand<GetNodeForLocationResult>("DOM.getNodeForLocation", params, GetNodeForLocationResultSchema); }
  export type GetOuterHTMLParams = { "nodeId"?: DOM.NodeId; "backendNodeId"?: DOM.BackendNodeId; "objectId"?: Runtime.RemoteObjectId; "includeShadowDOM"?: boolean };
  export type GetOuterHTMLResult = { "outerHTML": string };
  const GetOuterHTMLResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "outerHTML": S.String });
  export function getOuterHTML(params: GetOuterHTMLParams = {}): CdpCommand<GetOuterHTMLResult> { return cdpCommand<GetOuterHTMLResult>("DOM.getOuterHTML", params, GetOuterHTMLResultSchema); }
  export type GetRelayoutBoundaryParams = { "nodeId": DOM.NodeId };
  export type GetRelayoutBoundaryResult = { "nodeId": DOM.NodeId };
  const GetRelayoutBoundaryResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodeId": S.suspend(() => DOM.NodeIdSchema) });
  export function getRelayoutBoundary(params: GetRelayoutBoundaryParams): CdpCommand<GetRelayoutBoundaryResult> { return cdpCommand<GetRelayoutBoundaryResult>("DOM.getRelayoutBoundary", params, GetRelayoutBoundaryResultSchema); }
  export type GetSearchResultsParams = { "searchId": string; "fromIndex": number; "toIndex": number };
  export type GetSearchResultsResult = { "nodeIds": Array<DOM.NodeId> };
  const GetSearchResultsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodeIds": S.Array(S.suspend(() => DOM.NodeIdSchema)) });
  export function getSearchResults(params: GetSearchResultsParams): CdpCommand<GetSearchResultsResult> { return cdpCommand<GetSearchResultsResult>("DOM.getSearchResults", params, GetSearchResultsResultSchema); }
  export type HideHighlightParams = {  };
  export type HideHighlightResult = {  };
  const HideHighlightResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function hideHighlight(params: HideHighlightParams = {}): CdpCommand<HideHighlightResult> { return cdpCommand<HideHighlightResult>("DOM.hideHighlight", params, HideHighlightResultSchema); }
  export type HighlightNodeParams = {  };
  export type HighlightNodeResult = {  };
  const HighlightNodeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function highlightNode(params: HighlightNodeParams = {}): CdpCommand<HighlightNodeResult> { return cdpCommand<HighlightNodeResult>("DOM.highlightNode", params, HighlightNodeResultSchema); }
  export type HighlightRectParams = {  };
  export type HighlightRectResult = {  };
  const HighlightRectResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function highlightRect(params: HighlightRectParams = {}): CdpCommand<HighlightRectResult> { return cdpCommand<HighlightRectResult>("DOM.highlightRect", params, HighlightRectResultSchema); }
  export type MarkUndoableStateParams = {  };
  export type MarkUndoableStateResult = {  };
  const MarkUndoableStateResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function markUndoableState(params: MarkUndoableStateParams = {}): CdpCommand<MarkUndoableStateResult> { return cdpCommand<MarkUndoableStateResult>("DOM.markUndoableState", params, MarkUndoableStateResultSchema); }
  export type MoveToParams = { "nodeId": DOM.NodeId; "targetNodeId": DOM.NodeId; "insertBeforeNodeId"?: DOM.NodeId };
  export type MoveToResult = { "nodeId": DOM.NodeId };
  const MoveToResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodeId": S.suspend(() => DOM.NodeIdSchema) });
  export function moveTo(params: MoveToParams): CdpCommand<MoveToResult> { return cdpCommand<MoveToResult>("DOM.moveTo", params, MoveToResultSchema); }
  export type PerformSearchParams = { "query": string; "includeUserAgentShadowDOM"?: boolean };
  export type PerformSearchResult = { "searchId": string; "resultCount": number };
  const PerformSearchResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "searchId": S.String, "resultCount": S.Int });
  export function performSearch(params: PerformSearchParams): CdpCommand<PerformSearchResult> { return cdpCommand<PerformSearchResult>("DOM.performSearch", params, PerformSearchResultSchema); }
  export type PushNodeByPathToFrontendParams = { "path": string };
  export type PushNodeByPathToFrontendResult = { "nodeId": DOM.NodeId };
  const PushNodeByPathToFrontendResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodeId": S.suspend(() => DOM.NodeIdSchema) });
  export function pushNodeByPathToFrontend(params: PushNodeByPathToFrontendParams): CdpCommand<PushNodeByPathToFrontendResult> { return cdpCommand<PushNodeByPathToFrontendResult>("DOM.pushNodeByPathToFrontend", params, PushNodeByPathToFrontendResultSchema); }
  export type PushNodesByBackendIdsToFrontendParams = { "backendNodeIds": Array<DOM.BackendNodeId> };
  export type PushNodesByBackendIdsToFrontendResult = { "nodeIds": Array<DOM.NodeId> };
  const PushNodesByBackendIdsToFrontendResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodeIds": S.Array(S.suspend(() => DOM.NodeIdSchema)) });
  export function pushNodesByBackendIdsToFrontend(params: PushNodesByBackendIdsToFrontendParams): CdpCommand<PushNodesByBackendIdsToFrontendResult> { return cdpCommand<PushNodesByBackendIdsToFrontendResult>("DOM.pushNodesByBackendIdsToFrontend", params, PushNodesByBackendIdsToFrontendResultSchema); }
  export type QuerySelectorParams = { "nodeId": DOM.NodeId; "selector": string };
  export type QuerySelectorResult = { "nodeId": DOM.NodeId };
  const QuerySelectorResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodeId": S.suspend(() => DOM.NodeIdSchema) });
  export function querySelector(params: QuerySelectorParams): CdpCommand<QuerySelectorResult> { return cdpCommand<QuerySelectorResult>("DOM.querySelector", params, QuerySelectorResultSchema); }
  export type QuerySelectorAllParams = { "nodeId": DOM.NodeId; "selector": string };
  export type QuerySelectorAllResult = { "nodeIds": Array<DOM.NodeId> };
  const QuerySelectorAllResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodeIds": S.Array(S.suspend(() => DOM.NodeIdSchema)) });
  export function querySelectorAll(params: QuerySelectorAllParams): CdpCommand<QuerySelectorAllResult> { return cdpCommand<QuerySelectorAllResult>("DOM.querySelectorAll", params, QuerySelectorAllResultSchema); }
  export type GetTopLayerElementsParams = {  };
  export type GetTopLayerElementsResult = { "nodeIds": Array<DOM.NodeId> };
  const GetTopLayerElementsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodeIds": S.Array(S.suspend(() => DOM.NodeIdSchema)) });
  export function getTopLayerElements(params: GetTopLayerElementsParams = {}): CdpCommand<GetTopLayerElementsResult> { return cdpCommand<GetTopLayerElementsResult>("DOM.getTopLayerElements", params, GetTopLayerElementsResultSchema); }
  export type GetElementByRelationParams = { "nodeId": DOM.NodeId; "relation": "PopoverTarget" | "InterestTarget" | "CommandFor" };
  export type GetElementByRelationResult = { "nodeId": DOM.NodeId };
  const GetElementByRelationResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodeId": S.suspend(() => DOM.NodeIdSchema) });
  export function getElementByRelation(params: GetElementByRelationParams): CdpCommand<GetElementByRelationResult> { return cdpCommand<GetElementByRelationResult>("DOM.getElementByRelation", params, GetElementByRelationResultSchema); }
  export type RedoParams = {  };
  export type RedoResult = {  };
  const RedoResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function redo(params: RedoParams = {}): CdpCommand<RedoResult> { return cdpCommand<RedoResult>("DOM.redo", params, RedoResultSchema); }
  export type RemoveAttributeParams = { "nodeId": DOM.NodeId; "name": string };
  export type RemoveAttributeResult = {  };
  const RemoveAttributeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function removeAttribute(params: RemoveAttributeParams): CdpCommand<RemoveAttributeResult> { return cdpCommand<RemoveAttributeResult>("DOM.removeAttribute", params, RemoveAttributeResultSchema); }
  export type RemoveNodeParams = { "nodeId": DOM.NodeId };
  export type RemoveNodeResult = {  };
  const RemoveNodeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function removeNode(params: RemoveNodeParams): CdpCommand<RemoveNodeResult> { return cdpCommand<RemoveNodeResult>("DOM.removeNode", params, RemoveNodeResultSchema); }
  export type RequestChildNodesParams = { "nodeId": DOM.NodeId; "depth"?: number; "pierce"?: boolean };
  export type RequestChildNodesResult = {  };
  const RequestChildNodesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function requestChildNodes(params: RequestChildNodesParams): CdpCommand<RequestChildNodesResult> { return cdpCommand<RequestChildNodesResult>("DOM.requestChildNodes", params, RequestChildNodesResultSchema); }
  export type RequestNodeParams = { "objectId": Runtime.RemoteObjectId };
  export type RequestNodeResult = { "nodeId": DOM.NodeId };
  const RequestNodeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodeId": S.suspend(() => DOM.NodeIdSchema) });
  export function requestNode(params: RequestNodeParams): CdpCommand<RequestNodeResult> { return cdpCommand<RequestNodeResult>("DOM.requestNode", params, RequestNodeResultSchema); }
  export type ResolveNodeParams = { "nodeId"?: DOM.NodeId; "backendNodeId"?: DOM.BackendNodeId; "objectGroup"?: string; "executionContextId"?: Runtime.ExecutionContextId };
  export type ResolveNodeResult = { "object": Runtime.RemoteObject };
  const ResolveNodeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "object": S.suspend(() => Runtime.RemoteObjectSchema) });
  export function resolveNode(params: ResolveNodeParams = {}): CdpCommand<ResolveNodeResult> { return cdpCommand<ResolveNodeResult>("DOM.resolveNode", params, ResolveNodeResultSchema); }
  export type SetAttributeValueParams = { "nodeId": DOM.NodeId; "name": string; "value": string };
  export type SetAttributeValueResult = {  };
  const SetAttributeValueResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setAttributeValue(params: SetAttributeValueParams): CdpCommand<SetAttributeValueResult> { return cdpCommand<SetAttributeValueResult>("DOM.setAttributeValue", params, SetAttributeValueResultSchema); }
  export type SetAttributesAsTextParams = { "nodeId": DOM.NodeId; "text": string; "name"?: string };
  export type SetAttributesAsTextResult = {  };
  const SetAttributesAsTextResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setAttributesAsText(params: SetAttributesAsTextParams): CdpCommand<SetAttributesAsTextResult> { return cdpCommand<SetAttributesAsTextResult>("DOM.setAttributesAsText", params, SetAttributesAsTextResultSchema); }
  export type SetFileInputFilesParams = { "files": Array<string>; "nodeId"?: DOM.NodeId; "backendNodeId"?: DOM.BackendNodeId; "objectId"?: Runtime.RemoteObjectId };
  export type SetFileInputFilesResult = {  };
  const SetFileInputFilesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setFileInputFiles(params: SetFileInputFilesParams): CdpCommand<SetFileInputFilesResult> { return cdpCommand<SetFileInputFilesResult>("DOM.setFileInputFiles", params, SetFileInputFilesResultSchema); }
  export type SetNodeStackTracesEnabledParams = { "enable": boolean };
  export type SetNodeStackTracesEnabledResult = {  };
  const SetNodeStackTracesEnabledResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setNodeStackTracesEnabled(params: SetNodeStackTracesEnabledParams): CdpCommand<SetNodeStackTracesEnabledResult> { return cdpCommand<SetNodeStackTracesEnabledResult>("DOM.setNodeStackTracesEnabled", params, SetNodeStackTracesEnabledResultSchema); }
  export type GetNodeStackTracesParams = { "nodeId": DOM.NodeId };
  export type GetNodeStackTracesResult = { "creation"?: Runtime.StackTrace };
  const GetNodeStackTracesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "creation": S.optionalKey(S.suspend(() => Runtime.StackTraceSchema)) });
  export function getNodeStackTraces(params: GetNodeStackTracesParams): CdpCommand<GetNodeStackTracesResult> { return cdpCommand<GetNodeStackTracesResult>("DOM.getNodeStackTraces", params, GetNodeStackTracesResultSchema); }
  export type GetFileInfoParams = { "objectId": Runtime.RemoteObjectId };
  export type GetFileInfoResult = { "path": string };
  const GetFileInfoResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "path": S.String });
  export function getFileInfo(params: GetFileInfoParams): CdpCommand<GetFileInfoResult> { return cdpCommand<GetFileInfoResult>("DOM.getFileInfo", params, GetFileInfoResultSchema); }
  export type GetDetachedDomNodesParams = {  };
  export type GetDetachedDomNodesResult = { "detachedNodes": Array<DOM.DetachedElementInfo> };
  const GetDetachedDomNodesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "detachedNodes": S.Array(S.suspend(() => DOM.DetachedElementInfoSchema)) });
  export function getDetachedDomNodes(params: GetDetachedDomNodesParams = {}): CdpCommand<GetDetachedDomNodesResult> { return cdpCommand<GetDetachedDomNodesResult>("DOM.getDetachedDomNodes", params, GetDetachedDomNodesResultSchema); }
  export type SetInspectedNodeParams = { "nodeId": DOM.NodeId };
  export type SetInspectedNodeResult = {  };
  const SetInspectedNodeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setInspectedNode(params: SetInspectedNodeParams): CdpCommand<SetInspectedNodeResult> { return cdpCommand<SetInspectedNodeResult>("DOM.setInspectedNode", params, SetInspectedNodeResultSchema); }
  export type SetNodeNameParams = { "nodeId": DOM.NodeId; "name": string };
  export type SetNodeNameResult = { "nodeId": DOM.NodeId };
  const SetNodeNameResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodeId": S.suspend(() => DOM.NodeIdSchema) });
  export function setNodeName(params: SetNodeNameParams): CdpCommand<SetNodeNameResult> { return cdpCommand<SetNodeNameResult>("DOM.setNodeName", params, SetNodeNameResultSchema); }
  export type SetNodeValueParams = { "nodeId": DOM.NodeId; "value": string };
  export type SetNodeValueResult = {  };
  const SetNodeValueResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setNodeValue(params: SetNodeValueParams): CdpCommand<SetNodeValueResult> { return cdpCommand<SetNodeValueResult>("DOM.setNodeValue", params, SetNodeValueResultSchema); }
  export type SetOuterHTMLParams = { "nodeId": DOM.NodeId; "outerHTML": string };
  export type SetOuterHTMLResult = {  };
  const SetOuterHTMLResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setOuterHTML(params: SetOuterHTMLParams): CdpCommand<SetOuterHTMLResult> { return cdpCommand<SetOuterHTMLResult>("DOM.setOuterHTML", params, SetOuterHTMLResultSchema); }
  export type UndoParams = {  };
  export type UndoResult = {  };
  const UndoResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function undo(params: UndoParams = {}): CdpCommand<UndoResult> { return cdpCommand<UndoResult>("DOM.undo", params, UndoResultSchema); }
  export type GetFrameOwnerParams = { "frameId": Page.FrameId };
  export type GetFrameOwnerResult = { "backendNodeId": DOM.BackendNodeId; "nodeId"?: DOM.NodeId };
  const GetFrameOwnerResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "backendNodeId": S.suspend(() => DOM.BackendNodeIdSchema), "nodeId": S.optionalKey(S.suspend(() => DOM.NodeIdSchema)) });
  export function getFrameOwner(params: GetFrameOwnerParams): CdpCommand<GetFrameOwnerResult> { return cdpCommand<GetFrameOwnerResult>("DOM.getFrameOwner", params, GetFrameOwnerResultSchema); }
  export type GetContainerForNodeParams = { "nodeId": DOM.NodeId; "containerName"?: string; "physicalAxes"?: DOM.PhysicalAxes; "logicalAxes"?: DOM.LogicalAxes; "queriesScrollState"?: boolean; "queriesAnchored"?: boolean };
  export type GetContainerForNodeResult = { "nodeId"?: DOM.NodeId };
  const GetContainerForNodeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodeId": S.optionalKey(S.suspend(() => DOM.NodeIdSchema)) });
  export function getContainerForNode(params: GetContainerForNodeParams): CdpCommand<GetContainerForNodeResult> { return cdpCommand<GetContainerForNodeResult>("DOM.getContainerForNode", params, GetContainerForNodeResultSchema); }
  export type GetQueryingDescendantsForContainerParams = { "nodeId": DOM.NodeId };
  export type GetQueryingDescendantsForContainerResult = { "nodeIds": Array<DOM.NodeId> };
  const GetQueryingDescendantsForContainerResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodeIds": S.Array(S.suspend(() => DOM.NodeIdSchema)) });
  export function getQueryingDescendantsForContainer(params: GetQueryingDescendantsForContainerParams): CdpCommand<GetQueryingDescendantsForContainerResult> { return cdpCommand<GetQueryingDescendantsForContainerResult>("DOM.getQueryingDescendantsForContainer", params, GetQueryingDescendantsForContainerResultSchema); }
  export type GetAnchorElementParams = { "nodeId": DOM.NodeId; "anchorSpecifier"?: string };
  export type GetAnchorElementResult = { "nodeId": DOM.NodeId };
  const GetAnchorElementResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodeId": S.suspend(() => DOM.NodeIdSchema) });
  export function getAnchorElement(params: GetAnchorElementParams): CdpCommand<GetAnchorElementResult> { return cdpCommand<GetAnchorElementResult>("DOM.getAnchorElement", params, GetAnchorElementResultSchema); }
  export type ForceShowPopoverParams = { "nodeId": DOM.NodeId; "enable": boolean };
  export type ForceShowPopoverResult = { "nodeIds": Array<DOM.NodeId> };
  const ForceShowPopoverResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodeIds": S.Array(S.suspend(() => DOM.NodeIdSchema)) });
  export function forceShowPopover(params: ForceShowPopoverParams): CdpCommand<ForceShowPopoverResult> { return cdpCommand<ForceShowPopoverResult>("DOM.forceShowPopover", params, ForceShowPopoverResultSchema); }
  export const events = {
    attributeModified: cdpEvent<{ "nodeId": DOM.NodeId; "name": string; "value": string }>("DOM.attributeModified", S.Struct({ "nodeId": S.suspend(() => DOM.NodeIdSchema), "name": S.String, "value": S.String })),
    adoptedStyleSheetsModified: cdpEvent<{ "nodeId": DOM.NodeId; "adoptedStyleSheets": Array<DOM.StyleSheetId> }>("DOM.adoptedStyleSheetsModified", S.Struct({ "nodeId": S.suspend(() => DOM.NodeIdSchema), "adoptedStyleSheets": S.Array(S.suspend(() => DOM.StyleSheetIdSchema)) })),
    attributeRemoved: cdpEvent<{ "nodeId": DOM.NodeId; "name": string }>("DOM.attributeRemoved", S.Struct({ "nodeId": S.suspend(() => DOM.NodeIdSchema), "name": S.String })),
    characterDataModified: cdpEvent<{ "nodeId": DOM.NodeId; "characterData": string }>("DOM.characterDataModified", S.Struct({ "nodeId": S.suspend(() => DOM.NodeIdSchema), "characterData": S.String })),
    childNodeCountUpdated: cdpEvent<{ "nodeId": DOM.NodeId; "childNodeCount": number }>("DOM.childNodeCountUpdated", S.Struct({ "nodeId": S.suspend(() => DOM.NodeIdSchema), "childNodeCount": S.Int })),
    childNodeInserted: cdpEvent<{ "parentNodeId": DOM.NodeId; "previousNodeId": DOM.NodeId; "node": DOM.Node }>("DOM.childNodeInserted", S.Struct({ "parentNodeId": S.suspend(() => DOM.NodeIdSchema), "previousNodeId": S.suspend(() => DOM.NodeIdSchema), "node": S.suspend(() => DOM.NodeSchema) })),
    childNodeRemoved: cdpEvent<{ "parentNodeId": DOM.NodeId; "nodeId": DOM.NodeId }>("DOM.childNodeRemoved", S.Struct({ "parentNodeId": S.suspend(() => DOM.NodeIdSchema), "nodeId": S.suspend(() => DOM.NodeIdSchema) })),
    distributedNodesUpdated: cdpEvent<{ "insertionPointId": DOM.NodeId; "distributedNodes": Array<DOM.BackendNode> }>("DOM.distributedNodesUpdated", S.Struct({ "insertionPointId": S.suspend(() => DOM.NodeIdSchema), "distributedNodes": S.Array(S.suspend(() => DOM.BackendNodeSchema)) })),
    documentUpdated: cdpEvent<{  }>("DOM.documentUpdated", S.Struct({  })),
    inlineStyleInvalidated: cdpEvent<{ "nodeIds": Array<DOM.NodeId> }>("DOM.inlineStyleInvalidated", S.Struct({ "nodeIds": S.Array(S.suspend(() => DOM.NodeIdSchema)) })),
    pseudoElementAdded: cdpEvent<{ "parentId": DOM.NodeId; "pseudoElement": DOM.Node }>("DOM.pseudoElementAdded", S.Struct({ "parentId": S.suspend(() => DOM.NodeIdSchema), "pseudoElement": S.suspend(() => DOM.NodeSchema) })),
    topLayerElementsUpdated: cdpEvent<{  }>("DOM.topLayerElementsUpdated", S.Struct({  })),
    scrollableFlagUpdated: cdpEvent<{ "nodeId": DOM.NodeId; "isScrollable": boolean }>("DOM.scrollableFlagUpdated", S.Struct({ "nodeId": S.suspend(() => DOM.NodeIdSchema), "isScrollable": S.Boolean })),
    affectedByStartingStylesFlagUpdated: cdpEvent<{ "nodeId": DOM.NodeId; "affectedByStartingStyles": boolean }>("DOM.affectedByStartingStylesFlagUpdated", S.Struct({ "nodeId": S.suspend(() => DOM.NodeIdSchema), "affectedByStartingStyles": S.Boolean })),
    pseudoElementRemoved: cdpEvent<{ "parentId": DOM.NodeId; "pseudoElementId": DOM.NodeId }>("DOM.pseudoElementRemoved", S.Struct({ "parentId": S.suspend(() => DOM.NodeIdSchema), "pseudoElementId": S.suspend(() => DOM.NodeIdSchema) })),
    setChildNodes: cdpEvent<{ "parentId": DOM.NodeId; "nodes": Array<DOM.Node> }>("DOM.setChildNodes", S.Struct({ "parentId": S.suspend(() => DOM.NodeIdSchema), "nodes": S.Array(S.suspend(() => DOM.NodeSchema)) })),
    shadowRootPopped: cdpEvent<{ "hostId": DOM.NodeId; "rootId": DOM.NodeId }>("DOM.shadowRootPopped", S.Struct({ "hostId": S.suspend(() => DOM.NodeIdSchema), "rootId": S.suspend(() => DOM.NodeIdSchema) })),
    shadowRootPushed: cdpEvent<{ "hostId": DOM.NodeId; "root": DOM.Node }>("DOM.shadowRootPushed", S.Struct({ "hostId": S.suspend(() => DOM.NodeIdSchema), "root": S.suspend(() => DOM.NodeSchema) })),
  };
}
export namespace DOMDebugger {
  export type DOMBreakpointType = "subtree-modified" | "attribute-modified" | "node-removed";
  export const DOMBreakpointTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["subtree-modified","attribute-modified","node-removed"]);
  export function parseDOMBreakpointType(value: unknown): DOMBreakpointType { return decodeProtocol<DOMBreakpointType>("DOMDebugger.DOMBreakpointType", DOMBreakpointTypeSchema, value); }
  export type CSPViolationType = "trustedtype-sink-violation" | "trustedtype-policy-violation";
  export const CSPViolationTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["trustedtype-sink-violation","trustedtype-policy-violation"]);
  export function parseCSPViolationType(value: unknown): CSPViolationType { return decodeProtocol<CSPViolationType>("DOMDebugger.CSPViolationType", CSPViolationTypeSchema, value); }
  export type EventListener = { "type": string; "useCapture": boolean; "passive": boolean; "once": boolean; "scriptId": Runtime.ScriptId; "lineNumber": number; "columnNumber": number; "handler"?: Runtime.RemoteObject; "originalHandler"?: Runtime.RemoteObject; "backendNodeId"?: DOM.BackendNodeId };
  export const EventListenerSchema: S.ConstraintDecoder<unknown> = S.Struct({ "type": S.String, "useCapture": S.Boolean, "passive": S.Boolean, "once": S.Boolean, "scriptId": S.suspend(() => Runtime.ScriptIdSchema), "lineNumber": S.Int, "columnNumber": S.Int, "handler": S.optionalKey(S.suspend(() => Runtime.RemoteObjectSchema)), "originalHandler": S.optionalKey(S.suspend(() => Runtime.RemoteObjectSchema)), "backendNodeId": S.optionalKey(S.suspend(() => DOM.BackendNodeIdSchema)) });
  export function parseEventListener(value: unknown): EventListener { return decodeProtocol<EventListener>("DOMDebugger.EventListener", EventListenerSchema, value); }
  export type GetEventListenersParams = { "objectId": Runtime.RemoteObjectId; "depth"?: number; "pierce"?: boolean };
  export type GetEventListenersResult = { "listeners": Array<DOMDebugger.EventListener> };
  const GetEventListenersResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "listeners": S.Array(S.suspend(() => DOMDebugger.EventListenerSchema)) });
  export function getEventListeners(params: GetEventListenersParams): CdpCommand<GetEventListenersResult> { return cdpCommand<GetEventListenersResult>("DOMDebugger.getEventListeners", params, GetEventListenersResultSchema); }
  export type RemoveDOMBreakpointParams = { "nodeId": DOM.NodeId; "type": DOMDebugger.DOMBreakpointType };
  export type RemoveDOMBreakpointResult = {  };
  const RemoveDOMBreakpointResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function removeDOMBreakpoint(params: RemoveDOMBreakpointParams): CdpCommand<RemoveDOMBreakpointResult> { return cdpCommand<RemoveDOMBreakpointResult>("DOMDebugger.removeDOMBreakpoint", params, RemoveDOMBreakpointResultSchema); }
  export type RemoveEventListenerBreakpointParams = { "eventName": string; "targetName"?: string };
  export type RemoveEventListenerBreakpointResult = {  };
  const RemoveEventListenerBreakpointResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function removeEventListenerBreakpoint(params: RemoveEventListenerBreakpointParams): CdpCommand<RemoveEventListenerBreakpointResult> { return cdpCommand<RemoveEventListenerBreakpointResult>("DOMDebugger.removeEventListenerBreakpoint", params, RemoveEventListenerBreakpointResultSchema); }
  export type RemoveInstrumentationBreakpointParams = { "eventName": string };
  export type RemoveInstrumentationBreakpointResult = {  };
  const RemoveInstrumentationBreakpointResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function removeInstrumentationBreakpoint(params: RemoveInstrumentationBreakpointParams): CdpCommand<RemoveInstrumentationBreakpointResult> { return cdpCommand<RemoveInstrumentationBreakpointResult>("DOMDebugger.removeInstrumentationBreakpoint", params, RemoveInstrumentationBreakpointResultSchema); }
  export type RemoveXHRBreakpointParams = { "url": string };
  export type RemoveXHRBreakpointResult = {  };
  const RemoveXHRBreakpointResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function removeXHRBreakpoint(params: RemoveXHRBreakpointParams): CdpCommand<RemoveXHRBreakpointResult> { return cdpCommand<RemoveXHRBreakpointResult>("DOMDebugger.removeXHRBreakpoint", params, RemoveXHRBreakpointResultSchema); }
  export type SetBreakOnCSPViolationParams = { "violationTypes": Array<DOMDebugger.CSPViolationType> };
  export type SetBreakOnCSPViolationResult = {  };
  const SetBreakOnCSPViolationResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setBreakOnCSPViolation(params: SetBreakOnCSPViolationParams): CdpCommand<SetBreakOnCSPViolationResult> { return cdpCommand<SetBreakOnCSPViolationResult>("DOMDebugger.setBreakOnCSPViolation", params, SetBreakOnCSPViolationResultSchema); }
  export type SetDOMBreakpointParams = { "nodeId": DOM.NodeId; "type": DOMDebugger.DOMBreakpointType };
  export type SetDOMBreakpointResult = {  };
  const SetDOMBreakpointResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setDOMBreakpoint(params: SetDOMBreakpointParams): CdpCommand<SetDOMBreakpointResult> { return cdpCommand<SetDOMBreakpointResult>("DOMDebugger.setDOMBreakpoint", params, SetDOMBreakpointResultSchema); }
  export type SetEventListenerBreakpointParams = { "eventName": string; "targetName"?: string };
  export type SetEventListenerBreakpointResult = {  };
  const SetEventListenerBreakpointResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setEventListenerBreakpoint(params: SetEventListenerBreakpointParams): CdpCommand<SetEventListenerBreakpointResult> { return cdpCommand<SetEventListenerBreakpointResult>("DOMDebugger.setEventListenerBreakpoint", params, SetEventListenerBreakpointResultSchema); }
  export type SetInstrumentationBreakpointParams = { "eventName": string };
  export type SetInstrumentationBreakpointResult = {  };
  const SetInstrumentationBreakpointResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setInstrumentationBreakpoint(params: SetInstrumentationBreakpointParams): CdpCommand<SetInstrumentationBreakpointResult> { return cdpCommand<SetInstrumentationBreakpointResult>("DOMDebugger.setInstrumentationBreakpoint", params, SetInstrumentationBreakpointResultSchema); }
  export type SetXHRBreakpointParams = { "url": string };
  export type SetXHRBreakpointResult = {  };
  const SetXHRBreakpointResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setXHRBreakpoint(params: SetXHRBreakpointParams): CdpCommand<SetXHRBreakpointResult> { return cdpCommand<SetXHRBreakpointResult>("DOMDebugger.setXHRBreakpoint", params, SetXHRBreakpointResultSchema); }
  export const events = {
  };
}
export namespace DOMSnapshot {
  export type DOMNode = { "nodeType": number; "nodeName": string; "nodeValue": string; "textValue"?: string; "inputValue"?: string; "inputChecked"?: boolean; "optionSelected"?: boolean; "backendNodeId": DOM.BackendNodeId; "childNodeIndexes"?: Array<number>; "attributes"?: Array<DOMSnapshot.NameValue>; "pseudoElementIndexes"?: Array<number>; "layoutNodeIndex"?: number; "documentURL"?: string; "baseURL"?: string; "contentLanguage"?: string; "documentEncoding"?: string; "publicId"?: string; "systemId"?: string; "frameId"?: Page.FrameId; "contentDocumentIndex"?: number; "pseudoType"?: DOM.PseudoType; "shadowRootType"?: DOM.ShadowRootType; "isClickable"?: boolean; "eventListeners"?: Array<DOMDebugger.EventListener>; "currentSourceURL"?: string; "originURL"?: string; "scrollOffsetX"?: number; "scrollOffsetY"?: number };
  export const DOMNodeSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodeType": S.Int, "nodeName": S.String, "nodeValue": S.String, "textValue": S.optionalKey(S.String), "inputValue": S.optionalKey(S.String), "inputChecked": S.optionalKey(S.Boolean), "optionSelected": S.optionalKey(S.Boolean), "backendNodeId": S.suspend(() => DOM.BackendNodeIdSchema), "childNodeIndexes": S.optionalKey(S.Array(S.Int)), "attributes": S.optionalKey(S.Array(S.suspend(() => DOMSnapshot.NameValueSchema))), "pseudoElementIndexes": S.optionalKey(S.Array(S.Int)), "layoutNodeIndex": S.optionalKey(S.Int), "documentURL": S.optionalKey(S.String), "baseURL": S.optionalKey(S.String), "contentLanguage": S.optionalKey(S.String), "documentEncoding": S.optionalKey(S.String), "publicId": S.optionalKey(S.String), "systemId": S.optionalKey(S.String), "frameId": S.optionalKey(S.suspend(() => Page.FrameIdSchema)), "contentDocumentIndex": S.optionalKey(S.Int), "pseudoType": S.optionalKey(S.suspend(() => DOM.PseudoTypeSchema)), "shadowRootType": S.optionalKey(S.suspend(() => DOM.ShadowRootTypeSchema)), "isClickable": S.optionalKey(S.Boolean), "eventListeners": S.optionalKey(S.Array(S.suspend(() => DOMDebugger.EventListenerSchema))), "currentSourceURL": S.optionalKey(S.String), "originURL": S.optionalKey(S.String), "scrollOffsetX": S.optionalKey(S.Finite), "scrollOffsetY": S.optionalKey(S.Finite) });
  export function parseDOMNode(value: unknown): DOMNode { return decodeProtocol<DOMNode>("DOMSnapshot.DOMNode", DOMNodeSchema, value); }
  export type InlineTextBox = { "boundingBox": DOM.Rect; "startCharacterIndex": number; "numCharacters": number };
  export const InlineTextBoxSchema: S.ConstraintDecoder<unknown> = S.Struct({ "boundingBox": S.suspend(() => DOM.RectSchema), "startCharacterIndex": S.Int, "numCharacters": S.Int });
  export function parseInlineTextBox(value: unknown): InlineTextBox { return decodeProtocol<InlineTextBox>("DOMSnapshot.InlineTextBox", InlineTextBoxSchema, value); }
  export type LayoutTreeNode = { "domNodeIndex": number; "boundingBox": DOM.Rect; "layoutText"?: string; "inlineTextNodes"?: Array<DOMSnapshot.InlineTextBox>; "styleIndex"?: number; "paintOrder"?: number; "isStackingContext"?: boolean };
  export const LayoutTreeNodeSchema: S.ConstraintDecoder<unknown> = S.Struct({ "domNodeIndex": S.Int, "boundingBox": S.suspend(() => DOM.RectSchema), "layoutText": S.optionalKey(S.String), "inlineTextNodes": S.optionalKey(S.Array(S.suspend(() => DOMSnapshot.InlineTextBoxSchema))), "styleIndex": S.optionalKey(S.Int), "paintOrder": S.optionalKey(S.Int), "isStackingContext": S.optionalKey(S.Boolean) });
  export function parseLayoutTreeNode(value: unknown): LayoutTreeNode { return decodeProtocol<LayoutTreeNode>("DOMSnapshot.LayoutTreeNode", LayoutTreeNodeSchema, value); }
  export type ComputedStyle = { "properties": Array<DOMSnapshot.NameValue> };
  export const ComputedStyleSchema: S.ConstraintDecoder<unknown> = S.Struct({ "properties": S.Array(S.suspend(() => DOMSnapshot.NameValueSchema)) });
  export function parseComputedStyle(value: unknown): ComputedStyle { return decodeProtocol<ComputedStyle>("DOMSnapshot.ComputedStyle", ComputedStyleSchema, value); }
  export type NameValue = { "name": string; "value": string };
  export const NameValueSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "value": S.String });
  export function parseNameValue(value: unknown): NameValue { return decodeProtocol<NameValue>("DOMSnapshot.NameValue", NameValueSchema, value); }
  export type StringIndex = number;
  export const StringIndexSchema: S.ConstraintDecoder<unknown> = S.Int;
  export function parseStringIndex(value: unknown): StringIndex { return decodeProtocol<StringIndex>("DOMSnapshot.StringIndex", StringIndexSchema, value); }
  export type ArrayOfStrings = Array<DOMSnapshot.StringIndex>;
  export const ArrayOfStringsSchema: S.ConstraintDecoder<unknown> = S.Array(S.suspend(() => DOMSnapshot.StringIndexSchema));
  export function parseArrayOfStrings(value: unknown): ArrayOfStrings { return decodeProtocol<ArrayOfStrings>("DOMSnapshot.ArrayOfStrings", ArrayOfStringsSchema, value); }
  export type RareStringData = { "index": Array<number>; "value": Array<DOMSnapshot.StringIndex> };
  export const RareStringDataSchema: S.ConstraintDecoder<unknown> = S.Struct({ "index": S.Array(S.Int), "value": S.Array(S.suspend(() => DOMSnapshot.StringIndexSchema)) });
  export function parseRareStringData(value: unknown): RareStringData { return decodeProtocol<RareStringData>("DOMSnapshot.RareStringData", RareStringDataSchema, value); }
  export type RareBooleanData = { "index": Array<number> };
  export const RareBooleanDataSchema: S.ConstraintDecoder<unknown> = S.Struct({ "index": S.Array(S.Int) });
  export function parseRareBooleanData(value: unknown): RareBooleanData { return decodeProtocol<RareBooleanData>("DOMSnapshot.RareBooleanData", RareBooleanDataSchema, value); }
  export type RareIntegerData = { "index": Array<number>; "value": Array<number> };
  export const RareIntegerDataSchema: S.ConstraintDecoder<unknown> = S.Struct({ "index": S.Array(S.Int), "value": S.Array(S.Int) });
  export function parseRareIntegerData(value: unknown): RareIntegerData { return decodeProtocol<RareIntegerData>("DOMSnapshot.RareIntegerData", RareIntegerDataSchema, value); }
  export type Rectangle = Array<number>;
  export const RectangleSchema: S.ConstraintDecoder<unknown> = S.Array(S.Finite);
  export function parseRectangle(value: unknown): Rectangle { return decodeProtocol<Rectangle>("DOMSnapshot.Rectangle", RectangleSchema, value); }
  export type DocumentSnapshot = { "documentURL": DOMSnapshot.StringIndex; "title": DOMSnapshot.StringIndex; "baseURL": DOMSnapshot.StringIndex; "contentLanguage": DOMSnapshot.StringIndex; "encodingName": DOMSnapshot.StringIndex; "publicId": DOMSnapshot.StringIndex; "systemId": DOMSnapshot.StringIndex; "frameId": DOMSnapshot.StringIndex; "nodes": DOMSnapshot.NodeTreeSnapshot; "layout": DOMSnapshot.LayoutTreeSnapshot; "textBoxes": DOMSnapshot.TextBoxSnapshot; "scrollOffsetX"?: number; "scrollOffsetY"?: number; "contentWidth"?: number; "contentHeight"?: number };
  export const DocumentSnapshotSchema: S.ConstraintDecoder<unknown> = S.Struct({ "documentURL": S.suspend(() => DOMSnapshot.StringIndexSchema), "title": S.suspend(() => DOMSnapshot.StringIndexSchema), "baseURL": S.suspend(() => DOMSnapshot.StringIndexSchema), "contentLanguage": S.suspend(() => DOMSnapshot.StringIndexSchema), "encodingName": S.suspend(() => DOMSnapshot.StringIndexSchema), "publicId": S.suspend(() => DOMSnapshot.StringIndexSchema), "systemId": S.suspend(() => DOMSnapshot.StringIndexSchema), "frameId": S.suspend(() => DOMSnapshot.StringIndexSchema), "nodes": S.suspend(() => DOMSnapshot.NodeTreeSnapshotSchema), "layout": S.suspend(() => DOMSnapshot.LayoutTreeSnapshotSchema), "textBoxes": S.suspend(() => DOMSnapshot.TextBoxSnapshotSchema), "scrollOffsetX": S.optionalKey(S.Finite), "scrollOffsetY": S.optionalKey(S.Finite), "contentWidth": S.optionalKey(S.Finite), "contentHeight": S.optionalKey(S.Finite) });
  export function parseDocumentSnapshot(value: unknown): DocumentSnapshot { return decodeProtocol<DocumentSnapshot>("DOMSnapshot.DocumentSnapshot", DocumentSnapshotSchema, value); }
  export type NodeTreeSnapshot = { "parentIndex"?: Array<number>; "nodeType"?: Array<number>; "shadowRootType"?: DOMSnapshot.RareStringData; "nodeName"?: Array<DOMSnapshot.StringIndex>; "nodeValue"?: Array<DOMSnapshot.StringIndex>; "backendNodeId"?: Array<DOM.BackendNodeId>; "attributes"?: Array<DOMSnapshot.ArrayOfStrings>; "textValue"?: DOMSnapshot.RareStringData; "inputValue"?: DOMSnapshot.RareStringData; "inputChecked"?: DOMSnapshot.RareBooleanData; "optionSelected"?: DOMSnapshot.RareBooleanData; "contentDocumentIndex"?: DOMSnapshot.RareIntegerData; "pseudoType"?: DOMSnapshot.RareStringData; "pseudoIdentifier"?: DOMSnapshot.RareStringData; "isClickable"?: DOMSnapshot.RareBooleanData; "currentSourceURL"?: DOMSnapshot.RareStringData; "originURL"?: DOMSnapshot.RareStringData };
  export const NodeTreeSnapshotSchema: S.ConstraintDecoder<unknown> = S.Struct({ "parentIndex": S.optionalKey(S.Array(S.Int)), "nodeType": S.optionalKey(S.Array(S.Int)), "shadowRootType": S.optionalKey(S.suspend(() => DOMSnapshot.RareStringDataSchema)), "nodeName": S.optionalKey(S.Array(S.suspend(() => DOMSnapshot.StringIndexSchema))), "nodeValue": S.optionalKey(S.Array(S.suspend(() => DOMSnapshot.StringIndexSchema))), "backendNodeId": S.optionalKey(S.Array(S.suspend(() => DOM.BackendNodeIdSchema))), "attributes": S.optionalKey(S.Array(S.suspend(() => DOMSnapshot.ArrayOfStringsSchema))), "textValue": S.optionalKey(S.suspend(() => DOMSnapshot.RareStringDataSchema)), "inputValue": S.optionalKey(S.suspend(() => DOMSnapshot.RareStringDataSchema)), "inputChecked": S.optionalKey(S.suspend(() => DOMSnapshot.RareBooleanDataSchema)), "optionSelected": S.optionalKey(S.suspend(() => DOMSnapshot.RareBooleanDataSchema)), "contentDocumentIndex": S.optionalKey(S.suspend(() => DOMSnapshot.RareIntegerDataSchema)), "pseudoType": S.optionalKey(S.suspend(() => DOMSnapshot.RareStringDataSchema)), "pseudoIdentifier": S.optionalKey(S.suspend(() => DOMSnapshot.RareStringDataSchema)), "isClickable": S.optionalKey(S.suspend(() => DOMSnapshot.RareBooleanDataSchema)), "currentSourceURL": S.optionalKey(S.suspend(() => DOMSnapshot.RareStringDataSchema)), "originURL": S.optionalKey(S.suspend(() => DOMSnapshot.RareStringDataSchema)) });
  export function parseNodeTreeSnapshot(value: unknown): NodeTreeSnapshot { return decodeProtocol<NodeTreeSnapshot>("DOMSnapshot.NodeTreeSnapshot", NodeTreeSnapshotSchema, value); }
  export type LayoutTreeSnapshot = { "nodeIndex": Array<number>; "styles": Array<DOMSnapshot.ArrayOfStrings>; "bounds": Array<DOMSnapshot.Rectangle>; "text": Array<DOMSnapshot.StringIndex>; "stackingContexts": DOMSnapshot.RareBooleanData; "paintOrders"?: Array<number>; "offsetRects"?: Array<DOMSnapshot.Rectangle>; "scrollRects"?: Array<DOMSnapshot.Rectangle>; "clientRects"?: Array<DOMSnapshot.Rectangle>; "blendedBackgroundColors"?: Array<DOMSnapshot.StringIndex>; "textColorOpacities"?: Array<number> };
  export const LayoutTreeSnapshotSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodeIndex": S.Array(S.Int), "styles": S.Array(S.suspend(() => DOMSnapshot.ArrayOfStringsSchema)), "bounds": S.Array(S.suspend(() => DOMSnapshot.RectangleSchema)), "text": S.Array(S.suspend(() => DOMSnapshot.StringIndexSchema)), "stackingContexts": S.suspend(() => DOMSnapshot.RareBooleanDataSchema), "paintOrders": S.optionalKey(S.Array(S.Int)), "offsetRects": S.optionalKey(S.Array(S.suspend(() => DOMSnapshot.RectangleSchema))), "scrollRects": S.optionalKey(S.Array(S.suspend(() => DOMSnapshot.RectangleSchema))), "clientRects": S.optionalKey(S.Array(S.suspend(() => DOMSnapshot.RectangleSchema))), "blendedBackgroundColors": S.optionalKey(S.Array(S.suspend(() => DOMSnapshot.StringIndexSchema))), "textColorOpacities": S.optionalKey(S.Array(S.Finite)) });
  export function parseLayoutTreeSnapshot(value: unknown): LayoutTreeSnapshot { return decodeProtocol<LayoutTreeSnapshot>("DOMSnapshot.LayoutTreeSnapshot", LayoutTreeSnapshotSchema, value); }
  export type TextBoxSnapshot = { "layoutIndex": Array<number>; "bounds": Array<DOMSnapshot.Rectangle>; "start": Array<number>; "length": Array<number> };
  export const TextBoxSnapshotSchema: S.ConstraintDecoder<unknown> = S.Struct({ "layoutIndex": S.Array(S.Int), "bounds": S.Array(S.suspend(() => DOMSnapshot.RectangleSchema)), "start": S.Array(S.Int), "length": S.Array(S.Int) });
  export function parseTextBoxSnapshot(value: unknown): TextBoxSnapshot { return decodeProtocol<TextBoxSnapshot>("DOMSnapshot.TextBoxSnapshot", TextBoxSnapshotSchema, value); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("DOMSnapshot.disable", params, DisableResultSchema); }
  export type EnableParams = {  };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("DOMSnapshot.enable", params, EnableResultSchema); }
  export type GetSnapshotParams = { "computedStyleWhitelist": Array<string>; "includeEventListeners"?: boolean; "includePaintOrder"?: boolean; "includeUserAgentShadowTree"?: boolean };
  export type GetSnapshotResult = { "domNodes": Array<DOMSnapshot.DOMNode>; "layoutTreeNodes": Array<DOMSnapshot.LayoutTreeNode>; "computedStyles": Array<DOMSnapshot.ComputedStyle> };
  const GetSnapshotResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "domNodes": S.Array(S.suspend(() => DOMSnapshot.DOMNodeSchema)), "layoutTreeNodes": S.Array(S.suspend(() => DOMSnapshot.LayoutTreeNodeSchema)), "computedStyles": S.Array(S.suspend(() => DOMSnapshot.ComputedStyleSchema)) });
  export function getSnapshot(params: GetSnapshotParams): CdpCommand<GetSnapshotResult> { return cdpCommand<GetSnapshotResult>("DOMSnapshot.getSnapshot", params, GetSnapshotResultSchema); }
  export type CaptureSnapshotParams = { "computedStyles": Array<string>; "includePaintOrder"?: boolean; "includeDOMRects"?: boolean; "includeBlendedBackgroundColors"?: boolean; "includeTextColorOpacities"?: boolean };
  export type CaptureSnapshotResult = { "documents": Array<DOMSnapshot.DocumentSnapshot>; "strings": Array<string> };
  const CaptureSnapshotResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "documents": S.Array(S.suspend(() => DOMSnapshot.DocumentSnapshotSchema)), "strings": S.Array(S.String) });
  export function captureSnapshot(params: CaptureSnapshotParams): CdpCommand<CaptureSnapshotResult> { return cdpCommand<CaptureSnapshotResult>("DOMSnapshot.captureSnapshot", params, CaptureSnapshotResultSchema); }
  export const events = {
  };
}
export namespace DOMStorage {
  export type SerializedStorageKey = string;
  export const SerializedStorageKeySchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseSerializedStorageKey(value: unknown): SerializedStorageKey { return decodeProtocol<SerializedStorageKey>("DOMStorage.SerializedStorageKey", SerializedStorageKeySchema, value); }
  export type StorageId = { "securityOrigin"?: string; "storageKey"?: DOMStorage.SerializedStorageKey; "isLocalStorage": boolean };
  export const StorageIdSchema: S.ConstraintDecoder<unknown> = S.Struct({ "securityOrigin": S.optionalKey(S.String), "storageKey": S.optionalKey(S.suspend(() => DOMStorage.SerializedStorageKeySchema)), "isLocalStorage": S.Boolean });
  export function parseStorageId(value: unknown): StorageId { return decodeProtocol<StorageId>("DOMStorage.StorageId", StorageIdSchema, value); }
  export type Item = Array<string>;
  export const ItemSchema: S.ConstraintDecoder<unknown> = S.Array(S.String);
  export function parseItem(value: unknown): Item { return decodeProtocol<Item>("DOMStorage.Item", ItemSchema, value); }
  export type ClearParams = { "storageId": DOMStorage.StorageId };
  export type ClearResult = {  };
  const ClearResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function clear(params: ClearParams): CdpCommand<ClearResult> { return cdpCommand<ClearResult>("DOMStorage.clear", params, ClearResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("DOMStorage.disable", params, DisableResultSchema); }
  export type EnableParams = {  };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("DOMStorage.enable", params, EnableResultSchema); }
  export type GetDOMStorageItemsParams = { "storageId": DOMStorage.StorageId };
  export type GetDOMStorageItemsResult = { "entries": Array<DOMStorage.Item> };
  const GetDOMStorageItemsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "entries": S.Array(S.suspend(() => DOMStorage.ItemSchema)) });
  export function getDOMStorageItems(params: GetDOMStorageItemsParams): CdpCommand<GetDOMStorageItemsResult> { return cdpCommand<GetDOMStorageItemsResult>("DOMStorage.getDOMStorageItems", params, GetDOMStorageItemsResultSchema); }
  export type RemoveDOMStorageItemParams = { "storageId": DOMStorage.StorageId; "key": string };
  export type RemoveDOMStorageItemResult = {  };
  const RemoveDOMStorageItemResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function removeDOMStorageItem(params: RemoveDOMStorageItemParams): CdpCommand<RemoveDOMStorageItemResult> { return cdpCommand<RemoveDOMStorageItemResult>("DOMStorage.removeDOMStorageItem", params, RemoveDOMStorageItemResultSchema); }
  export type SetDOMStorageItemParams = { "storageId": DOMStorage.StorageId; "key": string; "value": string };
  export type SetDOMStorageItemResult = {  };
  const SetDOMStorageItemResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setDOMStorageItem(params: SetDOMStorageItemParams): CdpCommand<SetDOMStorageItemResult> { return cdpCommand<SetDOMStorageItemResult>("DOMStorage.setDOMStorageItem", params, SetDOMStorageItemResultSchema); }
  export const events = {
    domStorageItemAdded: cdpEvent<{ "storageId": DOMStorage.StorageId; "key": string; "newValue": string }>("DOMStorage.domStorageItemAdded", S.Struct({ "storageId": S.suspend(() => DOMStorage.StorageIdSchema), "key": S.String, "newValue": S.String })),
    domStorageItemRemoved: cdpEvent<{ "storageId": DOMStorage.StorageId; "key": string }>("DOMStorage.domStorageItemRemoved", S.Struct({ "storageId": S.suspend(() => DOMStorage.StorageIdSchema), "key": S.String })),
    domStorageItemUpdated: cdpEvent<{ "storageId": DOMStorage.StorageId; "key": string; "oldValue": string; "newValue": string }>("DOMStorage.domStorageItemUpdated", S.Struct({ "storageId": S.suspend(() => DOMStorage.StorageIdSchema), "key": S.String, "oldValue": S.String, "newValue": S.String })),
    domStorageItemsCleared: cdpEvent<{ "storageId": DOMStorage.StorageId }>("DOMStorage.domStorageItemsCleared", S.Struct({ "storageId": S.suspend(() => DOMStorage.StorageIdSchema) })),
  };
}
export namespace DeviceAccess {
  export type RequestId = string;
  export const RequestIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseRequestId(value: unknown): RequestId { return decodeProtocol<RequestId>("DeviceAccess.RequestId", RequestIdSchema, value); }
  export type DeviceId = string;
  export const DeviceIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseDeviceId(value: unknown): DeviceId { return decodeProtocol<DeviceId>("DeviceAccess.DeviceId", DeviceIdSchema, value); }
  export type PromptDevice = { "id": DeviceAccess.DeviceId; "name": string };
  export const PromptDeviceSchema: S.ConstraintDecoder<unknown> = S.Struct({ "id": S.suspend(() => DeviceAccess.DeviceIdSchema), "name": S.String });
  export function parsePromptDevice(value: unknown): PromptDevice { return decodeProtocol<PromptDevice>("DeviceAccess.PromptDevice", PromptDeviceSchema, value); }
  export type EnableParams = {  };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("DeviceAccess.enable", params, EnableResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("DeviceAccess.disable", params, DisableResultSchema); }
  export type SelectPromptParams = { "id": DeviceAccess.RequestId; "deviceId": DeviceAccess.DeviceId };
  export type SelectPromptResult = {  };
  const SelectPromptResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function selectPrompt(params: SelectPromptParams): CdpCommand<SelectPromptResult> { return cdpCommand<SelectPromptResult>("DeviceAccess.selectPrompt", params, SelectPromptResultSchema); }
  export type CancelPromptParams = { "id": DeviceAccess.RequestId };
  export type CancelPromptResult = {  };
  const CancelPromptResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function cancelPrompt(params: CancelPromptParams): CdpCommand<CancelPromptResult> { return cdpCommand<CancelPromptResult>("DeviceAccess.cancelPrompt", params, CancelPromptResultSchema); }
  export const events = {
    deviceRequestPrompted: cdpEvent<{ "id": DeviceAccess.RequestId; "devices": Array<DeviceAccess.PromptDevice> }>("DeviceAccess.deviceRequestPrompted", S.Struct({ "id": S.suspend(() => DeviceAccess.RequestIdSchema), "devices": S.Array(S.suspend(() => DeviceAccess.PromptDeviceSchema)) })),
  };
}
export namespace DeviceOrientation {
  export type ClearDeviceOrientationOverrideParams = {  };
  export type ClearDeviceOrientationOverrideResult = {  };
  const ClearDeviceOrientationOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function clearDeviceOrientationOverride(params: ClearDeviceOrientationOverrideParams = {}): CdpCommand<ClearDeviceOrientationOverrideResult> { return cdpCommand<ClearDeviceOrientationOverrideResult>("DeviceOrientation.clearDeviceOrientationOverride", params, ClearDeviceOrientationOverrideResultSchema); }
  export type SetDeviceOrientationOverrideParams = { "alpha": number; "beta": number; "gamma": number };
  export type SetDeviceOrientationOverrideResult = {  };
  const SetDeviceOrientationOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setDeviceOrientationOverride(params: SetDeviceOrientationOverrideParams): CdpCommand<SetDeviceOrientationOverrideResult> { return cdpCommand<SetDeviceOrientationOverrideResult>("DeviceOrientation.setDeviceOrientationOverride", params, SetDeviceOrientationOverrideResultSchema); }
  export const events = {
  };
}
export namespace Emulation {
  export type SafeAreaInsets = { "top"?: number; "topMax"?: number; "left"?: number; "leftMax"?: number; "bottom"?: number; "bottomMax"?: number; "right"?: number; "rightMax"?: number };
  export const SafeAreaInsetsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "top": S.optionalKey(S.Int), "topMax": S.optionalKey(S.Int), "left": S.optionalKey(S.Int), "leftMax": S.optionalKey(S.Int), "bottom": S.optionalKey(S.Int), "bottomMax": S.optionalKey(S.Int), "right": S.optionalKey(S.Int), "rightMax": S.optionalKey(S.Int) });
  export function parseSafeAreaInsets(value: unknown): SafeAreaInsets { return decodeProtocol<SafeAreaInsets>("Emulation.SafeAreaInsets", SafeAreaInsetsSchema, value); }
  export type ScreenOrientation = { "type": "portraitPrimary" | "portraitSecondary" | "landscapePrimary" | "landscapeSecondary"; "angle": number };
  export const ScreenOrientationSchema: S.ConstraintDecoder<unknown> = S.Struct({ "type": S.Literals(["portraitPrimary","portraitSecondary","landscapePrimary","landscapeSecondary"]), "angle": S.Int });
  export function parseScreenOrientation(value: unknown): ScreenOrientation { return decodeProtocol<ScreenOrientation>("Emulation.ScreenOrientation", ScreenOrientationSchema, value); }
  export type DisplayFeature = { "orientation": "vertical" | "horizontal"; "offset": number; "maskLength": number };
  export const DisplayFeatureSchema: S.ConstraintDecoder<unknown> = S.Struct({ "orientation": S.Literals(["vertical","horizontal"]), "offset": S.Int, "maskLength": S.Int });
  export function parseDisplayFeature(value: unknown): DisplayFeature { return decodeProtocol<DisplayFeature>("Emulation.DisplayFeature", DisplayFeatureSchema, value); }
  export type DevicePosture = { "type": "continuous" | "folded" };
  export const DevicePostureSchema: S.ConstraintDecoder<unknown> = S.Struct({ "type": S.Literals(["continuous","folded"]) });
  export function parseDevicePosture(value: unknown): DevicePosture { return decodeProtocol<DevicePosture>("Emulation.DevicePosture", DevicePostureSchema, value); }
  export type MediaFeature = { "name": string; "value": string };
  export const MediaFeatureSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "value": S.String });
  export function parseMediaFeature(value: unknown): MediaFeature { return decodeProtocol<MediaFeature>("Emulation.MediaFeature", MediaFeatureSchema, value); }
  export type VirtualTimePolicy = "advance" | "pause" | "pauseIfNetworkFetchesPending";
  export const VirtualTimePolicySchema: S.ConstraintDecoder<unknown> = S.Literals(["advance","pause","pauseIfNetworkFetchesPending"]);
  export function parseVirtualTimePolicy(value: unknown): VirtualTimePolicy { return decodeProtocol<VirtualTimePolicy>("Emulation.VirtualTimePolicy", VirtualTimePolicySchema, value); }
  export type UserAgentBrandVersion = { "brand": string; "version": string };
  export const UserAgentBrandVersionSchema: S.ConstraintDecoder<unknown> = S.Struct({ "brand": S.String, "version": S.String });
  export function parseUserAgentBrandVersion(value: unknown): UserAgentBrandVersion { return decodeProtocol<UserAgentBrandVersion>("Emulation.UserAgentBrandVersion", UserAgentBrandVersionSchema, value); }
  export type UserAgentMetadata = { "brands"?: Array<Emulation.UserAgentBrandVersion>; "fullVersionList"?: Array<Emulation.UserAgentBrandVersion>; "fullVersion"?: string; "platform": string; "platformVersion": string; "architecture": string; "model": string; "mobile": boolean; "bitness"?: string; "wow64"?: boolean; "formFactors"?: Array<string> };
  export const UserAgentMetadataSchema: S.ConstraintDecoder<unknown> = S.Struct({ "brands": S.optionalKey(S.Array(S.suspend(() => Emulation.UserAgentBrandVersionSchema))), "fullVersionList": S.optionalKey(S.Array(S.suspend(() => Emulation.UserAgentBrandVersionSchema))), "fullVersion": S.optionalKey(S.String), "platform": S.String, "platformVersion": S.String, "architecture": S.String, "model": S.String, "mobile": S.Boolean, "bitness": S.optionalKey(S.String), "wow64": S.optionalKey(S.Boolean), "formFactors": S.optionalKey(S.Array(S.String)) });
  export function parseUserAgentMetadata(value: unknown): UserAgentMetadata { return decodeProtocol<UserAgentMetadata>("Emulation.UserAgentMetadata", UserAgentMetadataSchema, value); }
  export type SensorType = "absolute-orientation" | "accelerometer" | "ambient-light" | "gravity" | "gyroscope" | "linear-acceleration" | "magnetometer" | "relative-orientation";
  export const SensorTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["absolute-orientation","accelerometer","ambient-light","gravity","gyroscope","linear-acceleration","magnetometer","relative-orientation"]);
  export function parseSensorType(value: unknown): SensorType { return decodeProtocol<SensorType>("Emulation.SensorType", SensorTypeSchema, value); }
  export type SensorMetadata = { "available"?: boolean; "minimumFrequency"?: number; "maximumFrequency"?: number };
  export const SensorMetadataSchema: S.ConstraintDecoder<unknown> = S.Struct({ "available": S.optionalKey(S.Boolean), "minimumFrequency": S.optionalKey(S.Finite), "maximumFrequency": S.optionalKey(S.Finite) });
  export function parseSensorMetadata(value: unknown): SensorMetadata { return decodeProtocol<SensorMetadata>("Emulation.SensorMetadata", SensorMetadataSchema, value); }
  export type SensorReadingSingle = { "value": number };
  export const SensorReadingSingleSchema: S.ConstraintDecoder<unknown> = S.Struct({ "value": S.Finite });
  export function parseSensorReadingSingle(value: unknown): SensorReadingSingle { return decodeProtocol<SensorReadingSingle>("Emulation.SensorReadingSingle", SensorReadingSingleSchema, value); }
  export type SensorReadingXYZ = { "x": number; "y": number; "z": number };
  export const SensorReadingXYZSchema: S.ConstraintDecoder<unknown> = S.Struct({ "x": S.Finite, "y": S.Finite, "z": S.Finite });
  export function parseSensorReadingXYZ(value: unknown): SensorReadingXYZ { return decodeProtocol<SensorReadingXYZ>("Emulation.SensorReadingXYZ", SensorReadingXYZSchema, value); }
  export type SensorReadingQuaternion = { "x": number; "y": number; "z": number; "w": number };
  export const SensorReadingQuaternionSchema: S.ConstraintDecoder<unknown> = S.Struct({ "x": S.Finite, "y": S.Finite, "z": S.Finite, "w": S.Finite });
  export function parseSensorReadingQuaternion(value: unknown): SensorReadingQuaternion { return decodeProtocol<SensorReadingQuaternion>("Emulation.SensorReadingQuaternion", SensorReadingQuaternionSchema, value); }
  export type SensorReading = { "single"?: Emulation.SensorReadingSingle; "xyz"?: Emulation.SensorReadingXYZ; "quaternion"?: Emulation.SensorReadingQuaternion };
  export const SensorReadingSchema: S.ConstraintDecoder<unknown> = S.Struct({ "single": S.optionalKey(S.suspend(() => Emulation.SensorReadingSingleSchema)), "xyz": S.optionalKey(S.suspend(() => Emulation.SensorReadingXYZSchema)), "quaternion": S.optionalKey(S.suspend(() => Emulation.SensorReadingQuaternionSchema)) });
  export function parseSensorReading(value: unknown): SensorReading { return decodeProtocol<SensorReading>("Emulation.SensorReading", SensorReadingSchema, value); }
  export type PressureSource = "cpu";
  export const PressureSourceSchema: S.ConstraintDecoder<unknown> = S.Literals(["cpu"]);
  export function parsePressureSource(value: unknown): PressureSource { return decodeProtocol<PressureSource>("Emulation.PressureSource", PressureSourceSchema, value); }
  export type PressureState = "nominal" | "fair" | "serious" | "critical";
  export const PressureStateSchema: S.ConstraintDecoder<unknown> = S.Literals(["nominal","fair","serious","critical"]);
  export function parsePressureState(value: unknown): PressureState { return decodeProtocol<PressureState>("Emulation.PressureState", PressureStateSchema, value); }
  export type PressureMetadata = { "available"?: boolean };
  export const PressureMetadataSchema: S.ConstraintDecoder<unknown> = S.Struct({ "available": S.optionalKey(S.Boolean) });
  export function parsePressureMetadata(value: unknown): PressureMetadata { return decodeProtocol<PressureMetadata>("Emulation.PressureMetadata", PressureMetadataSchema, value); }
  export type WorkAreaInsets = { "top"?: number; "left"?: number; "bottom"?: number; "right"?: number };
  export const WorkAreaInsetsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "top": S.optionalKey(S.Int), "left": S.optionalKey(S.Int), "bottom": S.optionalKey(S.Int), "right": S.optionalKey(S.Int) });
  export function parseWorkAreaInsets(value: unknown): WorkAreaInsets { return decodeProtocol<WorkAreaInsets>("Emulation.WorkAreaInsets", WorkAreaInsetsSchema, value); }
  export type ScreenId = string;
  export const ScreenIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseScreenId(value: unknown): ScreenId { return decodeProtocol<ScreenId>("Emulation.ScreenId", ScreenIdSchema, value); }
  export type ScreenInfo = { "left": number; "top": number; "width": number; "height": number; "availLeft": number; "availTop": number; "availWidth": number; "availHeight": number; "devicePixelRatio": number; "orientation": Emulation.ScreenOrientation; "colorDepth": number; "isExtended": boolean; "isInternal": boolean; "isPrimary": boolean; "label": string; "id": Emulation.ScreenId };
  export const ScreenInfoSchema: S.ConstraintDecoder<unknown> = S.Struct({ "left": S.Int, "top": S.Int, "width": S.Int, "height": S.Int, "availLeft": S.Int, "availTop": S.Int, "availWidth": S.Int, "availHeight": S.Int, "devicePixelRatio": S.Finite, "orientation": S.suspend(() => Emulation.ScreenOrientationSchema), "colorDepth": S.Int, "isExtended": S.Boolean, "isInternal": S.Boolean, "isPrimary": S.Boolean, "label": S.String, "id": S.suspend(() => Emulation.ScreenIdSchema) });
  export function parseScreenInfo(value: unknown): ScreenInfo { return decodeProtocol<ScreenInfo>("Emulation.ScreenInfo", ScreenInfoSchema, value); }
  export type DisabledImageType = "avif" | "webp";
  export const DisabledImageTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["avif","webp"]);
  export function parseDisabledImageType(value: unknown): DisabledImageType { return decodeProtocol<DisabledImageType>("Emulation.DisabledImageType", DisabledImageTypeSchema, value); }
  export type CanEmulateParams = {  };
  export type CanEmulateResult = { "result": boolean };
  const CanEmulateResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "result": S.Boolean });
  export function canEmulate(params: CanEmulateParams = {}): CdpCommand<CanEmulateResult> { return cdpCommand<CanEmulateResult>("Emulation.canEmulate", params, CanEmulateResultSchema); }
  export type ClearDeviceMetricsOverrideParams = {  };
  export type ClearDeviceMetricsOverrideResult = {  };
  const ClearDeviceMetricsOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function clearDeviceMetricsOverride(params: ClearDeviceMetricsOverrideParams = {}): CdpCommand<ClearDeviceMetricsOverrideResult> { return cdpCommand<ClearDeviceMetricsOverrideResult>("Emulation.clearDeviceMetricsOverride", params, ClearDeviceMetricsOverrideResultSchema); }
  export type ClearGeolocationOverrideParams = {  };
  export type ClearGeolocationOverrideResult = {  };
  const ClearGeolocationOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function clearGeolocationOverride(params: ClearGeolocationOverrideParams = {}): CdpCommand<ClearGeolocationOverrideResult> { return cdpCommand<ClearGeolocationOverrideResult>("Emulation.clearGeolocationOverride", params, ClearGeolocationOverrideResultSchema); }
  export type ResetPageScaleFactorParams = {  };
  export type ResetPageScaleFactorResult = {  };
  const ResetPageScaleFactorResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function resetPageScaleFactor(params: ResetPageScaleFactorParams = {}): CdpCommand<ResetPageScaleFactorResult> { return cdpCommand<ResetPageScaleFactorResult>("Emulation.resetPageScaleFactor", params, ResetPageScaleFactorResultSchema); }
  export type SetFocusEmulationEnabledParams = { "enabled": boolean };
  export type SetFocusEmulationEnabledResult = {  };
  const SetFocusEmulationEnabledResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setFocusEmulationEnabled(params: SetFocusEmulationEnabledParams): CdpCommand<SetFocusEmulationEnabledResult> { return cdpCommand<SetFocusEmulationEnabledResult>("Emulation.setFocusEmulationEnabled", params, SetFocusEmulationEnabledResultSchema); }
  export type SetAutoDarkModeOverrideParams = { "enabled"?: boolean };
  export type SetAutoDarkModeOverrideResult = {  };
  const SetAutoDarkModeOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setAutoDarkModeOverride(params: SetAutoDarkModeOverrideParams = {}): CdpCommand<SetAutoDarkModeOverrideResult> { return cdpCommand<SetAutoDarkModeOverrideResult>("Emulation.setAutoDarkModeOverride", params, SetAutoDarkModeOverrideResultSchema); }
  export type SetCPUThrottlingRateParams = { "rate": number };
  export type SetCPUThrottlingRateResult = {  };
  const SetCPUThrottlingRateResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setCPUThrottlingRate(params: SetCPUThrottlingRateParams): CdpCommand<SetCPUThrottlingRateResult> { return cdpCommand<SetCPUThrottlingRateResult>("Emulation.setCPUThrottlingRate", params, SetCPUThrottlingRateResultSchema); }
  export type SetDefaultBackgroundColorOverrideParams = { "color"?: DOM.RGBA };
  export type SetDefaultBackgroundColorOverrideResult = {  };
  const SetDefaultBackgroundColorOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setDefaultBackgroundColorOverride(params: SetDefaultBackgroundColorOverrideParams = {}): CdpCommand<SetDefaultBackgroundColorOverrideResult> { return cdpCommand<SetDefaultBackgroundColorOverrideResult>("Emulation.setDefaultBackgroundColorOverride", params, SetDefaultBackgroundColorOverrideResultSchema); }
  export type SetSafeAreaInsetsOverrideParams = { "insets": Emulation.SafeAreaInsets };
  export type SetSafeAreaInsetsOverrideResult = {  };
  const SetSafeAreaInsetsOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setSafeAreaInsetsOverride(params: SetSafeAreaInsetsOverrideParams): CdpCommand<SetSafeAreaInsetsOverrideResult> { return cdpCommand<SetSafeAreaInsetsOverrideResult>("Emulation.setSafeAreaInsetsOverride", params, SetSafeAreaInsetsOverrideResultSchema); }
  export type SetDeviceMetricsOverrideParams = { "width": number; "height": number; "deviceScaleFactor": number; "mobile": boolean; "scale"?: number; "screenWidth"?: number; "screenHeight"?: number; "positionX"?: number; "positionY"?: number; "dontSetVisibleSize"?: boolean; "screenOrientation"?: Emulation.ScreenOrientation; "viewport"?: Page.Viewport; "displayFeature"?: Emulation.DisplayFeature; "devicePosture"?: Emulation.DevicePosture };
  export type SetDeviceMetricsOverrideResult = {  };
  const SetDeviceMetricsOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setDeviceMetricsOverride(params: SetDeviceMetricsOverrideParams): CdpCommand<SetDeviceMetricsOverrideResult> { return cdpCommand<SetDeviceMetricsOverrideResult>("Emulation.setDeviceMetricsOverride", params, SetDeviceMetricsOverrideResultSchema); }
  export type SetDevicePostureOverrideParams = { "posture": Emulation.DevicePosture };
  export type SetDevicePostureOverrideResult = {  };
  const SetDevicePostureOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setDevicePostureOverride(params: SetDevicePostureOverrideParams): CdpCommand<SetDevicePostureOverrideResult> { return cdpCommand<SetDevicePostureOverrideResult>("Emulation.setDevicePostureOverride", params, SetDevicePostureOverrideResultSchema); }
  export type ClearDevicePostureOverrideParams = {  };
  export type ClearDevicePostureOverrideResult = {  };
  const ClearDevicePostureOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function clearDevicePostureOverride(params: ClearDevicePostureOverrideParams = {}): CdpCommand<ClearDevicePostureOverrideResult> { return cdpCommand<ClearDevicePostureOverrideResult>("Emulation.clearDevicePostureOverride", params, ClearDevicePostureOverrideResultSchema); }
  export type SetDisplayFeaturesOverrideParams = { "features": Array<Emulation.DisplayFeature> };
  export type SetDisplayFeaturesOverrideResult = {  };
  const SetDisplayFeaturesOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setDisplayFeaturesOverride(params: SetDisplayFeaturesOverrideParams): CdpCommand<SetDisplayFeaturesOverrideResult> { return cdpCommand<SetDisplayFeaturesOverrideResult>("Emulation.setDisplayFeaturesOverride", params, SetDisplayFeaturesOverrideResultSchema); }
  export type ClearDisplayFeaturesOverrideParams = {  };
  export type ClearDisplayFeaturesOverrideResult = {  };
  const ClearDisplayFeaturesOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function clearDisplayFeaturesOverride(params: ClearDisplayFeaturesOverrideParams = {}): CdpCommand<ClearDisplayFeaturesOverrideResult> { return cdpCommand<ClearDisplayFeaturesOverrideResult>("Emulation.clearDisplayFeaturesOverride", params, ClearDisplayFeaturesOverrideResultSchema); }
  export type SetScrollbarsHiddenParams = { "hidden": boolean };
  export type SetScrollbarsHiddenResult = {  };
  const SetScrollbarsHiddenResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setScrollbarsHidden(params: SetScrollbarsHiddenParams): CdpCommand<SetScrollbarsHiddenResult> { return cdpCommand<SetScrollbarsHiddenResult>("Emulation.setScrollbarsHidden", params, SetScrollbarsHiddenResultSchema); }
  export type SetDocumentCookieDisabledParams = { "disabled": boolean };
  export type SetDocumentCookieDisabledResult = {  };
  const SetDocumentCookieDisabledResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setDocumentCookieDisabled(params: SetDocumentCookieDisabledParams): CdpCommand<SetDocumentCookieDisabledResult> { return cdpCommand<SetDocumentCookieDisabledResult>("Emulation.setDocumentCookieDisabled", params, SetDocumentCookieDisabledResultSchema); }
  export type SetEmitTouchEventsForMouseParams = { "enabled": boolean; "configuration"?: "mobile" | "desktop" };
  export type SetEmitTouchEventsForMouseResult = {  };
  const SetEmitTouchEventsForMouseResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setEmitTouchEventsForMouse(params: SetEmitTouchEventsForMouseParams): CdpCommand<SetEmitTouchEventsForMouseResult> { return cdpCommand<SetEmitTouchEventsForMouseResult>("Emulation.setEmitTouchEventsForMouse", params, SetEmitTouchEventsForMouseResultSchema); }
  export type SetEmulatedMediaParams = { "media"?: string; "features"?: Array<Emulation.MediaFeature> };
  export type SetEmulatedMediaResult = {  };
  const SetEmulatedMediaResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setEmulatedMedia(params: SetEmulatedMediaParams = {}): CdpCommand<SetEmulatedMediaResult> { return cdpCommand<SetEmulatedMediaResult>("Emulation.setEmulatedMedia", params, SetEmulatedMediaResultSchema); }
  export type SetEmulatedVisionDeficiencyParams = { "type": "none" | "blurredVision" | "reducedContrast" | "achromatopsia" | "deuteranopia" | "protanopia" | "tritanopia" };
  export type SetEmulatedVisionDeficiencyResult = {  };
  const SetEmulatedVisionDeficiencyResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setEmulatedVisionDeficiency(params: SetEmulatedVisionDeficiencyParams): CdpCommand<SetEmulatedVisionDeficiencyResult> { return cdpCommand<SetEmulatedVisionDeficiencyResult>("Emulation.setEmulatedVisionDeficiency", params, SetEmulatedVisionDeficiencyResultSchema); }
  export type SetEmulatedOSTextScaleParams = { "scale"?: number };
  export type SetEmulatedOSTextScaleResult = {  };
  const SetEmulatedOSTextScaleResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setEmulatedOSTextScale(params: SetEmulatedOSTextScaleParams = {}): CdpCommand<SetEmulatedOSTextScaleResult> { return cdpCommand<SetEmulatedOSTextScaleResult>("Emulation.setEmulatedOSTextScale", params, SetEmulatedOSTextScaleResultSchema); }
  export type SetGeolocationOverrideParams = { "latitude"?: number; "longitude"?: number; "accuracy"?: number; "altitude"?: number; "altitudeAccuracy"?: number; "heading"?: number; "speed"?: number };
  export type SetGeolocationOverrideResult = {  };
  const SetGeolocationOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setGeolocationOverride(params: SetGeolocationOverrideParams = {}): CdpCommand<SetGeolocationOverrideResult> { return cdpCommand<SetGeolocationOverrideResult>("Emulation.setGeolocationOverride", params, SetGeolocationOverrideResultSchema); }
  export type GetOverriddenSensorInformationParams = { "type": Emulation.SensorType };
  export type GetOverriddenSensorInformationResult = { "requestedSamplingFrequency": number };
  const GetOverriddenSensorInformationResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "requestedSamplingFrequency": S.Finite });
  export function getOverriddenSensorInformation(params: GetOverriddenSensorInformationParams): CdpCommand<GetOverriddenSensorInformationResult> { return cdpCommand<GetOverriddenSensorInformationResult>("Emulation.getOverriddenSensorInformation", params, GetOverriddenSensorInformationResultSchema); }
  export type SetSensorOverrideEnabledParams = { "enabled": boolean; "type": Emulation.SensorType; "metadata"?: Emulation.SensorMetadata };
  export type SetSensorOverrideEnabledResult = {  };
  const SetSensorOverrideEnabledResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setSensorOverrideEnabled(params: SetSensorOverrideEnabledParams): CdpCommand<SetSensorOverrideEnabledResult> { return cdpCommand<SetSensorOverrideEnabledResult>("Emulation.setSensorOverrideEnabled", params, SetSensorOverrideEnabledResultSchema); }
  export type SetSensorOverrideReadingsParams = { "type": Emulation.SensorType; "reading": Emulation.SensorReading };
  export type SetSensorOverrideReadingsResult = {  };
  const SetSensorOverrideReadingsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setSensorOverrideReadings(params: SetSensorOverrideReadingsParams): CdpCommand<SetSensorOverrideReadingsResult> { return cdpCommand<SetSensorOverrideReadingsResult>("Emulation.setSensorOverrideReadings", params, SetSensorOverrideReadingsResultSchema); }
  export type SetPressureSourceOverrideEnabledParams = { "enabled": boolean; "source": Emulation.PressureSource; "metadata"?: Emulation.PressureMetadata };
  export type SetPressureSourceOverrideEnabledResult = {  };
  const SetPressureSourceOverrideEnabledResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setPressureSourceOverrideEnabled(params: SetPressureSourceOverrideEnabledParams): CdpCommand<SetPressureSourceOverrideEnabledResult> { return cdpCommand<SetPressureSourceOverrideEnabledResult>("Emulation.setPressureSourceOverrideEnabled", params, SetPressureSourceOverrideEnabledResultSchema); }
  export type SetPressureStateOverrideParams = { "source": Emulation.PressureSource; "state": Emulation.PressureState };
  export type SetPressureStateOverrideResult = {  };
  const SetPressureStateOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setPressureStateOverride(params: SetPressureStateOverrideParams): CdpCommand<SetPressureStateOverrideResult> { return cdpCommand<SetPressureStateOverrideResult>("Emulation.setPressureStateOverride", params, SetPressureStateOverrideResultSchema); }
  export type SetPressureDataOverrideParams = { "source": Emulation.PressureSource; "state": Emulation.PressureState; "ownContributionEstimate"?: number };
  export type SetPressureDataOverrideResult = {  };
  const SetPressureDataOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setPressureDataOverride(params: SetPressureDataOverrideParams): CdpCommand<SetPressureDataOverrideResult> { return cdpCommand<SetPressureDataOverrideResult>("Emulation.setPressureDataOverride", params, SetPressureDataOverrideResultSchema); }
  export type SetIdleOverrideParams = { "isUserActive": boolean; "isScreenUnlocked": boolean };
  export type SetIdleOverrideResult = {  };
  const SetIdleOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setIdleOverride(params: SetIdleOverrideParams): CdpCommand<SetIdleOverrideResult> { return cdpCommand<SetIdleOverrideResult>("Emulation.setIdleOverride", params, SetIdleOverrideResultSchema); }
  export type ClearIdleOverrideParams = {  };
  export type ClearIdleOverrideResult = {  };
  const ClearIdleOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function clearIdleOverride(params: ClearIdleOverrideParams = {}): CdpCommand<ClearIdleOverrideResult> { return cdpCommand<ClearIdleOverrideResult>("Emulation.clearIdleOverride", params, ClearIdleOverrideResultSchema); }
  export type SetNavigatorOverridesParams = { "platform": string };
  export type SetNavigatorOverridesResult = {  };
  const SetNavigatorOverridesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setNavigatorOverrides(params: SetNavigatorOverridesParams): CdpCommand<SetNavigatorOverridesResult> { return cdpCommand<SetNavigatorOverridesResult>("Emulation.setNavigatorOverrides", params, SetNavigatorOverridesResultSchema); }
  export type SetPageScaleFactorParams = { "pageScaleFactor": number };
  export type SetPageScaleFactorResult = {  };
  const SetPageScaleFactorResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setPageScaleFactor(params: SetPageScaleFactorParams): CdpCommand<SetPageScaleFactorResult> { return cdpCommand<SetPageScaleFactorResult>("Emulation.setPageScaleFactor", params, SetPageScaleFactorResultSchema); }
  export type SetScriptExecutionDisabledParams = { "value": boolean };
  export type SetScriptExecutionDisabledResult = {  };
  const SetScriptExecutionDisabledResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setScriptExecutionDisabled(params: SetScriptExecutionDisabledParams): CdpCommand<SetScriptExecutionDisabledResult> { return cdpCommand<SetScriptExecutionDisabledResult>("Emulation.setScriptExecutionDisabled", params, SetScriptExecutionDisabledResultSchema); }
  export type SetTouchEmulationEnabledParams = { "enabled": boolean; "maxTouchPoints"?: number };
  export type SetTouchEmulationEnabledResult = {  };
  const SetTouchEmulationEnabledResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setTouchEmulationEnabled(params: SetTouchEmulationEnabledParams): CdpCommand<SetTouchEmulationEnabledResult> { return cdpCommand<SetTouchEmulationEnabledResult>("Emulation.setTouchEmulationEnabled", params, SetTouchEmulationEnabledResultSchema); }
  export type SetVirtualTimePolicyParams = { "policy": Emulation.VirtualTimePolicy; "budget"?: number; "maxVirtualTimeTaskStarvationCount"?: number; "initialVirtualTime"?: Network.TimeSinceEpoch };
  export type SetVirtualTimePolicyResult = { "virtualTimeTicksBase": number };
  const SetVirtualTimePolicyResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "virtualTimeTicksBase": S.Finite });
  export function setVirtualTimePolicy(params: SetVirtualTimePolicyParams): CdpCommand<SetVirtualTimePolicyResult> { return cdpCommand<SetVirtualTimePolicyResult>("Emulation.setVirtualTimePolicy", params, SetVirtualTimePolicyResultSchema); }
  export type SetLocaleOverrideParams = { "locale"?: string };
  export type SetLocaleOverrideResult = {  };
  const SetLocaleOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setLocaleOverride(params: SetLocaleOverrideParams = {}): CdpCommand<SetLocaleOverrideResult> { return cdpCommand<SetLocaleOverrideResult>("Emulation.setLocaleOverride", params, SetLocaleOverrideResultSchema); }
  export type SetTimezoneOverrideParams = { "timezoneId": string };
  export type SetTimezoneOverrideResult = {  };
  const SetTimezoneOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setTimezoneOverride(params: SetTimezoneOverrideParams): CdpCommand<SetTimezoneOverrideResult> { return cdpCommand<SetTimezoneOverrideResult>("Emulation.setTimezoneOverride", params, SetTimezoneOverrideResultSchema); }
  export type SetVisibleSizeParams = { "width": number; "height": number };
  export type SetVisibleSizeResult = {  };
  const SetVisibleSizeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setVisibleSize(params: SetVisibleSizeParams): CdpCommand<SetVisibleSizeResult> { return cdpCommand<SetVisibleSizeResult>("Emulation.setVisibleSize", params, SetVisibleSizeResultSchema); }
  export type SetDisabledImageTypesParams = { "imageTypes": Array<Emulation.DisabledImageType> };
  export type SetDisabledImageTypesResult = {  };
  const SetDisabledImageTypesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setDisabledImageTypes(params: SetDisabledImageTypesParams): CdpCommand<SetDisabledImageTypesResult> { return cdpCommand<SetDisabledImageTypesResult>("Emulation.setDisabledImageTypes", params, SetDisabledImageTypesResultSchema); }
  export type SetDataSaverOverrideParams = { "dataSaverEnabled"?: boolean };
  export type SetDataSaverOverrideResult = {  };
  const SetDataSaverOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setDataSaverOverride(params: SetDataSaverOverrideParams = {}): CdpCommand<SetDataSaverOverrideResult> { return cdpCommand<SetDataSaverOverrideResult>("Emulation.setDataSaverOverride", params, SetDataSaverOverrideResultSchema); }
  export type SetHardwareConcurrencyOverrideParams = { "hardwareConcurrency": number };
  export type SetHardwareConcurrencyOverrideResult = {  };
  const SetHardwareConcurrencyOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setHardwareConcurrencyOverride(params: SetHardwareConcurrencyOverrideParams): CdpCommand<SetHardwareConcurrencyOverrideResult> { return cdpCommand<SetHardwareConcurrencyOverrideResult>("Emulation.setHardwareConcurrencyOverride", params, SetHardwareConcurrencyOverrideResultSchema); }
  export type SetUserAgentOverrideParams = { "userAgent": string; "acceptLanguage"?: string; "platform"?: string; "userAgentMetadata"?: Emulation.UserAgentMetadata };
  export type SetUserAgentOverrideResult = {  };
  const SetUserAgentOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setUserAgentOverride(params: SetUserAgentOverrideParams): CdpCommand<SetUserAgentOverrideResult> { return cdpCommand<SetUserAgentOverrideResult>("Emulation.setUserAgentOverride", params, SetUserAgentOverrideResultSchema); }
  export type SetAutomationOverrideParams = { "enabled": boolean };
  export type SetAutomationOverrideResult = {  };
  const SetAutomationOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setAutomationOverride(params: SetAutomationOverrideParams): CdpCommand<SetAutomationOverrideResult> { return cdpCommand<SetAutomationOverrideResult>("Emulation.setAutomationOverride", params, SetAutomationOverrideResultSchema); }
  export type SetSmallViewportHeightDifferenceOverrideParams = { "difference": number };
  export type SetSmallViewportHeightDifferenceOverrideResult = {  };
  const SetSmallViewportHeightDifferenceOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setSmallViewportHeightDifferenceOverride(params: SetSmallViewportHeightDifferenceOverrideParams): CdpCommand<SetSmallViewportHeightDifferenceOverrideResult> { return cdpCommand<SetSmallViewportHeightDifferenceOverrideResult>("Emulation.setSmallViewportHeightDifferenceOverride", params, SetSmallViewportHeightDifferenceOverrideResultSchema); }
  export type GetScreenInfosParams = {  };
  export type GetScreenInfosResult = { "screenInfos": Array<Emulation.ScreenInfo> };
  const GetScreenInfosResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "screenInfos": S.Array(S.suspend(() => Emulation.ScreenInfoSchema)) });
  export function getScreenInfos(params: GetScreenInfosParams = {}): CdpCommand<GetScreenInfosResult> { return cdpCommand<GetScreenInfosResult>("Emulation.getScreenInfos", params, GetScreenInfosResultSchema); }
  export type AddScreenParams = { "left": number; "top": number; "width": number; "height": number; "workAreaInsets"?: Emulation.WorkAreaInsets; "devicePixelRatio"?: number; "rotation"?: number; "colorDepth"?: number; "label"?: string; "isInternal"?: boolean };
  export type AddScreenResult = { "screenInfo": Emulation.ScreenInfo };
  const AddScreenResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "screenInfo": S.suspend(() => Emulation.ScreenInfoSchema) });
  export function addScreen(params: AddScreenParams): CdpCommand<AddScreenResult> { return cdpCommand<AddScreenResult>("Emulation.addScreen", params, AddScreenResultSchema); }
  export type RemoveScreenParams = { "screenId": Emulation.ScreenId };
  export type RemoveScreenResult = {  };
  const RemoveScreenResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function removeScreen(params: RemoveScreenParams): CdpCommand<RemoveScreenResult> { return cdpCommand<RemoveScreenResult>("Emulation.removeScreen", params, RemoveScreenResultSchema); }
  export const events = {
    virtualTimeBudgetExpired: cdpEvent<{  }>("Emulation.virtualTimeBudgetExpired", S.Struct({  })),
  };
}
export namespace EventBreakpoints {
  export type SetInstrumentationBreakpointParams = { "eventName": string };
  export type SetInstrumentationBreakpointResult = {  };
  const SetInstrumentationBreakpointResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setInstrumentationBreakpoint(params: SetInstrumentationBreakpointParams): CdpCommand<SetInstrumentationBreakpointResult> { return cdpCommand<SetInstrumentationBreakpointResult>("EventBreakpoints.setInstrumentationBreakpoint", params, SetInstrumentationBreakpointResultSchema); }
  export type RemoveInstrumentationBreakpointParams = { "eventName": string };
  export type RemoveInstrumentationBreakpointResult = {  };
  const RemoveInstrumentationBreakpointResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function removeInstrumentationBreakpoint(params: RemoveInstrumentationBreakpointParams): CdpCommand<RemoveInstrumentationBreakpointResult> { return cdpCommand<RemoveInstrumentationBreakpointResult>("EventBreakpoints.removeInstrumentationBreakpoint", params, RemoveInstrumentationBreakpointResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("EventBreakpoints.disable", params, DisableResultSchema); }
  export const events = {
  };
}
export namespace Extensions {
  export type StorageArea = "session" | "local" | "sync" | "managed";
  export const StorageAreaSchema: S.ConstraintDecoder<unknown> = S.Literals(["session","local","sync","managed"]);
  export function parseStorageArea(value: unknown): StorageArea { return decodeProtocol<StorageArea>("Extensions.StorageArea", StorageAreaSchema, value); }
  export type TriggerActionParams = { "id": string; "targetId": string };
  export type TriggerActionResult = {  };
  const TriggerActionResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function triggerAction(params: TriggerActionParams): CdpCommand<TriggerActionResult> { return cdpCommand<TriggerActionResult>("Extensions.triggerAction", params, TriggerActionResultSchema); }
  export type LoadUnpackedParams = { "path": string; "enableInIncognito"?: boolean };
  export type LoadUnpackedResult = { "id": string };
  const LoadUnpackedResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "id": S.String });
  export function loadUnpacked(params: LoadUnpackedParams): CdpCommand<LoadUnpackedResult> { return cdpCommand<LoadUnpackedResult>("Extensions.loadUnpacked", params, LoadUnpackedResultSchema); }
  export type UninstallParams = { "id": string };
  export type UninstallResult = {  };
  const UninstallResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function uninstall(params: UninstallParams): CdpCommand<UninstallResult> { return cdpCommand<UninstallResult>("Extensions.uninstall", params, UninstallResultSchema); }
  export type GetStorageItemsParams = { "id": string; "storageArea": Extensions.StorageArea; "keys"?: Array<string> };
  export type GetStorageItemsResult = { "data": Record<string, JSONValue> };
  const GetStorageItemsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "data": S.Record(S.String, S.MutableJson) });
  export function getStorageItems(params: GetStorageItemsParams): CdpCommand<GetStorageItemsResult> { return cdpCommand<GetStorageItemsResult>("Extensions.getStorageItems", params, GetStorageItemsResultSchema); }
  export type RemoveStorageItemsParams = { "id": string; "storageArea": Extensions.StorageArea; "keys": Array<string> };
  export type RemoveStorageItemsResult = {  };
  const RemoveStorageItemsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function removeStorageItems(params: RemoveStorageItemsParams): CdpCommand<RemoveStorageItemsResult> { return cdpCommand<RemoveStorageItemsResult>("Extensions.removeStorageItems", params, RemoveStorageItemsResultSchema); }
  export type ClearStorageItemsParams = { "id": string; "storageArea": Extensions.StorageArea };
  export type ClearStorageItemsResult = {  };
  const ClearStorageItemsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function clearStorageItems(params: ClearStorageItemsParams): CdpCommand<ClearStorageItemsResult> { return cdpCommand<ClearStorageItemsResult>("Extensions.clearStorageItems", params, ClearStorageItemsResultSchema); }
  export type SetStorageItemsParams = { "id": string; "storageArea": Extensions.StorageArea; "values": Record<string, JSONValue> };
  export type SetStorageItemsResult = {  };
  const SetStorageItemsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setStorageItems(params: SetStorageItemsParams): CdpCommand<SetStorageItemsResult> { return cdpCommand<SetStorageItemsResult>("Extensions.setStorageItems", params, SetStorageItemsResultSchema); }
  export const events = {
  };
}
export namespace FedCm {
  export type LoginState = "SignIn" | "SignUp";
  export const LoginStateSchema: S.ConstraintDecoder<unknown> = S.Literals(["SignIn","SignUp"]);
  export function parseLoginState(value: unknown): LoginState { return decodeProtocol<LoginState>("FedCm.LoginState", LoginStateSchema, value); }
  export type DialogType = "AccountChooser" | "AutoReauthn" | "ConfirmIdpLogin" | "Error";
  export const DialogTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["AccountChooser","AutoReauthn","ConfirmIdpLogin","Error"]);
  export function parseDialogType(value: unknown): DialogType { return decodeProtocol<DialogType>("FedCm.DialogType", DialogTypeSchema, value); }
  export type DialogButton = "ConfirmIdpLoginContinue" | "ErrorGotIt" | "ErrorMoreDetails";
  export const DialogButtonSchema: S.ConstraintDecoder<unknown> = S.Literals(["ConfirmIdpLoginContinue","ErrorGotIt","ErrorMoreDetails"]);
  export function parseDialogButton(value: unknown): DialogButton { return decodeProtocol<DialogButton>("FedCm.DialogButton", DialogButtonSchema, value); }
  export type AccountUrlType = "TermsOfService" | "PrivacyPolicy";
  export const AccountUrlTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["TermsOfService","PrivacyPolicy"]);
  export function parseAccountUrlType(value: unknown): AccountUrlType { return decodeProtocol<AccountUrlType>("FedCm.AccountUrlType", AccountUrlTypeSchema, value); }
  export type Account = { "accountId": string; "email": string; "name": string; "givenName": string; "pictureUrl": string; "idpConfigUrl": string; "idpLoginUrl": string; "loginState": FedCm.LoginState; "termsOfServiceUrl"?: string; "privacyPolicyUrl"?: string };
  export const AccountSchema: S.ConstraintDecoder<unknown> = S.Struct({ "accountId": S.String, "email": S.String, "name": S.String, "givenName": S.String, "pictureUrl": S.String, "idpConfigUrl": S.String, "idpLoginUrl": S.String, "loginState": S.suspend(() => FedCm.LoginStateSchema), "termsOfServiceUrl": S.optionalKey(S.String), "privacyPolicyUrl": S.optionalKey(S.String) });
  export function parseAccount(value: unknown): Account { return decodeProtocol<Account>("FedCm.Account", AccountSchema, value); }
  export type EnableParams = { "disableRejectionDelay"?: boolean };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("FedCm.enable", params, EnableResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("FedCm.disable", params, DisableResultSchema); }
  export type SelectAccountParams = { "dialogId": string; "accountIndex": number };
  export type SelectAccountResult = {  };
  const SelectAccountResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function selectAccount(params: SelectAccountParams): CdpCommand<SelectAccountResult> { return cdpCommand<SelectAccountResult>("FedCm.selectAccount", params, SelectAccountResultSchema); }
  export type ClickDialogButtonParams = { "dialogId": string; "dialogButton": FedCm.DialogButton };
  export type ClickDialogButtonResult = {  };
  const ClickDialogButtonResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function clickDialogButton(params: ClickDialogButtonParams): CdpCommand<ClickDialogButtonResult> { return cdpCommand<ClickDialogButtonResult>("FedCm.clickDialogButton", params, ClickDialogButtonResultSchema); }
  export type OpenUrlParams = { "dialogId": string; "accountIndex": number; "accountUrlType": FedCm.AccountUrlType };
  export type OpenUrlResult = {  };
  const OpenUrlResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function openUrl(params: OpenUrlParams): CdpCommand<OpenUrlResult> { return cdpCommand<OpenUrlResult>("FedCm.openUrl", params, OpenUrlResultSchema); }
  export type DismissDialogParams = { "dialogId": string; "triggerCooldown"?: boolean };
  export type DismissDialogResult = {  };
  const DismissDialogResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function dismissDialog(params: DismissDialogParams): CdpCommand<DismissDialogResult> { return cdpCommand<DismissDialogResult>("FedCm.dismissDialog", params, DismissDialogResultSchema); }
  export type ResetCooldownParams = {  };
  export type ResetCooldownResult = {  };
  const ResetCooldownResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function resetCooldown(params: ResetCooldownParams = {}): CdpCommand<ResetCooldownResult> { return cdpCommand<ResetCooldownResult>("FedCm.resetCooldown", params, ResetCooldownResultSchema); }
  export const events = {
    dialogShown: cdpEvent<{ "dialogId": string; "dialogType": FedCm.DialogType; "accounts": Array<FedCm.Account>; "title": string; "subtitle"?: string }>("FedCm.dialogShown", S.Struct({ "dialogId": S.String, "dialogType": S.suspend(() => FedCm.DialogTypeSchema), "accounts": S.Array(S.suspend(() => FedCm.AccountSchema)), "title": S.String, "subtitle": S.optionalKey(S.String) })),
    dialogClosed: cdpEvent<{ "dialogId": string }>("FedCm.dialogClosed", S.Struct({ "dialogId": S.String })),
  };
}
export namespace Fetch {
  export type RequestId = string;
  export const RequestIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseRequestId(value: unknown): RequestId { return decodeProtocol<RequestId>("Fetch.RequestId", RequestIdSchema, value); }
  export type RequestStage = "Request" | "Response";
  export const RequestStageSchema: S.ConstraintDecoder<unknown> = S.Literals(["Request","Response"]);
  export function parseRequestStage(value: unknown): RequestStage { return decodeProtocol<RequestStage>("Fetch.RequestStage", RequestStageSchema, value); }
  export type RequestPattern = { "urlPattern"?: string; "resourceType"?: Network.ResourceType; "requestStage"?: Fetch.RequestStage };
  export const RequestPatternSchema: S.ConstraintDecoder<unknown> = S.Struct({ "urlPattern": S.optionalKey(S.String), "resourceType": S.optionalKey(S.suspend(() => Network.ResourceTypeSchema)), "requestStage": S.optionalKey(S.suspend(() => Fetch.RequestStageSchema)) });
  export function parseRequestPattern(value: unknown): RequestPattern { return decodeProtocol<RequestPattern>("Fetch.RequestPattern", RequestPatternSchema, value); }
  export type HeaderEntry = { "name": string; "value": string };
  export const HeaderEntrySchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "value": S.String });
  export function parseHeaderEntry(value: unknown): HeaderEntry { return decodeProtocol<HeaderEntry>("Fetch.HeaderEntry", HeaderEntrySchema, value); }
  export type AuthChallenge = { "source"?: "Server" | "Proxy"; "origin": string; "scheme": string; "realm": string };
  export const AuthChallengeSchema: S.ConstraintDecoder<unknown> = S.Struct({ "source": S.optionalKey(S.Literals(["Server","Proxy"])), "origin": S.String, "scheme": S.String, "realm": S.String });
  export function parseAuthChallenge(value: unknown): AuthChallenge { return decodeProtocol<AuthChallenge>("Fetch.AuthChallenge", AuthChallengeSchema, value); }
  export type AuthChallengeResponse = { "response": "Default" | "CancelAuth" | "ProvideCredentials"; "username"?: string; "password"?: string };
  export const AuthChallengeResponseSchema: S.ConstraintDecoder<unknown> = S.Struct({ "response": S.Literals(["Default","CancelAuth","ProvideCredentials"]), "username": S.optionalKey(S.String), "password": S.optionalKey(S.String) });
  export function parseAuthChallengeResponse(value: unknown): AuthChallengeResponse { return decodeProtocol<AuthChallengeResponse>("Fetch.AuthChallengeResponse", AuthChallengeResponseSchema, value); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("Fetch.disable", params, DisableResultSchema); }
  export type EnableParams = { "patterns"?: Array<Fetch.RequestPattern>; "handleAuthRequests"?: boolean };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("Fetch.enable", params, EnableResultSchema); }
  export type FailRequestParams = { "requestId": Fetch.RequestId; "errorReason": Network.ErrorReason };
  export type FailRequestResult = {  };
  const FailRequestResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function failRequest(params: FailRequestParams): CdpCommand<FailRequestResult> { return cdpCommand<FailRequestResult>("Fetch.failRequest", params, FailRequestResultSchema); }
  export type FulfillRequestParams = { "requestId": Fetch.RequestId; "responseCode": number; "responseHeaders"?: Array<Fetch.HeaderEntry>; "binaryResponseHeaders"?: string; "body"?: string; "responsePhrase"?: string };
  export type FulfillRequestResult = {  };
  const FulfillRequestResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function fulfillRequest(params: FulfillRequestParams): CdpCommand<FulfillRequestResult> { return cdpCommand<FulfillRequestResult>("Fetch.fulfillRequest", params, FulfillRequestResultSchema); }
  export type ContinueRequestParams = { "requestId": Fetch.RequestId; "url"?: string; "method"?: string; "postData"?: string; "headers"?: Array<Fetch.HeaderEntry>; "interceptResponse"?: boolean };
  export type ContinueRequestResult = {  };
  const ContinueRequestResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function continueRequest(params: ContinueRequestParams): CdpCommand<ContinueRequestResult> { return cdpCommand<ContinueRequestResult>("Fetch.continueRequest", params, ContinueRequestResultSchema); }
  export type ContinueWithAuthParams = { "requestId": Fetch.RequestId; "authChallengeResponse": Fetch.AuthChallengeResponse };
  export type ContinueWithAuthResult = {  };
  const ContinueWithAuthResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function continueWithAuth(params: ContinueWithAuthParams): CdpCommand<ContinueWithAuthResult> { return cdpCommand<ContinueWithAuthResult>("Fetch.continueWithAuth", params, ContinueWithAuthResultSchema); }
  export type ContinueResponseParams = { "requestId": Fetch.RequestId; "responseCode"?: number; "responsePhrase"?: string; "responseHeaders"?: Array<Fetch.HeaderEntry>; "binaryResponseHeaders"?: string };
  export type ContinueResponseResult = {  };
  const ContinueResponseResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function continueResponse(params: ContinueResponseParams): CdpCommand<ContinueResponseResult> { return cdpCommand<ContinueResponseResult>("Fetch.continueResponse", params, ContinueResponseResultSchema); }
  export type GetResponseBodyParams = { "requestId": Fetch.RequestId };
  export type GetResponseBodyResult = { "body": string; "base64Encoded": boolean };
  const GetResponseBodyResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "body": S.String, "base64Encoded": S.Boolean });
  export function getResponseBody(params: GetResponseBodyParams): CdpCommand<GetResponseBodyResult> { return cdpCommand<GetResponseBodyResult>("Fetch.getResponseBody", params, GetResponseBodyResultSchema); }
  export type TakeResponseBodyAsStreamParams = { "requestId": Fetch.RequestId };
  export type TakeResponseBodyAsStreamResult = { "stream": IO.StreamHandle };
  const TakeResponseBodyAsStreamResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "stream": S.suspend(() => IO.StreamHandleSchema) });
  export function takeResponseBodyAsStream(params: TakeResponseBodyAsStreamParams): CdpCommand<TakeResponseBodyAsStreamResult> { return cdpCommand<TakeResponseBodyAsStreamResult>("Fetch.takeResponseBodyAsStream", params, TakeResponseBodyAsStreamResultSchema); }
  export const events = {
    requestPaused: cdpEvent<{ "requestId": Fetch.RequestId; "request": Network.Request; "frameId": Page.FrameId; "resourceType": Network.ResourceType; "responseErrorReason"?: Network.ErrorReason; "responseStatusCode"?: number; "responseStatusText"?: string; "responseHeaders"?: Array<Fetch.HeaderEntry>; "networkId"?: Network.RequestId; "redirectedRequestId"?: Fetch.RequestId }>("Fetch.requestPaused", S.Struct({ "requestId": S.suspend(() => Fetch.RequestIdSchema), "request": S.suspend(() => Network.RequestSchema), "frameId": S.suspend(() => Page.FrameIdSchema), "resourceType": S.suspend(() => Network.ResourceTypeSchema), "responseErrorReason": S.optionalKey(S.suspend(() => Network.ErrorReasonSchema)), "responseStatusCode": S.optionalKey(S.Int), "responseStatusText": S.optionalKey(S.String), "responseHeaders": S.optionalKey(S.Array(S.suspend(() => Fetch.HeaderEntrySchema))), "networkId": S.optionalKey(S.suspend(() => Network.RequestIdSchema)), "redirectedRequestId": S.optionalKey(S.suspend(() => Fetch.RequestIdSchema)) })),
    authRequired: cdpEvent<{ "requestId": Fetch.RequestId; "request": Network.Request; "frameId": Page.FrameId; "resourceType": Network.ResourceType; "authChallenge": Fetch.AuthChallenge }>("Fetch.authRequired", S.Struct({ "requestId": S.suspend(() => Fetch.RequestIdSchema), "request": S.suspend(() => Network.RequestSchema), "frameId": S.suspend(() => Page.FrameIdSchema), "resourceType": S.suspend(() => Network.ResourceTypeSchema), "authChallenge": S.suspend(() => Fetch.AuthChallengeSchema) })),
  };
}
export namespace FileSystem {
  export type File = { "name": string; "lastModified": Network.TimeSinceEpoch; "size": number; "type": string };
  export const FileSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "lastModified": S.suspend(() => Network.TimeSinceEpochSchema), "size": S.Finite, "type": S.String });
  export function parseFile(value: unknown): File { return decodeProtocol<File>("FileSystem.File", FileSchema, value); }
  export type Directory = { "name": string; "nestedDirectories": Array<string>; "nestedFiles": Array<FileSystem.File> };
  export const DirectorySchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "nestedDirectories": S.Array(S.String), "nestedFiles": S.Array(S.suspend(() => FileSystem.FileSchema)) });
  export function parseDirectory(value: unknown): Directory { return decodeProtocol<Directory>("FileSystem.Directory", DirectorySchema, value); }
  export type BucketFileSystemLocator = { "storageKey": Storage.SerializedStorageKey; "bucketName"?: string; "pathComponents": Array<string> };
  export const BucketFileSystemLocatorSchema: S.ConstraintDecoder<unknown> = S.Struct({ "storageKey": S.suspend(() => Storage.SerializedStorageKeySchema), "bucketName": S.optionalKey(S.String), "pathComponents": S.Array(S.String) });
  export function parseBucketFileSystemLocator(value: unknown): BucketFileSystemLocator { return decodeProtocol<BucketFileSystemLocator>("FileSystem.BucketFileSystemLocator", BucketFileSystemLocatorSchema, value); }
  export type GetDirectoryParams = { "bucketFileSystemLocator": FileSystem.BucketFileSystemLocator };
  export type GetDirectoryResult = { "directory": FileSystem.Directory };
  const GetDirectoryResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "directory": S.suspend(() => FileSystem.DirectorySchema) });
  export function getDirectory(params: GetDirectoryParams): CdpCommand<GetDirectoryResult> { return cdpCommand<GetDirectoryResult>("FileSystem.getDirectory", params, GetDirectoryResultSchema); }
  export const events = {
  };
}
export namespace HeadlessExperimental {
  export type ScreenshotParams = { "format"?: "jpeg" | "png" | "webp"; "quality"?: number; "optimizeForSpeed"?: boolean };
  export const ScreenshotParamsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "format": S.optionalKey(S.Literals(["jpeg","png","webp"])), "quality": S.optionalKey(S.Int), "optimizeForSpeed": S.optionalKey(S.Boolean) });
  export function parseScreenshotParams(value: unknown): ScreenshotParams { return decodeProtocol<ScreenshotParams>("HeadlessExperimental.ScreenshotParams", ScreenshotParamsSchema, value); }
  export type BeginFrameParams = { "frameTimeTicks"?: number; "interval"?: number; "noDisplayUpdates"?: boolean; "screenshot"?: HeadlessExperimental.ScreenshotParams };
  export type BeginFrameResult = { "hasDamage": boolean; "screenshotData"?: string };
  const BeginFrameResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "hasDamage": S.Boolean, "screenshotData": S.optionalKey(S.String) });
  export function beginFrame(params: BeginFrameParams = {}): CdpCommand<BeginFrameResult> { return cdpCommand<BeginFrameResult>("HeadlessExperimental.beginFrame", params, BeginFrameResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("HeadlessExperimental.disable", params, DisableResultSchema); }
  export type EnableParams = {  };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("HeadlessExperimental.enable", params, EnableResultSchema); }
  export const events = {
  };
}
export namespace IO {
  export type StreamHandle = string;
  export const StreamHandleSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseStreamHandle(value: unknown): StreamHandle { return decodeProtocol<StreamHandle>("IO.StreamHandle", StreamHandleSchema, value); }
  export type CloseParams = { "handle": IO.StreamHandle };
  export type CloseResult = {  };
  const CloseResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function close(params: CloseParams): CdpCommand<CloseResult> { return cdpCommand<CloseResult>("IO.close", params, CloseResultSchema); }
  export type ReadParams = { "handle": IO.StreamHandle; "offset"?: number; "size"?: number };
  export type ReadResult = { "base64Encoded"?: boolean; "data": string; "eof": boolean };
  const ReadResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "base64Encoded": S.optionalKey(S.Boolean), "data": S.String, "eof": S.Boolean });
  export function read(params: ReadParams): CdpCommand<ReadResult> { return cdpCommand<ReadResult>("IO.read", params, ReadResultSchema); }
  export type ResolveBlobParams = { "objectId": Runtime.RemoteObjectId };
  export type ResolveBlobResult = { "uuid": string };
  const ResolveBlobResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "uuid": S.String });
  export function resolveBlob(params: ResolveBlobParams): CdpCommand<ResolveBlobResult> { return cdpCommand<ResolveBlobResult>("IO.resolveBlob", params, ResolveBlobResultSchema); }
  export const events = {
  };
}
export namespace IndexedDB {
  export type DatabaseWithObjectStores = { "name": string; "version": number; "objectStores": Array<IndexedDB.ObjectStore> };
  export const DatabaseWithObjectStoresSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "version": S.Finite, "objectStores": S.Array(S.suspend(() => IndexedDB.ObjectStoreSchema)) });
  export function parseDatabaseWithObjectStores(value: unknown): DatabaseWithObjectStores { return decodeProtocol<DatabaseWithObjectStores>("IndexedDB.DatabaseWithObjectStores", DatabaseWithObjectStoresSchema, value); }
  export type ObjectStore = { "name": string; "keyPath": IndexedDB.KeyPath; "autoIncrement": boolean; "indexes": Array<IndexedDB.ObjectStoreIndex> };
  export const ObjectStoreSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "keyPath": S.suspend(() => IndexedDB.KeyPathSchema), "autoIncrement": S.Boolean, "indexes": S.Array(S.suspend(() => IndexedDB.ObjectStoreIndexSchema)) });
  export function parseObjectStore(value: unknown): ObjectStore { return decodeProtocol<ObjectStore>("IndexedDB.ObjectStore", ObjectStoreSchema, value); }
  export type ObjectStoreIndex = { "name": string; "keyPath": IndexedDB.KeyPath; "unique": boolean; "multiEntry": boolean };
  export const ObjectStoreIndexSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "keyPath": S.suspend(() => IndexedDB.KeyPathSchema), "unique": S.Boolean, "multiEntry": S.Boolean });
  export function parseObjectStoreIndex(value: unknown): ObjectStoreIndex { return decodeProtocol<ObjectStoreIndex>("IndexedDB.ObjectStoreIndex", ObjectStoreIndexSchema, value); }
  export type Key = { "type": "number" | "string" | "date" | "array"; "number"?: number; "string"?: string; "date"?: number; "array"?: Array<IndexedDB.Key> };
  export const KeySchema: S.ConstraintDecoder<unknown> = S.Struct({ "type": S.Literals(["number","string","date","array"]), "number": S.optionalKey(S.Finite), "string": S.optionalKey(S.String), "date": S.optionalKey(S.Finite), "array": S.optionalKey(S.Array(S.suspend(() => IndexedDB.KeySchema))) });
  export function parseKey(value: unknown): Key { return decodeProtocol<Key>("IndexedDB.Key", KeySchema, value); }
  export type KeyRange = { "lower"?: IndexedDB.Key; "upper"?: IndexedDB.Key; "lowerOpen": boolean; "upperOpen": boolean };
  export const KeyRangeSchema: S.ConstraintDecoder<unknown> = S.Struct({ "lower": S.optionalKey(S.suspend(() => IndexedDB.KeySchema)), "upper": S.optionalKey(S.suspend(() => IndexedDB.KeySchema)), "lowerOpen": S.Boolean, "upperOpen": S.Boolean });
  export function parseKeyRange(value: unknown): KeyRange { return decodeProtocol<KeyRange>("IndexedDB.KeyRange", KeyRangeSchema, value); }
  export type DataEntry = { "key": Runtime.RemoteObject; "primaryKey": Runtime.RemoteObject; "value": Runtime.RemoteObject };
  export const DataEntrySchema: S.ConstraintDecoder<unknown> = S.Struct({ "key": S.suspend(() => Runtime.RemoteObjectSchema), "primaryKey": S.suspend(() => Runtime.RemoteObjectSchema), "value": S.suspend(() => Runtime.RemoteObjectSchema) });
  export function parseDataEntry(value: unknown): DataEntry { return decodeProtocol<DataEntry>("IndexedDB.DataEntry", DataEntrySchema, value); }
  export type KeyPath = { "type": "null" | "string" | "array"; "string"?: string; "array"?: Array<string> };
  export const KeyPathSchema: S.ConstraintDecoder<unknown> = S.Struct({ "type": S.Literals(["null","string","array"]), "string": S.optionalKey(S.String), "array": S.optionalKey(S.Array(S.String)) });
  export function parseKeyPath(value: unknown): KeyPath { return decodeProtocol<KeyPath>("IndexedDB.KeyPath", KeyPathSchema, value); }
  export type ClearObjectStoreParams = { "securityOrigin"?: string; "storageKey"?: string; "storageBucket"?: Storage.StorageBucket; "databaseName": string; "objectStoreName": string };
  export type ClearObjectStoreResult = {  };
  const ClearObjectStoreResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function clearObjectStore(params: ClearObjectStoreParams): CdpCommand<ClearObjectStoreResult> { return cdpCommand<ClearObjectStoreResult>("IndexedDB.clearObjectStore", params, ClearObjectStoreResultSchema); }
  export type DeleteDatabaseParams = { "securityOrigin"?: string; "storageKey"?: string; "storageBucket"?: Storage.StorageBucket; "databaseName": string };
  export type DeleteDatabaseResult = {  };
  const DeleteDatabaseResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function deleteDatabase(params: DeleteDatabaseParams): CdpCommand<DeleteDatabaseResult> { return cdpCommand<DeleteDatabaseResult>("IndexedDB.deleteDatabase", params, DeleteDatabaseResultSchema); }
  export type DeleteObjectStoreEntriesParams = { "securityOrigin"?: string; "storageKey"?: string; "storageBucket"?: Storage.StorageBucket; "databaseName": string; "objectStoreName": string; "keyRange": IndexedDB.KeyRange };
  export type DeleteObjectStoreEntriesResult = {  };
  const DeleteObjectStoreEntriesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function deleteObjectStoreEntries(params: DeleteObjectStoreEntriesParams): CdpCommand<DeleteObjectStoreEntriesResult> { return cdpCommand<DeleteObjectStoreEntriesResult>("IndexedDB.deleteObjectStoreEntries", params, DeleteObjectStoreEntriesResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("IndexedDB.disable", params, DisableResultSchema); }
  export type EnableParams = {  };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("IndexedDB.enable", params, EnableResultSchema); }
  export type RequestDataParams = { "securityOrigin"?: string; "storageKey"?: string; "storageBucket"?: Storage.StorageBucket; "databaseName": string; "objectStoreName": string; "indexName"?: string; "skipCount": number; "pageSize": number; "keyRange"?: IndexedDB.KeyRange };
  export type RequestDataResult = { "objectStoreDataEntries": Array<IndexedDB.DataEntry>; "hasMore": boolean };
  const RequestDataResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "objectStoreDataEntries": S.Array(S.suspend(() => IndexedDB.DataEntrySchema)), "hasMore": S.Boolean });
  export function requestData(params: RequestDataParams): CdpCommand<RequestDataResult> { return cdpCommand<RequestDataResult>("IndexedDB.requestData", params, RequestDataResultSchema); }
  export type GetMetadataParams = { "securityOrigin"?: string; "storageKey"?: string; "storageBucket"?: Storage.StorageBucket; "databaseName": string; "objectStoreName": string };
  export type GetMetadataResult = { "entriesCount": number; "keyGeneratorValue": number };
  const GetMetadataResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "entriesCount": S.Finite, "keyGeneratorValue": S.Finite });
  export function getMetadata(params: GetMetadataParams): CdpCommand<GetMetadataResult> { return cdpCommand<GetMetadataResult>("IndexedDB.getMetadata", params, GetMetadataResultSchema); }
  export type RequestDatabaseParams = { "securityOrigin"?: string; "storageKey"?: string; "storageBucket"?: Storage.StorageBucket; "databaseName": string };
  export type RequestDatabaseResult = { "databaseWithObjectStores": IndexedDB.DatabaseWithObjectStores };
  const RequestDatabaseResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "databaseWithObjectStores": S.suspend(() => IndexedDB.DatabaseWithObjectStoresSchema) });
  export function requestDatabase(params: RequestDatabaseParams): CdpCommand<RequestDatabaseResult> { return cdpCommand<RequestDatabaseResult>("IndexedDB.requestDatabase", params, RequestDatabaseResultSchema); }
  export type RequestDatabaseNamesParams = { "securityOrigin"?: string; "storageKey"?: string; "storageBucket"?: Storage.StorageBucket };
  export type RequestDatabaseNamesResult = { "databaseNames": Array<string> };
  const RequestDatabaseNamesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "databaseNames": S.Array(S.String) });
  export function requestDatabaseNames(params: RequestDatabaseNamesParams = {}): CdpCommand<RequestDatabaseNamesResult> { return cdpCommand<RequestDatabaseNamesResult>("IndexedDB.requestDatabaseNames", params, RequestDatabaseNamesResultSchema); }
  export const events = {
  };
}
export namespace Input {
  export type TouchPoint = { "x": number; "y": number; "radiusX"?: number; "radiusY"?: number; "rotationAngle"?: number; "force"?: number; "tangentialPressure"?: number; "tiltX"?: number; "tiltY"?: number; "twist"?: number; "id"?: number };
  export const TouchPointSchema: S.ConstraintDecoder<unknown> = S.Struct({ "x": S.Finite, "y": S.Finite, "radiusX": S.optionalKey(S.Finite), "radiusY": S.optionalKey(S.Finite), "rotationAngle": S.optionalKey(S.Finite), "force": S.optionalKey(S.Finite), "tangentialPressure": S.optionalKey(S.Finite), "tiltX": S.optionalKey(S.Finite), "tiltY": S.optionalKey(S.Finite), "twist": S.optionalKey(S.Int), "id": S.optionalKey(S.Finite) });
  export function parseTouchPoint(value: unknown): TouchPoint { return decodeProtocol<TouchPoint>("Input.TouchPoint", TouchPointSchema, value); }
  export type GestureSourceType = "default" | "touch" | "mouse";
  export const GestureSourceTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["default","touch","mouse"]);
  export function parseGestureSourceType(value: unknown): GestureSourceType { return decodeProtocol<GestureSourceType>("Input.GestureSourceType", GestureSourceTypeSchema, value); }
  export type MouseButton = "none" | "left" | "middle" | "right" | "back" | "forward";
  export const MouseButtonSchema: S.ConstraintDecoder<unknown> = S.Literals(["none","left","middle","right","back","forward"]);
  export function parseMouseButton(value: unknown): MouseButton { return decodeProtocol<MouseButton>("Input.MouseButton", MouseButtonSchema, value); }
  export type TimeSinceEpoch = number;
  export const TimeSinceEpochSchema: S.ConstraintDecoder<unknown> = S.Finite;
  export function parseTimeSinceEpoch(value: unknown): TimeSinceEpoch { return decodeProtocol<TimeSinceEpoch>("Input.TimeSinceEpoch", TimeSinceEpochSchema, value); }
  export type DragDataItem = { "mimeType": string; "data": string; "title"?: string; "baseURL"?: string };
  export const DragDataItemSchema: S.ConstraintDecoder<unknown> = S.Struct({ "mimeType": S.String, "data": S.String, "title": S.optionalKey(S.String), "baseURL": S.optionalKey(S.String) });
  export function parseDragDataItem(value: unknown): DragDataItem { return decodeProtocol<DragDataItem>("Input.DragDataItem", DragDataItemSchema, value); }
  export type DragData = { "items": Array<Input.DragDataItem>; "files"?: Array<string>; "dragOperationsMask": number };
  export const DragDataSchema: S.ConstraintDecoder<unknown> = S.Struct({ "items": S.Array(S.suspend(() => Input.DragDataItemSchema)), "files": S.optionalKey(S.Array(S.String)), "dragOperationsMask": S.Int });
  export function parseDragData(value: unknown): DragData { return decodeProtocol<DragData>("Input.DragData", DragDataSchema, value); }
  export type DispatchDragEventParams = { "type": "dragEnter" | "dragOver" | "drop" | "dragCancel"; "x": number; "y": number; "data": Input.DragData; "modifiers"?: number };
  export type DispatchDragEventResult = {  };
  const DispatchDragEventResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function dispatchDragEvent(params: DispatchDragEventParams): CdpCommand<DispatchDragEventResult> { return cdpCommand<DispatchDragEventResult>("Input.dispatchDragEvent", params, DispatchDragEventResultSchema); }
  export type DispatchKeyEventParams = { "type": "keyDown" | "keyUp" | "rawKeyDown" | "char"; "modifiers"?: number; "timestamp"?: Input.TimeSinceEpoch; "text"?: string; "unmodifiedText"?: string; "keyIdentifier"?: string; "code"?: string; "key"?: string; "windowsVirtualKeyCode"?: number; "nativeVirtualKeyCode"?: number; "autoRepeat"?: boolean; "isKeypad"?: boolean; "isSystemKey"?: boolean; "location"?: number; "commands"?: Array<string> };
  export type DispatchKeyEventResult = {  };
  const DispatchKeyEventResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function dispatchKeyEvent(params: DispatchKeyEventParams): CdpCommand<DispatchKeyEventResult> { return cdpCommand<DispatchKeyEventResult>("Input.dispatchKeyEvent", params, DispatchKeyEventResultSchema); }
  export type InsertTextParams = { "text": string };
  export type InsertTextResult = {  };
  const InsertTextResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function insertText(params: InsertTextParams): CdpCommand<InsertTextResult> { return cdpCommand<InsertTextResult>("Input.insertText", params, InsertTextResultSchema); }
  export type ImeSetCompositionParams = { "text": string; "selectionStart": number; "selectionEnd": number; "replacementStart"?: number; "replacementEnd"?: number };
  export type ImeSetCompositionResult = {  };
  const ImeSetCompositionResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function imeSetComposition(params: ImeSetCompositionParams): CdpCommand<ImeSetCompositionResult> { return cdpCommand<ImeSetCompositionResult>("Input.imeSetComposition", params, ImeSetCompositionResultSchema); }
  export type DispatchMouseEventParams = { "type": "mousePressed" | "mouseReleased" | "mouseMoved" | "mouseWheel"; "x": number; "y": number; "modifiers"?: number; "timestamp"?: Input.TimeSinceEpoch; "button"?: Input.MouseButton; "buttons"?: number; "clickCount"?: number; "force"?: number; "tangentialPressure"?: number; "tiltX"?: number; "tiltY"?: number; "twist"?: number; "deltaX"?: number; "deltaY"?: number; "pointerType"?: "mouse" | "pen" };
  export type DispatchMouseEventResult = {  };
  const DispatchMouseEventResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function dispatchMouseEvent(params: DispatchMouseEventParams): CdpCommand<DispatchMouseEventResult> { return cdpCommand<DispatchMouseEventResult>("Input.dispatchMouseEvent", params, DispatchMouseEventResultSchema); }
  export type DispatchTouchEventParams = { "type": "touchStart" | "touchEnd" | "touchMove" | "touchCancel"; "touchPoints": Array<Input.TouchPoint>; "modifiers"?: number; "timestamp"?: Input.TimeSinceEpoch };
  export type DispatchTouchEventResult = {  };
  const DispatchTouchEventResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function dispatchTouchEvent(params: DispatchTouchEventParams): CdpCommand<DispatchTouchEventResult> { return cdpCommand<DispatchTouchEventResult>("Input.dispatchTouchEvent", params, DispatchTouchEventResultSchema); }
  export type CancelDraggingParams = {  };
  export type CancelDraggingResult = {  };
  const CancelDraggingResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function cancelDragging(params: CancelDraggingParams = {}): CdpCommand<CancelDraggingResult> { return cdpCommand<CancelDraggingResult>("Input.cancelDragging", params, CancelDraggingResultSchema); }
  export type EmulateTouchFromMouseEventParams = { "type": "mousePressed" | "mouseReleased" | "mouseMoved" | "mouseWheel"; "x": number; "y": number; "button": Input.MouseButton; "timestamp"?: Input.TimeSinceEpoch; "deltaX"?: number; "deltaY"?: number; "modifiers"?: number; "clickCount"?: number };
  export type EmulateTouchFromMouseEventResult = {  };
  const EmulateTouchFromMouseEventResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function emulateTouchFromMouseEvent(params: EmulateTouchFromMouseEventParams): CdpCommand<EmulateTouchFromMouseEventResult> { return cdpCommand<EmulateTouchFromMouseEventResult>("Input.emulateTouchFromMouseEvent", params, EmulateTouchFromMouseEventResultSchema); }
  export type SetIgnoreInputEventsParams = { "ignore": boolean };
  export type SetIgnoreInputEventsResult = {  };
  const SetIgnoreInputEventsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setIgnoreInputEvents(params: SetIgnoreInputEventsParams): CdpCommand<SetIgnoreInputEventsResult> { return cdpCommand<SetIgnoreInputEventsResult>("Input.setIgnoreInputEvents", params, SetIgnoreInputEventsResultSchema); }
  export type SetInterceptDragsParams = { "enabled": boolean };
  export type SetInterceptDragsResult = {  };
  const SetInterceptDragsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setInterceptDrags(params: SetInterceptDragsParams): CdpCommand<SetInterceptDragsResult> { return cdpCommand<SetInterceptDragsResult>("Input.setInterceptDrags", params, SetInterceptDragsResultSchema); }
  export type SynthesizePinchGestureParams = { "x": number; "y": number; "scaleFactor": number; "relativeSpeed"?: number; "gestureSourceType"?: Input.GestureSourceType };
  export type SynthesizePinchGestureResult = {  };
  const SynthesizePinchGestureResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function synthesizePinchGesture(params: SynthesizePinchGestureParams): CdpCommand<SynthesizePinchGestureResult> { return cdpCommand<SynthesizePinchGestureResult>("Input.synthesizePinchGesture", params, SynthesizePinchGestureResultSchema); }
  export type SynthesizeScrollGestureParams = { "x": number; "y": number; "xDistance"?: number; "yDistance"?: number; "xOverscroll"?: number; "yOverscroll"?: number; "preventFling"?: boolean; "speed"?: number; "gestureSourceType"?: Input.GestureSourceType; "repeatCount"?: number; "repeatDelayMs"?: number; "interactionMarkerName"?: string };
  export type SynthesizeScrollGestureResult = {  };
  const SynthesizeScrollGestureResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function synthesizeScrollGesture(params: SynthesizeScrollGestureParams): CdpCommand<SynthesizeScrollGestureResult> { return cdpCommand<SynthesizeScrollGestureResult>("Input.synthesizeScrollGesture", params, SynthesizeScrollGestureResultSchema); }
  export type SynthesizeTapGestureParams = { "x": number; "y": number; "duration"?: number; "tapCount"?: number; "gestureSourceType"?: Input.GestureSourceType };
  export type SynthesizeTapGestureResult = {  };
  const SynthesizeTapGestureResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function synthesizeTapGesture(params: SynthesizeTapGestureParams): CdpCommand<SynthesizeTapGestureResult> { return cdpCommand<SynthesizeTapGestureResult>("Input.synthesizeTapGesture", params, SynthesizeTapGestureResultSchema); }
  export const events = {
    dragIntercepted: cdpEvent<{ "data": Input.DragData }>("Input.dragIntercepted", S.Struct({ "data": S.suspend(() => Input.DragDataSchema) })),
  };
}
export namespace Inspector {
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("Inspector.disable", params, DisableResultSchema); }
  export type EnableParams = {  };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("Inspector.enable", params, EnableResultSchema); }
  export const events = {
    detached: cdpEvent<{ "reason": string }>("Inspector.detached", S.Struct({ "reason": S.String })),
    targetCrashed: cdpEvent<{  }>("Inspector.targetCrashed", S.Struct({  })),
    targetReloadedAfterCrash: cdpEvent<{  }>("Inspector.targetReloadedAfterCrash", S.Struct({  })),
    workerScriptLoaded: cdpEvent<{  }>("Inspector.workerScriptLoaded", S.Struct({  })),
  };
}
export namespace LayerTree {
  export type LayerId = string;
  export const LayerIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseLayerId(value: unknown): LayerId { return decodeProtocol<LayerId>("LayerTree.LayerId", LayerIdSchema, value); }
  export type SnapshotId = string;
  export const SnapshotIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseSnapshotId(value: unknown): SnapshotId { return decodeProtocol<SnapshotId>("LayerTree.SnapshotId", SnapshotIdSchema, value); }
  export type ScrollRect = { "rect": DOM.Rect; "type": "RepaintsOnScroll" | "TouchEventHandler" | "WheelEventHandler" };
  export const ScrollRectSchema: S.ConstraintDecoder<unknown> = S.Struct({ "rect": S.suspend(() => DOM.RectSchema), "type": S.Literals(["RepaintsOnScroll","TouchEventHandler","WheelEventHandler"]) });
  export function parseScrollRect(value: unknown): ScrollRect { return decodeProtocol<ScrollRect>("LayerTree.ScrollRect", ScrollRectSchema, value); }
  export type StickyPositionConstraint = { "stickyBoxRect": DOM.Rect; "containingBlockRect": DOM.Rect; "nearestLayerShiftingStickyBox"?: LayerTree.LayerId; "nearestLayerShiftingContainingBlock"?: LayerTree.LayerId };
  export const StickyPositionConstraintSchema: S.ConstraintDecoder<unknown> = S.Struct({ "stickyBoxRect": S.suspend(() => DOM.RectSchema), "containingBlockRect": S.suspend(() => DOM.RectSchema), "nearestLayerShiftingStickyBox": S.optionalKey(S.suspend(() => LayerTree.LayerIdSchema)), "nearestLayerShiftingContainingBlock": S.optionalKey(S.suspend(() => LayerTree.LayerIdSchema)) });
  export function parseStickyPositionConstraint(value: unknown): StickyPositionConstraint { return decodeProtocol<StickyPositionConstraint>("LayerTree.StickyPositionConstraint", StickyPositionConstraintSchema, value); }
  export type PictureTile = { "x": number; "y": number; "picture": string };
  export const PictureTileSchema: S.ConstraintDecoder<unknown> = S.Struct({ "x": S.Finite, "y": S.Finite, "picture": S.String });
  export function parsePictureTile(value: unknown): PictureTile { return decodeProtocol<PictureTile>("LayerTree.PictureTile", PictureTileSchema, value); }
  export type Layer = { "layerId": LayerTree.LayerId; "parentLayerId"?: LayerTree.LayerId; "backendNodeId"?: DOM.BackendNodeId; "offsetX": number; "offsetY": number; "width": number; "height": number; "transform"?: Array<number>; "anchorX"?: number; "anchorY"?: number; "anchorZ"?: number; "paintCount": number; "drawsContent": boolean; "invisible"?: boolean; "scrollRects"?: Array<LayerTree.ScrollRect>; "stickyPositionConstraint"?: LayerTree.StickyPositionConstraint };
  export const LayerSchema: S.ConstraintDecoder<unknown> = S.Struct({ "layerId": S.suspend(() => LayerTree.LayerIdSchema), "parentLayerId": S.optionalKey(S.suspend(() => LayerTree.LayerIdSchema)), "backendNodeId": S.optionalKey(S.suspend(() => DOM.BackendNodeIdSchema)), "offsetX": S.Finite, "offsetY": S.Finite, "width": S.Finite, "height": S.Finite, "transform": S.optionalKey(S.Array(S.Finite)), "anchorX": S.optionalKey(S.Finite), "anchorY": S.optionalKey(S.Finite), "anchorZ": S.optionalKey(S.Finite), "paintCount": S.Int, "drawsContent": S.Boolean, "invisible": S.optionalKey(S.Boolean), "scrollRects": S.optionalKey(S.Array(S.suspend(() => LayerTree.ScrollRectSchema))), "stickyPositionConstraint": S.optionalKey(S.suspend(() => LayerTree.StickyPositionConstraintSchema)) });
  export function parseLayer(value: unknown): Layer { return decodeProtocol<Layer>("LayerTree.Layer", LayerSchema, value); }
  export type PaintProfile = Array<number>;
  export const PaintProfileSchema: S.ConstraintDecoder<unknown> = S.Array(S.Finite);
  export function parsePaintProfile(value: unknown): PaintProfile { return decodeProtocol<PaintProfile>("LayerTree.PaintProfile", PaintProfileSchema, value); }
  export type CompositingReasonsParams = { "layerId": LayerTree.LayerId };
  export type CompositingReasonsResult = { "compositingReasons": Array<string>; "compositingReasonIds": Array<string> };
  const CompositingReasonsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "compositingReasons": S.Array(S.String), "compositingReasonIds": S.Array(S.String) });
  export function compositingReasons(params: CompositingReasonsParams): CdpCommand<CompositingReasonsResult> { return cdpCommand<CompositingReasonsResult>("LayerTree.compositingReasons", params, CompositingReasonsResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("LayerTree.disable", params, DisableResultSchema); }
  export type EnableParams = {  };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("LayerTree.enable", params, EnableResultSchema); }
  export type LoadSnapshotParams = { "tiles": Array<LayerTree.PictureTile> };
  export type LoadSnapshotResult = { "snapshotId": LayerTree.SnapshotId };
  const LoadSnapshotResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "snapshotId": S.suspend(() => LayerTree.SnapshotIdSchema) });
  export function loadSnapshot(params: LoadSnapshotParams): CdpCommand<LoadSnapshotResult> { return cdpCommand<LoadSnapshotResult>("LayerTree.loadSnapshot", params, LoadSnapshotResultSchema); }
  export type MakeSnapshotParams = { "layerId": LayerTree.LayerId };
  export type MakeSnapshotResult = { "snapshotId": LayerTree.SnapshotId };
  const MakeSnapshotResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "snapshotId": S.suspend(() => LayerTree.SnapshotIdSchema) });
  export function makeSnapshot(params: MakeSnapshotParams): CdpCommand<MakeSnapshotResult> { return cdpCommand<MakeSnapshotResult>("LayerTree.makeSnapshot", params, MakeSnapshotResultSchema); }
  export type ProfileSnapshotParams = { "snapshotId": LayerTree.SnapshotId; "minRepeatCount"?: number; "minDuration"?: number; "clipRect"?: DOM.Rect };
  export type ProfileSnapshotResult = { "timings": Array<LayerTree.PaintProfile> };
  const ProfileSnapshotResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "timings": S.Array(S.suspend(() => LayerTree.PaintProfileSchema)) });
  export function profileSnapshot(params: ProfileSnapshotParams): CdpCommand<ProfileSnapshotResult> { return cdpCommand<ProfileSnapshotResult>("LayerTree.profileSnapshot", params, ProfileSnapshotResultSchema); }
  export type ReleaseSnapshotParams = { "snapshotId": LayerTree.SnapshotId };
  export type ReleaseSnapshotResult = {  };
  const ReleaseSnapshotResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function releaseSnapshot(params: ReleaseSnapshotParams): CdpCommand<ReleaseSnapshotResult> { return cdpCommand<ReleaseSnapshotResult>("LayerTree.releaseSnapshot", params, ReleaseSnapshotResultSchema); }
  export type ReplaySnapshotParams = { "snapshotId": LayerTree.SnapshotId; "fromStep"?: number; "toStep"?: number; "scale"?: number };
  export type ReplaySnapshotResult = { "dataURL": string };
  const ReplaySnapshotResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "dataURL": S.String });
  export function replaySnapshot(params: ReplaySnapshotParams): CdpCommand<ReplaySnapshotResult> { return cdpCommand<ReplaySnapshotResult>("LayerTree.replaySnapshot", params, ReplaySnapshotResultSchema); }
  export type SnapshotCommandLogParams = { "snapshotId": LayerTree.SnapshotId };
  export type SnapshotCommandLogResult = { "commandLog": Array<Record<string, JSONValue>> };
  const SnapshotCommandLogResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "commandLog": S.Array(S.Record(S.String, S.MutableJson)) });
  export function snapshotCommandLog(params: SnapshotCommandLogParams): CdpCommand<SnapshotCommandLogResult> { return cdpCommand<SnapshotCommandLogResult>("LayerTree.snapshotCommandLog", params, SnapshotCommandLogResultSchema); }
  export const events = {
    layerPainted: cdpEvent<{ "layerId": LayerTree.LayerId; "clip": DOM.Rect }>("LayerTree.layerPainted", S.Struct({ "layerId": S.suspend(() => LayerTree.LayerIdSchema), "clip": S.suspend(() => DOM.RectSchema) })),
    layerTreeDidChange: cdpEvent<{ "layers"?: Array<LayerTree.Layer> }>("LayerTree.layerTreeDidChange", S.Struct({ "layers": S.optionalKey(S.Array(S.suspend(() => LayerTree.LayerSchema))) })),
  };
}
export namespace Log {
  export type LogEntry = { "source": "xml" | "javascript" | "network" | "storage" | "appcache" | "rendering" | "security" | "deprecation" | "worker" | "violation" | "intervention" | "recommendation" | "other"; "level": "verbose" | "info" | "warning" | "error"; "text": string; "category"?: "cors"; "timestamp": Runtime.Timestamp; "url"?: string; "lineNumber"?: number; "stackTrace"?: Runtime.StackTrace; "networkRequestId"?: Network.RequestId; "workerId"?: string; "args"?: Array<Runtime.RemoteObject> };
  export const LogEntrySchema: S.ConstraintDecoder<unknown> = S.Struct({ "source": S.Literals(["xml","javascript","network","storage","appcache","rendering","security","deprecation","worker","violation","intervention","recommendation","other"]), "level": S.Literals(["verbose","info","warning","error"]), "text": S.String, "category": S.optionalKey(S.Literals(["cors"])), "timestamp": S.suspend(() => Runtime.TimestampSchema), "url": S.optionalKey(S.String), "lineNumber": S.optionalKey(S.Int), "stackTrace": S.optionalKey(S.suspend(() => Runtime.StackTraceSchema)), "networkRequestId": S.optionalKey(S.suspend(() => Network.RequestIdSchema)), "workerId": S.optionalKey(S.String), "args": S.optionalKey(S.Array(S.suspend(() => Runtime.RemoteObjectSchema))) });
  export function parseLogEntry(value: unknown): LogEntry { return decodeProtocol<LogEntry>("Log.LogEntry", LogEntrySchema, value); }
  export type ViolationSetting = { "name": "longTask" | "longLayout" | "blockedEvent" | "blockedParser" | "discouragedAPIUse" | "handler" | "recurringHandler"; "threshold": number };
  export const ViolationSettingSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.Literals(["longTask","longLayout","blockedEvent","blockedParser","discouragedAPIUse","handler","recurringHandler"]), "threshold": S.Finite });
  export function parseViolationSetting(value: unknown): ViolationSetting { return decodeProtocol<ViolationSetting>("Log.ViolationSetting", ViolationSettingSchema, value); }
  export type ClearParams = {  };
  export type ClearResult = {  };
  const ClearResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function clear(params: ClearParams = {}): CdpCommand<ClearResult> { return cdpCommand<ClearResult>("Log.clear", params, ClearResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("Log.disable", params, DisableResultSchema); }
  export type EnableParams = {  };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("Log.enable", params, EnableResultSchema); }
  export type StartViolationsReportParams = { "config": Array<Log.ViolationSetting> };
  export type StartViolationsReportResult = {  };
  const StartViolationsReportResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function startViolationsReport(params: StartViolationsReportParams): CdpCommand<StartViolationsReportResult> { return cdpCommand<StartViolationsReportResult>("Log.startViolationsReport", params, StartViolationsReportResultSchema); }
  export type StopViolationsReportParams = {  };
  export type StopViolationsReportResult = {  };
  const StopViolationsReportResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function stopViolationsReport(params: StopViolationsReportParams = {}): CdpCommand<StopViolationsReportResult> { return cdpCommand<StopViolationsReportResult>("Log.stopViolationsReport", params, StopViolationsReportResultSchema); }
  export const events = {
    entryAdded: cdpEvent<{ "entry": Log.LogEntry }>("Log.entryAdded", S.Struct({ "entry": S.suspend(() => Log.LogEntrySchema) })),
  };
}
export namespace Media {
  export type PlayerId = string;
  export const PlayerIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parsePlayerId(value: unknown): PlayerId { return decodeProtocol<PlayerId>("Media.PlayerId", PlayerIdSchema, value); }
  export type Timestamp = number;
  export const TimestampSchema: S.ConstraintDecoder<unknown> = S.Finite;
  export function parseTimestamp(value: unknown): Timestamp { return decodeProtocol<Timestamp>("Media.Timestamp", TimestampSchema, value); }
  export type PlayerMessage = { "level": "error" | "warning" | "info" | "debug"; "message": string };
  export const PlayerMessageSchema: S.ConstraintDecoder<unknown> = S.Struct({ "level": S.Literals(["error","warning","info","debug"]), "message": S.String });
  export function parsePlayerMessage(value: unknown): PlayerMessage { return decodeProtocol<PlayerMessage>("Media.PlayerMessage", PlayerMessageSchema, value); }
  export type PlayerProperty = { "name": string; "value": string };
  export const PlayerPropertySchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "value": S.String });
  export function parsePlayerProperty(value: unknown): PlayerProperty { return decodeProtocol<PlayerProperty>("Media.PlayerProperty", PlayerPropertySchema, value); }
  export type PlayerEvent = { "timestamp": Media.Timestamp; "value": string };
  export const PlayerEventSchema: S.ConstraintDecoder<unknown> = S.Struct({ "timestamp": S.suspend(() => Media.TimestampSchema), "value": S.String });
  export function parsePlayerEvent(value: unknown): PlayerEvent { return decodeProtocol<PlayerEvent>("Media.PlayerEvent", PlayerEventSchema, value); }
  export type PlayerErrorSourceLocation = { "file": string; "line": number };
  export const PlayerErrorSourceLocationSchema: S.ConstraintDecoder<unknown> = S.Struct({ "file": S.String, "line": S.Int });
  export function parsePlayerErrorSourceLocation(value: unknown): PlayerErrorSourceLocation { return decodeProtocol<PlayerErrorSourceLocation>("Media.PlayerErrorSourceLocation", PlayerErrorSourceLocationSchema, value); }
  export type PlayerError = { "errorType": string; "code": number; "stack": Array<Media.PlayerErrorSourceLocation>; "cause": Array<Media.PlayerError>; "data": Record<string, JSONValue> };
  export const PlayerErrorSchema: S.ConstraintDecoder<unknown> = S.Struct({ "errorType": S.String, "code": S.Int, "stack": S.Array(S.suspend(() => Media.PlayerErrorSourceLocationSchema)), "cause": S.Array(S.suspend(() => Media.PlayerErrorSchema)), "data": S.Record(S.String, S.MutableJson) });
  export function parsePlayerError(value: unknown): PlayerError { return decodeProtocol<PlayerError>("Media.PlayerError", PlayerErrorSchema, value); }
  export type Player = { "playerId": Media.PlayerId; "domNodeId"?: DOM.BackendNodeId };
  export const PlayerSchema: S.ConstraintDecoder<unknown> = S.Struct({ "playerId": S.suspend(() => Media.PlayerIdSchema), "domNodeId": S.optionalKey(S.suspend(() => DOM.BackendNodeIdSchema)) });
  export function parsePlayer(value: unknown): Player { return decodeProtocol<Player>("Media.Player", PlayerSchema, value); }
  export type EnableParams = {  };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("Media.enable", params, EnableResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("Media.disable", params, DisableResultSchema); }
  export const events = {
    playerPropertiesChanged: cdpEvent<{ "playerId": Media.PlayerId; "properties": Array<Media.PlayerProperty> }>("Media.playerPropertiesChanged", S.Struct({ "playerId": S.suspend(() => Media.PlayerIdSchema), "properties": S.Array(S.suspend(() => Media.PlayerPropertySchema)) })),
    playerEventsAdded: cdpEvent<{ "playerId": Media.PlayerId; "events": Array<Media.PlayerEvent> }>("Media.playerEventsAdded", S.Struct({ "playerId": S.suspend(() => Media.PlayerIdSchema), "events": S.Array(S.suspend(() => Media.PlayerEventSchema)) })),
    playerMessagesLogged: cdpEvent<{ "playerId": Media.PlayerId; "messages": Array<Media.PlayerMessage> }>("Media.playerMessagesLogged", S.Struct({ "playerId": S.suspend(() => Media.PlayerIdSchema), "messages": S.Array(S.suspend(() => Media.PlayerMessageSchema)) })),
    playerErrorsRaised: cdpEvent<{ "playerId": Media.PlayerId; "errors": Array<Media.PlayerError> }>("Media.playerErrorsRaised", S.Struct({ "playerId": S.suspend(() => Media.PlayerIdSchema), "errors": S.Array(S.suspend(() => Media.PlayerErrorSchema)) })),
    playerCreated: cdpEvent<{ "player": Media.Player }>("Media.playerCreated", S.Struct({ "player": S.suspend(() => Media.PlayerSchema) })),
  };
}
export namespace Memory {
  export type PressureLevel = "moderate" | "critical";
  export const PressureLevelSchema: S.ConstraintDecoder<unknown> = S.Literals(["moderate","critical"]);
  export function parsePressureLevel(value: unknown): PressureLevel { return decodeProtocol<PressureLevel>("Memory.PressureLevel", PressureLevelSchema, value); }
  export type SamplingProfileNode = { "size": number; "total": number; "stack": Array<string> };
  export const SamplingProfileNodeSchema: S.ConstraintDecoder<unknown> = S.Struct({ "size": S.Finite, "total": S.Finite, "stack": S.Array(S.String) });
  export function parseSamplingProfileNode(value: unknown): SamplingProfileNode { return decodeProtocol<SamplingProfileNode>("Memory.SamplingProfileNode", SamplingProfileNodeSchema, value); }
  export type SamplingProfile = { "samples": Array<Memory.SamplingProfileNode>; "modules": Array<Memory.Module> };
  export const SamplingProfileSchema: S.ConstraintDecoder<unknown> = S.Struct({ "samples": S.Array(S.suspend(() => Memory.SamplingProfileNodeSchema)), "modules": S.Array(S.suspend(() => Memory.ModuleSchema)) });
  export function parseSamplingProfile(value: unknown): SamplingProfile { return decodeProtocol<SamplingProfile>("Memory.SamplingProfile", SamplingProfileSchema, value); }
  export type Module = { "name": string; "uuid": string; "baseAddress": string; "size": number };
  export const ModuleSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "uuid": S.String, "baseAddress": S.String, "size": S.Finite });
  export function parseModule(value: unknown): Module { return decodeProtocol<Module>("Memory.Module", ModuleSchema, value); }
  export type DOMCounter = { "name": string; "count": number };
  export const DOMCounterSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "count": S.Int });
  export function parseDOMCounter(value: unknown): DOMCounter { return decodeProtocol<DOMCounter>("Memory.DOMCounter", DOMCounterSchema, value); }
  export type GetDOMCountersParams = {  };
  export type GetDOMCountersResult = { "documents": number; "nodes": number; "jsEventListeners": number };
  const GetDOMCountersResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "documents": S.Int, "nodes": S.Int, "jsEventListeners": S.Int });
  export function getDOMCounters(params: GetDOMCountersParams = {}): CdpCommand<GetDOMCountersResult> { return cdpCommand<GetDOMCountersResult>("Memory.getDOMCounters", params, GetDOMCountersResultSchema); }
  export type GetDOMCountersForLeakDetectionParams = {  };
  export type GetDOMCountersForLeakDetectionResult = { "counters": Array<Memory.DOMCounter> };
  const GetDOMCountersForLeakDetectionResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "counters": S.Array(S.suspend(() => Memory.DOMCounterSchema)) });
  export function getDOMCountersForLeakDetection(params: GetDOMCountersForLeakDetectionParams = {}): CdpCommand<GetDOMCountersForLeakDetectionResult> { return cdpCommand<GetDOMCountersForLeakDetectionResult>("Memory.getDOMCountersForLeakDetection", params, GetDOMCountersForLeakDetectionResultSchema); }
  export type PrepareForLeakDetectionParams = {  };
  export type PrepareForLeakDetectionResult = {  };
  const PrepareForLeakDetectionResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function prepareForLeakDetection(params: PrepareForLeakDetectionParams = {}): CdpCommand<PrepareForLeakDetectionResult> { return cdpCommand<PrepareForLeakDetectionResult>("Memory.prepareForLeakDetection", params, PrepareForLeakDetectionResultSchema); }
  export type ForciblyPurgeJavaScriptMemoryParams = {  };
  export type ForciblyPurgeJavaScriptMemoryResult = {  };
  const ForciblyPurgeJavaScriptMemoryResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function forciblyPurgeJavaScriptMemory(params: ForciblyPurgeJavaScriptMemoryParams = {}): CdpCommand<ForciblyPurgeJavaScriptMemoryResult> { return cdpCommand<ForciblyPurgeJavaScriptMemoryResult>("Memory.forciblyPurgeJavaScriptMemory", params, ForciblyPurgeJavaScriptMemoryResultSchema); }
  export type SetPressureNotificationsSuppressedParams = { "suppressed": boolean };
  export type SetPressureNotificationsSuppressedResult = {  };
  const SetPressureNotificationsSuppressedResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setPressureNotificationsSuppressed(params: SetPressureNotificationsSuppressedParams): CdpCommand<SetPressureNotificationsSuppressedResult> { return cdpCommand<SetPressureNotificationsSuppressedResult>("Memory.setPressureNotificationsSuppressed", params, SetPressureNotificationsSuppressedResultSchema); }
  export type SimulatePressureNotificationParams = { "level": Memory.PressureLevel };
  export type SimulatePressureNotificationResult = {  };
  const SimulatePressureNotificationResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function simulatePressureNotification(params: SimulatePressureNotificationParams): CdpCommand<SimulatePressureNotificationResult> { return cdpCommand<SimulatePressureNotificationResult>("Memory.simulatePressureNotification", params, SimulatePressureNotificationResultSchema); }
  export type StartSamplingParams = { "samplingInterval"?: number; "suppressRandomness"?: boolean };
  export type StartSamplingResult = {  };
  const StartSamplingResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function startSampling(params: StartSamplingParams = {}): CdpCommand<StartSamplingResult> { return cdpCommand<StartSamplingResult>("Memory.startSampling", params, StartSamplingResultSchema); }
  export type StopSamplingParams = {  };
  export type StopSamplingResult = {  };
  const StopSamplingResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function stopSampling(params: StopSamplingParams = {}): CdpCommand<StopSamplingResult> { return cdpCommand<StopSamplingResult>("Memory.stopSampling", params, StopSamplingResultSchema); }
  export type GetAllTimeSamplingProfileParams = {  };
  export type GetAllTimeSamplingProfileResult = { "profile": Memory.SamplingProfile };
  const GetAllTimeSamplingProfileResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "profile": S.suspend(() => Memory.SamplingProfileSchema) });
  export function getAllTimeSamplingProfile(params: GetAllTimeSamplingProfileParams = {}): CdpCommand<GetAllTimeSamplingProfileResult> { return cdpCommand<GetAllTimeSamplingProfileResult>("Memory.getAllTimeSamplingProfile", params, GetAllTimeSamplingProfileResultSchema); }
  export type GetBrowserSamplingProfileParams = {  };
  export type GetBrowserSamplingProfileResult = { "profile": Memory.SamplingProfile };
  const GetBrowserSamplingProfileResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "profile": S.suspend(() => Memory.SamplingProfileSchema) });
  export function getBrowserSamplingProfile(params: GetBrowserSamplingProfileParams = {}): CdpCommand<GetBrowserSamplingProfileResult> { return cdpCommand<GetBrowserSamplingProfileResult>("Memory.getBrowserSamplingProfile", params, GetBrowserSamplingProfileResultSchema); }
  export type GetSamplingProfileParams = {  };
  export type GetSamplingProfileResult = { "profile": Memory.SamplingProfile };
  const GetSamplingProfileResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "profile": S.suspend(() => Memory.SamplingProfileSchema) });
  export function getSamplingProfile(params: GetSamplingProfileParams = {}): CdpCommand<GetSamplingProfileResult> { return cdpCommand<GetSamplingProfileResult>("Memory.getSamplingProfile", params, GetSamplingProfileResultSchema); }
  export const events = {
  };
}
export namespace Network {
  export type ResourceType = "Document" | "Stylesheet" | "Image" | "Media" | "Font" | "Script" | "TextTrack" | "XHR" | "Fetch" | "Prefetch" | "EventSource" | "WebSocket" | "Manifest" | "SignedExchange" | "Ping" | "CSPViolationReport" | "Preflight" | "FedCM" | "Other";
  export const ResourceTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["Document","Stylesheet","Image","Media","Font","Script","TextTrack","XHR","Fetch","Prefetch","EventSource","WebSocket","Manifest","SignedExchange","Ping","CSPViolationReport","Preflight","FedCM","Other"]);
  export function parseResourceType(value: unknown): ResourceType { return decodeProtocol<ResourceType>("Network.ResourceType", ResourceTypeSchema, value); }
  export type LoaderId = string;
  export const LoaderIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseLoaderId(value: unknown): LoaderId { return decodeProtocol<LoaderId>("Network.LoaderId", LoaderIdSchema, value); }
  export type RequestId = string;
  export const RequestIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseRequestId(value: unknown): RequestId { return decodeProtocol<RequestId>("Network.RequestId", RequestIdSchema, value); }
  export type InterceptionId = string;
  export const InterceptionIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseInterceptionId(value: unknown): InterceptionId { return decodeProtocol<InterceptionId>("Network.InterceptionId", InterceptionIdSchema, value); }
  export type ErrorReason = "Failed" | "Aborted" | "TimedOut" | "AccessDenied" | "ConnectionClosed" | "ConnectionReset" | "ConnectionRefused" | "ConnectionAborted" | "ConnectionFailed" | "NameNotResolved" | "InternetDisconnected" | "AddressUnreachable" | "BlockedByClient" | "BlockedByResponse";
  export const ErrorReasonSchema: S.ConstraintDecoder<unknown> = S.Literals(["Failed","Aborted","TimedOut","AccessDenied","ConnectionClosed","ConnectionReset","ConnectionRefused","ConnectionAborted","ConnectionFailed","NameNotResolved","InternetDisconnected","AddressUnreachable","BlockedByClient","BlockedByResponse"]);
  export function parseErrorReason(value: unknown): ErrorReason { return decodeProtocol<ErrorReason>("Network.ErrorReason", ErrorReasonSchema, value); }
  export type TimeSinceEpoch = number;
  export const TimeSinceEpochSchema: S.ConstraintDecoder<unknown> = S.Finite;
  export function parseTimeSinceEpoch(value: unknown): TimeSinceEpoch { return decodeProtocol<TimeSinceEpoch>("Network.TimeSinceEpoch", TimeSinceEpochSchema, value); }
  export type MonotonicTime = number;
  export const MonotonicTimeSchema: S.ConstraintDecoder<unknown> = S.Finite;
  export function parseMonotonicTime(value: unknown): MonotonicTime { return decodeProtocol<MonotonicTime>("Network.MonotonicTime", MonotonicTimeSchema, value); }
  export type Headers = Record<string, JSONValue>;
  export const HeadersSchema: S.ConstraintDecoder<unknown> = S.Record(S.String, S.MutableJson);
  export function parseHeaders(value: unknown): Headers { return decodeProtocol<Headers>("Network.Headers", HeadersSchema, value); }
  export type ConnectionType = "none" | "cellular2g" | "cellular3g" | "cellular4g" | "bluetooth" | "ethernet" | "wifi" | "wimax" | "other";
  export const ConnectionTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["none","cellular2g","cellular3g","cellular4g","bluetooth","ethernet","wifi","wimax","other"]);
  export function parseConnectionType(value: unknown): ConnectionType { return decodeProtocol<ConnectionType>("Network.ConnectionType", ConnectionTypeSchema, value); }
  export type CookieSameSite = "Strict" | "Lax" | "None";
  export const CookieSameSiteSchema: S.ConstraintDecoder<unknown> = S.Literals(["Strict","Lax","None"]);
  export function parseCookieSameSite(value: unknown): CookieSameSite { return decodeProtocol<CookieSameSite>("Network.CookieSameSite", CookieSameSiteSchema, value); }
  export type CookiePriority = "Low" | "Medium" | "High";
  export const CookiePrioritySchema: S.ConstraintDecoder<unknown> = S.Literals(["Low","Medium","High"]);
  export function parseCookiePriority(value: unknown): CookiePriority { return decodeProtocol<CookiePriority>("Network.CookiePriority", CookiePrioritySchema, value); }
  export type CookieSourceScheme = "Unset" | "NonSecure" | "Secure";
  export const CookieSourceSchemeSchema: S.ConstraintDecoder<unknown> = S.Literals(["Unset","NonSecure","Secure"]);
  export function parseCookieSourceScheme(value: unknown): CookieSourceScheme { return decodeProtocol<CookieSourceScheme>("Network.CookieSourceScheme", CookieSourceSchemeSchema, value); }
  export type ResourceTiming = { "requestTime": number; "proxyStart": number; "proxyEnd": number; "dnsStart": number; "dnsEnd": number; "connectStart": number; "connectEnd": number; "sslStart": number; "sslEnd": number; "workerStart": number; "workerReady": number; "workerFetchStart": number; "workerRespondWithSettled": number; "workerRouterEvaluationStart"?: number; "workerCacheLookupStart"?: number; "sendStart": number; "sendEnd": number; "pushStart": number; "pushEnd": number; "receiveHeadersStart": number; "receiveHeadersEnd": number };
  export const ResourceTimingSchema: S.ConstraintDecoder<unknown> = S.Struct({ "requestTime": S.Finite, "proxyStart": S.Finite, "proxyEnd": S.Finite, "dnsStart": S.Finite, "dnsEnd": S.Finite, "connectStart": S.Finite, "connectEnd": S.Finite, "sslStart": S.Finite, "sslEnd": S.Finite, "workerStart": S.Finite, "workerReady": S.Finite, "workerFetchStart": S.Finite, "workerRespondWithSettled": S.Finite, "workerRouterEvaluationStart": S.optionalKey(S.Finite), "workerCacheLookupStart": S.optionalKey(S.Finite), "sendStart": S.Finite, "sendEnd": S.Finite, "pushStart": S.Finite, "pushEnd": S.Finite, "receiveHeadersStart": S.Finite, "receiveHeadersEnd": S.Finite });
  export function parseResourceTiming(value: unknown): ResourceTiming { return decodeProtocol<ResourceTiming>("Network.ResourceTiming", ResourceTimingSchema, value); }
  export type ResourcePriority = "VeryLow" | "Low" | "Medium" | "High" | "VeryHigh";
  export const ResourcePrioritySchema: S.ConstraintDecoder<unknown> = S.Literals(["VeryLow","Low","Medium","High","VeryHigh"]);
  export function parseResourcePriority(value: unknown): ResourcePriority { return decodeProtocol<ResourcePriority>("Network.ResourcePriority", ResourcePrioritySchema, value); }
  export type RenderBlockingBehavior = "Blocking" | "InBodyParserBlocking" | "NonBlocking" | "NonBlockingDynamic" | "PotentiallyBlocking";
  export const RenderBlockingBehaviorSchema: S.ConstraintDecoder<unknown> = S.Literals(["Blocking","InBodyParserBlocking","NonBlocking","NonBlockingDynamic","PotentiallyBlocking"]);
  export function parseRenderBlockingBehavior(value: unknown): RenderBlockingBehavior { return decodeProtocol<RenderBlockingBehavior>("Network.RenderBlockingBehavior", RenderBlockingBehaviorSchema, value); }
  export type PostDataEntry = { "bytes"?: string };
  export const PostDataEntrySchema: S.ConstraintDecoder<unknown> = S.Struct({ "bytes": S.optionalKey(S.String) });
  export function parsePostDataEntry(value: unknown): PostDataEntry { return decodeProtocol<PostDataEntry>("Network.PostDataEntry", PostDataEntrySchema, value); }
  export type Request = { "url": string; "urlFragment"?: string; "method": string; "headers": Network.Headers; "postData"?: string; "hasPostData"?: boolean; "postDataEntries"?: Array<Network.PostDataEntry>; "mixedContentType"?: Security.MixedContentType; "initialPriority": Network.ResourcePriority; "referrerPolicy": "unsafe-url" | "no-referrer-when-downgrade" | "no-referrer" | "origin" | "origin-when-cross-origin" | "same-origin" | "strict-origin" | "strict-origin-when-cross-origin"; "isLinkPreload"?: boolean; "trustTokenParams"?: Network.TrustTokenParams; "isSameSite"?: boolean; "isAdRelated"?: boolean };
  export const RequestSchema: S.ConstraintDecoder<unknown> = S.Struct({ "url": S.String, "urlFragment": S.optionalKey(S.String), "method": S.String, "headers": S.suspend(() => Network.HeadersSchema), "postData": S.optionalKey(S.String), "hasPostData": S.optionalKey(S.Boolean), "postDataEntries": S.optionalKey(S.Array(S.suspend(() => Network.PostDataEntrySchema))), "mixedContentType": S.optionalKey(S.suspend(() => Security.MixedContentTypeSchema)), "initialPriority": S.suspend(() => Network.ResourcePrioritySchema), "referrerPolicy": S.Literals(["unsafe-url","no-referrer-when-downgrade","no-referrer","origin","origin-when-cross-origin","same-origin","strict-origin","strict-origin-when-cross-origin"]), "isLinkPreload": S.optionalKey(S.Boolean), "trustTokenParams": S.optionalKey(S.suspend(() => Network.TrustTokenParamsSchema)), "isSameSite": S.optionalKey(S.Boolean), "isAdRelated": S.optionalKey(S.Boolean) });
  export function parseRequest(value: unknown): Request { return decodeProtocol<Request>("Network.Request", RequestSchema, value); }
  export type SignedCertificateTimestamp = { "status": string; "origin": string; "logDescription": string; "logId": string; "timestamp": number; "hashAlgorithm": string; "signatureAlgorithm": string; "signatureData": string };
  export const SignedCertificateTimestampSchema: S.ConstraintDecoder<unknown> = S.Struct({ "status": S.String, "origin": S.String, "logDescription": S.String, "logId": S.String, "timestamp": S.Finite, "hashAlgorithm": S.String, "signatureAlgorithm": S.String, "signatureData": S.String });
  export function parseSignedCertificateTimestamp(value: unknown): SignedCertificateTimestamp { return decodeProtocol<SignedCertificateTimestamp>("Network.SignedCertificateTimestamp", SignedCertificateTimestampSchema, value); }
  export type SecurityDetails = { "protocol": string; "keyExchange": string; "keyExchangeGroup"?: string; "cipher": string; "mac"?: string; "certificateId": Security.CertificateId; "subjectName": string; "sanList": Array<string>; "issuer": string; "validFrom": Network.TimeSinceEpoch; "validTo": Network.TimeSinceEpoch; "signedCertificateTimestampList": Array<Network.SignedCertificateTimestamp>; "certificateTransparencyCompliance": Network.CertificateTransparencyCompliance; "serverSignatureAlgorithm"?: number; "encryptedClientHello": boolean };
  export const SecurityDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "protocol": S.String, "keyExchange": S.String, "keyExchangeGroup": S.optionalKey(S.String), "cipher": S.String, "mac": S.optionalKey(S.String), "certificateId": S.suspend(() => Security.CertificateIdSchema), "subjectName": S.String, "sanList": S.Array(S.String), "issuer": S.String, "validFrom": S.suspend(() => Network.TimeSinceEpochSchema), "validTo": S.suspend(() => Network.TimeSinceEpochSchema), "signedCertificateTimestampList": S.Array(S.suspend(() => Network.SignedCertificateTimestampSchema)), "certificateTransparencyCompliance": S.suspend(() => Network.CertificateTransparencyComplianceSchema), "serverSignatureAlgorithm": S.optionalKey(S.Int), "encryptedClientHello": S.Boolean });
  export function parseSecurityDetails(value: unknown): SecurityDetails { return decodeProtocol<SecurityDetails>("Network.SecurityDetails", SecurityDetailsSchema, value); }
  export type CertificateTransparencyCompliance = "unknown" | "not-compliant" | "compliant";
  export const CertificateTransparencyComplianceSchema: S.ConstraintDecoder<unknown> = S.Literals(["unknown","not-compliant","compliant"]);
  export function parseCertificateTransparencyCompliance(value: unknown): CertificateTransparencyCompliance { return decodeProtocol<CertificateTransparencyCompliance>("Network.CertificateTransparencyCompliance", CertificateTransparencyComplianceSchema, value); }
  export type BlockedReason = "other" | "csp" | "mixed-content" | "origin" | "inspector" | "integrity" | "subresource-filter" | "content-type" | "coep-frame-resource-needs-coep-header" | "coop-sandboxed-iframe-cannot-navigate-to-coop-page" | "corp-not-same-origin" | "corp-not-same-origin-after-defaulted-to-same-origin-by-coep" | "corp-not-same-origin-after-defaulted-to-same-origin-by-dip" | "corp-not-same-origin-after-defaulted-to-same-origin-by-coep-and-dip" | "corp-not-same-site" | "sri-message-signature-mismatch";
  export const BlockedReasonSchema: S.ConstraintDecoder<unknown> = S.Literals(["other","csp","mixed-content","origin","inspector","integrity","subresource-filter","content-type","coep-frame-resource-needs-coep-header","coop-sandboxed-iframe-cannot-navigate-to-coop-page","corp-not-same-origin","corp-not-same-origin-after-defaulted-to-same-origin-by-coep","corp-not-same-origin-after-defaulted-to-same-origin-by-dip","corp-not-same-origin-after-defaulted-to-same-origin-by-coep-and-dip","corp-not-same-site","sri-message-signature-mismatch"]);
  export function parseBlockedReason(value: unknown): BlockedReason { return decodeProtocol<BlockedReason>("Network.BlockedReason", BlockedReasonSchema, value); }
  export type CorsError = "DisallowedByMode" | "InvalidResponse" | "WildcardOriginNotAllowed" | "MissingAllowOriginHeader" | "MultipleAllowOriginValues" | "InvalidAllowOriginValue" | "AllowOriginMismatch" | "InvalidAllowCredentials" | "CorsDisabledScheme" | "PreflightInvalidStatus" | "PreflightDisallowedRedirect" | "PreflightWildcardOriginNotAllowed" | "PreflightMissingAllowOriginHeader" | "PreflightMultipleAllowOriginValues" | "PreflightInvalidAllowOriginValue" | "PreflightAllowOriginMismatch" | "PreflightInvalidAllowCredentials" | "PreflightMissingAllowExternal" | "PreflightInvalidAllowExternal" | "InvalidAllowMethodsPreflightResponse" | "InvalidAllowHeadersPreflightResponse" | "MethodDisallowedByPreflightResponse" | "HeaderDisallowedByPreflightResponse" | "RedirectContainsCredentials" | "InsecurePrivateNetwork" | "InvalidPrivateNetworkAccess" | "NoCorsRedirectModeNotFollow" | "LocalNetworkAccessPermissionDenied";
  export const CorsErrorSchema: S.ConstraintDecoder<unknown> = S.Literals(["DisallowedByMode","InvalidResponse","WildcardOriginNotAllowed","MissingAllowOriginHeader","MultipleAllowOriginValues","InvalidAllowOriginValue","AllowOriginMismatch","InvalidAllowCredentials","CorsDisabledScheme","PreflightInvalidStatus","PreflightDisallowedRedirect","PreflightWildcardOriginNotAllowed","PreflightMissingAllowOriginHeader","PreflightMultipleAllowOriginValues","PreflightInvalidAllowOriginValue","PreflightAllowOriginMismatch","PreflightInvalidAllowCredentials","PreflightMissingAllowExternal","PreflightInvalidAllowExternal","InvalidAllowMethodsPreflightResponse","InvalidAllowHeadersPreflightResponse","MethodDisallowedByPreflightResponse","HeaderDisallowedByPreflightResponse","RedirectContainsCredentials","InsecurePrivateNetwork","InvalidPrivateNetworkAccess","NoCorsRedirectModeNotFollow","LocalNetworkAccessPermissionDenied"]);
  export function parseCorsError(value: unknown): CorsError { return decodeProtocol<CorsError>("Network.CorsError", CorsErrorSchema, value); }
  export type CorsErrorStatus = { "corsError": Network.CorsError; "failedParameter": string };
  export const CorsErrorStatusSchema: S.ConstraintDecoder<unknown> = S.Struct({ "corsError": S.suspend(() => Network.CorsErrorSchema), "failedParameter": S.String });
  export function parseCorsErrorStatus(value: unknown): CorsErrorStatus { return decodeProtocol<CorsErrorStatus>("Network.CorsErrorStatus", CorsErrorStatusSchema, value); }
  export type ServiceWorkerResponseSource = "cache-storage" | "http-cache" | "fallback-code" | "network";
  export const ServiceWorkerResponseSourceSchema: S.ConstraintDecoder<unknown> = S.Literals(["cache-storage","http-cache","fallback-code","network"]);
  export function parseServiceWorkerResponseSource(value: unknown): ServiceWorkerResponseSource { return decodeProtocol<ServiceWorkerResponseSource>("Network.ServiceWorkerResponseSource", ServiceWorkerResponseSourceSchema, value); }
  export type TrustTokenParams = { "operation": Network.TrustTokenOperationType; "refreshPolicy": "UseCached" | "Refresh"; "issuers"?: Array<string> };
  export const TrustTokenParamsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "operation": S.suspend(() => Network.TrustTokenOperationTypeSchema), "refreshPolicy": S.Literals(["UseCached","Refresh"]), "issuers": S.optionalKey(S.Array(S.String)) });
  export function parseTrustTokenParams(value: unknown): TrustTokenParams { return decodeProtocol<TrustTokenParams>("Network.TrustTokenParams", TrustTokenParamsSchema, value); }
  export type TrustTokenOperationType = "Issuance" | "Redemption" | "Signing";
  export const TrustTokenOperationTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["Issuance","Redemption","Signing"]);
  export function parseTrustTokenOperationType(value: unknown): TrustTokenOperationType { return decodeProtocol<TrustTokenOperationType>("Network.TrustTokenOperationType", TrustTokenOperationTypeSchema, value); }
  export type AlternateProtocolUsage = "alternativeJobWonWithoutRace" | "alternativeJobWonRace" | "mainJobWonRace" | "mappingMissing" | "broken" | "dnsAlpnH3JobWonWithoutRace" | "dnsAlpnH3JobWonRace" | "unspecifiedReason";
  export const AlternateProtocolUsageSchema: S.ConstraintDecoder<unknown> = S.Literals(["alternativeJobWonWithoutRace","alternativeJobWonRace","mainJobWonRace","mappingMissing","broken","dnsAlpnH3JobWonWithoutRace","dnsAlpnH3JobWonRace","unspecifiedReason"]);
  export function parseAlternateProtocolUsage(value: unknown): AlternateProtocolUsage { return decodeProtocol<AlternateProtocolUsage>("Network.AlternateProtocolUsage", AlternateProtocolUsageSchema, value); }
  export type ServiceWorkerRouterSource = "network" | "cache" | "fetch-event" | "race-network-and-fetch-handler" | "race-network-and-cache";
  export const ServiceWorkerRouterSourceSchema: S.ConstraintDecoder<unknown> = S.Literals(["network","cache","fetch-event","race-network-and-fetch-handler","race-network-and-cache"]);
  export function parseServiceWorkerRouterSource(value: unknown): ServiceWorkerRouterSource { return decodeProtocol<ServiceWorkerRouterSource>("Network.ServiceWorkerRouterSource", ServiceWorkerRouterSourceSchema, value); }
  export type ServiceWorkerRouterInfo = { "ruleIdMatched"?: number; "matchedSourceType"?: Network.ServiceWorkerRouterSource; "actualSourceType"?: Network.ServiceWorkerRouterSource };
  export const ServiceWorkerRouterInfoSchema: S.ConstraintDecoder<unknown> = S.Struct({ "ruleIdMatched": S.optionalKey(S.Int), "matchedSourceType": S.optionalKey(S.suspend(() => Network.ServiceWorkerRouterSourceSchema)), "actualSourceType": S.optionalKey(S.suspend(() => Network.ServiceWorkerRouterSourceSchema)) });
  export function parseServiceWorkerRouterInfo(value: unknown): ServiceWorkerRouterInfo { return decodeProtocol<ServiceWorkerRouterInfo>("Network.ServiceWorkerRouterInfo", ServiceWorkerRouterInfoSchema, value); }
  export type Response = { "url": string; "status": number; "statusText": string; "headers": Network.Headers; "headersText"?: string; "mimeType": string; "charset": string; "requestHeaders"?: Network.Headers; "requestHeadersText"?: string; "connectionReused": boolean; "connectionId": number; "remoteIPAddress"?: string; "remotePort"?: number; "fromDiskCache"?: boolean; "fromServiceWorker"?: boolean; "fromPrefetchCache"?: boolean; "fromEarlyHints"?: boolean; "serviceWorkerRouterInfo"?: Network.ServiceWorkerRouterInfo; "encodedDataLength": number; "timing"?: Network.ResourceTiming; "serviceWorkerResponseSource"?: Network.ServiceWorkerResponseSource; "responseTime"?: Network.TimeSinceEpoch; "cacheStorageCacheName"?: string; "protocol"?: string; "alternateProtocolUsage"?: Network.AlternateProtocolUsage; "securityState": Security.SecurityState; "securityDetails"?: Network.SecurityDetails };
  export const ResponseSchema: S.ConstraintDecoder<unknown> = S.Struct({ "url": S.String, "status": S.Int, "statusText": S.String, "headers": S.suspend(() => Network.HeadersSchema), "headersText": S.optionalKey(S.String), "mimeType": S.String, "charset": S.String, "requestHeaders": S.optionalKey(S.suspend(() => Network.HeadersSchema)), "requestHeadersText": S.optionalKey(S.String), "connectionReused": S.Boolean, "connectionId": S.Finite, "remoteIPAddress": S.optionalKey(S.String), "remotePort": S.optionalKey(S.Int), "fromDiskCache": S.optionalKey(S.Boolean), "fromServiceWorker": S.optionalKey(S.Boolean), "fromPrefetchCache": S.optionalKey(S.Boolean), "fromEarlyHints": S.optionalKey(S.Boolean), "serviceWorkerRouterInfo": S.optionalKey(S.suspend(() => Network.ServiceWorkerRouterInfoSchema)), "encodedDataLength": S.Finite, "timing": S.optionalKey(S.suspend(() => Network.ResourceTimingSchema)), "serviceWorkerResponseSource": S.optionalKey(S.suspend(() => Network.ServiceWorkerResponseSourceSchema)), "responseTime": S.optionalKey(S.suspend(() => Network.TimeSinceEpochSchema)), "cacheStorageCacheName": S.optionalKey(S.String), "protocol": S.optionalKey(S.String), "alternateProtocolUsage": S.optionalKey(S.suspend(() => Network.AlternateProtocolUsageSchema)), "securityState": S.suspend(() => Security.SecurityStateSchema), "securityDetails": S.optionalKey(S.suspend(() => Network.SecurityDetailsSchema)) });
  export function parseResponse(value: unknown): Response { return decodeProtocol<Response>("Network.Response", ResponseSchema, value); }
  export type WebSocketRequest = { "headers": Network.Headers };
  export const WebSocketRequestSchema: S.ConstraintDecoder<unknown> = S.Struct({ "headers": S.suspend(() => Network.HeadersSchema) });
  export function parseWebSocketRequest(value: unknown): WebSocketRequest { return decodeProtocol<WebSocketRequest>("Network.WebSocketRequest", WebSocketRequestSchema, value); }
  export type WebSocketResponse = { "status": number; "statusText": string; "headers": Network.Headers; "headersText"?: string; "requestHeaders"?: Network.Headers; "requestHeadersText"?: string };
  export const WebSocketResponseSchema: S.ConstraintDecoder<unknown> = S.Struct({ "status": S.Int, "statusText": S.String, "headers": S.suspend(() => Network.HeadersSchema), "headersText": S.optionalKey(S.String), "requestHeaders": S.optionalKey(S.suspend(() => Network.HeadersSchema)), "requestHeadersText": S.optionalKey(S.String) });
  export function parseWebSocketResponse(value: unknown): WebSocketResponse { return decodeProtocol<WebSocketResponse>("Network.WebSocketResponse", WebSocketResponseSchema, value); }
  export type WebSocketFrame = { "opcode": number; "mask": boolean; "payloadData": string };
  export const WebSocketFrameSchema: S.ConstraintDecoder<unknown> = S.Struct({ "opcode": S.Finite, "mask": S.Boolean, "payloadData": S.String });
  export function parseWebSocketFrame(value: unknown): WebSocketFrame { return decodeProtocol<WebSocketFrame>("Network.WebSocketFrame", WebSocketFrameSchema, value); }
  export type CachedResource = { "url": string; "type": Network.ResourceType; "response"?: Network.Response; "bodySize": number };
  export const CachedResourceSchema: S.ConstraintDecoder<unknown> = S.Struct({ "url": S.String, "type": S.suspend(() => Network.ResourceTypeSchema), "response": S.optionalKey(S.suspend(() => Network.ResponseSchema)), "bodySize": S.Finite });
  export function parseCachedResource(value: unknown): CachedResource { return decodeProtocol<CachedResource>("Network.CachedResource", CachedResourceSchema, value); }
  export type Initiator = { "type": "parser" | "script" | "preload" | "SignedExchange" | "preflight" | "FedCM" | "other"; "stack"?: Runtime.StackTrace; "url"?: string; "lineNumber"?: number; "columnNumber"?: number; "requestId"?: Network.RequestId };
  export const InitiatorSchema: S.ConstraintDecoder<unknown> = S.Struct({ "type": S.Literals(["parser","script","preload","SignedExchange","preflight","FedCM","other"]), "stack": S.optionalKey(S.suspend(() => Runtime.StackTraceSchema)), "url": S.optionalKey(S.String), "lineNumber": S.optionalKey(S.Finite), "columnNumber": S.optionalKey(S.Finite), "requestId": S.optionalKey(S.suspend(() => Network.RequestIdSchema)) });
  export function parseInitiator(value: unknown): Initiator { return decodeProtocol<Initiator>("Network.Initiator", InitiatorSchema, value); }
  export type CookiePartitionKey = { "topLevelSite": string; "hasCrossSiteAncestor": boolean };
  export const CookiePartitionKeySchema: S.ConstraintDecoder<unknown> = S.Struct({ "topLevelSite": S.String, "hasCrossSiteAncestor": S.Boolean });
  export function parseCookiePartitionKey(value: unknown): CookiePartitionKey { return decodeProtocol<CookiePartitionKey>("Network.CookiePartitionKey", CookiePartitionKeySchema, value); }
  export type Cookie = { "name": string; "value": string; "domain": string; "path": string; "expires": number; "size": number; "httpOnly": boolean; "secure": boolean; "session": boolean; "sameSite"?: Network.CookieSameSite; "priority": Network.CookiePriority; "sourceScheme": Network.CookieSourceScheme; "sourcePort": number; "partitionKey"?: Network.CookiePartitionKey; "partitionKeyOpaque"?: boolean };
  export const CookieSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "value": S.String, "domain": S.String, "path": S.String, "expires": S.Finite, "size": S.Int, "httpOnly": S.Boolean, "secure": S.Boolean, "session": S.Boolean, "sameSite": S.optionalKey(S.suspend(() => Network.CookieSameSiteSchema)), "priority": S.suspend(() => Network.CookiePrioritySchema), "sourceScheme": S.suspend(() => Network.CookieSourceSchemeSchema), "sourcePort": S.Int, "partitionKey": S.optionalKey(S.suspend(() => Network.CookiePartitionKeySchema)), "partitionKeyOpaque": S.optionalKey(S.Boolean) });
  export function parseCookie(value: unknown): Cookie { return decodeProtocol<Cookie>("Network.Cookie", CookieSchema, value); }
  export type SetCookieBlockedReason = "SecureOnly" | "SameSiteStrict" | "SameSiteLax" | "SameSiteUnspecifiedTreatedAsLax" | "SameSiteNoneInsecure" | "UserPreferences" | "ThirdPartyPhaseout" | "ThirdPartyBlockedInFirstPartySet" | "SyntaxError" | "SchemeNotSupported" | "OverwriteSecure" | "InvalidDomain" | "InvalidPrefix" | "UnknownError" | "SchemefulSameSiteStrict" | "SchemefulSameSiteLax" | "SchemefulSameSiteUnspecifiedTreatedAsLax" | "NameValuePairExceedsMaxSize" | "DisallowedCharacter" | "NoCookieContent";
  export const SetCookieBlockedReasonSchema: S.ConstraintDecoder<unknown> = S.Literals(["SecureOnly","SameSiteStrict","SameSiteLax","SameSiteUnspecifiedTreatedAsLax","SameSiteNoneInsecure","UserPreferences","ThirdPartyPhaseout","ThirdPartyBlockedInFirstPartySet","SyntaxError","SchemeNotSupported","OverwriteSecure","InvalidDomain","InvalidPrefix","UnknownError","SchemefulSameSiteStrict","SchemefulSameSiteLax","SchemefulSameSiteUnspecifiedTreatedAsLax","NameValuePairExceedsMaxSize","DisallowedCharacter","NoCookieContent"]);
  export function parseSetCookieBlockedReason(value: unknown): SetCookieBlockedReason { return decodeProtocol<SetCookieBlockedReason>("Network.SetCookieBlockedReason", SetCookieBlockedReasonSchema, value); }
  export type CookieBlockedReason = "SecureOnly" | "NotOnPath" | "DomainMismatch" | "SameSiteStrict" | "SameSiteLax" | "SameSiteUnspecifiedTreatedAsLax" | "SameSiteNoneInsecure" | "UserPreferences" | "ThirdPartyPhaseout" | "ThirdPartyBlockedInFirstPartySet" | "UnknownError" | "SchemefulSameSiteStrict" | "SchemefulSameSiteLax" | "SchemefulSameSiteUnspecifiedTreatedAsLax" | "NameValuePairExceedsMaxSize" | "PortMismatch" | "SchemeMismatch" | "AnonymousContext";
  export const CookieBlockedReasonSchema: S.ConstraintDecoder<unknown> = S.Literals(["SecureOnly","NotOnPath","DomainMismatch","SameSiteStrict","SameSiteLax","SameSiteUnspecifiedTreatedAsLax","SameSiteNoneInsecure","UserPreferences","ThirdPartyPhaseout","ThirdPartyBlockedInFirstPartySet","UnknownError","SchemefulSameSiteStrict","SchemefulSameSiteLax","SchemefulSameSiteUnspecifiedTreatedAsLax","NameValuePairExceedsMaxSize","PortMismatch","SchemeMismatch","AnonymousContext"]);
  export function parseCookieBlockedReason(value: unknown): CookieBlockedReason { return decodeProtocol<CookieBlockedReason>("Network.CookieBlockedReason", CookieBlockedReasonSchema, value); }
  export type CookieExemptionReason = "None" | "UserSetting" | "TPCDMetadata" | "TPCDDeprecationTrial" | "TopLevelTPCDDeprecationTrial" | "TPCDHeuristics" | "EnterprisePolicy" | "StorageAccess" | "TopLevelStorageAccess" | "Scheme" | "SameSiteNoneCookiesInSandbox";
  export const CookieExemptionReasonSchema: S.ConstraintDecoder<unknown> = S.Literals(["None","UserSetting","TPCDMetadata","TPCDDeprecationTrial","TopLevelTPCDDeprecationTrial","TPCDHeuristics","EnterprisePolicy","StorageAccess","TopLevelStorageAccess","Scheme","SameSiteNoneCookiesInSandbox"]);
  export function parseCookieExemptionReason(value: unknown): CookieExemptionReason { return decodeProtocol<CookieExemptionReason>("Network.CookieExemptionReason", CookieExemptionReasonSchema, value); }
  export type BlockedSetCookieWithReason = { "blockedReasons": Array<Network.SetCookieBlockedReason>; "cookieLine": string; "cookie"?: Network.Cookie };
  export const BlockedSetCookieWithReasonSchema: S.ConstraintDecoder<unknown> = S.Struct({ "blockedReasons": S.Array(S.suspend(() => Network.SetCookieBlockedReasonSchema)), "cookieLine": S.String, "cookie": S.optionalKey(S.suspend(() => Network.CookieSchema)) });
  export function parseBlockedSetCookieWithReason(value: unknown): BlockedSetCookieWithReason { return decodeProtocol<BlockedSetCookieWithReason>("Network.BlockedSetCookieWithReason", BlockedSetCookieWithReasonSchema, value); }
  export type ExemptedSetCookieWithReason = { "exemptionReason": Network.CookieExemptionReason; "cookieLine": string; "cookie": Network.Cookie };
  export const ExemptedSetCookieWithReasonSchema: S.ConstraintDecoder<unknown> = S.Struct({ "exemptionReason": S.suspend(() => Network.CookieExemptionReasonSchema), "cookieLine": S.String, "cookie": S.suspend(() => Network.CookieSchema) });
  export function parseExemptedSetCookieWithReason(value: unknown): ExemptedSetCookieWithReason { return decodeProtocol<ExemptedSetCookieWithReason>("Network.ExemptedSetCookieWithReason", ExemptedSetCookieWithReasonSchema, value); }
  export type AssociatedCookie = { "cookie": Network.Cookie; "blockedReasons": Array<Network.CookieBlockedReason>; "exemptionReason"?: Network.CookieExemptionReason };
  export const AssociatedCookieSchema: S.ConstraintDecoder<unknown> = S.Struct({ "cookie": S.suspend(() => Network.CookieSchema), "blockedReasons": S.Array(S.suspend(() => Network.CookieBlockedReasonSchema)), "exemptionReason": S.optionalKey(S.suspend(() => Network.CookieExemptionReasonSchema)) });
  export function parseAssociatedCookie(value: unknown): AssociatedCookie { return decodeProtocol<AssociatedCookie>("Network.AssociatedCookie", AssociatedCookieSchema, value); }
  export type CookieParam = { "name": string; "value": string; "url"?: string; "domain"?: string; "path"?: string; "secure"?: boolean; "httpOnly"?: boolean; "sameSite"?: Network.CookieSameSite; "expires"?: Network.TimeSinceEpoch; "priority"?: Network.CookiePriority; "sourceScheme"?: Network.CookieSourceScheme; "sourcePort"?: number; "partitionKey"?: Network.CookiePartitionKey };
  export const CookieParamSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "value": S.String, "url": S.optionalKey(S.String), "domain": S.optionalKey(S.String), "path": S.optionalKey(S.String), "secure": S.optionalKey(S.Boolean), "httpOnly": S.optionalKey(S.Boolean), "sameSite": S.optionalKey(S.suspend(() => Network.CookieSameSiteSchema)), "expires": S.optionalKey(S.suspend(() => Network.TimeSinceEpochSchema)), "priority": S.optionalKey(S.suspend(() => Network.CookiePrioritySchema)), "sourceScheme": S.optionalKey(S.suspend(() => Network.CookieSourceSchemeSchema)), "sourcePort": S.optionalKey(S.Int), "partitionKey": S.optionalKey(S.suspend(() => Network.CookiePartitionKeySchema)) });
  export function parseCookieParam(value: unknown): CookieParam { return decodeProtocol<CookieParam>("Network.CookieParam", CookieParamSchema, value); }
  export type AuthChallenge = { "source"?: "Server" | "Proxy"; "origin": string; "scheme": string; "realm": string };
  export const AuthChallengeSchema: S.ConstraintDecoder<unknown> = S.Struct({ "source": S.optionalKey(S.Literals(["Server","Proxy"])), "origin": S.String, "scheme": S.String, "realm": S.String });
  export function parseAuthChallenge(value: unknown): AuthChallenge { return decodeProtocol<AuthChallenge>("Network.AuthChallenge", AuthChallengeSchema, value); }
  export type AuthChallengeResponse = { "response": "Default" | "CancelAuth" | "ProvideCredentials"; "username"?: string; "password"?: string };
  export const AuthChallengeResponseSchema: S.ConstraintDecoder<unknown> = S.Struct({ "response": S.Literals(["Default","CancelAuth","ProvideCredentials"]), "username": S.optionalKey(S.String), "password": S.optionalKey(S.String) });
  export function parseAuthChallengeResponse(value: unknown): AuthChallengeResponse { return decodeProtocol<AuthChallengeResponse>("Network.AuthChallengeResponse", AuthChallengeResponseSchema, value); }
  export type InterceptionStage = "Request" | "HeadersReceived";
  export const InterceptionStageSchema: S.ConstraintDecoder<unknown> = S.Literals(["Request","HeadersReceived"]);
  export function parseInterceptionStage(value: unknown): InterceptionStage { return decodeProtocol<InterceptionStage>("Network.InterceptionStage", InterceptionStageSchema, value); }
  export type RequestPattern = { "urlPattern"?: string; "resourceType"?: Network.ResourceType; "interceptionStage"?: Network.InterceptionStage };
  export const RequestPatternSchema: S.ConstraintDecoder<unknown> = S.Struct({ "urlPattern": S.optionalKey(S.String), "resourceType": S.optionalKey(S.suspend(() => Network.ResourceTypeSchema)), "interceptionStage": S.optionalKey(S.suspend(() => Network.InterceptionStageSchema)) });
  export function parseRequestPattern(value: unknown): RequestPattern { return decodeProtocol<RequestPattern>("Network.RequestPattern", RequestPatternSchema, value); }
  export type SignedExchangeSignature = { "label": string; "signature": string; "integrity": string; "certUrl"?: string; "certSha256"?: string; "validityUrl": string; "date": number; "expires": number; "certificates"?: Array<string> };
  export const SignedExchangeSignatureSchema: S.ConstraintDecoder<unknown> = S.Struct({ "label": S.String, "signature": S.String, "integrity": S.String, "certUrl": S.optionalKey(S.String), "certSha256": S.optionalKey(S.String), "validityUrl": S.String, "date": S.Int, "expires": S.Int, "certificates": S.optionalKey(S.Array(S.String)) });
  export function parseSignedExchangeSignature(value: unknown): SignedExchangeSignature { return decodeProtocol<SignedExchangeSignature>("Network.SignedExchangeSignature", SignedExchangeSignatureSchema, value); }
  export type SignedExchangeHeader = { "requestUrl": string; "responseCode": number; "responseHeaders": Network.Headers; "signatures": Array<Network.SignedExchangeSignature>; "headerIntegrity": string };
  export const SignedExchangeHeaderSchema: S.ConstraintDecoder<unknown> = S.Struct({ "requestUrl": S.String, "responseCode": S.Int, "responseHeaders": S.suspend(() => Network.HeadersSchema), "signatures": S.Array(S.suspend(() => Network.SignedExchangeSignatureSchema)), "headerIntegrity": S.String });
  export function parseSignedExchangeHeader(value: unknown): SignedExchangeHeader { return decodeProtocol<SignedExchangeHeader>("Network.SignedExchangeHeader", SignedExchangeHeaderSchema, value); }
  export type SignedExchangeErrorField = "signatureSig" | "signatureIntegrity" | "signatureCertUrl" | "signatureCertSha256" | "signatureValidityUrl" | "signatureTimestamps";
  export const SignedExchangeErrorFieldSchema: S.ConstraintDecoder<unknown> = S.Literals(["signatureSig","signatureIntegrity","signatureCertUrl","signatureCertSha256","signatureValidityUrl","signatureTimestamps"]);
  export function parseSignedExchangeErrorField(value: unknown): SignedExchangeErrorField { return decodeProtocol<SignedExchangeErrorField>("Network.SignedExchangeErrorField", SignedExchangeErrorFieldSchema, value); }
  export type SignedExchangeError = { "message": string; "signatureIndex"?: number; "errorField"?: Network.SignedExchangeErrorField };
  export const SignedExchangeErrorSchema: S.ConstraintDecoder<unknown> = S.Struct({ "message": S.String, "signatureIndex": S.optionalKey(S.Int), "errorField": S.optionalKey(S.suspend(() => Network.SignedExchangeErrorFieldSchema)) });
  export function parseSignedExchangeError(value: unknown): SignedExchangeError { return decodeProtocol<SignedExchangeError>("Network.SignedExchangeError", SignedExchangeErrorSchema, value); }
  export type SignedExchangeInfo = { "outerResponse": Network.Response; "hasExtraInfo": boolean; "header"?: Network.SignedExchangeHeader; "securityDetails"?: Network.SecurityDetails; "errors"?: Array<Network.SignedExchangeError> };
  export const SignedExchangeInfoSchema: S.ConstraintDecoder<unknown> = S.Struct({ "outerResponse": S.suspend(() => Network.ResponseSchema), "hasExtraInfo": S.Boolean, "header": S.optionalKey(S.suspend(() => Network.SignedExchangeHeaderSchema)), "securityDetails": S.optionalKey(S.suspend(() => Network.SecurityDetailsSchema)), "errors": S.optionalKey(S.Array(S.suspend(() => Network.SignedExchangeErrorSchema))) });
  export function parseSignedExchangeInfo(value: unknown): SignedExchangeInfo { return decodeProtocol<SignedExchangeInfo>("Network.SignedExchangeInfo", SignedExchangeInfoSchema, value); }
  export type ContentEncoding = "deflate" | "gzip" | "br" | "zstd";
  export const ContentEncodingSchema: S.ConstraintDecoder<unknown> = S.Literals(["deflate","gzip","br","zstd"]);
  export function parseContentEncoding(value: unknown): ContentEncoding { return decodeProtocol<ContentEncoding>("Network.ContentEncoding", ContentEncodingSchema, value); }
  export type NetworkConditions = { "urlPattern": string; "latency": number; "downloadThroughput": number; "uploadThroughput": number; "connectionType"?: Network.ConnectionType; "packetLoss"?: number; "packetQueueLength"?: number; "packetReordering"?: boolean };
  export const NetworkConditionsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "urlPattern": S.String, "latency": S.Finite, "downloadThroughput": S.Finite, "uploadThroughput": S.Finite, "connectionType": S.optionalKey(S.suspend(() => Network.ConnectionTypeSchema)), "packetLoss": S.optionalKey(S.Finite), "packetQueueLength": S.optionalKey(S.Int), "packetReordering": S.optionalKey(S.Boolean) });
  export function parseNetworkConditions(value: unknown): NetworkConditions { return decodeProtocol<NetworkConditions>("Network.NetworkConditions", NetworkConditionsSchema, value); }
  export type BlockPattern = { "urlPattern": string; "block": boolean };
  export const BlockPatternSchema: S.ConstraintDecoder<unknown> = S.Struct({ "urlPattern": S.String, "block": S.Boolean });
  export function parseBlockPattern(value: unknown): BlockPattern { return decodeProtocol<BlockPattern>("Network.BlockPattern", BlockPatternSchema, value); }
  export type DirectSocketDnsQueryType = "ipv4" | "ipv6";
  export const DirectSocketDnsQueryTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["ipv4","ipv6"]);
  export function parseDirectSocketDnsQueryType(value: unknown): DirectSocketDnsQueryType { return decodeProtocol<DirectSocketDnsQueryType>("Network.DirectSocketDnsQueryType", DirectSocketDnsQueryTypeSchema, value); }
  export type DirectTCPSocketOptions = { "noDelay": boolean; "keepAliveDelay"?: number; "sendBufferSize"?: number; "receiveBufferSize"?: number; "dnsQueryType"?: Network.DirectSocketDnsQueryType };
  export const DirectTCPSocketOptionsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "noDelay": S.Boolean, "keepAliveDelay": S.optionalKey(S.Finite), "sendBufferSize": S.optionalKey(S.Finite), "receiveBufferSize": S.optionalKey(S.Finite), "dnsQueryType": S.optionalKey(S.suspend(() => Network.DirectSocketDnsQueryTypeSchema)) });
  export function parseDirectTCPSocketOptions(value: unknown): DirectTCPSocketOptions { return decodeProtocol<DirectTCPSocketOptions>("Network.DirectTCPSocketOptions", DirectTCPSocketOptionsSchema, value); }
  export type DirectUDPSocketOptions = { "remoteAddr"?: string; "remotePort"?: number; "localAddr"?: string; "localPort"?: number; "dnsQueryType"?: Network.DirectSocketDnsQueryType; "sendBufferSize"?: number; "receiveBufferSize"?: number; "multicastLoopback"?: boolean; "multicastTimeToLive"?: number; "multicastAllowAddressSharing"?: boolean };
  export const DirectUDPSocketOptionsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "remoteAddr": S.optionalKey(S.String), "remotePort": S.optionalKey(S.Int), "localAddr": S.optionalKey(S.String), "localPort": S.optionalKey(S.Int), "dnsQueryType": S.optionalKey(S.suspend(() => Network.DirectSocketDnsQueryTypeSchema)), "sendBufferSize": S.optionalKey(S.Finite), "receiveBufferSize": S.optionalKey(S.Finite), "multicastLoopback": S.optionalKey(S.Boolean), "multicastTimeToLive": S.optionalKey(S.Int), "multicastAllowAddressSharing": S.optionalKey(S.Boolean) });
  export function parseDirectUDPSocketOptions(value: unknown): DirectUDPSocketOptions { return decodeProtocol<DirectUDPSocketOptions>("Network.DirectUDPSocketOptions", DirectUDPSocketOptionsSchema, value); }
  export type DirectUDPMessage = { "data": string; "remoteAddr"?: string; "remotePort"?: number };
  export const DirectUDPMessageSchema: S.ConstraintDecoder<unknown> = S.Struct({ "data": S.String, "remoteAddr": S.optionalKey(S.String), "remotePort": S.optionalKey(S.Int) });
  export function parseDirectUDPMessage(value: unknown): DirectUDPMessage { return decodeProtocol<DirectUDPMessage>("Network.DirectUDPMessage", DirectUDPMessageSchema, value); }
  export type LocalNetworkAccessRequestPolicy = "Allow" | "BlockFromInsecureToMorePrivate" | "WarnFromInsecureToMorePrivate" | "PermissionBlock" | "PermissionWarn";
  export const LocalNetworkAccessRequestPolicySchema: S.ConstraintDecoder<unknown> = S.Literals(["Allow","BlockFromInsecureToMorePrivate","WarnFromInsecureToMorePrivate","PermissionBlock","PermissionWarn"]);
  export function parseLocalNetworkAccessRequestPolicy(value: unknown): LocalNetworkAccessRequestPolicy { return decodeProtocol<LocalNetworkAccessRequestPolicy>("Network.LocalNetworkAccessRequestPolicy", LocalNetworkAccessRequestPolicySchema, value); }
  export type IPAddressSpace = "Loopback" | "Local" | "Public" | "Unknown";
  export const IPAddressSpaceSchema: S.ConstraintDecoder<unknown> = S.Literals(["Loopback","Local","Public","Unknown"]);
  export function parseIPAddressSpace(value: unknown): IPAddressSpace { return decodeProtocol<IPAddressSpace>("Network.IPAddressSpace", IPAddressSpaceSchema, value); }
  export type ConnectTiming = { "requestTime": number };
  export const ConnectTimingSchema: S.ConstraintDecoder<unknown> = S.Struct({ "requestTime": S.Finite });
  export function parseConnectTiming(value: unknown): ConnectTiming { return decodeProtocol<ConnectTiming>("Network.ConnectTiming", ConnectTimingSchema, value); }
  export type ClientSecurityState = { "initiatorIsSecureContext": boolean; "initiatorIPAddressSpace": Network.IPAddressSpace; "localNetworkAccessRequestPolicy": Network.LocalNetworkAccessRequestPolicy };
  export const ClientSecurityStateSchema: S.ConstraintDecoder<unknown> = S.Struct({ "initiatorIsSecureContext": S.Boolean, "initiatorIPAddressSpace": S.suspend(() => Network.IPAddressSpaceSchema), "localNetworkAccessRequestPolicy": S.suspend(() => Network.LocalNetworkAccessRequestPolicySchema) });
  export function parseClientSecurityState(value: unknown): ClientSecurityState { return decodeProtocol<ClientSecurityState>("Network.ClientSecurityState", ClientSecurityStateSchema, value); }
  export type CrossOriginOpenerPolicyValue = "SameOrigin" | "SameOriginAllowPopups" | "RestrictProperties" | "UnsafeNone" | "SameOriginPlusCoep" | "RestrictPropertiesPlusCoep" | "NoopenerAllowPopups";
  export const CrossOriginOpenerPolicyValueSchema: S.ConstraintDecoder<unknown> = S.Literals(["SameOrigin","SameOriginAllowPopups","RestrictProperties","UnsafeNone","SameOriginPlusCoep","RestrictPropertiesPlusCoep","NoopenerAllowPopups"]);
  export function parseCrossOriginOpenerPolicyValue(value: unknown): CrossOriginOpenerPolicyValue { return decodeProtocol<CrossOriginOpenerPolicyValue>("Network.CrossOriginOpenerPolicyValue", CrossOriginOpenerPolicyValueSchema, value); }
  export type CrossOriginOpenerPolicyStatus = { "value": Network.CrossOriginOpenerPolicyValue; "reportOnlyValue": Network.CrossOriginOpenerPolicyValue; "reportingEndpoint"?: string; "reportOnlyReportingEndpoint"?: string };
  export const CrossOriginOpenerPolicyStatusSchema: S.ConstraintDecoder<unknown> = S.Struct({ "value": S.suspend(() => Network.CrossOriginOpenerPolicyValueSchema), "reportOnlyValue": S.suspend(() => Network.CrossOriginOpenerPolicyValueSchema), "reportingEndpoint": S.optionalKey(S.String), "reportOnlyReportingEndpoint": S.optionalKey(S.String) });
  export function parseCrossOriginOpenerPolicyStatus(value: unknown): CrossOriginOpenerPolicyStatus { return decodeProtocol<CrossOriginOpenerPolicyStatus>("Network.CrossOriginOpenerPolicyStatus", CrossOriginOpenerPolicyStatusSchema, value); }
  export type CrossOriginEmbedderPolicyValue = "None" | "Credentialless" | "RequireCorp";
  export const CrossOriginEmbedderPolicyValueSchema: S.ConstraintDecoder<unknown> = S.Literals(["None","Credentialless","RequireCorp"]);
  export function parseCrossOriginEmbedderPolicyValue(value: unknown): CrossOriginEmbedderPolicyValue { return decodeProtocol<CrossOriginEmbedderPolicyValue>("Network.CrossOriginEmbedderPolicyValue", CrossOriginEmbedderPolicyValueSchema, value); }
  export type CrossOriginEmbedderPolicyStatus = { "value": Network.CrossOriginEmbedderPolicyValue; "reportOnlyValue": Network.CrossOriginEmbedderPolicyValue; "reportingEndpoint"?: string; "reportOnlyReportingEndpoint"?: string };
  export const CrossOriginEmbedderPolicyStatusSchema: S.ConstraintDecoder<unknown> = S.Struct({ "value": S.suspend(() => Network.CrossOriginEmbedderPolicyValueSchema), "reportOnlyValue": S.suspend(() => Network.CrossOriginEmbedderPolicyValueSchema), "reportingEndpoint": S.optionalKey(S.String), "reportOnlyReportingEndpoint": S.optionalKey(S.String) });
  export function parseCrossOriginEmbedderPolicyStatus(value: unknown): CrossOriginEmbedderPolicyStatus { return decodeProtocol<CrossOriginEmbedderPolicyStatus>("Network.CrossOriginEmbedderPolicyStatus", CrossOriginEmbedderPolicyStatusSchema, value); }
  export type ContentSecurityPolicySource = "HTTP" | "Meta";
  export const ContentSecurityPolicySourceSchema: S.ConstraintDecoder<unknown> = S.Literals(["HTTP","Meta"]);
  export function parseContentSecurityPolicySource(value: unknown): ContentSecurityPolicySource { return decodeProtocol<ContentSecurityPolicySource>("Network.ContentSecurityPolicySource", ContentSecurityPolicySourceSchema, value); }
  export type ContentSecurityPolicyStatus = { "effectiveDirectives": string; "isEnforced": boolean; "source": Network.ContentSecurityPolicySource };
  export const ContentSecurityPolicyStatusSchema: S.ConstraintDecoder<unknown> = S.Struct({ "effectiveDirectives": S.String, "isEnforced": S.Boolean, "source": S.suspend(() => Network.ContentSecurityPolicySourceSchema) });
  export function parseContentSecurityPolicyStatus(value: unknown): ContentSecurityPolicyStatus { return decodeProtocol<ContentSecurityPolicyStatus>("Network.ContentSecurityPolicyStatus", ContentSecurityPolicyStatusSchema, value); }
  export type SecurityIsolationStatus = { "coop"?: Network.CrossOriginOpenerPolicyStatus; "coep"?: Network.CrossOriginEmbedderPolicyStatus; "csp"?: Array<Network.ContentSecurityPolicyStatus> };
  export const SecurityIsolationStatusSchema: S.ConstraintDecoder<unknown> = S.Struct({ "coop": S.optionalKey(S.suspend(() => Network.CrossOriginOpenerPolicyStatusSchema)), "coep": S.optionalKey(S.suspend(() => Network.CrossOriginEmbedderPolicyStatusSchema)), "csp": S.optionalKey(S.Array(S.suspend(() => Network.ContentSecurityPolicyStatusSchema))) });
  export function parseSecurityIsolationStatus(value: unknown): SecurityIsolationStatus { return decodeProtocol<SecurityIsolationStatus>("Network.SecurityIsolationStatus", SecurityIsolationStatusSchema, value); }
  export type ReportStatus = "Queued" | "Pending" | "MarkedForRemoval" | "Success";
  export const ReportStatusSchema: S.ConstraintDecoder<unknown> = S.Literals(["Queued","Pending","MarkedForRemoval","Success"]);
  export function parseReportStatus(value: unknown): ReportStatus { return decodeProtocol<ReportStatus>("Network.ReportStatus", ReportStatusSchema, value); }
  export type ReportId = string;
  export const ReportIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseReportId(value: unknown): ReportId { return decodeProtocol<ReportId>("Network.ReportId", ReportIdSchema, value); }
  export type ReportingApiReport = { "id": Network.ReportId; "initiatorUrl": string; "destination": string; "type": string; "timestamp": Network.TimeSinceEpoch; "depth": number; "completedAttempts": number; "body": Record<string, JSONValue>; "status": Network.ReportStatus };
  export const ReportingApiReportSchema: S.ConstraintDecoder<unknown> = S.Struct({ "id": S.suspend(() => Network.ReportIdSchema), "initiatorUrl": S.String, "destination": S.String, "type": S.String, "timestamp": S.suspend(() => Network.TimeSinceEpochSchema), "depth": S.Int, "completedAttempts": S.Int, "body": S.Record(S.String, S.MutableJson), "status": S.suspend(() => Network.ReportStatusSchema) });
  export function parseReportingApiReport(value: unknown): ReportingApiReport { return decodeProtocol<ReportingApiReport>("Network.ReportingApiReport", ReportingApiReportSchema, value); }
  export type ReportingApiEndpoint = { "url": string; "groupName": string };
  export const ReportingApiEndpointSchema: S.ConstraintDecoder<unknown> = S.Struct({ "url": S.String, "groupName": S.String });
  export function parseReportingApiEndpoint(value: unknown): ReportingApiEndpoint { return decodeProtocol<ReportingApiEndpoint>("Network.ReportingApiEndpoint", ReportingApiEndpointSchema, value); }
  export type DeviceBoundSessionKey = { "site": string; "id": string };
  export const DeviceBoundSessionKeySchema: S.ConstraintDecoder<unknown> = S.Struct({ "site": S.String, "id": S.String });
  export function parseDeviceBoundSessionKey(value: unknown): DeviceBoundSessionKey { return decodeProtocol<DeviceBoundSessionKey>("Network.DeviceBoundSessionKey", DeviceBoundSessionKeySchema, value); }
  export type DeviceBoundSessionWithUsage = { "sessionKey": Network.DeviceBoundSessionKey; "usage": "NotInScope" | "InScopeRefreshNotYetNeeded" | "InScopeRefreshNotAllowed" | "ProactiveRefreshNotPossible" | "ProactiveRefreshAttempted" | "Deferred" };
  export const DeviceBoundSessionWithUsageSchema: S.ConstraintDecoder<unknown> = S.Struct({ "sessionKey": S.suspend(() => Network.DeviceBoundSessionKeySchema), "usage": S.Literals(["NotInScope","InScopeRefreshNotYetNeeded","InScopeRefreshNotAllowed","ProactiveRefreshNotPossible","ProactiveRefreshAttempted","Deferred"]) });
  export function parseDeviceBoundSessionWithUsage(value: unknown): DeviceBoundSessionWithUsage { return decodeProtocol<DeviceBoundSessionWithUsage>("Network.DeviceBoundSessionWithUsage", DeviceBoundSessionWithUsageSchema, value); }
  export type DeviceBoundSessionCookieCraving = { "name": string; "domain": string; "path": string; "secure": boolean; "httpOnly": boolean; "sameSite"?: Network.CookieSameSite };
  export const DeviceBoundSessionCookieCravingSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "domain": S.String, "path": S.String, "secure": S.Boolean, "httpOnly": S.Boolean, "sameSite": S.optionalKey(S.suspend(() => Network.CookieSameSiteSchema)) });
  export function parseDeviceBoundSessionCookieCraving(value: unknown): DeviceBoundSessionCookieCraving { return decodeProtocol<DeviceBoundSessionCookieCraving>("Network.DeviceBoundSessionCookieCraving", DeviceBoundSessionCookieCravingSchema, value); }
  export type DeviceBoundSessionUrlRule = { "ruleType": "Exclude" | "Include"; "hostPattern": string; "pathPrefix": string };
  export const DeviceBoundSessionUrlRuleSchema: S.ConstraintDecoder<unknown> = S.Struct({ "ruleType": S.Literals(["Exclude","Include"]), "hostPattern": S.String, "pathPrefix": S.String });
  export function parseDeviceBoundSessionUrlRule(value: unknown): DeviceBoundSessionUrlRule { return decodeProtocol<DeviceBoundSessionUrlRule>("Network.DeviceBoundSessionUrlRule", DeviceBoundSessionUrlRuleSchema, value); }
  export type DeviceBoundSessionInclusionRules = { "origin": string; "includeSite": boolean; "urlRules": Array<Network.DeviceBoundSessionUrlRule> };
  export const DeviceBoundSessionInclusionRulesSchema: S.ConstraintDecoder<unknown> = S.Struct({ "origin": S.String, "includeSite": S.Boolean, "urlRules": S.Array(S.suspend(() => Network.DeviceBoundSessionUrlRuleSchema)) });
  export function parseDeviceBoundSessionInclusionRules(value: unknown): DeviceBoundSessionInclusionRules { return decodeProtocol<DeviceBoundSessionInclusionRules>("Network.DeviceBoundSessionInclusionRules", DeviceBoundSessionInclusionRulesSchema, value); }
  export type DeviceBoundSession = { "key": Network.DeviceBoundSessionKey; "refreshUrl": string; "inclusionRules": Network.DeviceBoundSessionInclusionRules; "cookieCravings": Array<Network.DeviceBoundSessionCookieCraving>; "expiryDate": Network.TimeSinceEpoch; "cachedChallenge"?: string; "allowedRefreshInitiators": Array<string> };
  export const DeviceBoundSessionSchema: S.ConstraintDecoder<unknown> = S.Struct({ "key": S.suspend(() => Network.DeviceBoundSessionKeySchema), "refreshUrl": S.String, "inclusionRules": S.suspend(() => Network.DeviceBoundSessionInclusionRulesSchema), "cookieCravings": S.Array(S.suspend(() => Network.DeviceBoundSessionCookieCravingSchema)), "expiryDate": S.suspend(() => Network.TimeSinceEpochSchema), "cachedChallenge": S.optionalKey(S.String), "allowedRefreshInitiators": S.Array(S.String) });
  export function parseDeviceBoundSession(value: unknown): DeviceBoundSession { return decodeProtocol<DeviceBoundSession>("Network.DeviceBoundSession", DeviceBoundSessionSchema, value); }
  export type DeviceBoundSessionEventId = string;
  export const DeviceBoundSessionEventIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseDeviceBoundSessionEventId(value: unknown): DeviceBoundSessionEventId { return decodeProtocol<DeviceBoundSessionEventId>("Network.DeviceBoundSessionEventId", DeviceBoundSessionEventIdSchema, value); }
  export type DeviceBoundSessionFetchResult = "Success" | "KeyError" | "SigningError" | "ServerRequestedTermination" | "InvalidSessionId" | "InvalidChallenge" | "TooManyChallenges" | "InvalidFetcherUrl" | "InvalidRefreshUrl" | "TransientHttpError" | "ScopeOriginSameSiteMismatch" | "RefreshUrlSameSiteMismatch" | "MismatchedSessionId" | "MissingScope" | "NoCredentials" | "SubdomainRegistrationWellKnownUnavailable" | "SubdomainRegistrationUnauthorized" | "SubdomainRegistrationWellKnownMalformed" | "SessionProviderWellKnownUnavailable" | "RelyingPartyWellKnownUnavailable" | "FederatedKeyThumbprintMismatch" | "InvalidFederatedSessionUrl" | "InvalidFederatedKey" | "TooManyRelyingOriginLabels" | "BoundCookieSetForbidden" | "NetError" | "ProxyError" | "EmptySessionConfig" | "InvalidCredentialsConfig" | "InvalidCredentialsType" | "InvalidCredentialsEmptyName" | "InvalidCredentialsCookie" | "PersistentHttpError" | "RegistrationAttemptedChallenge" | "InvalidScopeOrigin" | "ScopeOriginContainsPath" | "RefreshInitiatorNotString" | "RefreshInitiatorInvalidHostPattern" | "InvalidScopeSpecification" | "MissingScopeSpecificationType" | "EmptyScopeSpecificationDomain" | "EmptyScopeSpecificationPath" | "InvalidScopeSpecificationType" | "InvalidScopeIncludeSite" | "MissingScopeIncludeSite" | "FederatedNotAuthorizedByProvider" | "FederatedNotAuthorizedByRelyingParty" | "SessionProviderWellKnownMalformed" | "SessionProviderWellKnownHasProviderOrigin" | "RelyingPartyWellKnownMalformed" | "RelyingPartyWellKnownHasRelyingOrigins" | "InvalidFederatedSessionProviderSessionMissing" | "InvalidFederatedSessionWrongProviderOrigin" | "InvalidCredentialsCookieCreationTime" | "InvalidCredentialsCookieName" | "InvalidCredentialsCookieParsing" | "InvalidCredentialsCookieUnpermittedAttribute" | "InvalidCredentialsCookieInvalidDomain" | "InvalidCredentialsCookiePrefix" | "InvalidScopeRulePath" | "InvalidScopeRuleHostPattern" | "ScopeRuleOriginScopedHostPatternMismatch" | "ScopeRuleSiteScopedHostPatternMismatch" | "SigningQuotaExceeded" | "InvalidConfigJson" | "InvalidFederatedSessionProviderFailedToRestoreKey" | "FailedToUnwrapKey" | "SessionDeletedDuringRefresh";
  export const DeviceBoundSessionFetchResultSchema: S.ConstraintDecoder<unknown> = S.Literals(["Success","KeyError","SigningError","ServerRequestedTermination","InvalidSessionId","InvalidChallenge","TooManyChallenges","InvalidFetcherUrl","InvalidRefreshUrl","TransientHttpError","ScopeOriginSameSiteMismatch","RefreshUrlSameSiteMismatch","MismatchedSessionId","MissingScope","NoCredentials","SubdomainRegistrationWellKnownUnavailable","SubdomainRegistrationUnauthorized","SubdomainRegistrationWellKnownMalformed","SessionProviderWellKnownUnavailable","RelyingPartyWellKnownUnavailable","FederatedKeyThumbprintMismatch","InvalidFederatedSessionUrl","InvalidFederatedKey","TooManyRelyingOriginLabels","BoundCookieSetForbidden","NetError","ProxyError","EmptySessionConfig","InvalidCredentialsConfig","InvalidCredentialsType","InvalidCredentialsEmptyName","InvalidCredentialsCookie","PersistentHttpError","RegistrationAttemptedChallenge","InvalidScopeOrigin","ScopeOriginContainsPath","RefreshInitiatorNotString","RefreshInitiatorInvalidHostPattern","InvalidScopeSpecification","MissingScopeSpecificationType","EmptyScopeSpecificationDomain","EmptyScopeSpecificationPath","InvalidScopeSpecificationType","InvalidScopeIncludeSite","MissingScopeIncludeSite","FederatedNotAuthorizedByProvider","FederatedNotAuthorizedByRelyingParty","SessionProviderWellKnownMalformed","SessionProviderWellKnownHasProviderOrigin","RelyingPartyWellKnownMalformed","RelyingPartyWellKnownHasRelyingOrigins","InvalidFederatedSessionProviderSessionMissing","InvalidFederatedSessionWrongProviderOrigin","InvalidCredentialsCookieCreationTime","InvalidCredentialsCookieName","InvalidCredentialsCookieParsing","InvalidCredentialsCookieUnpermittedAttribute","InvalidCredentialsCookieInvalidDomain","InvalidCredentialsCookiePrefix","InvalidScopeRulePath","InvalidScopeRuleHostPattern","ScopeRuleOriginScopedHostPatternMismatch","ScopeRuleSiteScopedHostPatternMismatch","SigningQuotaExceeded","InvalidConfigJson","InvalidFederatedSessionProviderFailedToRestoreKey","FailedToUnwrapKey","SessionDeletedDuringRefresh"]);
  export function parseDeviceBoundSessionFetchResult(value: unknown): DeviceBoundSessionFetchResult { return decodeProtocol<DeviceBoundSessionFetchResult>("Network.DeviceBoundSessionFetchResult", DeviceBoundSessionFetchResultSchema, value); }
  export type CreationEventDetails = { "fetchResult": Network.DeviceBoundSessionFetchResult; "newSession"?: Network.DeviceBoundSession };
  export const CreationEventDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "fetchResult": S.suspend(() => Network.DeviceBoundSessionFetchResultSchema), "newSession": S.optionalKey(S.suspend(() => Network.DeviceBoundSessionSchema)) });
  export function parseCreationEventDetails(value: unknown): CreationEventDetails { return decodeProtocol<CreationEventDetails>("Network.CreationEventDetails", CreationEventDetailsSchema, value); }
  export type RefreshEventDetails = { "refreshResult": "Refreshed" | "InitializedService" | "Unreachable" | "ServerError" | "RefreshQuotaExceeded" | "FatalError" | "SigningQuotaExceeded"; "fetchResult"?: Network.DeviceBoundSessionFetchResult; "newSession"?: Network.DeviceBoundSession; "wasFullyProactiveRefresh": boolean };
  export const RefreshEventDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "refreshResult": S.Literals(["Refreshed","InitializedService","Unreachable","ServerError","RefreshQuotaExceeded","FatalError","SigningQuotaExceeded"]), "fetchResult": S.optionalKey(S.suspend(() => Network.DeviceBoundSessionFetchResultSchema)), "newSession": S.optionalKey(S.suspend(() => Network.DeviceBoundSessionSchema)), "wasFullyProactiveRefresh": S.Boolean });
  export function parseRefreshEventDetails(value: unknown): RefreshEventDetails { return decodeProtocol<RefreshEventDetails>("Network.RefreshEventDetails", RefreshEventDetailsSchema, value); }
  export type TerminationEventDetails = { "deletionReason": "Expired" | "FailedToRestoreKey" | "FailedToUnwrapKey" | "StoragePartitionCleared" | "ClearBrowsingData" | "ServerRequested" | "InvalidSessionParams" | "RefreshFatalError" };
  export const TerminationEventDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "deletionReason": S.Literals(["Expired","FailedToRestoreKey","FailedToUnwrapKey","StoragePartitionCleared","ClearBrowsingData","ServerRequested","InvalidSessionParams","RefreshFatalError"]) });
  export function parseTerminationEventDetails(value: unknown): TerminationEventDetails { return decodeProtocol<TerminationEventDetails>("Network.TerminationEventDetails", TerminationEventDetailsSchema, value); }
  export type ChallengeEventDetails = { "challengeResult": "Success" | "NoSessionId" | "NoSessionMatch" | "CantSetBoundCookie"; "challenge": string };
  export const ChallengeEventDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "challengeResult": S.Literals(["Success","NoSessionId","NoSessionMatch","CantSetBoundCookie"]), "challenge": S.String });
  export function parseChallengeEventDetails(value: unknown): ChallengeEventDetails { return decodeProtocol<ChallengeEventDetails>("Network.ChallengeEventDetails", ChallengeEventDetailsSchema, value); }
  export type LoadNetworkResourcePageResult = { "success": boolean; "netError"?: number; "netErrorName"?: string; "httpStatusCode"?: number; "stream"?: IO.StreamHandle; "headers"?: Network.Headers };
  export const LoadNetworkResourcePageResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "success": S.Boolean, "netError": S.optionalKey(S.Finite), "netErrorName": S.optionalKey(S.String), "httpStatusCode": S.optionalKey(S.Finite), "stream": S.optionalKey(S.suspend(() => IO.StreamHandleSchema)), "headers": S.optionalKey(S.suspend(() => Network.HeadersSchema)) });
  export function parseLoadNetworkResourcePageResult(value: unknown): LoadNetworkResourcePageResult { return decodeProtocol<LoadNetworkResourcePageResult>("Network.LoadNetworkResourcePageResult", LoadNetworkResourcePageResultSchema, value); }
  export type LoadNetworkResourceOptions = { "disableCache": boolean; "includeCredentials": boolean };
  export const LoadNetworkResourceOptionsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "disableCache": S.Boolean, "includeCredentials": S.Boolean });
  export function parseLoadNetworkResourceOptions(value: unknown): LoadNetworkResourceOptions { return decodeProtocol<LoadNetworkResourceOptions>("Network.LoadNetworkResourceOptions", LoadNetworkResourceOptionsSchema, value); }
  export type SetAcceptedEncodingsParams = { "encodings": Array<Network.ContentEncoding> };
  export type SetAcceptedEncodingsResult = {  };
  const SetAcceptedEncodingsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setAcceptedEncodings(params: SetAcceptedEncodingsParams): CdpCommand<SetAcceptedEncodingsResult> { return cdpCommand<SetAcceptedEncodingsResult>("Network.setAcceptedEncodings", params, SetAcceptedEncodingsResultSchema); }
  export type ClearAcceptedEncodingsOverrideParams = {  };
  export type ClearAcceptedEncodingsOverrideResult = {  };
  const ClearAcceptedEncodingsOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function clearAcceptedEncodingsOverride(params: ClearAcceptedEncodingsOverrideParams = {}): CdpCommand<ClearAcceptedEncodingsOverrideResult> { return cdpCommand<ClearAcceptedEncodingsOverrideResult>("Network.clearAcceptedEncodingsOverride", params, ClearAcceptedEncodingsOverrideResultSchema); }
  export type CanClearBrowserCacheParams = {  };
  export type CanClearBrowserCacheResult = { "result": boolean };
  const CanClearBrowserCacheResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "result": S.Boolean });
  export function canClearBrowserCache(params: CanClearBrowserCacheParams = {}): CdpCommand<CanClearBrowserCacheResult> { return cdpCommand<CanClearBrowserCacheResult>("Network.canClearBrowserCache", params, CanClearBrowserCacheResultSchema); }
  export type CanClearBrowserCookiesParams = {  };
  export type CanClearBrowserCookiesResult = { "result": boolean };
  const CanClearBrowserCookiesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "result": S.Boolean });
  export function canClearBrowserCookies(params: CanClearBrowserCookiesParams = {}): CdpCommand<CanClearBrowserCookiesResult> { return cdpCommand<CanClearBrowserCookiesResult>("Network.canClearBrowserCookies", params, CanClearBrowserCookiesResultSchema); }
  export type CanEmulateNetworkConditionsParams = {  };
  export type CanEmulateNetworkConditionsResult = { "result": boolean };
  const CanEmulateNetworkConditionsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "result": S.Boolean });
  export function canEmulateNetworkConditions(params: CanEmulateNetworkConditionsParams = {}): CdpCommand<CanEmulateNetworkConditionsResult> { return cdpCommand<CanEmulateNetworkConditionsResult>("Network.canEmulateNetworkConditions", params, CanEmulateNetworkConditionsResultSchema); }
  export type ClearBrowserCacheParams = {  };
  export type ClearBrowserCacheResult = {  };
  const ClearBrowserCacheResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function clearBrowserCache(params: ClearBrowserCacheParams = {}): CdpCommand<ClearBrowserCacheResult> { return cdpCommand<ClearBrowserCacheResult>("Network.clearBrowserCache", params, ClearBrowserCacheResultSchema); }
  export type ClearBrowserCookiesParams = {  };
  export type ClearBrowserCookiesResult = {  };
  const ClearBrowserCookiesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function clearBrowserCookies(params: ClearBrowserCookiesParams = {}): CdpCommand<ClearBrowserCookiesResult> { return cdpCommand<ClearBrowserCookiesResult>("Network.clearBrowserCookies", params, ClearBrowserCookiesResultSchema); }
  export type ContinueInterceptedRequestParams = { "interceptionId": Network.InterceptionId; "errorReason"?: Network.ErrorReason; "rawResponse"?: string; "url"?: string; "method"?: string; "postData"?: string; "headers"?: Network.Headers; "authChallengeResponse"?: Network.AuthChallengeResponse };
  export type ContinueInterceptedRequestResult = {  };
  const ContinueInterceptedRequestResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function continueInterceptedRequest(params: ContinueInterceptedRequestParams): CdpCommand<ContinueInterceptedRequestResult> { return cdpCommand<ContinueInterceptedRequestResult>("Network.continueInterceptedRequest", params, ContinueInterceptedRequestResultSchema); }
  export type DeleteCookiesParams = { "name": string; "url"?: string; "domain"?: string; "path"?: string; "partitionKey"?: Network.CookiePartitionKey };
  export type DeleteCookiesResult = {  };
  const DeleteCookiesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function deleteCookies(params: DeleteCookiesParams): CdpCommand<DeleteCookiesResult> { return cdpCommand<DeleteCookiesResult>("Network.deleteCookies", params, DeleteCookiesResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("Network.disable", params, DisableResultSchema); }
  export type EmulateNetworkConditionsParams = { "offline": boolean; "latency": number; "downloadThroughput": number; "uploadThroughput": number; "connectionType"?: Network.ConnectionType; "packetLoss"?: number; "packetQueueLength"?: number; "packetReordering"?: boolean };
  export type EmulateNetworkConditionsResult = {  };
  const EmulateNetworkConditionsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function emulateNetworkConditions(params: EmulateNetworkConditionsParams): CdpCommand<EmulateNetworkConditionsResult> { return cdpCommand<EmulateNetworkConditionsResult>("Network.emulateNetworkConditions", params, EmulateNetworkConditionsResultSchema); }
  export type EmulateNetworkConditionsByRuleParams = { "offline": boolean; "matchedNetworkConditions": Array<Network.NetworkConditions> };
  export type EmulateNetworkConditionsByRuleResult = { "ruleIds": Array<string> };
  const EmulateNetworkConditionsByRuleResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "ruleIds": S.Array(S.String) });
  export function emulateNetworkConditionsByRule(params: EmulateNetworkConditionsByRuleParams): CdpCommand<EmulateNetworkConditionsByRuleResult> { return cdpCommand<EmulateNetworkConditionsByRuleResult>("Network.emulateNetworkConditionsByRule", params, EmulateNetworkConditionsByRuleResultSchema); }
  export type OverrideNetworkStateParams = { "offline": boolean; "latency": number; "downloadThroughput": number; "uploadThroughput": number; "connectionType"?: Network.ConnectionType };
  export type OverrideNetworkStateResult = {  };
  const OverrideNetworkStateResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function overrideNetworkState(params: OverrideNetworkStateParams): CdpCommand<OverrideNetworkStateResult> { return cdpCommand<OverrideNetworkStateResult>("Network.overrideNetworkState", params, OverrideNetworkStateResultSchema); }
  export type EnableParams = { "maxTotalBufferSize"?: number; "maxResourceBufferSize"?: number; "maxPostDataSize"?: number; "reportDirectSocketTraffic"?: boolean; "enableDurableMessages"?: boolean };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("Network.enable", params, EnableResultSchema); }
  export type ConfigureDurableMessagesParams = { "maxTotalBufferSize"?: number; "maxResourceBufferSize"?: number };
  export type ConfigureDurableMessagesResult = {  };
  const ConfigureDurableMessagesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function configureDurableMessages(params: ConfigureDurableMessagesParams = {}): CdpCommand<ConfigureDurableMessagesResult> { return cdpCommand<ConfigureDurableMessagesResult>("Network.configureDurableMessages", params, ConfigureDurableMessagesResultSchema); }
  export type GetAllCookiesParams = {  };
  export type GetAllCookiesResult = { "cookies": Array<Network.Cookie> };
  const GetAllCookiesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "cookies": S.Array(S.suspend(() => Network.CookieSchema)) });
  export function getAllCookies(params: GetAllCookiesParams = {}): CdpCommand<GetAllCookiesResult> { return cdpCommand<GetAllCookiesResult>("Network.getAllCookies", params, GetAllCookiesResultSchema); }
  export type GetCertificateParams = { "origin": string };
  export type GetCertificateResult = { "tableNames": Array<string> };
  const GetCertificateResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "tableNames": S.Array(S.String) });
  export function getCertificate(params: GetCertificateParams): CdpCommand<GetCertificateResult> { return cdpCommand<GetCertificateResult>("Network.getCertificate", params, GetCertificateResultSchema); }
  export type GetCookiesParams = { "urls"?: Array<string> };
  export type GetCookiesResult = { "cookies": Array<Network.Cookie> };
  const GetCookiesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "cookies": S.Array(S.suspend(() => Network.CookieSchema)) });
  export function getCookies(params: GetCookiesParams = {}): CdpCommand<GetCookiesResult> { return cdpCommand<GetCookiesResult>("Network.getCookies", params, GetCookiesResultSchema); }
  export type GetResponseBodyParams = { "requestId": Network.RequestId };
  export type GetResponseBodyResult = { "body": string; "base64Encoded": boolean };
  const GetResponseBodyResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "body": S.String, "base64Encoded": S.Boolean });
  export function getResponseBody(params: GetResponseBodyParams): CdpCommand<GetResponseBodyResult> { return cdpCommand<GetResponseBodyResult>("Network.getResponseBody", params, GetResponseBodyResultSchema); }
  export type GetRequestPostDataParams = { "requestId": Network.RequestId };
  export type GetRequestPostDataResult = { "postData": string; "base64Encoded": boolean };
  const GetRequestPostDataResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "postData": S.String, "base64Encoded": S.Boolean });
  export function getRequestPostData(params: GetRequestPostDataParams): CdpCommand<GetRequestPostDataResult> { return cdpCommand<GetRequestPostDataResult>("Network.getRequestPostData", params, GetRequestPostDataResultSchema); }
  export type GetResponseBodyForInterceptionParams = { "interceptionId": Network.InterceptionId };
  export type GetResponseBodyForInterceptionResult = { "body": string; "base64Encoded": boolean };
  const GetResponseBodyForInterceptionResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "body": S.String, "base64Encoded": S.Boolean });
  export function getResponseBodyForInterception(params: GetResponseBodyForInterceptionParams): CdpCommand<GetResponseBodyForInterceptionResult> { return cdpCommand<GetResponseBodyForInterceptionResult>("Network.getResponseBodyForInterception", params, GetResponseBodyForInterceptionResultSchema); }
  export type TakeResponseBodyForInterceptionAsStreamParams = { "interceptionId": Network.InterceptionId };
  export type TakeResponseBodyForInterceptionAsStreamResult = { "stream": IO.StreamHandle };
  const TakeResponseBodyForInterceptionAsStreamResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "stream": S.suspend(() => IO.StreamHandleSchema) });
  export function takeResponseBodyForInterceptionAsStream(params: TakeResponseBodyForInterceptionAsStreamParams): CdpCommand<TakeResponseBodyForInterceptionAsStreamResult> { return cdpCommand<TakeResponseBodyForInterceptionAsStreamResult>("Network.takeResponseBodyForInterceptionAsStream", params, TakeResponseBodyForInterceptionAsStreamResultSchema); }
  export type ReplayXHRParams = { "requestId": Network.RequestId };
  export type ReplayXHRResult = {  };
  const ReplayXHRResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function replayXHR(params: ReplayXHRParams): CdpCommand<ReplayXHRResult> { return cdpCommand<ReplayXHRResult>("Network.replayXHR", params, ReplayXHRResultSchema); }
  export type SearchInResponseBodyParams = { "requestId": Network.RequestId; "query": string; "caseSensitive"?: boolean; "isRegex"?: boolean };
  export type SearchInResponseBodyResult = { "result": Array<Debugger.SearchMatch> };
  const SearchInResponseBodyResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "result": S.Array(S.suspend(() => Debugger.SearchMatchSchema)) });
  export function searchInResponseBody(params: SearchInResponseBodyParams): CdpCommand<SearchInResponseBodyResult> { return cdpCommand<SearchInResponseBodyResult>("Network.searchInResponseBody", params, SearchInResponseBodyResultSchema); }
  export type SetBlockedURLsParams = { "urlPatterns"?: Array<Network.BlockPattern>; "urls"?: Array<string> };
  export type SetBlockedURLsResult = {  };
  const SetBlockedURLsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setBlockedURLs(params: SetBlockedURLsParams = {}): CdpCommand<SetBlockedURLsResult> { return cdpCommand<SetBlockedURLsResult>("Network.setBlockedURLs", params, SetBlockedURLsResultSchema); }
  export type SetBypassServiceWorkerParams = { "bypass": boolean };
  export type SetBypassServiceWorkerResult = {  };
  const SetBypassServiceWorkerResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setBypassServiceWorker(params: SetBypassServiceWorkerParams): CdpCommand<SetBypassServiceWorkerResult> { return cdpCommand<SetBypassServiceWorkerResult>("Network.setBypassServiceWorker", params, SetBypassServiceWorkerResultSchema); }
  export type SetCacheDisabledParams = { "cacheDisabled": boolean };
  export type SetCacheDisabledResult = {  };
  const SetCacheDisabledResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setCacheDisabled(params: SetCacheDisabledParams): CdpCommand<SetCacheDisabledResult> { return cdpCommand<SetCacheDisabledResult>("Network.setCacheDisabled", params, SetCacheDisabledResultSchema); }
  export type SetCookieParams = { "name": string; "value": string; "url"?: string; "domain"?: string; "path"?: string; "secure"?: boolean; "httpOnly"?: boolean; "sameSite"?: Network.CookieSameSite; "expires"?: Network.TimeSinceEpoch; "priority"?: Network.CookiePriority; "sourceScheme"?: Network.CookieSourceScheme; "sourcePort"?: number; "partitionKey"?: Network.CookiePartitionKey };
  export type SetCookieResult = { "success": boolean };
  const SetCookieResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "success": S.Boolean });
  export function setCookie(params: SetCookieParams): CdpCommand<SetCookieResult> { return cdpCommand<SetCookieResult>("Network.setCookie", params, SetCookieResultSchema); }
  export type SetCookiesParams = { "cookies": Array<Network.CookieParam> };
  export type SetCookiesResult = {  };
  const SetCookiesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setCookies(params: SetCookiesParams): CdpCommand<SetCookiesResult> { return cdpCommand<SetCookiesResult>("Network.setCookies", params, SetCookiesResultSchema); }
  export type SetExtraHTTPHeadersParams = { "headers": Network.Headers };
  export type SetExtraHTTPHeadersResult = {  };
  const SetExtraHTTPHeadersResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setExtraHTTPHeaders(params: SetExtraHTTPHeadersParams): CdpCommand<SetExtraHTTPHeadersResult> { return cdpCommand<SetExtraHTTPHeadersResult>("Network.setExtraHTTPHeaders", params, SetExtraHTTPHeadersResultSchema); }
  export type SetAttachDebugStackParams = { "enabled": boolean };
  export type SetAttachDebugStackResult = {  };
  const SetAttachDebugStackResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setAttachDebugStack(params: SetAttachDebugStackParams): CdpCommand<SetAttachDebugStackResult> { return cdpCommand<SetAttachDebugStackResult>("Network.setAttachDebugStack", params, SetAttachDebugStackResultSchema); }
  export type SetRequestInterceptionParams = { "patterns": Array<Network.RequestPattern> };
  export type SetRequestInterceptionResult = {  };
  const SetRequestInterceptionResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setRequestInterception(params: SetRequestInterceptionParams): CdpCommand<SetRequestInterceptionResult> { return cdpCommand<SetRequestInterceptionResult>("Network.setRequestInterception", params, SetRequestInterceptionResultSchema); }
  export type SetUserAgentOverrideParams = { "userAgent": string; "acceptLanguage"?: string; "platform"?: string; "userAgentMetadata"?: Emulation.UserAgentMetadata };
  export type SetUserAgentOverrideResult = {  };
  const SetUserAgentOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setUserAgentOverride(params: SetUserAgentOverrideParams): CdpCommand<SetUserAgentOverrideResult> { return cdpCommand<SetUserAgentOverrideResult>("Network.setUserAgentOverride", params, SetUserAgentOverrideResultSchema); }
  export type StreamResourceContentParams = { "requestId": Network.RequestId };
  export type StreamResourceContentResult = { "bufferedData": string };
  const StreamResourceContentResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "bufferedData": S.String });
  export function streamResourceContent(params: StreamResourceContentParams): CdpCommand<StreamResourceContentResult> { return cdpCommand<StreamResourceContentResult>("Network.streamResourceContent", params, StreamResourceContentResultSchema); }
  export type GetSecurityIsolationStatusParams = { "frameId"?: Page.FrameId };
  export type GetSecurityIsolationStatusResult = { "status": Network.SecurityIsolationStatus };
  const GetSecurityIsolationStatusResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "status": S.suspend(() => Network.SecurityIsolationStatusSchema) });
  export function getSecurityIsolationStatus(params: GetSecurityIsolationStatusParams = {}): CdpCommand<GetSecurityIsolationStatusResult> { return cdpCommand<GetSecurityIsolationStatusResult>("Network.getSecurityIsolationStatus", params, GetSecurityIsolationStatusResultSchema); }
  export type EnableReportingApiParams = { "enable": boolean };
  export type EnableReportingApiResult = {  };
  const EnableReportingApiResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enableReportingApi(params: EnableReportingApiParams): CdpCommand<EnableReportingApiResult> { return cdpCommand<EnableReportingApiResult>("Network.enableReportingApi", params, EnableReportingApiResultSchema); }
  export type EnableDeviceBoundSessionsParams = { "enable": boolean };
  export type EnableDeviceBoundSessionsResult = {  };
  const EnableDeviceBoundSessionsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enableDeviceBoundSessions(params: EnableDeviceBoundSessionsParams): CdpCommand<EnableDeviceBoundSessionsResult> { return cdpCommand<EnableDeviceBoundSessionsResult>("Network.enableDeviceBoundSessions", params, EnableDeviceBoundSessionsResultSchema); }
  export type FetchSchemefulSiteParams = { "origin": string };
  export type FetchSchemefulSiteResult = { "schemefulSite": string };
  const FetchSchemefulSiteResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "schemefulSite": S.String });
  export function fetchSchemefulSite(params: FetchSchemefulSiteParams): CdpCommand<FetchSchemefulSiteResult> { return cdpCommand<FetchSchemefulSiteResult>("Network.fetchSchemefulSite", params, FetchSchemefulSiteResultSchema); }
  export type LoadNetworkResourceParams = { "frameId"?: Page.FrameId; "url": string; "options": Network.LoadNetworkResourceOptions };
  export type LoadNetworkResourceResult = { "resource": Network.LoadNetworkResourcePageResult };
  const LoadNetworkResourceResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "resource": S.suspend(() => Network.LoadNetworkResourcePageResultSchema) });
  export function loadNetworkResource(params: LoadNetworkResourceParams): CdpCommand<LoadNetworkResourceResult> { return cdpCommand<LoadNetworkResourceResult>("Network.loadNetworkResource", params, LoadNetworkResourceResultSchema); }
  export type SetCookieControlsParams = { "enableThirdPartyCookieRestriction": boolean; "disableThirdPartyCookieMetadata": boolean; "disableThirdPartyCookieHeuristics": boolean };
  export type SetCookieControlsResult = {  };
  const SetCookieControlsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setCookieControls(params: SetCookieControlsParams): CdpCommand<SetCookieControlsResult> { return cdpCommand<SetCookieControlsResult>("Network.setCookieControls", params, SetCookieControlsResultSchema); }
  export const events = {
    dataReceived: cdpEvent<{ "requestId": Network.RequestId; "timestamp": Network.MonotonicTime; "dataLength": number; "encodedDataLength": number; "data"?: string }>("Network.dataReceived", S.Struct({ "requestId": S.suspend(() => Network.RequestIdSchema), "timestamp": S.suspend(() => Network.MonotonicTimeSchema), "dataLength": S.Int, "encodedDataLength": S.Int, "data": S.optionalKey(S.String) })),
    eventSourceMessageReceived: cdpEvent<{ "requestId": Network.RequestId; "timestamp": Network.MonotonicTime; "eventName": string; "eventId": string; "data": string }>("Network.eventSourceMessageReceived", S.Struct({ "requestId": S.suspend(() => Network.RequestIdSchema), "timestamp": S.suspend(() => Network.MonotonicTimeSchema), "eventName": S.String, "eventId": S.String, "data": S.String })),
    loadingFailed: cdpEvent<{ "requestId": Network.RequestId; "timestamp": Network.MonotonicTime; "type": Network.ResourceType; "errorText": string; "canceled"?: boolean; "blockedReason"?: Network.BlockedReason; "corsErrorStatus"?: Network.CorsErrorStatus }>("Network.loadingFailed", S.Struct({ "requestId": S.suspend(() => Network.RequestIdSchema), "timestamp": S.suspend(() => Network.MonotonicTimeSchema), "type": S.suspend(() => Network.ResourceTypeSchema), "errorText": S.String, "canceled": S.optionalKey(S.Boolean), "blockedReason": S.optionalKey(S.suspend(() => Network.BlockedReasonSchema)), "corsErrorStatus": S.optionalKey(S.suspend(() => Network.CorsErrorStatusSchema)) })),
    loadingFinished: cdpEvent<{ "requestId": Network.RequestId; "timestamp": Network.MonotonicTime; "encodedDataLength": number }>("Network.loadingFinished", S.Struct({ "requestId": S.suspend(() => Network.RequestIdSchema), "timestamp": S.suspend(() => Network.MonotonicTimeSchema), "encodedDataLength": S.Finite })),
    requestIntercepted: cdpEvent<{ "interceptionId": Network.InterceptionId; "request": Network.Request; "frameId": Page.FrameId; "resourceType": Network.ResourceType; "isNavigationRequest": boolean; "isDownload"?: boolean; "redirectUrl"?: string; "authChallenge"?: Network.AuthChallenge; "responseErrorReason"?: Network.ErrorReason; "responseStatusCode"?: number; "responseHeaders"?: Network.Headers; "requestId"?: Network.RequestId }>("Network.requestIntercepted", S.Struct({ "interceptionId": S.suspend(() => Network.InterceptionIdSchema), "request": S.suspend(() => Network.RequestSchema), "frameId": S.suspend(() => Page.FrameIdSchema), "resourceType": S.suspend(() => Network.ResourceTypeSchema), "isNavigationRequest": S.Boolean, "isDownload": S.optionalKey(S.Boolean), "redirectUrl": S.optionalKey(S.String), "authChallenge": S.optionalKey(S.suspend(() => Network.AuthChallengeSchema)), "responseErrorReason": S.optionalKey(S.suspend(() => Network.ErrorReasonSchema)), "responseStatusCode": S.optionalKey(S.Int), "responseHeaders": S.optionalKey(S.suspend(() => Network.HeadersSchema)), "requestId": S.optionalKey(S.suspend(() => Network.RequestIdSchema)) })),
    requestServedFromCache: cdpEvent<{ "requestId": Network.RequestId }>("Network.requestServedFromCache", S.Struct({ "requestId": S.suspend(() => Network.RequestIdSchema) })),
    requestWillBeSent: cdpEvent<{ "requestId": Network.RequestId; "loaderId": Network.LoaderId; "documentURL": string; "request": Network.Request; "timestamp": Network.MonotonicTime; "wallTime": Network.TimeSinceEpoch; "initiator": Network.Initiator; "redirectHasExtraInfo": boolean; "redirectResponse"?: Network.Response; "type"?: Network.ResourceType; "frameId"?: Page.FrameId; "hasUserGesture"?: boolean; "renderBlockingBehavior"?: Network.RenderBlockingBehavior }>("Network.requestWillBeSent", S.Struct({ "requestId": S.suspend(() => Network.RequestIdSchema), "loaderId": S.suspend(() => Network.LoaderIdSchema), "documentURL": S.String, "request": S.suspend(() => Network.RequestSchema), "timestamp": S.suspend(() => Network.MonotonicTimeSchema), "wallTime": S.suspend(() => Network.TimeSinceEpochSchema), "initiator": S.suspend(() => Network.InitiatorSchema), "redirectHasExtraInfo": S.Boolean, "redirectResponse": S.optionalKey(S.suspend(() => Network.ResponseSchema)), "type": S.optionalKey(S.suspend(() => Network.ResourceTypeSchema)), "frameId": S.optionalKey(S.suspend(() => Page.FrameIdSchema)), "hasUserGesture": S.optionalKey(S.Boolean), "renderBlockingBehavior": S.optionalKey(S.suspend(() => Network.RenderBlockingBehaviorSchema)) })),
    resourceChangedPriority: cdpEvent<{ "requestId": Network.RequestId; "newPriority": Network.ResourcePriority; "timestamp": Network.MonotonicTime }>("Network.resourceChangedPriority", S.Struct({ "requestId": S.suspend(() => Network.RequestIdSchema), "newPriority": S.suspend(() => Network.ResourcePrioritySchema), "timestamp": S.suspend(() => Network.MonotonicTimeSchema) })),
    signedExchangeReceived: cdpEvent<{ "requestId": Network.RequestId; "info": Network.SignedExchangeInfo }>("Network.signedExchangeReceived", S.Struct({ "requestId": S.suspend(() => Network.RequestIdSchema), "info": S.suspend(() => Network.SignedExchangeInfoSchema) })),
    responseReceived: cdpEvent<{ "requestId": Network.RequestId; "loaderId": Network.LoaderId; "timestamp": Network.MonotonicTime; "type": Network.ResourceType; "response": Network.Response; "hasExtraInfo": boolean; "frameId"?: Page.FrameId }>("Network.responseReceived", S.Struct({ "requestId": S.suspend(() => Network.RequestIdSchema), "loaderId": S.suspend(() => Network.LoaderIdSchema), "timestamp": S.suspend(() => Network.MonotonicTimeSchema), "type": S.suspend(() => Network.ResourceTypeSchema), "response": S.suspend(() => Network.ResponseSchema), "hasExtraInfo": S.Boolean, "frameId": S.optionalKey(S.suspend(() => Page.FrameIdSchema)) })),
    webSocketClosed: cdpEvent<{ "requestId": Network.RequestId; "timestamp": Network.MonotonicTime }>("Network.webSocketClosed", S.Struct({ "requestId": S.suspend(() => Network.RequestIdSchema), "timestamp": S.suspend(() => Network.MonotonicTimeSchema) })),
    webSocketCreated: cdpEvent<{ "requestId": Network.RequestId; "url": string; "initiator"?: Network.Initiator }>("Network.webSocketCreated", S.Struct({ "requestId": S.suspend(() => Network.RequestIdSchema), "url": S.String, "initiator": S.optionalKey(S.suspend(() => Network.InitiatorSchema)) })),
    webSocketFrameError: cdpEvent<{ "requestId": Network.RequestId; "timestamp": Network.MonotonicTime; "errorMessage": string }>("Network.webSocketFrameError", S.Struct({ "requestId": S.suspend(() => Network.RequestIdSchema), "timestamp": S.suspend(() => Network.MonotonicTimeSchema), "errorMessage": S.String })),
    webSocketFrameReceived: cdpEvent<{ "requestId": Network.RequestId; "timestamp": Network.MonotonicTime; "response": Network.WebSocketFrame }>("Network.webSocketFrameReceived", S.Struct({ "requestId": S.suspend(() => Network.RequestIdSchema), "timestamp": S.suspend(() => Network.MonotonicTimeSchema), "response": S.suspend(() => Network.WebSocketFrameSchema) })),
    webSocketFrameSent: cdpEvent<{ "requestId": Network.RequestId; "timestamp": Network.MonotonicTime; "response": Network.WebSocketFrame }>("Network.webSocketFrameSent", S.Struct({ "requestId": S.suspend(() => Network.RequestIdSchema), "timestamp": S.suspend(() => Network.MonotonicTimeSchema), "response": S.suspend(() => Network.WebSocketFrameSchema) })),
    webSocketHandshakeResponseReceived: cdpEvent<{ "requestId": Network.RequestId; "timestamp": Network.MonotonicTime; "response": Network.WebSocketResponse }>("Network.webSocketHandshakeResponseReceived", S.Struct({ "requestId": S.suspend(() => Network.RequestIdSchema), "timestamp": S.suspend(() => Network.MonotonicTimeSchema), "response": S.suspend(() => Network.WebSocketResponseSchema) })),
    webSocketWillSendHandshakeRequest: cdpEvent<{ "requestId": Network.RequestId; "timestamp": Network.MonotonicTime; "wallTime": Network.TimeSinceEpoch; "request": Network.WebSocketRequest }>("Network.webSocketWillSendHandshakeRequest", S.Struct({ "requestId": S.suspend(() => Network.RequestIdSchema), "timestamp": S.suspend(() => Network.MonotonicTimeSchema), "wallTime": S.suspend(() => Network.TimeSinceEpochSchema), "request": S.suspend(() => Network.WebSocketRequestSchema) })),
    webTransportCreated: cdpEvent<{ "transportId": Network.RequestId; "url": string; "timestamp": Network.MonotonicTime; "initiator"?: Network.Initiator }>("Network.webTransportCreated", S.Struct({ "transportId": S.suspend(() => Network.RequestIdSchema), "url": S.String, "timestamp": S.suspend(() => Network.MonotonicTimeSchema), "initiator": S.optionalKey(S.suspend(() => Network.InitiatorSchema)) })),
    webTransportConnectionEstablished: cdpEvent<{ "transportId": Network.RequestId; "timestamp": Network.MonotonicTime }>("Network.webTransportConnectionEstablished", S.Struct({ "transportId": S.suspend(() => Network.RequestIdSchema), "timestamp": S.suspend(() => Network.MonotonicTimeSchema) })),
    webTransportClosed: cdpEvent<{ "transportId": Network.RequestId; "timestamp": Network.MonotonicTime }>("Network.webTransportClosed", S.Struct({ "transportId": S.suspend(() => Network.RequestIdSchema), "timestamp": S.suspend(() => Network.MonotonicTimeSchema) })),
    directTCPSocketCreated: cdpEvent<{ "identifier": Network.RequestId; "remoteAddr": string; "remotePort": number; "options": Network.DirectTCPSocketOptions; "timestamp": Network.MonotonicTime; "initiator"?: Network.Initiator }>("Network.directTCPSocketCreated", S.Struct({ "identifier": S.suspend(() => Network.RequestIdSchema), "remoteAddr": S.String, "remotePort": S.Int, "options": S.suspend(() => Network.DirectTCPSocketOptionsSchema), "timestamp": S.suspend(() => Network.MonotonicTimeSchema), "initiator": S.optionalKey(S.suspend(() => Network.InitiatorSchema)) })),
    directTCPSocketOpened: cdpEvent<{ "identifier": Network.RequestId; "remoteAddr": string; "remotePort": number; "timestamp": Network.MonotonicTime; "localAddr"?: string; "localPort"?: number }>("Network.directTCPSocketOpened", S.Struct({ "identifier": S.suspend(() => Network.RequestIdSchema), "remoteAddr": S.String, "remotePort": S.Int, "timestamp": S.suspend(() => Network.MonotonicTimeSchema), "localAddr": S.optionalKey(S.String), "localPort": S.optionalKey(S.Int) })),
    directTCPSocketAborted: cdpEvent<{ "identifier": Network.RequestId; "errorMessage": string; "timestamp": Network.MonotonicTime }>("Network.directTCPSocketAborted", S.Struct({ "identifier": S.suspend(() => Network.RequestIdSchema), "errorMessage": S.String, "timestamp": S.suspend(() => Network.MonotonicTimeSchema) })),
    directTCPSocketClosed: cdpEvent<{ "identifier": Network.RequestId; "timestamp": Network.MonotonicTime }>("Network.directTCPSocketClosed", S.Struct({ "identifier": S.suspend(() => Network.RequestIdSchema), "timestamp": S.suspend(() => Network.MonotonicTimeSchema) })),
    directTCPSocketChunkSent: cdpEvent<{ "identifier": Network.RequestId; "data": string; "timestamp": Network.MonotonicTime }>("Network.directTCPSocketChunkSent", S.Struct({ "identifier": S.suspend(() => Network.RequestIdSchema), "data": S.String, "timestamp": S.suspend(() => Network.MonotonicTimeSchema) })),
    directTCPSocketChunkReceived: cdpEvent<{ "identifier": Network.RequestId; "data": string; "timestamp": Network.MonotonicTime }>("Network.directTCPSocketChunkReceived", S.Struct({ "identifier": S.suspend(() => Network.RequestIdSchema), "data": S.String, "timestamp": S.suspend(() => Network.MonotonicTimeSchema) })),
    directUDPSocketJoinedMulticastGroup: cdpEvent<{ "identifier": Network.RequestId; "IPAddress": string }>("Network.directUDPSocketJoinedMulticastGroup", S.Struct({ "identifier": S.suspend(() => Network.RequestIdSchema), "IPAddress": S.String })),
    directUDPSocketLeftMulticastGroup: cdpEvent<{ "identifier": Network.RequestId; "IPAddress": string }>("Network.directUDPSocketLeftMulticastGroup", S.Struct({ "identifier": S.suspend(() => Network.RequestIdSchema), "IPAddress": S.String })),
    directUDPSocketCreated: cdpEvent<{ "identifier": Network.RequestId; "options": Network.DirectUDPSocketOptions; "timestamp": Network.MonotonicTime; "initiator"?: Network.Initiator }>("Network.directUDPSocketCreated", S.Struct({ "identifier": S.suspend(() => Network.RequestIdSchema), "options": S.suspend(() => Network.DirectUDPSocketOptionsSchema), "timestamp": S.suspend(() => Network.MonotonicTimeSchema), "initiator": S.optionalKey(S.suspend(() => Network.InitiatorSchema)) })),
    directUDPSocketOpened: cdpEvent<{ "identifier": Network.RequestId; "localAddr": string; "localPort": number; "timestamp": Network.MonotonicTime; "remoteAddr"?: string; "remotePort"?: number }>("Network.directUDPSocketOpened", S.Struct({ "identifier": S.suspend(() => Network.RequestIdSchema), "localAddr": S.String, "localPort": S.Int, "timestamp": S.suspend(() => Network.MonotonicTimeSchema), "remoteAddr": S.optionalKey(S.String), "remotePort": S.optionalKey(S.Int) })),
    directUDPSocketAborted: cdpEvent<{ "identifier": Network.RequestId; "errorMessage": string; "timestamp": Network.MonotonicTime }>("Network.directUDPSocketAborted", S.Struct({ "identifier": S.suspend(() => Network.RequestIdSchema), "errorMessage": S.String, "timestamp": S.suspend(() => Network.MonotonicTimeSchema) })),
    directUDPSocketClosed: cdpEvent<{ "identifier": Network.RequestId; "timestamp": Network.MonotonicTime }>("Network.directUDPSocketClosed", S.Struct({ "identifier": S.suspend(() => Network.RequestIdSchema), "timestamp": S.suspend(() => Network.MonotonicTimeSchema) })),
    directUDPSocketChunkSent: cdpEvent<{ "identifier": Network.RequestId; "message": Network.DirectUDPMessage; "timestamp": Network.MonotonicTime }>("Network.directUDPSocketChunkSent", S.Struct({ "identifier": S.suspend(() => Network.RequestIdSchema), "message": S.suspend(() => Network.DirectUDPMessageSchema), "timestamp": S.suspend(() => Network.MonotonicTimeSchema) })),
    directUDPSocketChunkReceived: cdpEvent<{ "identifier": Network.RequestId; "message": Network.DirectUDPMessage; "timestamp": Network.MonotonicTime }>("Network.directUDPSocketChunkReceived", S.Struct({ "identifier": S.suspend(() => Network.RequestIdSchema), "message": S.suspend(() => Network.DirectUDPMessageSchema), "timestamp": S.suspend(() => Network.MonotonicTimeSchema) })),
    requestWillBeSentExtraInfo: cdpEvent<{ "requestId": Network.RequestId; "associatedCookies": Array<Network.AssociatedCookie>; "headers": Network.Headers; "connectTiming": Network.ConnectTiming; "deviceBoundSessionUsages"?: Array<Network.DeviceBoundSessionWithUsage>; "clientSecurityState"?: Network.ClientSecurityState; "siteHasCookieInOtherPartition"?: boolean; "appliedNetworkConditionsId"?: string }>("Network.requestWillBeSentExtraInfo", S.Struct({ "requestId": S.suspend(() => Network.RequestIdSchema), "associatedCookies": S.Array(S.suspend(() => Network.AssociatedCookieSchema)), "headers": S.suspend(() => Network.HeadersSchema), "connectTiming": S.suspend(() => Network.ConnectTimingSchema), "deviceBoundSessionUsages": S.optionalKey(S.Array(S.suspend(() => Network.DeviceBoundSessionWithUsageSchema))), "clientSecurityState": S.optionalKey(S.suspend(() => Network.ClientSecurityStateSchema)), "siteHasCookieInOtherPartition": S.optionalKey(S.Boolean), "appliedNetworkConditionsId": S.optionalKey(S.String) })),
    responseReceivedExtraInfo: cdpEvent<{ "requestId": Network.RequestId; "blockedCookies": Array<Network.BlockedSetCookieWithReason>; "headers": Network.Headers; "resourceIPAddressSpace": Network.IPAddressSpace; "statusCode": number; "headersText"?: string; "cookiePartitionKey"?: Network.CookiePartitionKey; "cookiePartitionKeyOpaque"?: boolean; "exemptedCookies"?: Array<Network.ExemptedSetCookieWithReason> }>("Network.responseReceivedExtraInfo", S.Struct({ "requestId": S.suspend(() => Network.RequestIdSchema), "blockedCookies": S.Array(S.suspend(() => Network.BlockedSetCookieWithReasonSchema)), "headers": S.suspend(() => Network.HeadersSchema), "resourceIPAddressSpace": S.suspend(() => Network.IPAddressSpaceSchema), "statusCode": S.Int, "headersText": S.optionalKey(S.String), "cookiePartitionKey": S.optionalKey(S.suspend(() => Network.CookiePartitionKeySchema)), "cookiePartitionKeyOpaque": S.optionalKey(S.Boolean), "exemptedCookies": S.optionalKey(S.Array(S.suspend(() => Network.ExemptedSetCookieWithReasonSchema))) })),
    responseReceivedEarlyHints: cdpEvent<{ "requestId": Network.RequestId; "headers": Network.Headers }>("Network.responseReceivedEarlyHints", S.Struct({ "requestId": S.suspend(() => Network.RequestIdSchema), "headers": S.suspend(() => Network.HeadersSchema) })),
    trustTokenOperationDone: cdpEvent<{ "status": "Ok" | "InvalidArgument" | "MissingIssuerKeys" | "FailedPrecondition" | "ResourceExhausted" | "AlreadyExists" | "ResourceLimited" | "Unauthorized" | "BadResponse" | "InternalError" | "UnknownError" | "FulfilledLocally" | "SiteIssuerLimit"; "type": Network.TrustTokenOperationType; "requestId": Network.RequestId; "topLevelOrigin"?: string; "issuerOrigin"?: string; "issuedTokenCount"?: number }>("Network.trustTokenOperationDone", S.Struct({ "status": S.Literals(["Ok","InvalidArgument","MissingIssuerKeys","FailedPrecondition","ResourceExhausted","AlreadyExists","ResourceLimited","Unauthorized","BadResponse","InternalError","UnknownError","FulfilledLocally","SiteIssuerLimit"]), "type": S.suspend(() => Network.TrustTokenOperationTypeSchema), "requestId": S.suspend(() => Network.RequestIdSchema), "topLevelOrigin": S.optionalKey(S.String), "issuerOrigin": S.optionalKey(S.String), "issuedTokenCount": S.optionalKey(S.Int) })),
    policyUpdated: cdpEvent<{  }>("Network.policyUpdated", S.Struct({  })),
    reportingApiReportAdded: cdpEvent<{ "report": Network.ReportingApiReport }>("Network.reportingApiReportAdded", S.Struct({ "report": S.suspend(() => Network.ReportingApiReportSchema) })),
    reportingApiReportUpdated: cdpEvent<{ "report": Network.ReportingApiReport }>("Network.reportingApiReportUpdated", S.Struct({ "report": S.suspend(() => Network.ReportingApiReportSchema) })),
    reportingApiEndpointsChangedForOrigin: cdpEvent<{ "origin": string; "endpoints": Array<Network.ReportingApiEndpoint> }>("Network.reportingApiEndpointsChangedForOrigin", S.Struct({ "origin": S.String, "endpoints": S.Array(S.suspend(() => Network.ReportingApiEndpointSchema)) })),
    deviceBoundSessionsAdded: cdpEvent<{ "sessions": Array<Network.DeviceBoundSession> }>("Network.deviceBoundSessionsAdded", S.Struct({ "sessions": S.Array(S.suspend(() => Network.DeviceBoundSessionSchema)) })),
    deviceBoundSessionEventOccurred: cdpEvent<{ "eventId": Network.DeviceBoundSessionEventId; "site": string; "succeeded": boolean; "sessionId"?: string; "creationEventDetails"?: Network.CreationEventDetails; "refreshEventDetails"?: Network.RefreshEventDetails; "terminationEventDetails"?: Network.TerminationEventDetails; "challengeEventDetails"?: Network.ChallengeEventDetails }>("Network.deviceBoundSessionEventOccurred", S.Struct({ "eventId": S.suspend(() => Network.DeviceBoundSessionEventIdSchema), "site": S.String, "succeeded": S.Boolean, "sessionId": S.optionalKey(S.String), "creationEventDetails": S.optionalKey(S.suspend(() => Network.CreationEventDetailsSchema)), "refreshEventDetails": S.optionalKey(S.suspend(() => Network.RefreshEventDetailsSchema)), "terminationEventDetails": S.optionalKey(S.suspend(() => Network.TerminationEventDetailsSchema)), "challengeEventDetails": S.optionalKey(S.suspend(() => Network.ChallengeEventDetailsSchema)) })),
  };
}
export namespace Overlay {
  export type SourceOrderConfig = { "parentOutlineColor": DOM.RGBA; "childOutlineColor": DOM.RGBA };
  export const SourceOrderConfigSchema: S.ConstraintDecoder<unknown> = S.Struct({ "parentOutlineColor": S.suspend(() => DOM.RGBASchema), "childOutlineColor": S.suspend(() => DOM.RGBASchema) });
  export function parseSourceOrderConfig(value: unknown): SourceOrderConfig { return decodeProtocol<SourceOrderConfig>("Overlay.SourceOrderConfig", SourceOrderConfigSchema, value); }
  export type GridHighlightConfig = { "showGridExtensionLines"?: boolean; "showPositiveLineNumbers"?: boolean; "showNegativeLineNumbers"?: boolean; "showAreaNames"?: boolean; "showLineNames"?: boolean; "showTrackSizes"?: boolean; "gridBorderColor"?: DOM.RGBA; "cellBorderColor"?: DOM.RGBA; "rowLineColor"?: DOM.RGBA; "columnLineColor"?: DOM.RGBA; "gridBorderDash"?: boolean; "cellBorderDash"?: boolean; "rowLineDash"?: boolean; "columnLineDash"?: boolean; "rowGapColor"?: DOM.RGBA; "rowHatchColor"?: DOM.RGBA; "columnGapColor"?: DOM.RGBA; "columnHatchColor"?: DOM.RGBA; "areaBorderColor"?: DOM.RGBA; "gridBackgroundColor"?: DOM.RGBA };
  export const GridHighlightConfigSchema: S.ConstraintDecoder<unknown> = S.Struct({ "showGridExtensionLines": S.optionalKey(S.Boolean), "showPositiveLineNumbers": S.optionalKey(S.Boolean), "showNegativeLineNumbers": S.optionalKey(S.Boolean), "showAreaNames": S.optionalKey(S.Boolean), "showLineNames": S.optionalKey(S.Boolean), "showTrackSizes": S.optionalKey(S.Boolean), "gridBorderColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)), "cellBorderColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)), "rowLineColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)), "columnLineColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)), "gridBorderDash": S.optionalKey(S.Boolean), "cellBorderDash": S.optionalKey(S.Boolean), "rowLineDash": S.optionalKey(S.Boolean), "columnLineDash": S.optionalKey(S.Boolean), "rowGapColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)), "rowHatchColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)), "columnGapColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)), "columnHatchColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)), "areaBorderColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)), "gridBackgroundColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)) });
  export function parseGridHighlightConfig(value: unknown): GridHighlightConfig { return decodeProtocol<GridHighlightConfig>("Overlay.GridHighlightConfig", GridHighlightConfigSchema, value); }
  export type FlexContainerHighlightConfig = { "containerBorder"?: Overlay.LineStyle; "lineSeparator"?: Overlay.LineStyle; "itemSeparator"?: Overlay.LineStyle; "mainDistributedSpace"?: Overlay.BoxStyle; "crossDistributedSpace"?: Overlay.BoxStyle; "rowGapSpace"?: Overlay.BoxStyle; "columnGapSpace"?: Overlay.BoxStyle; "crossAlignment"?: Overlay.LineStyle };
  export const FlexContainerHighlightConfigSchema: S.ConstraintDecoder<unknown> = S.Struct({ "containerBorder": S.optionalKey(S.suspend(() => Overlay.LineStyleSchema)), "lineSeparator": S.optionalKey(S.suspend(() => Overlay.LineStyleSchema)), "itemSeparator": S.optionalKey(S.suspend(() => Overlay.LineStyleSchema)), "mainDistributedSpace": S.optionalKey(S.suspend(() => Overlay.BoxStyleSchema)), "crossDistributedSpace": S.optionalKey(S.suspend(() => Overlay.BoxStyleSchema)), "rowGapSpace": S.optionalKey(S.suspend(() => Overlay.BoxStyleSchema)), "columnGapSpace": S.optionalKey(S.suspend(() => Overlay.BoxStyleSchema)), "crossAlignment": S.optionalKey(S.suspend(() => Overlay.LineStyleSchema)) });
  export function parseFlexContainerHighlightConfig(value: unknown): FlexContainerHighlightConfig { return decodeProtocol<FlexContainerHighlightConfig>("Overlay.FlexContainerHighlightConfig", FlexContainerHighlightConfigSchema, value); }
  export type FlexItemHighlightConfig = { "baseSizeBox"?: Overlay.BoxStyle; "baseSizeBorder"?: Overlay.LineStyle; "flexibilityArrow"?: Overlay.LineStyle };
  export const FlexItemHighlightConfigSchema: S.ConstraintDecoder<unknown> = S.Struct({ "baseSizeBox": S.optionalKey(S.suspend(() => Overlay.BoxStyleSchema)), "baseSizeBorder": S.optionalKey(S.suspend(() => Overlay.LineStyleSchema)), "flexibilityArrow": S.optionalKey(S.suspend(() => Overlay.LineStyleSchema)) });
  export function parseFlexItemHighlightConfig(value: unknown): FlexItemHighlightConfig { return decodeProtocol<FlexItemHighlightConfig>("Overlay.FlexItemHighlightConfig", FlexItemHighlightConfigSchema, value); }
  export type LineStyle = { "color"?: DOM.RGBA; "pattern"?: "dashed" | "dotted" };
  export const LineStyleSchema: S.ConstraintDecoder<unknown> = S.Struct({ "color": S.optionalKey(S.suspend(() => DOM.RGBASchema)), "pattern": S.optionalKey(S.Literals(["dashed","dotted"])) });
  export function parseLineStyle(value: unknown): LineStyle { return decodeProtocol<LineStyle>("Overlay.LineStyle", LineStyleSchema, value); }
  export type BoxStyle = { "fillColor"?: DOM.RGBA; "hatchColor"?: DOM.RGBA };
  export const BoxStyleSchema: S.ConstraintDecoder<unknown> = S.Struct({ "fillColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)), "hatchColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)) });
  export function parseBoxStyle(value: unknown): BoxStyle { return decodeProtocol<BoxStyle>("Overlay.BoxStyle", BoxStyleSchema, value); }
  export type ContrastAlgorithm = "aa" | "aaa" | "apca";
  export const ContrastAlgorithmSchema: S.ConstraintDecoder<unknown> = S.Literals(["aa","aaa","apca"]);
  export function parseContrastAlgorithm(value: unknown): ContrastAlgorithm { return decodeProtocol<ContrastAlgorithm>("Overlay.ContrastAlgorithm", ContrastAlgorithmSchema, value); }
  export type HighlightConfig = { "showInfo"?: boolean; "showStyles"?: boolean; "showRulers"?: boolean; "showAccessibilityInfo"?: boolean; "showExtensionLines"?: boolean; "contentColor"?: DOM.RGBA; "paddingColor"?: DOM.RGBA; "borderColor"?: DOM.RGBA; "marginColor"?: DOM.RGBA; "eventTargetColor"?: DOM.RGBA; "shapeColor"?: DOM.RGBA; "shapeMarginColor"?: DOM.RGBA; "cssGridColor"?: DOM.RGBA; "colorFormat"?: Overlay.ColorFormat; "gridHighlightConfig"?: Overlay.GridHighlightConfig; "flexContainerHighlightConfig"?: Overlay.FlexContainerHighlightConfig; "flexItemHighlightConfig"?: Overlay.FlexItemHighlightConfig; "contrastAlgorithm"?: Overlay.ContrastAlgorithm; "containerQueryContainerHighlightConfig"?: Overlay.ContainerQueryContainerHighlightConfig };
  export const HighlightConfigSchema: S.ConstraintDecoder<unknown> = S.Struct({ "showInfo": S.optionalKey(S.Boolean), "showStyles": S.optionalKey(S.Boolean), "showRulers": S.optionalKey(S.Boolean), "showAccessibilityInfo": S.optionalKey(S.Boolean), "showExtensionLines": S.optionalKey(S.Boolean), "contentColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)), "paddingColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)), "borderColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)), "marginColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)), "eventTargetColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)), "shapeColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)), "shapeMarginColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)), "cssGridColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)), "colorFormat": S.optionalKey(S.suspend(() => Overlay.ColorFormatSchema)), "gridHighlightConfig": S.optionalKey(S.suspend(() => Overlay.GridHighlightConfigSchema)), "flexContainerHighlightConfig": S.optionalKey(S.suspend(() => Overlay.FlexContainerHighlightConfigSchema)), "flexItemHighlightConfig": S.optionalKey(S.suspend(() => Overlay.FlexItemHighlightConfigSchema)), "contrastAlgorithm": S.optionalKey(S.suspend(() => Overlay.ContrastAlgorithmSchema)), "containerQueryContainerHighlightConfig": S.optionalKey(S.suspend(() => Overlay.ContainerQueryContainerHighlightConfigSchema)) });
  export function parseHighlightConfig(value: unknown): HighlightConfig { return decodeProtocol<HighlightConfig>("Overlay.HighlightConfig", HighlightConfigSchema, value); }
  export type ColorFormat = "rgb" | "hsl" | "hwb" | "hex";
  export const ColorFormatSchema: S.ConstraintDecoder<unknown> = S.Literals(["rgb","hsl","hwb","hex"]);
  export function parseColorFormat(value: unknown): ColorFormat { return decodeProtocol<ColorFormat>("Overlay.ColorFormat", ColorFormatSchema, value); }
  export type GridNodeHighlightConfig = { "gridHighlightConfig": Overlay.GridHighlightConfig; "nodeId": DOM.NodeId };
  export const GridNodeHighlightConfigSchema: S.ConstraintDecoder<unknown> = S.Struct({ "gridHighlightConfig": S.suspend(() => Overlay.GridHighlightConfigSchema), "nodeId": S.suspend(() => DOM.NodeIdSchema) });
  export function parseGridNodeHighlightConfig(value: unknown): GridNodeHighlightConfig { return decodeProtocol<GridNodeHighlightConfig>("Overlay.GridNodeHighlightConfig", GridNodeHighlightConfigSchema, value); }
  export type FlexNodeHighlightConfig = { "flexContainerHighlightConfig": Overlay.FlexContainerHighlightConfig; "nodeId": DOM.NodeId };
  export const FlexNodeHighlightConfigSchema: S.ConstraintDecoder<unknown> = S.Struct({ "flexContainerHighlightConfig": S.suspend(() => Overlay.FlexContainerHighlightConfigSchema), "nodeId": S.suspend(() => DOM.NodeIdSchema) });
  export function parseFlexNodeHighlightConfig(value: unknown): FlexNodeHighlightConfig { return decodeProtocol<FlexNodeHighlightConfig>("Overlay.FlexNodeHighlightConfig", FlexNodeHighlightConfigSchema, value); }
  export type ScrollSnapContainerHighlightConfig = { "snapportBorder"?: Overlay.LineStyle; "snapAreaBorder"?: Overlay.LineStyle; "scrollMarginColor"?: DOM.RGBA; "scrollPaddingColor"?: DOM.RGBA };
  export const ScrollSnapContainerHighlightConfigSchema: S.ConstraintDecoder<unknown> = S.Struct({ "snapportBorder": S.optionalKey(S.suspend(() => Overlay.LineStyleSchema)), "snapAreaBorder": S.optionalKey(S.suspend(() => Overlay.LineStyleSchema)), "scrollMarginColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)), "scrollPaddingColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)) });
  export function parseScrollSnapContainerHighlightConfig(value: unknown): ScrollSnapContainerHighlightConfig { return decodeProtocol<ScrollSnapContainerHighlightConfig>("Overlay.ScrollSnapContainerHighlightConfig", ScrollSnapContainerHighlightConfigSchema, value); }
  export type ScrollSnapHighlightConfig = { "scrollSnapContainerHighlightConfig": Overlay.ScrollSnapContainerHighlightConfig; "nodeId": DOM.NodeId };
  export const ScrollSnapHighlightConfigSchema: S.ConstraintDecoder<unknown> = S.Struct({ "scrollSnapContainerHighlightConfig": S.suspend(() => Overlay.ScrollSnapContainerHighlightConfigSchema), "nodeId": S.suspend(() => DOM.NodeIdSchema) });
  export function parseScrollSnapHighlightConfig(value: unknown): ScrollSnapHighlightConfig { return decodeProtocol<ScrollSnapHighlightConfig>("Overlay.ScrollSnapHighlightConfig", ScrollSnapHighlightConfigSchema, value); }
  export type HingeConfig = { "rect": DOM.Rect; "contentColor"?: DOM.RGBA; "outlineColor"?: DOM.RGBA };
  export const HingeConfigSchema: S.ConstraintDecoder<unknown> = S.Struct({ "rect": S.suspend(() => DOM.RectSchema), "contentColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)), "outlineColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)) });
  export function parseHingeConfig(value: unknown): HingeConfig { return decodeProtocol<HingeConfig>("Overlay.HingeConfig", HingeConfigSchema, value); }
  export type WindowControlsOverlayConfig = { "showCSS": boolean; "selectedPlatform": string; "themeColor": string };
  export const WindowControlsOverlayConfigSchema: S.ConstraintDecoder<unknown> = S.Struct({ "showCSS": S.Boolean, "selectedPlatform": S.String, "themeColor": S.String });
  export function parseWindowControlsOverlayConfig(value: unknown): WindowControlsOverlayConfig { return decodeProtocol<WindowControlsOverlayConfig>("Overlay.WindowControlsOverlayConfig", WindowControlsOverlayConfigSchema, value); }
  export type ContainerQueryHighlightConfig = { "containerQueryContainerHighlightConfig": Overlay.ContainerQueryContainerHighlightConfig; "nodeId": DOM.NodeId };
  export const ContainerQueryHighlightConfigSchema: S.ConstraintDecoder<unknown> = S.Struct({ "containerQueryContainerHighlightConfig": S.suspend(() => Overlay.ContainerQueryContainerHighlightConfigSchema), "nodeId": S.suspend(() => DOM.NodeIdSchema) });
  export function parseContainerQueryHighlightConfig(value: unknown): ContainerQueryHighlightConfig { return decodeProtocol<ContainerQueryHighlightConfig>("Overlay.ContainerQueryHighlightConfig", ContainerQueryHighlightConfigSchema, value); }
  export type ContainerQueryContainerHighlightConfig = { "containerBorder"?: Overlay.LineStyle; "descendantBorder"?: Overlay.LineStyle };
  export const ContainerQueryContainerHighlightConfigSchema: S.ConstraintDecoder<unknown> = S.Struct({ "containerBorder": S.optionalKey(S.suspend(() => Overlay.LineStyleSchema)), "descendantBorder": S.optionalKey(S.suspend(() => Overlay.LineStyleSchema)) });
  export function parseContainerQueryContainerHighlightConfig(value: unknown): ContainerQueryContainerHighlightConfig { return decodeProtocol<ContainerQueryContainerHighlightConfig>("Overlay.ContainerQueryContainerHighlightConfig", ContainerQueryContainerHighlightConfigSchema, value); }
  export type IsolatedElementHighlightConfig = { "isolationModeHighlightConfig": Overlay.IsolationModeHighlightConfig; "nodeId": DOM.NodeId };
  export const IsolatedElementHighlightConfigSchema: S.ConstraintDecoder<unknown> = S.Struct({ "isolationModeHighlightConfig": S.suspend(() => Overlay.IsolationModeHighlightConfigSchema), "nodeId": S.suspend(() => DOM.NodeIdSchema) });
  export function parseIsolatedElementHighlightConfig(value: unknown): IsolatedElementHighlightConfig { return decodeProtocol<IsolatedElementHighlightConfig>("Overlay.IsolatedElementHighlightConfig", IsolatedElementHighlightConfigSchema, value); }
  export type IsolationModeHighlightConfig = { "resizerColor"?: DOM.RGBA; "resizerHandleColor"?: DOM.RGBA; "maskColor"?: DOM.RGBA };
  export const IsolationModeHighlightConfigSchema: S.ConstraintDecoder<unknown> = S.Struct({ "resizerColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)), "resizerHandleColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)), "maskColor": S.optionalKey(S.suspend(() => DOM.RGBASchema)) });
  export function parseIsolationModeHighlightConfig(value: unknown): IsolationModeHighlightConfig { return decodeProtocol<IsolationModeHighlightConfig>("Overlay.IsolationModeHighlightConfig", IsolationModeHighlightConfigSchema, value); }
  export type InspectMode = "searchForNode" | "searchForUAShadowDOM" | "captureAreaScreenshot" | "none";
  export const InspectModeSchema: S.ConstraintDecoder<unknown> = S.Literals(["searchForNode","searchForUAShadowDOM","captureAreaScreenshot","none"]);
  export function parseInspectMode(value: unknown): InspectMode { return decodeProtocol<InspectMode>("Overlay.InspectMode", InspectModeSchema, value); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("Overlay.disable", params, DisableResultSchema); }
  export type EnableParams = {  };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("Overlay.enable", params, EnableResultSchema); }
  export type GetHighlightObjectForTestParams = { "nodeId": DOM.NodeId; "includeDistance"?: boolean; "includeStyle"?: boolean; "colorFormat"?: Overlay.ColorFormat; "showAccessibilityInfo"?: boolean };
  export type GetHighlightObjectForTestResult = { "highlight": Record<string, JSONValue> };
  const GetHighlightObjectForTestResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "highlight": S.Record(S.String, S.MutableJson) });
  export function getHighlightObjectForTest(params: GetHighlightObjectForTestParams): CdpCommand<GetHighlightObjectForTestResult> { return cdpCommand<GetHighlightObjectForTestResult>("Overlay.getHighlightObjectForTest", params, GetHighlightObjectForTestResultSchema); }
  export type GetGridHighlightObjectsForTestParams = { "nodeIds": Array<DOM.NodeId> };
  export type GetGridHighlightObjectsForTestResult = { "highlights": Record<string, JSONValue> };
  const GetGridHighlightObjectsForTestResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "highlights": S.Record(S.String, S.MutableJson) });
  export function getGridHighlightObjectsForTest(params: GetGridHighlightObjectsForTestParams): CdpCommand<GetGridHighlightObjectsForTestResult> { return cdpCommand<GetGridHighlightObjectsForTestResult>("Overlay.getGridHighlightObjectsForTest", params, GetGridHighlightObjectsForTestResultSchema); }
  export type GetSourceOrderHighlightObjectForTestParams = { "nodeId": DOM.NodeId };
  export type GetSourceOrderHighlightObjectForTestResult = { "highlight": Record<string, JSONValue> };
  const GetSourceOrderHighlightObjectForTestResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "highlight": S.Record(S.String, S.MutableJson) });
  export function getSourceOrderHighlightObjectForTest(params: GetSourceOrderHighlightObjectForTestParams): CdpCommand<GetSourceOrderHighlightObjectForTestResult> { return cdpCommand<GetSourceOrderHighlightObjectForTestResult>("Overlay.getSourceOrderHighlightObjectForTest", params, GetSourceOrderHighlightObjectForTestResultSchema); }
  export type HideHighlightParams = {  };
  export type HideHighlightResult = {  };
  const HideHighlightResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function hideHighlight(params: HideHighlightParams = {}): CdpCommand<HideHighlightResult> { return cdpCommand<HideHighlightResult>("Overlay.hideHighlight", params, HideHighlightResultSchema); }
  export type HighlightFrameParams = { "frameId": Page.FrameId; "contentColor"?: DOM.RGBA; "contentOutlineColor"?: DOM.RGBA };
  export type HighlightFrameResult = {  };
  const HighlightFrameResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function highlightFrame(params: HighlightFrameParams): CdpCommand<HighlightFrameResult> { return cdpCommand<HighlightFrameResult>("Overlay.highlightFrame", params, HighlightFrameResultSchema); }
  export type HighlightNodeParams = { "highlightConfig": Overlay.HighlightConfig; "nodeId"?: DOM.NodeId; "backendNodeId"?: DOM.BackendNodeId; "objectId"?: Runtime.RemoteObjectId; "selector"?: string };
  export type HighlightNodeResult = {  };
  const HighlightNodeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function highlightNode(params: HighlightNodeParams): CdpCommand<HighlightNodeResult> { return cdpCommand<HighlightNodeResult>("Overlay.highlightNode", params, HighlightNodeResultSchema); }
  export type HighlightQuadParams = { "quad": DOM.Quad; "color"?: DOM.RGBA; "outlineColor"?: DOM.RGBA };
  export type HighlightQuadResult = {  };
  const HighlightQuadResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function highlightQuad(params: HighlightQuadParams): CdpCommand<HighlightQuadResult> { return cdpCommand<HighlightQuadResult>("Overlay.highlightQuad", params, HighlightQuadResultSchema); }
  export type HighlightRectParams = { "x": number; "y": number; "width": number; "height": number; "color"?: DOM.RGBA; "outlineColor"?: DOM.RGBA };
  export type HighlightRectResult = {  };
  const HighlightRectResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function highlightRect(params: HighlightRectParams): CdpCommand<HighlightRectResult> { return cdpCommand<HighlightRectResult>("Overlay.highlightRect", params, HighlightRectResultSchema); }
  export type HighlightSourceOrderParams = { "sourceOrderConfig": Overlay.SourceOrderConfig; "nodeId"?: DOM.NodeId; "backendNodeId"?: DOM.BackendNodeId; "objectId"?: Runtime.RemoteObjectId };
  export type HighlightSourceOrderResult = {  };
  const HighlightSourceOrderResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function highlightSourceOrder(params: HighlightSourceOrderParams): CdpCommand<HighlightSourceOrderResult> { return cdpCommand<HighlightSourceOrderResult>("Overlay.highlightSourceOrder", params, HighlightSourceOrderResultSchema); }
  export type SetInspectModeParams = { "mode": Overlay.InspectMode; "highlightConfig"?: Overlay.HighlightConfig };
  export type SetInspectModeResult = {  };
  const SetInspectModeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setInspectMode(params: SetInspectModeParams): CdpCommand<SetInspectModeResult> { return cdpCommand<SetInspectModeResult>("Overlay.setInspectMode", params, SetInspectModeResultSchema); }
  export type SetShowAdHighlightsParams = { "show": boolean };
  export type SetShowAdHighlightsResult = {  };
  const SetShowAdHighlightsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setShowAdHighlights(params: SetShowAdHighlightsParams): CdpCommand<SetShowAdHighlightsResult> { return cdpCommand<SetShowAdHighlightsResult>("Overlay.setShowAdHighlights", params, SetShowAdHighlightsResultSchema); }
  export type SetPausedInDebuggerMessageParams = { "message"?: string };
  export type SetPausedInDebuggerMessageResult = {  };
  const SetPausedInDebuggerMessageResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setPausedInDebuggerMessage(params: SetPausedInDebuggerMessageParams = {}): CdpCommand<SetPausedInDebuggerMessageResult> { return cdpCommand<SetPausedInDebuggerMessageResult>("Overlay.setPausedInDebuggerMessage", params, SetPausedInDebuggerMessageResultSchema); }
  export type SetShowDebugBordersParams = { "show": boolean };
  export type SetShowDebugBordersResult = {  };
  const SetShowDebugBordersResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setShowDebugBorders(params: SetShowDebugBordersParams): CdpCommand<SetShowDebugBordersResult> { return cdpCommand<SetShowDebugBordersResult>("Overlay.setShowDebugBorders", params, SetShowDebugBordersResultSchema); }
  export type SetShowFPSCounterParams = { "show": boolean };
  export type SetShowFPSCounterResult = {  };
  const SetShowFPSCounterResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setShowFPSCounter(params: SetShowFPSCounterParams): CdpCommand<SetShowFPSCounterResult> { return cdpCommand<SetShowFPSCounterResult>("Overlay.setShowFPSCounter", params, SetShowFPSCounterResultSchema); }
  export type SetShowGridOverlaysParams = { "gridNodeHighlightConfigs": Array<Overlay.GridNodeHighlightConfig> };
  export type SetShowGridOverlaysResult = {  };
  const SetShowGridOverlaysResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setShowGridOverlays(params: SetShowGridOverlaysParams): CdpCommand<SetShowGridOverlaysResult> { return cdpCommand<SetShowGridOverlaysResult>("Overlay.setShowGridOverlays", params, SetShowGridOverlaysResultSchema); }
  export type SetShowFlexOverlaysParams = { "flexNodeHighlightConfigs": Array<Overlay.FlexNodeHighlightConfig> };
  export type SetShowFlexOverlaysResult = {  };
  const SetShowFlexOverlaysResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setShowFlexOverlays(params: SetShowFlexOverlaysParams): CdpCommand<SetShowFlexOverlaysResult> { return cdpCommand<SetShowFlexOverlaysResult>("Overlay.setShowFlexOverlays", params, SetShowFlexOverlaysResultSchema); }
  export type SetShowScrollSnapOverlaysParams = { "scrollSnapHighlightConfigs": Array<Overlay.ScrollSnapHighlightConfig> };
  export type SetShowScrollSnapOverlaysResult = {  };
  const SetShowScrollSnapOverlaysResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setShowScrollSnapOverlays(params: SetShowScrollSnapOverlaysParams): CdpCommand<SetShowScrollSnapOverlaysResult> { return cdpCommand<SetShowScrollSnapOverlaysResult>("Overlay.setShowScrollSnapOverlays", params, SetShowScrollSnapOverlaysResultSchema); }
  export type SetShowContainerQueryOverlaysParams = { "containerQueryHighlightConfigs": Array<Overlay.ContainerQueryHighlightConfig> };
  export type SetShowContainerQueryOverlaysResult = {  };
  const SetShowContainerQueryOverlaysResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setShowContainerQueryOverlays(params: SetShowContainerQueryOverlaysParams): CdpCommand<SetShowContainerQueryOverlaysResult> { return cdpCommand<SetShowContainerQueryOverlaysResult>("Overlay.setShowContainerQueryOverlays", params, SetShowContainerQueryOverlaysResultSchema); }
  export type SetShowPaintRectsParams = { "result": boolean };
  export type SetShowPaintRectsResult = {  };
  const SetShowPaintRectsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setShowPaintRects(params: SetShowPaintRectsParams): CdpCommand<SetShowPaintRectsResult> { return cdpCommand<SetShowPaintRectsResult>("Overlay.setShowPaintRects", params, SetShowPaintRectsResultSchema); }
  export type SetShowLayoutShiftRegionsParams = { "result": boolean };
  export type SetShowLayoutShiftRegionsResult = {  };
  const SetShowLayoutShiftRegionsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setShowLayoutShiftRegions(params: SetShowLayoutShiftRegionsParams): CdpCommand<SetShowLayoutShiftRegionsResult> { return cdpCommand<SetShowLayoutShiftRegionsResult>("Overlay.setShowLayoutShiftRegions", params, SetShowLayoutShiftRegionsResultSchema); }
  export type SetShowScrollBottleneckRectsParams = { "show": boolean };
  export type SetShowScrollBottleneckRectsResult = {  };
  const SetShowScrollBottleneckRectsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setShowScrollBottleneckRects(params: SetShowScrollBottleneckRectsParams): CdpCommand<SetShowScrollBottleneckRectsResult> { return cdpCommand<SetShowScrollBottleneckRectsResult>("Overlay.setShowScrollBottleneckRects", params, SetShowScrollBottleneckRectsResultSchema); }
  export type SetShowHitTestBordersParams = { "show": boolean };
  export type SetShowHitTestBordersResult = {  };
  const SetShowHitTestBordersResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setShowHitTestBorders(params: SetShowHitTestBordersParams): CdpCommand<SetShowHitTestBordersResult> { return cdpCommand<SetShowHitTestBordersResult>("Overlay.setShowHitTestBorders", params, SetShowHitTestBordersResultSchema); }
  export type SetShowWebVitalsParams = { "show": boolean };
  export type SetShowWebVitalsResult = {  };
  const SetShowWebVitalsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setShowWebVitals(params: SetShowWebVitalsParams): CdpCommand<SetShowWebVitalsResult> { return cdpCommand<SetShowWebVitalsResult>("Overlay.setShowWebVitals", params, SetShowWebVitalsResultSchema); }
  export type SetShowViewportSizeOnResizeParams = { "show": boolean };
  export type SetShowViewportSizeOnResizeResult = {  };
  const SetShowViewportSizeOnResizeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setShowViewportSizeOnResize(params: SetShowViewportSizeOnResizeParams): CdpCommand<SetShowViewportSizeOnResizeResult> { return cdpCommand<SetShowViewportSizeOnResizeResult>("Overlay.setShowViewportSizeOnResize", params, SetShowViewportSizeOnResizeResultSchema); }
  export type SetShowHingeParams = { "hingeConfig"?: Overlay.HingeConfig };
  export type SetShowHingeResult = {  };
  const SetShowHingeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setShowHinge(params: SetShowHingeParams = {}): CdpCommand<SetShowHingeResult> { return cdpCommand<SetShowHingeResult>("Overlay.setShowHinge", params, SetShowHingeResultSchema); }
  export type SetShowIsolatedElementsParams = { "isolatedElementHighlightConfigs": Array<Overlay.IsolatedElementHighlightConfig> };
  export type SetShowIsolatedElementsResult = {  };
  const SetShowIsolatedElementsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setShowIsolatedElements(params: SetShowIsolatedElementsParams): CdpCommand<SetShowIsolatedElementsResult> { return cdpCommand<SetShowIsolatedElementsResult>("Overlay.setShowIsolatedElements", params, SetShowIsolatedElementsResultSchema); }
  export type SetShowWindowControlsOverlayParams = { "windowControlsOverlayConfig"?: Overlay.WindowControlsOverlayConfig };
  export type SetShowWindowControlsOverlayResult = {  };
  const SetShowWindowControlsOverlayResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setShowWindowControlsOverlay(params: SetShowWindowControlsOverlayParams = {}): CdpCommand<SetShowWindowControlsOverlayResult> { return cdpCommand<SetShowWindowControlsOverlayResult>("Overlay.setShowWindowControlsOverlay", params, SetShowWindowControlsOverlayResultSchema); }
  export const events = {
    inspectNodeRequested: cdpEvent<{ "backendNodeId": DOM.BackendNodeId }>("Overlay.inspectNodeRequested", S.Struct({ "backendNodeId": S.suspend(() => DOM.BackendNodeIdSchema) })),
    nodeHighlightRequested: cdpEvent<{ "nodeId": DOM.NodeId }>("Overlay.nodeHighlightRequested", S.Struct({ "nodeId": S.suspend(() => DOM.NodeIdSchema) })),
    screenshotRequested: cdpEvent<{ "viewport": Page.Viewport }>("Overlay.screenshotRequested", S.Struct({ "viewport": S.suspend(() => Page.ViewportSchema) })),
    inspectModeCanceled: cdpEvent<{  }>("Overlay.inspectModeCanceled", S.Struct({  })),
  };
}
export namespace PWA {
  export type FileHandlerAccept = { "mediaType": string; "fileExtensions": Array<string> };
  export const FileHandlerAcceptSchema: S.ConstraintDecoder<unknown> = S.Struct({ "mediaType": S.String, "fileExtensions": S.Array(S.String) });
  export function parseFileHandlerAccept(value: unknown): FileHandlerAccept { return decodeProtocol<FileHandlerAccept>("PWA.FileHandlerAccept", FileHandlerAcceptSchema, value); }
  export type FileHandler = { "action": string; "accepts": Array<PWA.FileHandlerAccept>; "displayName": string };
  export const FileHandlerSchema: S.ConstraintDecoder<unknown> = S.Struct({ "action": S.String, "accepts": S.Array(S.suspend(() => PWA.FileHandlerAcceptSchema)), "displayName": S.String });
  export function parseFileHandler(value: unknown): FileHandler { return decodeProtocol<FileHandler>("PWA.FileHandler", FileHandlerSchema, value); }
  export type DisplayMode = "standalone" | "browser";
  export const DisplayModeSchema: S.ConstraintDecoder<unknown> = S.Literals(["standalone","browser"]);
  export function parseDisplayMode(value: unknown): DisplayMode { return decodeProtocol<DisplayMode>("PWA.DisplayMode", DisplayModeSchema, value); }
  export type GetOsAppStateParams = { "manifestId": string };
  export type GetOsAppStateResult = { "badgeCount": number; "fileHandlers": Array<PWA.FileHandler> };
  const GetOsAppStateResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "badgeCount": S.Int, "fileHandlers": S.Array(S.suspend(() => PWA.FileHandlerSchema)) });
  export function getOsAppState(params: GetOsAppStateParams): CdpCommand<GetOsAppStateResult> { return cdpCommand<GetOsAppStateResult>("PWA.getOsAppState", params, GetOsAppStateResultSchema); }
  export type InstallParams = { "manifestId": string; "installUrlOrBundleUrl"?: string };
  export type InstallResult = {  };
  const InstallResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function install(params: InstallParams): CdpCommand<InstallResult> { return cdpCommand<InstallResult>("PWA.install", params, InstallResultSchema); }
  export type UninstallParams = { "manifestId": string };
  export type UninstallResult = {  };
  const UninstallResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function uninstall(params: UninstallParams): CdpCommand<UninstallResult> { return cdpCommand<UninstallResult>("PWA.uninstall", params, UninstallResultSchema); }
  export type LaunchParams = { "manifestId": string; "url"?: string };
  export type LaunchResult = { "targetId": Target.TargetID };
  const LaunchResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "targetId": S.suspend(() => Target.TargetIDSchema) });
  export function launch(params: LaunchParams): CdpCommand<LaunchResult> { return cdpCommand<LaunchResult>("PWA.launch", params, LaunchResultSchema); }
  export type LaunchFilesInAppParams = { "manifestId": string; "files": Array<string> };
  export type LaunchFilesInAppResult = { "targetIds": Array<Target.TargetID> };
  const LaunchFilesInAppResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "targetIds": S.Array(S.suspend(() => Target.TargetIDSchema)) });
  export function launchFilesInApp(params: LaunchFilesInAppParams): CdpCommand<LaunchFilesInAppResult> { return cdpCommand<LaunchFilesInAppResult>("PWA.launchFilesInApp", params, LaunchFilesInAppResultSchema); }
  export type OpenCurrentPageInAppParams = { "manifestId": string };
  export type OpenCurrentPageInAppResult = {  };
  const OpenCurrentPageInAppResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function openCurrentPageInApp(params: OpenCurrentPageInAppParams): CdpCommand<OpenCurrentPageInAppResult> { return cdpCommand<OpenCurrentPageInAppResult>("PWA.openCurrentPageInApp", params, OpenCurrentPageInAppResultSchema); }
  export type ChangeAppUserSettingsParams = { "manifestId": string; "linkCapturing"?: boolean; "displayMode"?: PWA.DisplayMode };
  export type ChangeAppUserSettingsResult = {  };
  const ChangeAppUserSettingsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function changeAppUserSettings(params: ChangeAppUserSettingsParams): CdpCommand<ChangeAppUserSettingsResult> { return cdpCommand<ChangeAppUserSettingsResult>("PWA.changeAppUserSettings", params, ChangeAppUserSettingsResultSchema); }
  export const events = {
  };
}
export namespace Page {
  export type FrameId = string;
  export const FrameIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseFrameId(value: unknown): FrameId { return decodeProtocol<FrameId>("Page.FrameId", FrameIdSchema, value); }
  export type AdFrameType = "none" | "child" | "root";
  export const AdFrameTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["none","child","root"]);
  export function parseAdFrameType(value: unknown): AdFrameType { return decodeProtocol<AdFrameType>("Page.AdFrameType", AdFrameTypeSchema, value); }
  export type AdFrameExplanation = "ParentIsAd" | "CreatedByAdScript" | "MatchedBlockingRule";
  export const AdFrameExplanationSchema: S.ConstraintDecoder<unknown> = S.Literals(["ParentIsAd","CreatedByAdScript","MatchedBlockingRule"]);
  export function parseAdFrameExplanation(value: unknown): AdFrameExplanation { return decodeProtocol<AdFrameExplanation>("Page.AdFrameExplanation", AdFrameExplanationSchema, value); }
  export type AdFrameStatus = { "adFrameType": Page.AdFrameType; "explanations"?: Array<Page.AdFrameExplanation> };
  export const AdFrameStatusSchema: S.ConstraintDecoder<unknown> = S.Struct({ "adFrameType": S.suspend(() => Page.AdFrameTypeSchema), "explanations": S.optionalKey(S.Array(S.suspend(() => Page.AdFrameExplanationSchema))) });
  export function parseAdFrameStatus(value: unknown): AdFrameStatus { return decodeProtocol<AdFrameStatus>("Page.AdFrameStatus", AdFrameStatusSchema, value); }
  export type AdScriptId = { "scriptId": Runtime.ScriptId; "debuggerId": Runtime.UniqueDebuggerId };
  export const AdScriptIdSchema: S.ConstraintDecoder<unknown> = S.Struct({ "scriptId": S.suspend(() => Runtime.ScriptIdSchema), "debuggerId": S.suspend(() => Runtime.UniqueDebuggerIdSchema) });
  export function parseAdScriptId(value: unknown): AdScriptId { return decodeProtocol<AdScriptId>("Page.AdScriptId", AdScriptIdSchema, value); }
  export type AdScriptAncestry = { "ancestryChain": Array<Page.AdScriptId>; "rootScriptFilterlistRule"?: string };
  export const AdScriptAncestrySchema: S.ConstraintDecoder<unknown> = S.Struct({ "ancestryChain": S.Array(S.suspend(() => Page.AdScriptIdSchema)), "rootScriptFilterlistRule": S.optionalKey(S.String) });
  export function parseAdScriptAncestry(value: unknown): AdScriptAncestry { return decodeProtocol<AdScriptAncestry>("Page.AdScriptAncestry", AdScriptAncestrySchema, value); }
  export type SecureContextType = "Secure" | "SecureLocalhost" | "InsecureScheme" | "InsecureAncestor";
  export const SecureContextTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["Secure","SecureLocalhost","InsecureScheme","InsecureAncestor"]);
  export function parseSecureContextType(value: unknown): SecureContextType { return decodeProtocol<SecureContextType>("Page.SecureContextType", SecureContextTypeSchema, value); }
  export type CrossOriginIsolatedContextType = "Isolated" | "NotIsolated" | "NotIsolatedFeatureDisabled";
  export const CrossOriginIsolatedContextTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["Isolated","NotIsolated","NotIsolatedFeatureDisabled"]);
  export function parseCrossOriginIsolatedContextType(value: unknown): CrossOriginIsolatedContextType { return decodeProtocol<CrossOriginIsolatedContextType>("Page.CrossOriginIsolatedContextType", CrossOriginIsolatedContextTypeSchema, value); }
  export type GatedAPIFeatures = "SharedArrayBuffers" | "SharedArrayBuffersTransferAllowed" | "PerformanceMeasureMemory" | "PerformanceProfile";
  export const GatedAPIFeaturesSchema: S.ConstraintDecoder<unknown> = S.Literals(["SharedArrayBuffers","SharedArrayBuffersTransferAllowed","PerformanceMeasureMemory","PerformanceProfile"]);
  export function parseGatedAPIFeatures(value: unknown): GatedAPIFeatures { return decodeProtocol<GatedAPIFeatures>("Page.GatedAPIFeatures", GatedAPIFeaturesSchema, value); }
  export type PermissionsPolicyFeature = "accelerometer" | "all-screens-capture" | "ambient-light-sensor" | "aria-notify" | "attribution-reporting" | "autofill" | "autoplay" | "bluetooth" | "browsing-topics" | "camera" | "captured-surface-control" | "ch-dpr" | "ch-device-memory" | "ch-downlink" | "ch-ect" | "ch-prefers-color-scheme" | "ch-prefers-reduced-motion" | "ch-prefers-reduced-transparency" | "ch-rtt" | "ch-save-data" | "ch-ua" | "ch-ua-arch" | "ch-ua-bitness" | "ch-ua-high-entropy-values" | "ch-ua-platform" | "ch-ua-model" | "ch-ua-mobile" | "ch-ua-form-factors" | "ch-ua-full-version" | "ch-ua-full-version-list" | "ch-ua-platform-version" | "ch-ua-wow64" | "ch-viewport-height" | "ch-viewport-width" | "ch-width" | "clipboard-read" | "clipboard-write" | "compute-pressure" | "controlled-frame" | "cross-origin-isolated" | "deferred-fetch" | "deferred-fetch-minimal" | "device-attributes" | "digital-credentials-create" | "digital-credentials-get" | "direct-sockets" | "direct-sockets-multicast" | "direct-sockets-private" | "display-capture" | "document-domain" | "encrypted-media" | "execution-while-out-of-viewport" | "execution-while-not-rendered" | "fenced-unpartitioned-storage-read" | "focus-without-user-activation" | "fullscreen" | "frobulate" | "gamepad" | "geolocation" | "gyroscope" | "hid" | "identity-credentials-get" | "idle-detection" | "interest-cohort" | "join-ad-interest-group" | "keyboard-map" | "language-detector" | "language-model" | "local-fonts" | "local-network" | "local-network-access" | "loopback-network" | "magnetometer" | "manual-text" | "media-playback-while-not-visible" | "microphone" | "midi" | "on-device-speech-recognition" | "otp-credentials" | "payment" | "picture-in-picture" | "private-aggregation" | "private-state-token-issuance" | "private-state-token-redemption" | "publickey-credentials-create" | "publickey-credentials-get" | "record-ad-auction-events" | "rewriter" | "run-ad-auction" | "screen-wake-lock" | "serial" | "shared-storage" | "shared-storage-select-url" | "smart-card" | "speaker-selection" | "storage-access" | "sub-apps" | "summarizer" | "sync-xhr" | "translator" | "unload" | "usb" | "usb-unrestricted" | "vertical-scroll" | "web-app-installation" | "web-printing" | "web-share" | "window-management" | "writer" | "xr-spatial-tracking";
  export const PermissionsPolicyFeatureSchema: S.ConstraintDecoder<unknown> = S.Literals(["accelerometer","all-screens-capture","ambient-light-sensor","aria-notify","attribution-reporting","autofill","autoplay","bluetooth","browsing-topics","camera","captured-surface-control","ch-dpr","ch-device-memory","ch-downlink","ch-ect","ch-prefers-color-scheme","ch-prefers-reduced-motion","ch-prefers-reduced-transparency","ch-rtt","ch-save-data","ch-ua","ch-ua-arch","ch-ua-bitness","ch-ua-high-entropy-values","ch-ua-platform","ch-ua-model","ch-ua-mobile","ch-ua-form-factors","ch-ua-full-version","ch-ua-full-version-list","ch-ua-platform-version","ch-ua-wow64","ch-viewport-height","ch-viewport-width","ch-width","clipboard-read","clipboard-write","compute-pressure","controlled-frame","cross-origin-isolated","deferred-fetch","deferred-fetch-minimal","device-attributes","digital-credentials-create","digital-credentials-get","direct-sockets","direct-sockets-multicast","direct-sockets-private","display-capture","document-domain","encrypted-media","execution-while-out-of-viewport","execution-while-not-rendered","fenced-unpartitioned-storage-read","focus-without-user-activation","fullscreen","frobulate","gamepad","geolocation","gyroscope","hid","identity-credentials-get","idle-detection","interest-cohort","join-ad-interest-group","keyboard-map","language-detector","language-model","local-fonts","local-network","local-network-access","loopback-network","magnetometer","manual-text","media-playback-while-not-visible","microphone","midi","on-device-speech-recognition","otp-credentials","payment","picture-in-picture","private-aggregation","private-state-token-issuance","private-state-token-redemption","publickey-credentials-create","publickey-credentials-get","record-ad-auction-events","rewriter","run-ad-auction","screen-wake-lock","serial","shared-storage","shared-storage-select-url","smart-card","speaker-selection","storage-access","sub-apps","summarizer","sync-xhr","translator","unload","usb","usb-unrestricted","vertical-scroll","web-app-installation","web-printing","web-share","window-management","writer","xr-spatial-tracking"]);
  export function parsePermissionsPolicyFeature(value: unknown): PermissionsPolicyFeature { return decodeProtocol<PermissionsPolicyFeature>("Page.PermissionsPolicyFeature", PermissionsPolicyFeatureSchema, value); }
  export type PermissionsPolicyBlockReason = "Header" | "IframeAttribute" | "InFencedFrameTree" | "InIsolatedApp";
  export const PermissionsPolicyBlockReasonSchema: S.ConstraintDecoder<unknown> = S.Literals(["Header","IframeAttribute","InFencedFrameTree","InIsolatedApp"]);
  export function parsePermissionsPolicyBlockReason(value: unknown): PermissionsPolicyBlockReason { return decodeProtocol<PermissionsPolicyBlockReason>("Page.PermissionsPolicyBlockReason", PermissionsPolicyBlockReasonSchema, value); }
  export type PermissionsPolicyBlockLocator = { "frameId": Page.FrameId; "blockReason": Page.PermissionsPolicyBlockReason };
  export const PermissionsPolicyBlockLocatorSchema: S.ConstraintDecoder<unknown> = S.Struct({ "frameId": S.suspend(() => Page.FrameIdSchema), "blockReason": S.suspend(() => Page.PermissionsPolicyBlockReasonSchema) });
  export function parsePermissionsPolicyBlockLocator(value: unknown): PermissionsPolicyBlockLocator { return decodeProtocol<PermissionsPolicyBlockLocator>("Page.PermissionsPolicyBlockLocator", PermissionsPolicyBlockLocatorSchema, value); }
  export type PermissionsPolicyFeatureState = { "feature": Page.PermissionsPolicyFeature; "allowed": boolean; "locator"?: Page.PermissionsPolicyBlockLocator };
  export const PermissionsPolicyFeatureStateSchema: S.ConstraintDecoder<unknown> = S.Struct({ "feature": S.suspend(() => Page.PermissionsPolicyFeatureSchema), "allowed": S.Boolean, "locator": S.optionalKey(S.suspend(() => Page.PermissionsPolicyBlockLocatorSchema)) });
  export function parsePermissionsPolicyFeatureState(value: unknown): PermissionsPolicyFeatureState { return decodeProtocol<PermissionsPolicyFeatureState>("Page.PermissionsPolicyFeatureState", PermissionsPolicyFeatureStateSchema, value); }
  export type OriginTrialTokenStatus = "Success" | "NotSupported" | "Insecure" | "Expired" | "WrongOrigin" | "InvalidSignature" | "Malformed" | "WrongVersion" | "FeatureDisabled" | "TokenDisabled" | "FeatureDisabledForUser" | "UnknownTrial";
  export const OriginTrialTokenStatusSchema: S.ConstraintDecoder<unknown> = S.Literals(["Success","NotSupported","Insecure","Expired","WrongOrigin","InvalidSignature","Malformed","WrongVersion","FeatureDisabled","TokenDisabled","FeatureDisabledForUser","UnknownTrial"]);
  export function parseOriginTrialTokenStatus(value: unknown): OriginTrialTokenStatus { return decodeProtocol<OriginTrialTokenStatus>("Page.OriginTrialTokenStatus", OriginTrialTokenStatusSchema, value); }
  export type OriginTrialStatus = "Enabled" | "ValidTokenNotProvided" | "OSNotSupported" | "TrialNotAllowed";
  export const OriginTrialStatusSchema: S.ConstraintDecoder<unknown> = S.Literals(["Enabled","ValidTokenNotProvided","OSNotSupported","TrialNotAllowed"]);
  export function parseOriginTrialStatus(value: unknown): OriginTrialStatus { return decodeProtocol<OriginTrialStatus>("Page.OriginTrialStatus", OriginTrialStatusSchema, value); }
  export type OriginTrialUsageRestriction = "None" | "Subset";
  export const OriginTrialUsageRestrictionSchema: S.ConstraintDecoder<unknown> = S.Literals(["None","Subset"]);
  export function parseOriginTrialUsageRestriction(value: unknown): OriginTrialUsageRestriction { return decodeProtocol<OriginTrialUsageRestriction>("Page.OriginTrialUsageRestriction", OriginTrialUsageRestrictionSchema, value); }
  export type OriginTrialToken = { "origin": string; "matchSubDomains": boolean; "trialName": string; "expiryTime": Network.TimeSinceEpoch; "isThirdParty": boolean; "usageRestriction": Page.OriginTrialUsageRestriction };
  export const OriginTrialTokenSchema: S.ConstraintDecoder<unknown> = S.Struct({ "origin": S.String, "matchSubDomains": S.Boolean, "trialName": S.String, "expiryTime": S.suspend(() => Network.TimeSinceEpochSchema), "isThirdParty": S.Boolean, "usageRestriction": S.suspend(() => Page.OriginTrialUsageRestrictionSchema) });
  export function parseOriginTrialToken(value: unknown): OriginTrialToken { return decodeProtocol<OriginTrialToken>("Page.OriginTrialToken", OriginTrialTokenSchema, value); }
  export type OriginTrialTokenWithStatus = { "rawTokenText": string; "parsedToken"?: Page.OriginTrialToken; "status": Page.OriginTrialTokenStatus };
  export const OriginTrialTokenWithStatusSchema: S.ConstraintDecoder<unknown> = S.Struct({ "rawTokenText": S.String, "parsedToken": S.optionalKey(S.suspend(() => Page.OriginTrialTokenSchema)), "status": S.suspend(() => Page.OriginTrialTokenStatusSchema) });
  export function parseOriginTrialTokenWithStatus(value: unknown): OriginTrialTokenWithStatus { return decodeProtocol<OriginTrialTokenWithStatus>("Page.OriginTrialTokenWithStatus", OriginTrialTokenWithStatusSchema, value); }
  export type OriginTrial = { "trialName": string; "status": Page.OriginTrialStatus; "tokensWithStatus": Array<Page.OriginTrialTokenWithStatus> };
  export const OriginTrialSchema: S.ConstraintDecoder<unknown> = S.Struct({ "trialName": S.String, "status": S.suspend(() => Page.OriginTrialStatusSchema), "tokensWithStatus": S.Array(S.suspend(() => Page.OriginTrialTokenWithStatusSchema)) });
  export function parseOriginTrial(value: unknown): OriginTrial { return decodeProtocol<OriginTrial>("Page.OriginTrial", OriginTrialSchema, value); }
  export type SecurityOriginDetails = { "isLocalhost": boolean };
  export const SecurityOriginDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "isLocalhost": S.Boolean });
  export function parseSecurityOriginDetails(value: unknown): SecurityOriginDetails { return decodeProtocol<SecurityOriginDetails>("Page.SecurityOriginDetails", SecurityOriginDetailsSchema, value); }
  export type Frame = { "id": Page.FrameId; "parentId"?: Page.FrameId; "loaderId": Network.LoaderId; "name"?: string; "url": string; "urlFragment"?: string; "domainAndRegistry": string; "securityOrigin": string; "securityOriginDetails"?: Page.SecurityOriginDetails; "mimeType": string; "unreachableUrl"?: string; "adFrameStatus"?: Page.AdFrameStatus; "secureContextType": Page.SecureContextType; "crossOriginIsolatedContextType": Page.CrossOriginIsolatedContextType; "gatedAPIFeatures": Array<Page.GatedAPIFeatures> };
  export const FrameSchema: S.ConstraintDecoder<unknown> = S.Struct({ "id": S.suspend(() => Page.FrameIdSchema), "parentId": S.optionalKey(S.suspend(() => Page.FrameIdSchema)), "loaderId": S.suspend(() => Network.LoaderIdSchema), "name": S.optionalKey(S.String), "url": S.String, "urlFragment": S.optionalKey(S.String), "domainAndRegistry": S.String, "securityOrigin": S.String, "securityOriginDetails": S.optionalKey(S.suspend(() => Page.SecurityOriginDetailsSchema)), "mimeType": S.String, "unreachableUrl": S.optionalKey(S.String), "adFrameStatus": S.optionalKey(S.suspend(() => Page.AdFrameStatusSchema)), "secureContextType": S.suspend(() => Page.SecureContextTypeSchema), "crossOriginIsolatedContextType": S.suspend(() => Page.CrossOriginIsolatedContextTypeSchema), "gatedAPIFeatures": S.Array(S.suspend(() => Page.GatedAPIFeaturesSchema)) });
  export function parseFrame(value: unknown): Frame { return decodeProtocol<Frame>("Page.Frame", FrameSchema, value); }
  export type FrameResource = { "url": string; "type": Network.ResourceType; "mimeType": string; "lastModified"?: Network.TimeSinceEpoch; "contentSize"?: number; "failed"?: boolean; "canceled"?: boolean };
  export const FrameResourceSchema: S.ConstraintDecoder<unknown> = S.Struct({ "url": S.String, "type": S.suspend(() => Network.ResourceTypeSchema), "mimeType": S.String, "lastModified": S.optionalKey(S.suspend(() => Network.TimeSinceEpochSchema)), "contentSize": S.optionalKey(S.Finite), "failed": S.optionalKey(S.Boolean), "canceled": S.optionalKey(S.Boolean) });
  export function parseFrameResource(value: unknown): FrameResource { return decodeProtocol<FrameResource>("Page.FrameResource", FrameResourceSchema, value); }
  export type FrameResourceTree = { "frame": Page.Frame; "childFrames"?: Array<Page.FrameResourceTree>; "resources": Array<Page.FrameResource> };
  export const FrameResourceTreeSchema: S.ConstraintDecoder<unknown> = S.Struct({ "frame": S.suspend(() => Page.FrameSchema), "childFrames": S.optionalKey(S.Array(S.suspend(() => Page.FrameResourceTreeSchema))), "resources": S.Array(S.suspend(() => Page.FrameResourceSchema)) });
  export function parseFrameResourceTree(value: unknown): FrameResourceTree { return decodeProtocol<FrameResourceTree>("Page.FrameResourceTree", FrameResourceTreeSchema, value); }
  export type FrameTree = { "frame": Page.Frame; "childFrames"?: Array<Page.FrameTree> };
  export const FrameTreeSchema: S.ConstraintDecoder<unknown> = S.Struct({ "frame": S.suspend(() => Page.FrameSchema), "childFrames": S.optionalKey(S.Array(S.suspend(() => Page.FrameTreeSchema))) });
  export function parseFrameTree(value: unknown): FrameTree { return decodeProtocol<FrameTree>("Page.FrameTree", FrameTreeSchema, value); }
  export type ScriptIdentifier = string;
  export const ScriptIdentifierSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseScriptIdentifier(value: unknown): ScriptIdentifier { return decodeProtocol<ScriptIdentifier>("Page.ScriptIdentifier", ScriptIdentifierSchema, value); }
  export type TransitionType = "link" | "typed" | "address_bar" | "auto_bookmark" | "auto_subframe" | "manual_subframe" | "generated" | "auto_toplevel" | "form_submit" | "reload" | "keyword" | "keyword_generated" | "other";
  export const TransitionTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["link","typed","address_bar","auto_bookmark","auto_subframe","manual_subframe","generated","auto_toplevel","form_submit","reload","keyword","keyword_generated","other"]);
  export function parseTransitionType(value: unknown): TransitionType { return decodeProtocol<TransitionType>("Page.TransitionType", TransitionTypeSchema, value); }
  export type NavigationEntry = { "id": number; "url": string; "userTypedURL": string; "title": string; "transitionType": Page.TransitionType };
  export const NavigationEntrySchema: S.ConstraintDecoder<unknown> = S.Struct({ "id": S.Int, "url": S.String, "userTypedURL": S.String, "title": S.String, "transitionType": S.suspend(() => Page.TransitionTypeSchema) });
  export function parseNavigationEntry(value: unknown): NavigationEntry { return decodeProtocol<NavigationEntry>("Page.NavigationEntry", NavigationEntrySchema, value); }
  export type ScreencastFrameMetadata = { "offsetTop": number; "pageScaleFactor": number; "deviceWidth": number; "deviceHeight": number; "scrollOffsetX": number; "scrollOffsetY": number; "timestamp"?: Network.TimeSinceEpoch };
  export const ScreencastFrameMetadataSchema: S.ConstraintDecoder<unknown> = S.Struct({ "offsetTop": S.Finite, "pageScaleFactor": S.Finite, "deviceWidth": S.Finite, "deviceHeight": S.Finite, "scrollOffsetX": S.Finite, "scrollOffsetY": S.Finite, "timestamp": S.optionalKey(S.suspend(() => Network.TimeSinceEpochSchema)) });
  export function parseScreencastFrameMetadata(value: unknown): ScreencastFrameMetadata { return decodeProtocol<ScreencastFrameMetadata>("Page.ScreencastFrameMetadata", ScreencastFrameMetadataSchema, value); }
  export type DialogType = "alert" | "confirm" | "prompt" | "beforeunload";
  export const DialogTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["alert","confirm","prompt","beforeunload"]);
  export function parseDialogType(value: unknown): DialogType { return decodeProtocol<DialogType>("Page.DialogType", DialogTypeSchema, value); }
  export type AppManifestError = { "message": string; "critical": number; "line": number; "column": number };
  export const AppManifestErrorSchema: S.ConstraintDecoder<unknown> = S.Struct({ "message": S.String, "critical": S.Int, "line": S.Int, "column": S.Int });
  export function parseAppManifestError(value: unknown): AppManifestError { return decodeProtocol<AppManifestError>("Page.AppManifestError", AppManifestErrorSchema, value); }
  export type AppManifestParsedProperties = { "scope": string };
  export const AppManifestParsedPropertiesSchema: S.ConstraintDecoder<unknown> = S.Struct({ "scope": S.String });
  export function parseAppManifestParsedProperties(value: unknown): AppManifestParsedProperties { return decodeProtocol<AppManifestParsedProperties>("Page.AppManifestParsedProperties", AppManifestParsedPropertiesSchema, value); }
  export type LayoutViewport = { "pageX": number; "pageY": number; "clientWidth": number; "clientHeight": number };
  export const LayoutViewportSchema: S.ConstraintDecoder<unknown> = S.Struct({ "pageX": S.Int, "pageY": S.Int, "clientWidth": S.Int, "clientHeight": S.Int });
  export function parseLayoutViewport(value: unknown): LayoutViewport { return decodeProtocol<LayoutViewport>("Page.LayoutViewport", LayoutViewportSchema, value); }
  export type VisualViewport = { "offsetX": number; "offsetY": number; "pageX": number; "pageY": number; "clientWidth": number; "clientHeight": number; "scale": number; "zoom"?: number };
  export const VisualViewportSchema: S.ConstraintDecoder<unknown> = S.Struct({ "offsetX": S.Finite, "offsetY": S.Finite, "pageX": S.Finite, "pageY": S.Finite, "clientWidth": S.Finite, "clientHeight": S.Finite, "scale": S.Finite, "zoom": S.optionalKey(S.Finite) });
  export function parseVisualViewport(value: unknown): VisualViewport { return decodeProtocol<VisualViewport>("Page.VisualViewport", VisualViewportSchema, value); }
  export type Viewport = { "x": number; "y": number; "width": number; "height": number; "scale": number };
  export const ViewportSchema: S.ConstraintDecoder<unknown> = S.Struct({ "x": S.Finite, "y": S.Finite, "width": S.Finite, "height": S.Finite, "scale": S.Finite });
  export function parseViewport(value: unknown): Viewport { return decodeProtocol<Viewport>("Page.Viewport", ViewportSchema, value); }
  export type FontFamilies = { "standard"?: string; "fixed"?: string; "serif"?: string; "sansSerif"?: string; "cursive"?: string; "fantasy"?: string; "math"?: string };
  export const FontFamiliesSchema: S.ConstraintDecoder<unknown> = S.Struct({ "standard": S.optionalKey(S.String), "fixed": S.optionalKey(S.String), "serif": S.optionalKey(S.String), "sansSerif": S.optionalKey(S.String), "cursive": S.optionalKey(S.String), "fantasy": S.optionalKey(S.String), "math": S.optionalKey(S.String) });
  export function parseFontFamilies(value: unknown): FontFamilies { return decodeProtocol<FontFamilies>("Page.FontFamilies", FontFamiliesSchema, value); }
  export type ScriptFontFamilies = { "script": string; "fontFamilies": Page.FontFamilies };
  export const ScriptFontFamiliesSchema: S.ConstraintDecoder<unknown> = S.Struct({ "script": S.String, "fontFamilies": S.suspend(() => Page.FontFamiliesSchema) });
  export function parseScriptFontFamilies(value: unknown): ScriptFontFamilies { return decodeProtocol<ScriptFontFamilies>("Page.ScriptFontFamilies", ScriptFontFamiliesSchema, value); }
  export type FontSizes = { "standard"?: number; "fixed"?: number };
  export const FontSizesSchema: S.ConstraintDecoder<unknown> = S.Struct({ "standard": S.optionalKey(S.Int), "fixed": S.optionalKey(S.Int) });
  export function parseFontSizes(value: unknown): FontSizes { return decodeProtocol<FontSizes>("Page.FontSizes", FontSizesSchema, value); }
  export type ClientNavigationReason = "anchorClick" | "formSubmissionGet" | "formSubmissionPost" | "httpHeaderRefresh" | "initialFrameNavigation" | "metaTagRefresh" | "other" | "pageBlockInterstitial" | "reload" | "scriptInitiated";
  export const ClientNavigationReasonSchema: S.ConstraintDecoder<unknown> = S.Literals(["anchorClick","formSubmissionGet","formSubmissionPost","httpHeaderRefresh","initialFrameNavigation","metaTagRefresh","other","pageBlockInterstitial","reload","scriptInitiated"]);
  export function parseClientNavigationReason(value: unknown): ClientNavigationReason { return decodeProtocol<ClientNavigationReason>("Page.ClientNavigationReason", ClientNavigationReasonSchema, value); }
  export type ClientNavigationDisposition = "currentTab" | "newTab" | "newWindow" | "download";
  export const ClientNavigationDispositionSchema: S.ConstraintDecoder<unknown> = S.Literals(["currentTab","newTab","newWindow","download"]);
  export function parseClientNavigationDisposition(value: unknown): ClientNavigationDisposition { return decodeProtocol<ClientNavigationDisposition>("Page.ClientNavigationDisposition", ClientNavigationDispositionSchema, value); }
  export type InstallabilityErrorArgument = { "name": string; "value": string };
  export const InstallabilityErrorArgumentSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "value": S.String });
  export function parseInstallabilityErrorArgument(value: unknown): InstallabilityErrorArgument { return decodeProtocol<InstallabilityErrorArgument>("Page.InstallabilityErrorArgument", InstallabilityErrorArgumentSchema, value); }
  export type InstallabilityError = { "errorId": string; "errorArguments": Array<Page.InstallabilityErrorArgument> };
  export const InstallabilityErrorSchema: S.ConstraintDecoder<unknown> = S.Struct({ "errorId": S.String, "errorArguments": S.Array(S.suspend(() => Page.InstallabilityErrorArgumentSchema)) });
  export function parseInstallabilityError(value: unknown): InstallabilityError { return decodeProtocol<InstallabilityError>("Page.InstallabilityError", InstallabilityErrorSchema, value); }
  export type ReferrerPolicy = "noReferrer" | "noReferrerWhenDowngrade" | "origin" | "originWhenCrossOrigin" | "sameOrigin" | "strictOrigin" | "strictOriginWhenCrossOrigin" | "unsafeUrl";
  export const ReferrerPolicySchema: S.ConstraintDecoder<unknown> = S.Literals(["noReferrer","noReferrerWhenDowngrade","origin","originWhenCrossOrigin","sameOrigin","strictOrigin","strictOriginWhenCrossOrigin","unsafeUrl"]);
  export function parseReferrerPolicy(value: unknown): ReferrerPolicy { return decodeProtocol<ReferrerPolicy>("Page.ReferrerPolicy", ReferrerPolicySchema, value); }
  export type CompilationCacheParams = { "url": string; "eager"?: boolean };
  export const CompilationCacheParamsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "url": S.String, "eager": S.optionalKey(S.Boolean) });
  export function parseCompilationCacheParams(value: unknown): CompilationCacheParams { return decodeProtocol<CompilationCacheParams>("Page.CompilationCacheParams", CompilationCacheParamsSchema, value); }
  export type FileFilter = { "name"?: string; "accepts"?: Array<string> };
  export const FileFilterSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.optionalKey(S.String), "accepts": S.optionalKey(S.Array(S.String)) });
  export function parseFileFilter(value: unknown): FileFilter { return decodeProtocol<FileFilter>("Page.FileFilter", FileFilterSchema, value); }
  export type FileHandler = { "action": string; "name": string; "icons"?: Array<Page.ImageResource>; "accepts"?: Array<Page.FileFilter>; "launchType": string };
  export const FileHandlerSchema: S.ConstraintDecoder<unknown> = S.Struct({ "action": S.String, "name": S.String, "icons": S.optionalKey(S.Array(S.suspend(() => Page.ImageResourceSchema))), "accepts": S.optionalKey(S.Array(S.suspend(() => Page.FileFilterSchema))), "launchType": S.String });
  export function parseFileHandler(value: unknown): FileHandler { return decodeProtocol<FileHandler>("Page.FileHandler", FileHandlerSchema, value); }
  export type ImageResource = { "url": string; "sizes"?: string; "type"?: string };
  export const ImageResourceSchema: S.ConstraintDecoder<unknown> = S.Struct({ "url": S.String, "sizes": S.optionalKey(S.String), "type": S.optionalKey(S.String) });
  export function parseImageResource(value: unknown): ImageResource { return decodeProtocol<ImageResource>("Page.ImageResource", ImageResourceSchema, value); }
  export type LaunchHandler = { "clientMode": string };
  export const LaunchHandlerSchema: S.ConstraintDecoder<unknown> = S.Struct({ "clientMode": S.String });
  export function parseLaunchHandler(value: unknown): LaunchHandler { return decodeProtocol<LaunchHandler>("Page.LaunchHandler", LaunchHandlerSchema, value); }
  export type ProtocolHandler = { "protocol": string; "url": string };
  export const ProtocolHandlerSchema: S.ConstraintDecoder<unknown> = S.Struct({ "protocol": S.String, "url": S.String });
  export function parseProtocolHandler(value: unknown): ProtocolHandler { return decodeProtocol<ProtocolHandler>("Page.ProtocolHandler", ProtocolHandlerSchema, value); }
  export type RelatedApplication = { "id"?: string; "url": string };
  export const RelatedApplicationSchema: S.ConstraintDecoder<unknown> = S.Struct({ "id": S.optionalKey(S.String), "url": S.String });
  export function parseRelatedApplication(value: unknown): RelatedApplication { return decodeProtocol<RelatedApplication>("Page.RelatedApplication", RelatedApplicationSchema, value); }
  export type ScopeExtension = { "origin": string; "hasOriginWildcard": boolean };
  export const ScopeExtensionSchema: S.ConstraintDecoder<unknown> = S.Struct({ "origin": S.String, "hasOriginWildcard": S.Boolean });
  export function parseScopeExtension(value: unknown): ScopeExtension { return decodeProtocol<ScopeExtension>("Page.ScopeExtension", ScopeExtensionSchema, value); }
  export type Screenshot = { "image": Page.ImageResource; "formFactor": string; "label"?: string };
  export const ScreenshotSchema: S.ConstraintDecoder<unknown> = S.Struct({ "image": S.suspend(() => Page.ImageResourceSchema), "formFactor": S.String, "label": S.optionalKey(S.String) });
  export function parseScreenshot(value: unknown): Screenshot { return decodeProtocol<Screenshot>("Page.Screenshot", ScreenshotSchema, value); }
  export type ShareTarget = { "action": string; "method": string; "enctype": string; "title"?: string; "text"?: string; "url"?: string; "files"?: Array<Page.FileFilter> };
  export const ShareTargetSchema: S.ConstraintDecoder<unknown> = S.Struct({ "action": S.String, "method": S.String, "enctype": S.String, "title": S.optionalKey(S.String), "text": S.optionalKey(S.String), "url": S.optionalKey(S.String), "files": S.optionalKey(S.Array(S.suspend(() => Page.FileFilterSchema))) });
  export function parseShareTarget(value: unknown): ShareTarget { return decodeProtocol<ShareTarget>("Page.ShareTarget", ShareTargetSchema, value); }
  export type Shortcut = { "name": string; "url": string };
  export const ShortcutSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "url": S.String });
  export function parseShortcut(value: unknown): Shortcut { return decodeProtocol<Shortcut>("Page.Shortcut", ShortcutSchema, value); }
  export type WebAppManifest = { "backgroundColor"?: string; "description"?: string; "dir"?: string; "display"?: string; "displayOverrides"?: Array<string>; "fileHandlers"?: Array<Page.FileHandler>; "icons"?: Array<Page.ImageResource>; "id"?: string; "lang"?: string; "launchHandler"?: Page.LaunchHandler; "name"?: string; "orientation"?: string; "preferRelatedApplications"?: boolean; "protocolHandlers"?: Array<Page.ProtocolHandler>; "relatedApplications"?: Array<Page.RelatedApplication>; "scope"?: string; "scopeExtensions"?: Array<Page.ScopeExtension>; "screenshots"?: Array<Page.Screenshot>; "shareTarget"?: Page.ShareTarget; "shortName"?: string; "shortcuts"?: Array<Page.Shortcut>; "startUrl"?: string; "themeColor"?: string };
  export const WebAppManifestSchema: S.ConstraintDecoder<unknown> = S.Struct({ "backgroundColor": S.optionalKey(S.String), "description": S.optionalKey(S.String), "dir": S.optionalKey(S.String), "display": S.optionalKey(S.String), "displayOverrides": S.optionalKey(S.Array(S.String)), "fileHandlers": S.optionalKey(S.Array(S.suspend(() => Page.FileHandlerSchema))), "icons": S.optionalKey(S.Array(S.suspend(() => Page.ImageResourceSchema))), "id": S.optionalKey(S.String), "lang": S.optionalKey(S.String), "launchHandler": S.optionalKey(S.suspend(() => Page.LaunchHandlerSchema)), "name": S.optionalKey(S.String), "orientation": S.optionalKey(S.String), "preferRelatedApplications": S.optionalKey(S.Boolean), "protocolHandlers": S.optionalKey(S.Array(S.suspend(() => Page.ProtocolHandlerSchema))), "relatedApplications": S.optionalKey(S.Array(S.suspend(() => Page.RelatedApplicationSchema))), "scope": S.optionalKey(S.String), "scopeExtensions": S.optionalKey(S.Array(S.suspend(() => Page.ScopeExtensionSchema))), "screenshots": S.optionalKey(S.Array(S.suspend(() => Page.ScreenshotSchema))), "shareTarget": S.optionalKey(S.suspend(() => Page.ShareTargetSchema)), "shortName": S.optionalKey(S.String), "shortcuts": S.optionalKey(S.Array(S.suspend(() => Page.ShortcutSchema))), "startUrl": S.optionalKey(S.String), "themeColor": S.optionalKey(S.String) });
  export function parseWebAppManifest(value: unknown): WebAppManifest { return decodeProtocol<WebAppManifest>("Page.WebAppManifest", WebAppManifestSchema, value); }
  export type NavigationType = "Navigation" | "BackForwardCacheRestore";
  export const NavigationTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["Navigation","BackForwardCacheRestore"]);
  export function parseNavigationType(value: unknown): NavigationType { return decodeProtocol<NavigationType>("Page.NavigationType", NavigationTypeSchema, value); }
  export type BackForwardCacheNotRestoredReason = "NotPrimaryMainFrame" | "BackForwardCacheDisabled" | "RelatedActiveContentsExist" | "HTTPStatusNotOK" | "SchemeNotHTTPOrHTTPS" | "Loading" | "WasGrantedMediaAccess" | "DisableForRenderFrameHostCalled" | "DomainNotAllowed" | "HTTPMethodNotGET" | "SubframeIsNavigating" | "Timeout" | "CacheLimit" | "JavaScriptExecution" | "RendererProcessKilled" | "RendererProcessCrashed" | "SchedulerTrackedFeatureUsed" | "ConflictingBrowsingInstance" | "CacheFlushed" | "ServiceWorkerVersionActivation" | "SessionRestored" | "ServiceWorkerPostMessage" | "EnteredBackForwardCacheBeforeServiceWorkerHostAdded" | "RenderFrameHostReused_SameSite" | "RenderFrameHostReused_CrossSite" | "ServiceWorkerClaim" | "IgnoreEventAndEvict" | "HaveInnerContents" | "TimeoutPuttingInCache" | "BackForwardCacheDisabledByLowMemory" | "BackForwardCacheDisabledByCommandLine" | "NetworkRequestDatapipeDrainedAsBytesConsumer" | "NetworkRequestRedirected" | "NetworkRequestTimeout" | "NetworkExceedsBufferLimit" | "NavigationCancelledWhileRestoring" | "NotMostRecentNavigationEntry" | "BackForwardCacheDisabledForPrerender" | "UserAgentOverrideDiffers" | "ForegroundCacheLimit" | "BrowsingInstanceNotSwapped" | "BackForwardCacheDisabledForDelegate" | "UnloadHandlerExistsInMainFrame" | "UnloadHandlerExistsInSubFrame" | "ServiceWorkerUnregistration" | "CacheControlNoStore" | "CacheControlNoStoreCookieModified" | "CacheControlNoStoreHTTPOnlyCookieModified" | "NoResponseHead" | "Unknown" | "ActivationNavigationsDisallowedForBug1234857" | "ErrorDocument" | "FencedFramesEmbedder" | "CookieDisabled" | "HTTPAuthRequired" | "CookieFlushed" | "BroadcastChannelOnMessage" | "WebViewSettingsChanged" | "WebViewJavaScriptObjectChanged" | "WebViewMessageListenerInjected" | "WebViewSafeBrowsingAllowlistChanged" | "WebViewDocumentStartJavascriptChanged" | "WebSocket" | "WebTransport" | "WebRTC" | "MainResourceHasCacheControlNoStore" | "MainResourceHasCacheControlNoCache" | "SubresourceHasCacheControlNoStore" | "SubresourceHasCacheControlNoCache" | "ContainsPlugins" | "DocumentLoaded" | "OutstandingNetworkRequestOthers" | "RequestedMIDIPermission" | "RequestedAudioCapturePermission" | "RequestedVideoCapturePermission" | "RequestedBackForwardCacheBlockedSensors" | "RequestedBackgroundWorkPermission" | "BroadcastChannel" | "WebXR" | "SharedWorker" | "SharedWorkerMessage" | "SharedWorkerWithNoActiveClient" | "WebLocks" | "WebHID" | "WebBluetooth" | "WebShare" | "RequestedStorageAccessGrant" | "WebNfc" | "OutstandingNetworkRequestFetch" | "OutstandingNetworkRequestXHR" | "AppBanner" | "Printing" | "WebDatabase" | "PictureInPicture" | "SpeechRecognizer" | "IdleManager" | "PaymentManager" | "SpeechSynthesis" | "KeyboardLock" | "WebOTPService" | "OutstandingNetworkRequestDirectSocket" | "InjectedJavascript" | "InjectedStyleSheet" | "KeepaliveRequest" | "IndexedDBEvent" | "Dummy" | "JsNetworkRequestReceivedCacheControlNoStoreResource" | "WebRTCUsedWithCCNS" | "WebTransportUsedWithCCNS" | "WebSocketUsedWithCCNS" | "SmartCard" | "LiveMediaStreamTrack" | "UnloadHandler" | "ParserAborted" | "ContentSecurityHandler" | "ContentWebAuthenticationAPI" | "ContentFileChooser" | "ContentSerial" | "ContentFileSystemAccess" | "ContentMediaDevicesDispatcherHost" | "ContentWebBluetooth" | "ContentWebUSB" | "ContentMediaSessionService" | "ContentScreenReader" | "ContentDiscarded" | "EmbedderPopupBlockerTabHelper" | "EmbedderSafeBrowsingTriggeredPopupBlocker" | "EmbedderSafeBrowsingThreatDetails" | "EmbedderAppBannerManager" | "EmbedderDomDistillerViewerSource" | "EmbedderDomDistillerSelfDeletingRequestDelegate" | "EmbedderOomInterventionTabHelper" | "EmbedderOfflinePage" | "EmbedderChromePasswordManagerClientBindCredentialManager" | "EmbedderPermissionRequestManager" | "EmbedderModalDialog" | "EmbedderExtensions" | "EmbedderExtensionMessaging" | "EmbedderExtensionMessagingForOpenPort" | "EmbedderExtensionSentMessageToCachedFrame" | "RequestedByWebViewClient" | "PostMessageByWebViewClient" | "CacheControlNoStoreDeviceBoundSessionTerminated" | "CacheLimitPrunedOnModerateMemoryPressure" | "CacheLimitPrunedOnCriticalMemoryPressure";
  export const BackForwardCacheNotRestoredReasonSchema: S.ConstraintDecoder<unknown> = S.Literals(["NotPrimaryMainFrame","BackForwardCacheDisabled","RelatedActiveContentsExist","HTTPStatusNotOK","SchemeNotHTTPOrHTTPS","Loading","WasGrantedMediaAccess","DisableForRenderFrameHostCalled","DomainNotAllowed","HTTPMethodNotGET","SubframeIsNavigating","Timeout","CacheLimit","JavaScriptExecution","RendererProcessKilled","RendererProcessCrashed","SchedulerTrackedFeatureUsed","ConflictingBrowsingInstance","CacheFlushed","ServiceWorkerVersionActivation","SessionRestored","ServiceWorkerPostMessage","EnteredBackForwardCacheBeforeServiceWorkerHostAdded","RenderFrameHostReused_SameSite","RenderFrameHostReused_CrossSite","ServiceWorkerClaim","IgnoreEventAndEvict","HaveInnerContents","TimeoutPuttingInCache","BackForwardCacheDisabledByLowMemory","BackForwardCacheDisabledByCommandLine","NetworkRequestDatapipeDrainedAsBytesConsumer","NetworkRequestRedirected","NetworkRequestTimeout","NetworkExceedsBufferLimit","NavigationCancelledWhileRestoring","NotMostRecentNavigationEntry","BackForwardCacheDisabledForPrerender","UserAgentOverrideDiffers","ForegroundCacheLimit","BrowsingInstanceNotSwapped","BackForwardCacheDisabledForDelegate","UnloadHandlerExistsInMainFrame","UnloadHandlerExistsInSubFrame","ServiceWorkerUnregistration","CacheControlNoStore","CacheControlNoStoreCookieModified","CacheControlNoStoreHTTPOnlyCookieModified","NoResponseHead","Unknown","ActivationNavigationsDisallowedForBug1234857","ErrorDocument","FencedFramesEmbedder","CookieDisabled","HTTPAuthRequired","CookieFlushed","BroadcastChannelOnMessage","WebViewSettingsChanged","WebViewJavaScriptObjectChanged","WebViewMessageListenerInjected","WebViewSafeBrowsingAllowlistChanged","WebViewDocumentStartJavascriptChanged","WebSocket","WebTransport","WebRTC","MainResourceHasCacheControlNoStore","MainResourceHasCacheControlNoCache","SubresourceHasCacheControlNoStore","SubresourceHasCacheControlNoCache","ContainsPlugins","DocumentLoaded","OutstandingNetworkRequestOthers","RequestedMIDIPermission","RequestedAudioCapturePermission","RequestedVideoCapturePermission","RequestedBackForwardCacheBlockedSensors","RequestedBackgroundWorkPermission","BroadcastChannel","WebXR","SharedWorker","SharedWorkerMessage","SharedWorkerWithNoActiveClient","WebLocks","WebHID","WebBluetooth","WebShare","RequestedStorageAccessGrant","WebNfc","OutstandingNetworkRequestFetch","OutstandingNetworkRequestXHR","AppBanner","Printing","WebDatabase","PictureInPicture","SpeechRecognizer","IdleManager","PaymentManager","SpeechSynthesis","KeyboardLock","WebOTPService","OutstandingNetworkRequestDirectSocket","InjectedJavascript","InjectedStyleSheet","KeepaliveRequest","IndexedDBEvent","Dummy","JsNetworkRequestReceivedCacheControlNoStoreResource","WebRTCUsedWithCCNS","WebTransportUsedWithCCNS","WebSocketUsedWithCCNS","SmartCard","LiveMediaStreamTrack","UnloadHandler","ParserAborted","ContentSecurityHandler","ContentWebAuthenticationAPI","ContentFileChooser","ContentSerial","ContentFileSystemAccess","ContentMediaDevicesDispatcherHost","ContentWebBluetooth","ContentWebUSB","ContentMediaSessionService","ContentScreenReader","ContentDiscarded","EmbedderPopupBlockerTabHelper","EmbedderSafeBrowsingTriggeredPopupBlocker","EmbedderSafeBrowsingThreatDetails","EmbedderAppBannerManager","EmbedderDomDistillerViewerSource","EmbedderDomDistillerSelfDeletingRequestDelegate","EmbedderOomInterventionTabHelper","EmbedderOfflinePage","EmbedderChromePasswordManagerClientBindCredentialManager","EmbedderPermissionRequestManager","EmbedderModalDialog","EmbedderExtensions","EmbedderExtensionMessaging","EmbedderExtensionMessagingForOpenPort","EmbedderExtensionSentMessageToCachedFrame","RequestedByWebViewClient","PostMessageByWebViewClient","CacheControlNoStoreDeviceBoundSessionTerminated","CacheLimitPrunedOnModerateMemoryPressure","CacheLimitPrunedOnCriticalMemoryPressure"]);
  export function parseBackForwardCacheNotRestoredReason(value: unknown): BackForwardCacheNotRestoredReason { return decodeProtocol<BackForwardCacheNotRestoredReason>("Page.BackForwardCacheNotRestoredReason", BackForwardCacheNotRestoredReasonSchema, value); }
  export type BackForwardCacheNotRestoredReasonType = "SupportPending" | "PageSupportNeeded" | "Circumstantial";
  export const BackForwardCacheNotRestoredReasonTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["SupportPending","PageSupportNeeded","Circumstantial"]);
  export function parseBackForwardCacheNotRestoredReasonType(value: unknown): BackForwardCacheNotRestoredReasonType { return decodeProtocol<BackForwardCacheNotRestoredReasonType>("Page.BackForwardCacheNotRestoredReasonType", BackForwardCacheNotRestoredReasonTypeSchema, value); }
  export type BackForwardCacheBlockingDetails = { "url"?: string; "function"?: string; "lineNumber": number; "columnNumber": number };
  export const BackForwardCacheBlockingDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "url": S.optionalKey(S.String), "function": S.optionalKey(S.String), "lineNumber": S.Int, "columnNumber": S.Int });
  export function parseBackForwardCacheBlockingDetails(value: unknown): BackForwardCacheBlockingDetails { return decodeProtocol<BackForwardCacheBlockingDetails>("Page.BackForwardCacheBlockingDetails", BackForwardCacheBlockingDetailsSchema, value); }
  export type BackForwardCacheNotRestoredExplanation = { "type": Page.BackForwardCacheNotRestoredReasonType; "reason": Page.BackForwardCacheNotRestoredReason; "context"?: string; "details"?: Array<Page.BackForwardCacheBlockingDetails> };
  export const BackForwardCacheNotRestoredExplanationSchema: S.ConstraintDecoder<unknown> = S.Struct({ "type": S.suspend(() => Page.BackForwardCacheNotRestoredReasonTypeSchema), "reason": S.suspend(() => Page.BackForwardCacheNotRestoredReasonSchema), "context": S.optionalKey(S.String), "details": S.optionalKey(S.Array(S.suspend(() => Page.BackForwardCacheBlockingDetailsSchema))) });
  export function parseBackForwardCacheNotRestoredExplanation(value: unknown): BackForwardCacheNotRestoredExplanation { return decodeProtocol<BackForwardCacheNotRestoredExplanation>("Page.BackForwardCacheNotRestoredExplanation", BackForwardCacheNotRestoredExplanationSchema, value); }
  export type BackForwardCacheNotRestoredExplanationTree = { "url": string; "explanations": Array<Page.BackForwardCacheNotRestoredExplanation>; "children": Array<Page.BackForwardCacheNotRestoredExplanationTree> };
  export const BackForwardCacheNotRestoredExplanationTreeSchema: S.ConstraintDecoder<unknown> = S.Struct({ "url": S.String, "explanations": S.Array(S.suspend(() => Page.BackForwardCacheNotRestoredExplanationSchema)), "children": S.Array(S.suspend(() => Page.BackForwardCacheNotRestoredExplanationTreeSchema)) });
  export function parseBackForwardCacheNotRestoredExplanationTree(value: unknown): BackForwardCacheNotRestoredExplanationTree { return decodeProtocol<BackForwardCacheNotRestoredExplanationTree>("Page.BackForwardCacheNotRestoredExplanationTree", BackForwardCacheNotRestoredExplanationTreeSchema, value); }
  export type AddScriptToEvaluateOnLoadParams = { "scriptSource": string };
  export type AddScriptToEvaluateOnLoadResult = { "identifier": Page.ScriptIdentifier };
  const AddScriptToEvaluateOnLoadResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "identifier": S.suspend(() => Page.ScriptIdentifierSchema) });
  export function addScriptToEvaluateOnLoad(params: AddScriptToEvaluateOnLoadParams): CdpCommand<AddScriptToEvaluateOnLoadResult> { return cdpCommand<AddScriptToEvaluateOnLoadResult>("Page.addScriptToEvaluateOnLoad", params, AddScriptToEvaluateOnLoadResultSchema); }
  export type AddScriptToEvaluateOnNewDocumentParams = { "source": string; "worldName"?: string; "includeCommandLineAPI"?: boolean; "runImmediately"?: boolean };
  export type AddScriptToEvaluateOnNewDocumentResult = { "identifier": Page.ScriptIdentifier };
  const AddScriptToEvaluateOnNewDocumentResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "identifier": S.suspend(() => Page.ScriptIdentifierSchema) });
  export function addScriptToEvaluateOnNewDocument(params: AddScriptToEvaluateOnNewDocumentParams): CdpCommand<AddScriptToEvaluateOnNewDocumentResult> { return cdpCommand<AddScriptToEvaluateOnNewDocumentResult>("Page.addScriptToEvaluateOnNewDocument", params, AddScriptToEvaluateOnNewDocumentResultSchema); }
  export type BringToFrontParams = {  };
  export type BringToFrontResult = {  };
  const BringToFrontResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function bringToFront(params: BringToFrontParams = {}): CdpCommand<BringToFrontResult> { return cdpCommand<BringToFrontResult>("Page.bringToFront", params, BringToFrontResultSchema); }
  export type CaptureScreenshotParams = { "format"?: "jpeg" | "png" | "webp"; "quality"?: number; "clip"?: Page.Viewport; "fromSurface"?: boolean; "captureBeyondViewport"?: boolean; "optimizeForSpeed"?: boolean };
  export type CaptureScreenshotResult = { "data": string };
  const CaptureScreenshotResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "data": S.String });
  export function captureScreenshot(params: CaptureScreenshotParams = {}): CdpCommand<CaptureScreenshotResult> { return cdpCommand<CaptureScreenshotResult>("Page.captureScreenshot", params, CaptureScreenshotResultSchema); }
  export type CaptureSnapshotParams = { "format"?: "mhtml" };
  export type CaptureSnapshotResult = { "data": string };
  const CaptureSnapshotResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "data": S.String });
  export function captureSnapshot(params: CaptureSnapshotParams = {}): CdpCommand<CaptureSnapshotResult> { return cdpCommand<CaptureSnapshotResult>("Page.captureSnapshot", params, CaptureSnapshotResultSchema); }
  export type ClearDeviceMetricsOverrideParams = {  };
  export type ClearDeviceMetricsOverrideResult = {  };
  const ClearDeviceMetricsOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function clearDeviceMetricsOverride(params: ClearDeviceMetricsOverrideParams = {}): CdpCommand<ClearDeviceMetricsOverrideResult> { return cdpCommand<ClearDeviceMetricsOverrideResult>("Page.clearDeviceMetricsOverride", params, ClearDeviceMetricsOverrideResultSchema); }
  export type ClearDeviceOrientationOverrideParams = {  };
  export type ClearDeviceOrientationOverrideResult = {  };
  const ClearDeviceOrientationOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function clearDeviceOrientationOverride(params: ClearDeviceOrientationOverrideParams = {}): CdpCommand<ClearDeviceOrientationOverrideResult> { return cdpCommand<ClearDeviceOrientationOverrideResult>("Page.clearDeviceOrientationOverride", params, ClearDeviceOrientationOverrideResultSchema); }
  export type ClearGeolocationOverrideParams = {  };
  export type ClearGeolocationOverrideResult = {  };
  const ClearGeolocationOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function clearGeolocationOverride(params: ClearGeolocationOverrideParams = {}): CdpCommand<ClearGeolocationOverrideResult> { return cdpCommand<ClearGeolocationOverrideResult>("Page.clearGeolocationOverride", params, ClearGeolocationOverrideResultSchema); }
  export type CreateIsolatedWorldParams = { "frameId": Page.FrameId; "worldName"?: string; "grantUniveralAccess"?: boolean };
  export type CreateIsolatedWorldResult = { "executionContextId": Runtime.ExecutionContextId };
  const CreateIsolatedWorldResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "executionContextId": S.suspend(() => Runtime.ExecutionContextIdSchema) });
  export function createIsolatedWorld(params: CreateIsolatedWorldParams): CdpCommand<CreateIsolatedWorldResult> { return cdpCommand<CreateIsolatedWorldResult>("Page.createIsolatedWorld", params, CreateIsolatedWorldResultSchema); }
  export type DeleteCookieParams = { "cookieName": string; "url": string };
  export type DeleteCookieResult = {  };
  const DeleteCookieResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function deleteCookie(params: DeleteCookieParams): CdpCommand<DeleteCookieResult> { return cdpCommand<DeleteCookieResult>("Page.deleteCookie", params, DeleteCookieResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("Page.disable", params, DisableResultSchema); }
  export type EnableParams = { "enableFileChooserOpenedEvent"?: boolean };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("Page.enable", params, EnableResultSchema); }
  export type GetAppManifestParams = { "manifestId"?: string };
  export type GetAppManifestResult = { "url": string; "errors": Array<Page.AppManifestError>; "data"?: string; "parsed"?: Page.AppManifestParsedProperties; "manifest": Page.WebAppManifest };
  const GetAppManifestResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "url": S.String, "errors": S.Array(S.suspend(() => Page.AppManifestErrorSchema)), "data": S.optionalKey(S.String), "parsed": S.optionalKey(S.suspend(() => Page.AppManifestParsedPropertiesSchema)), "manifest": S.suspend(() => Page.WebAppManifestSchema) });
  export function getAppManifest(params: GetAppManifestParams = {}): CdpCommand<GetAppManifestResult> { return cdpCommand<GetAppManifestResult>("Page.getAppManifest", params, GetAppManifestResultSchema); }
  export type GetInstallabilityErrorsParams = {  };
  export type GetInstallabilityErrorsResult = { "installabilityErrors": Array<Page.InstallabilityError> };
  const GetInstallabilityErrorsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "installabilityErrors": S.Array(S.suspend(() => Page.InstallabilityErrorSchema)) });
  export function getInstallabilityErrors(params: GetInstallabilityErrorsParams = {}): CdpCommand<GetInstallabilityErrorsResult> { return cdpCommand<GetInstallabilityErrorsResult>("Page.getInstallabilityErrors", params, GetInstallabilityErrorsResultSchema); }
  export type GetManifestIconsParams = {  };
  export type GetManifestIconsResult = { "primaryIcon"?: string };
  const GetManifestIconsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "primaryIcon": S.optionalKey(S.String) });
  export function getManifestIcons(params: GetManifestIconsParams = {}): CdpCommand<GetManifestIconsResult> { return cdpCommand<GetManifestIconsResult>("Page.getManifestIcons", params, GetManifestIconsResultSchema); }
  export type GetAppIdParams = {  };
  export type GetAppIdResult = { "appId"?: string; "recommendedId"?: string };
  const GetAppIdResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "appId": S.optionalKey(S.String), "recommendedId": S.optionalKey(S.String) });
  export function getAppId(params: GetAppIdParams = {}): CdpCommand<GetAppIdResult> { return cdpCommand<GetAppIdResult>("Page.getAppId", params, GetAppIdResultSchema); }
  export type GetAdScriptAncestryParams = { "frameId": Page.FrameId };
  export type GetAdScriptAncestryResult = { "adScriptAncestry"?: Page.AdScriptAncestry };
  const GetAdScriptAncestryResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "adScriptAncestry": S.optionalKey(S.suspend(() => Page.AdScriptAncestrySchema)) });
  export function getAdScriptAncestry(params: GetAdScriptAncestryParams): CdpCommand<GetAdScriptAncestryResult> { return cdpCommand<GetAdScriptAncestryResult>("Page.getAdScriptAncestry", params, GetAdScriptAncestryResultSchema); }
  export type GetFrameTreeParams = {  };
  export type GetFrameTreeResult = { "frameTree": Page.FrameTree };
  const GetFrameTreeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "frameTree": S.suspend(() => Page.FrameTreeSchema) });
  export function getFrameTree(params: GetFrameTreeParams = {}): CdpCommand<GetFrameTreeResult> { return cdpCommand<GetFrameTreeResult>("Page.getFrameTree", params, GetFrameTreeResultSchema); }
  export type GetLayoutMetricsParams = {  };
  export type GetLayoutMetricsResult = { "layoutViewport": Page.LayoutViewport; "visualViewport": Page.VisualViewport; "contentSize": DOM.Rect; "cssLayoutViewport": Page.LayoutViewport; "cssVisualViewport": Page.VisualViewport; "cssContentSize": DOM.Rect };
  const GetLayoutMetricsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "layoutViewport": S.suspend(() => Page.LayoutViewportSchema), "visualViewport": S.suspend(() => Page.VisualViewportSchema), "contentSize": S.suspend(() => DOM.RectSchema), "cssLayoutViewport": S.suspend(() => Page.LayoutViewportSchema), "cssVisualViewport": S.suspend(() => Page.VisualViewportSchema), "cssContentSize": S.suspend(() => DOM.RectSchema) });
  export function getLayoutMetrics(params: GetLayoutMetricsParams = {}): CdpCommand<GetLayoutMetricsResult> { return cdpCommand<GetLayoutMetricsResult>("Page.getLayoutMetrics", params, GetLayoutMetricsResultSchema); }
  export type GetNavigationHistoryParams = {  };
  export type GetNavigationHistoryResult = { "currentIndex": number; "entries": Array<Page.NavigationEntry> };
  const GetNavigationHistoryResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "currentIndex": S.Int, "entries": S.Array(S.suspend(() => Page.NavigationEntrySchema)) });
  export function getNavigationHistory(params: GetNavigationHistoryParams = {}): CdpCommand<GetNavigationHistoryResult> { return cdpCommand<GetNavigationHistoryResult>("Page.getNavigationHistory", params, GetNavigationHistoryResultSchema); }
  export type ResetNavigationHistoryParams = {  };
  export type ResetNavigationHistoryResult = {  };
  const ResetNavigationHistoryResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function resetNavigationHistory(params: ResetNavigationHistoryParams = {}): CdpCommand<ResetNavigationHistoryResult> { return cdpCommand<ResetNavigationHistoryResult>("Page.resetNavigationHistory", params, ResetNavigationHistoryResultSchema); }
  export type GetResourceContentParams = { "frameId": Page.FrameId; "url": string };
  export type GetResourceContentResult = { "content": string; "base64Encoded": boolean };
  const GetResourceContentResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "content": S.String, "base64Encoded": S.Boolean });
  export function getResourceContent(params: GetResourceContentParams): CdpCommand<GetResourceContentResult> { return cdpCommand<GetResourceContentResult>("Page.getResourceContent", params, GetResourceContentResultSchema); }
  export type GetResourceTreeParams = {  };
  export type GetResourceTreeResult = { "frameTree": Page.FrameResourceTree };
  const GetResourceTreeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "frameTree": S.suspend(() => Page.FrameResourceTreeSchema) });
  export function getResourceTree(params: GetResourceTreeParams = {}): CdpCommand<GetResourceTreeResult> { return cdpCommand<GetResourceTreeResult>("Page.getResourceTree", params, GetResourceTreeResultSchema); }
  export type HandleJavaScriptDialogParams = { "accept": boolean; "promptText"?: string };
  export type HandleJavaScriptDialogResult = {  };
  const HandleJavaScriptDialogResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function handleJavaScriptDialog(params: HandleJavaScriptDialogParams): CdpCommand<HandleJavaScriptDialogResult> { return cdpCommand<HandleJavaScriptDialogResult>("Page.handleJavaScriptDialog", params, HandleJavaScriptDialogResultSchema); }
  export type NavigateParams = { "url": string; "referrer"?: string; "transitionType"?: Page.TransitionType; "frameId"?: Page.FrameId; "referrerPolicy"?: Page.ReferrerPolicy };
  export type NavigateResult = { "frameId": Page.FrameId; "loaderId"?: Network.LoaderId; "errorText"?: string; "isDownload"?: boolean };
  const NavigateResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "frameId": S.suspend(() => Page.FrameIdSchema), "loaderId": S.optionalKey(S.suspend(() => Network.LoaderIdSchema)), "errorText": S.optionalKey(S.String), "isDownload": S.optionalKey(S.Boolean) });
  export function navigate(params: NavigateParams): CdpCommand<NavigateResult> { return cdpCommand<NavigateResult>("Page.navigate", params, NavigateResultSchema); }
  export type NavigateToHistoryEntryParams = { "entryId": number };
  export type NavigateToHistoryEntryResult = {  };
  const NavigateToHistoryEntryResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function navigateToHistoryEntry(params: NavigateToHistoryEntryParams): CdpCommand<NavigateToHistoryEntryResult> { return cdpCommand<NavigateToHistoryEntryResult>("Page.navigateToHistoryEntry", params, NavigateToHistoryEntryResultSchema); }
  export type PrintToPDFParams = { "landscape"?: boolean; "displayHeaderFooter"?: boolean; "printBackground"?: boolean; "scale"?: number; "paperWidth"?: number; "paperHeight"?: number; "marginTop"?: number; "marginBottom"?: number; "marginLeft"?: number; "marginRight"?: number; "pageRanges"?: string; "headerTemplate"?: string; "footerTemplate"?: string; "preferCSSPageSize"?: boolean; "transferMode"?: "ReturnAsBase64" | "ReturnAsStream"; "generateTaggedPDF"?: boolean; "generateDocumentOutline"?: boolean };
  export type PrintToPDFResult = { "data": string; "stream"?: IO.StreamHandle };
  const PrintToPDFResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "data": S.String, "stream": S.optionalKey(S.suspend(() => IO.StreamHandleSchema)) });
  export function printToPDF(params: PrintToPDFParams = {}): CdpCommand<PrintToPDFResult> { return cdpCommand<PrintToPDFResult>("Page.printToPDF", params, PrintToPDFResultSchema); }
  export type ReloadParams = { "ignoreCache"?: boolean; "scriptToEvaluateOnLoad"?: string; "loaderId"?: Network.LoaderId };
  export type ReloadResult = {  };
  const ReloadResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function reload(params: ReloadParams = {}): CdpCommand<ReloadResult> { return cdpCommand<ReloadResult>("Page.reload", params, ReloadResultSchema); }
  export type RemoveScriptToEvaluateOnLoadParams = { "identifier": Page.ScriptIdentifier };
  export type RemoveScriptToEvaluateOnLoadResult = {  };
  const RemoveScriptToEvaluateOnLoadResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function removeScriptToEvaluateOnLoad(params: RemoveScriptToEvaluateOnLoadParams): CdpCommand<RemoveScriptToEvaluateOnLoadResult> { return cdpCommand<RemoveScriptToEvaluateOnLoadResult>("Page.removeScriptToEvaluateOnLoad", params, RemoveScriptToEvaluateOnLoadResultSchema); }
  export type RemoveScriptToEvaluateOnNewDocumentParams = { "identifier": Page.ScriptIdentifier };
  export type RemoveScriptToEvaluateOnNewDocumentResult = {  };
  const RemoveScriptToEvaluateOnNewDocumentResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function removeScriptToEvaluateOnNewDocument(params: RemoveScriptToEvaluateOnNewDocumentParams): CdpCommand<RemoveScriptToEvaluateOnNewDocumentResult> { return cdpCommand<RemoveScriptToEvaluateOnNewDocumentResult>("Page.removeScriptToEvaluateOnNewDocument", params, RemoveScriptToEvaluateOnNewDocumentResultSchema); }
  export type ScreencastFrameAckParams = { "sessionId": number };
  export type ScreencastFrameAckResult = {  };
  const ScreencastFrameAckResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function screencastFrameAck(params: ScreencastFrameAckParams): CdpCommand<ScreencastFrameAckResult> { return cdpCommand<ScreencastFrameAckResult>("Page.screencastFrameAck", params, ScreencastFrameAckResultSchema); }
  export type SearchInResourceParams = { "frameId": Page.FrameId; "url": string; "query": string; "caseSensitive"?: boolean; "isRegex"?: boolean };
  export type SearchInResourceResult = { "result": Array<Debugger.SearchMatch> };
  const SearchInResourceResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "result": S.Array(S.suspend(() => Debugger.SearchMatchSchema)) });
  export function searchInResource(params: SearchInResourceParams): CdpCommand<SearchInResourceResult> { return cdpCommand<SearchInResourceResult>("Page.searchInResource", params, SearchInResourceResultSchema); }
  export type SetAdBlockingEnabledParams = { "enabled": boolean };
  export type SetAdBlockingEnabledResult = {  };
  const SetAdBlockingEnabledResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setAdBlockingEnabled(params: SetAdBlockingEnabledParams): CdpCommand<SetAdBlockingEnabledResult> { return cdpCommand<SetAdBlockingEnabledResult>("Page.setAdBlockingEnabled", params, SetAdBlockingEnabledResultSchema); }
  export type SetBypassCSPParams = { "enabled": boolean };
  export type SetBypassCSPResult = {  };
  const SetBypassCSPResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setBypassCSP(params: SetBypassCSPParams): CdpCommand<SetBypassCSPResult> { return cdpCommand<SetBypassCSPResult>("Page.setBypassCSP", params, SetBypassCSPResultSchema); }
  export type GetPermissionsPolicyStateParams = { "frameId": Page.FrameId };
  export type GetPermissionsPolicyStateResult = { "states": Array<Page.PermissionsPolicyFeatureState> };
  const GetPermissionsPolicyStateResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "states": S.Array(S.suspend(() => Page.PermissionsPolicyFeatureStateSchema)) });
  export function getPermissionsPolicyState(params: GetPermissionsPolicyStateParams): CdpCommand<GetPermissionsPolicyStateResult> { return cdpCommand<GetPermissionsPolicyStateResult>("Page.getPermissionsPolicyState", params, GetPermissionsPolicyStateResultSchema); }
  export type GetOriginTrialsParams = { "frameId": Page.FrameId };
  export type GetOriginTrialsResult = { "originTrials": Array<Page.OriginTrial> };
  const GetOriginTrialsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "originTrials": S.Array(S.suspend(() => Page.OriginTrialSchema)) });
  export function getOriginTrials(params: GetOriginTrialsParams): CdpCommand<GetOriginTrialsResult> { return cdpCommand<GetOriginTrialsResult>("Page.getOriginTrials", params, GetOriginTrialsResultSchema); }
  export type SetDeviceMetricsOverrideParams = { "width": number; "height": number; "deviceScaleFactor": number; "mobile": boolean; "scale"?: number; "screenWidth"?: number; "screenHeight"?: number; "positionX"?: number; "positionY"?: number; "dontSetVisibleSize"?: boolean; "screenOrientation"?: Emulation.ScreenOrientation; "viewport"?: Page.Viewport };
  export type SetDeviceMetricsOverrideResult = {  };
  const SetDeviceMetricsOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setDeviceMetricsOverride(params: SetDeviceMetricsOverrideParams): CdpCommand<SetDeviceMetricsOverrideResult> { return cdpCommand<SetDeviceMetricsOverrideResult>("Page.setDeviceMetricsOverride", params, SetDeviceMetricsOverrideResultSchema); }
  export type SetDeviceOrientationOverrideParams = { "alpha": number; "beta": number; "gamma": number };
  export type SetDeviceOrientationOverrideResult = {  };
  const SetDeviceOrientationOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setDeviceOrientationOverride(params: SetDeviceOrientationOverrideParams): CdpCommand<SetDeviceOrientationOverrideResult> { return cdpCommand<SetDeviceOrientationOverrideResult>("Page.setDeviceOrientationOverride", params, SetDeviceOrientationOverrideResultSchema); }
  export type SetFontFamiliesParams = { "fontFamilies": Page.FontFamilies; "forScripts"?: Array<Page.ScriptFontFamilies> };
  export type SetFontFamiliesResult = {  };
  const SetFontFamiliesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setFontFamilies(params: SetFontFamiliesParams): CdpCommand<SetFontFamiliesResult> { return cdpCommand<SetFontFamiliesResult>("Page.setFontFamilies", params, SetFontFamiliesResultSchema); }
  export type SetFontSizesParams = { "fontSizes": Page.FontSizes };
  export type SetFontSizesResult = {  };
  const SetFontSizesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setFontSizes(params: SetFontSizesParams): CdpCommand<SetFontSizesResult> { return cdpCommand<SetFontSizesResult>("Page.setFontSizes", params, SetFontSizesResultSchema); }
  export type SetDocumentContentParams = { "frameId": Page.FrameId; "html": string };
  export type SetDocumentContentResult = {  };
  const SetDocumentContentResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setDocumentContent(params: SetDocumentContentParams): CdpCommand<SetDocumentContentResult> { return cdpCommand<SetDocumentContentResult>("Page.setDocumentContent", params, SetDocumentContentResultSchema); }
  export type SetDownloadBehaviorParams = { "behavior": "deny" | "allow" | "default"; "downloadPath"?: string };
  export type SetDownloadBehaviorResult = {  };
  const SetDownloadBehaviorResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setDownloadBehavior(params: SetDownloadBehaviorParams): CdpCommand<SetDownloadBehaviorResult> { return cdpCommand<SetDownloadBehaviorResult>("Page.setDownloadBehavior", params, SetDownloadBehaviorResultSchema); }
  export type SetGeolocationOverrideParams = { "latitude"?: number; "longitude"?: number; "accuracy"?: number };
  export type SetGeolocationOverrideResult = {  };
  const SetGeolocationOverrideResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setGeolocationOverride(params: SetGeolocationOverrideParams = {}): CdpCommand<SetGeolocationOverrideResult> { return cdpCommand<SetGeolocationOverrideResult>("Page.setGeolocationOverride", params, SetGeolocationOverrideResultSchema); }
  export type SetLifecycleEventsEnabledParams = { "enabled": boolean };
  export type SetLifecycleEventsEnabledResult = {  };
  const SetLifecycleEventsEnabledResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setLifecycleEventsEnabled(params: SetLifecycleEventsEnabledParams): CdpCommand<SetLifecycleEventsEnabledResult> { return cdpCommand<SetLifecycleEventsEnabledResult>("Page.setLifecycleEventsEnabled", params, SetLifecycleEventsEnabledResultSchema); }
  export type SetTouchEmulationEnabledParams = { "enabled": boolean; "configuration"?: "mobile" | "desktop" };
  export type SetTouchEmulationEnabledResult = {  };
  const SetTouchEmulationEnabledResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setTouchEmulationEnabled(params: SetTouchEmulationEnabledParams): CdpCommand<SetTouchEmulationEnabledResult> { return cdpCommand<SetTouchEmulationEnabledResult>("Page.setTouchEmulationEnabled", params, SetTouchEmulationEnabledResultSchema); }
  export type StartScreencastParams = { "format"?: "jpeg" | "png"; "quality"?: number; "maxWidth"?: number; "maxHeight"?: number; "everyNthFrame"?: number };
  export type StartScreencastResult = {  };
  const StartScreencastResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function startScreencast(params: StartScreencastParams = {}): CdpCommand<StartScreencastResult> { return cdpCommand<StartScreencastResult>("Page.startScreencast", params, StartScreencastResultSchema); }
  export type StopLoadingParams = {  };
  export type StopLoadingResult = {  };
  const StopLoadingResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function stopLoading(params: StopLoadingParams = {}): CdpCommand<StopLoadingResult> { return cdpCommand<StopLoadingResult>("Page.stopLoading", params, StopLoadingResultSchema); }
  export type CrashParams = {  };
  export type CrashResult = {  };
  const CrashResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function crash(params: CrashParams = {}): CdpCommand<CrashResult> { return cdpCommand<CrashResult>("Page.crash", params, CrashResultSchema); }
  export type CloseParams = {  };
  export type CloseResult = {  };
  const CloseResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function close(params: CloseParams = {}): CdpCommand<CloseResult> { return cdpCommand<CloseResult>("Page.close", params, CloseResultSchema); }
  export type SetWebLifecycleStateParams = { "state": "frozen" | "active" };
  export type SetWebLifecycleStateResult = {  };
  const SetWebLifecycleStateResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setWebLifecycleState(params: SetWebLifecycleStateParams): CdpCommand<SetWebLifecycleStateResult> { return cdpCommand<SetWebLifecycleStateResult>("Page.setWebLifecycleState", params, SetWebLifecycleStateResultSchema); }
  export type StopScreencastParams = {  };
  export type StopScreencastResult = {  };
  const StopScreencastResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function stopScreencast(params: StopScreencastParams = {}): CdpCommand<StopScreencastResult> { return cdpCommand<StopScreencastResult>("Page.stopScreencast", params, StopScreencastResultSchema); }
  export type ProduceCompilationCacheParams = { "scripts": Array<Page.CompilationCacheParams> };
  export type ProduceCompilationCacheResult = {  };
  const ProduceCompilationCacheResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function produceCompilationCache(params: ProduceCompilationCacheParams): CdpCommand<ProduceCompilationCacheResult> { return cdpCommand<ProduceCompilationCacheResult>("Page.produceCompilationCache", params, ProduceCompilationCacheResultSchema); }
  export type AddCompilationCacheParams = { "url": string; "data": string };
  export type AddCompilationCacheResult = {  };
  const AddCompilationCacheResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function addCompilationCache(params: AddCompilationCacheParams): CdpCommand<AddCompilationCacheResult> { return cdpCommand<AddCompilationCacheResult>("Page.addCompilationCache", params, AddCompilationCacheResultSchema); }
  export type ClearCompilationCacheParams = {  };
  export type ClearCompilationCacheResult = {  };
  const ClearCompilationCacheResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function clearCompilationCache(params: ClearCompilationCacheParams = {}): CdpCommand<ClearCompilationCacheResult> { return cdpCommand<ClearCompilationCacheResult>("Page.clearCompilationCache", params, ClearCompilationCacheResultSchema); }
  export type SetSPCTransactionModeParams = { "mode": "none" | "autoAccept" | "autoChooseToAuthAnotherWay" | "autoReject" | "autoOptOut" };
  export type SetSPCTransactionModeResult = {  };
  const SetSPCTransactionModeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setSPCTransactionMode(params: SetSPCTransactionModeParams): CdpCommand<SetSPCTransactionModeResult> { return cdpCommand<SetSPCTransactionModeResult>("Page.setSPCTransactionMode", params, SetSPCTransactionModeResultSchema); }
  export type SetRPHRegistrationModeParams = { "mode": "none" | "autoAccept" | "autoReject" };
  export type SetRPHRegistrationModeResult = {  };
  const SetRPHRegistrationModeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setRPHRegistrationMode(params: SetRPHRegistrationModeParams): CdpCommand<SetRPHRegistrationModeResult> { return cdpCommand<SetRPHRegistrationModeResult>("Page.setRPHRegistrationMode", params, SetRPHRegistrationModeResultSchema); }
  export type GenerateTestReportParams = { "message": string; "group"?: string };
  export type GenerateTestReportResult = {  };
  const GenerateTestReportResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function generateTestReport(params: GenerateTestReportParams): CdpCommand<GenerateTestReportResult> { return cdpCommand<GenerateTestReportResult>("Page.generateTestReport", params, GenerateTestReportResultSchema); }
  export type WaitForDebuggerParams = {  };
  export type WaitForDebuggerResult = {  };
  const WaitForDebuggerResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function waitForDebugger(params: WaitForDebuggerParams = {}): CdpCommand<WaitForDebuggerResult> { return cdpCommand<WaitForDebuggerResult>("Page.waitForDebugger", params, WaitForDebuggerResultSchema); }
  export type SetInterceptFileChooserDialogParams = { "enabled": boolean; "cancel"?: boolean };
  export type SetInterceptFileChooserDialogResult = {  };
  const SetInterceptFileChooserDialogResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setInterceptFileChooserDialog(params: SetInterceptFileChooserDialogParams): CdpCommand<SetInterceptFileChooserDialogResult> { return cdpCommand<SetInterceptFileChooserDialogResult>("Page.setInterceptFileChooserDialog", params, SetInterceptFileChooserDialogResultSchema); }
  export type SetPrerenderingAllowedParams = { "isAllowed": boolean };
  export type SetPrerenderingAllowedResult = {  };
  const SetPrerenderingAllowedResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setPrerenderingAllowed(params: SetPrerenderingAllowedParams): CdpCommand<SetPrerenderingAllowedResult> { return cdpCommand<SetPrerenderingAllowedResult>("Page.setPrerenderingAllowed", params, SetPrerenderingAllowedResultSchema); }
  export type GetAnnotatedPageContentParams = { "includeActionableInformation"?: boolean };
  export type GetAnnotatedPageContentResult = { "content": string };
  const GetAnnotatedPageContentResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "content": S.String });
  export function getAnnotatedPageContent(params: GetAnnotatedPageContentParams = {}): CdpCommand<GetAnnotatedPageContentResult> { return cdpCommand<GetAnnotatedPageContentResult>("Page.getAnnotatedPageContent", params, GetAnnotatedPageContentResultSchema); }
  export const events = {
    domContentEventFired: cdpEvent<{ "timestamp": Network.MonotonicTime }>("Page.domContentEventFired", S.Struct({ "timestamp": S.suspend(() => Network.MonotonicTimeSchema) })),
    fileChooserOpened: cdpEvent<{ "frameId": Page.FrameId; "mode": "selectSingle" | "selectMultiple"; "backendNodeId"?: DOM.BackendNodeId }>("Page.fileChooserOpened", S.Struct({ "frameId": S.suspend(() => Page.FrameIdSchema), "mode": S.Literals(["selectSingle","selectMultiple"]), "backendNodeId": S.optionalKey(S.suspend(() => DOM.BackendNodeIdSchema)) })),
    frameAttached: cdpEvent<{ "frameId": Page.FrameId; "parentFrameId": Page.FrameId; "stack"?: Runtime.StackTrace }>("Page.frameAttached", S.Struct({ "frameId": S.suspend(() => Page.FrameIdSchema), "parentFrameId": S.suspend(() => Page.FrameIdSchema), "stack": S.optionalKey(S.suspend(() => Runtime.StackTraceSchema)) })),
    frameClearedScheduledNavigation: cdpEvent<{ "frameId": Page.FrameId }>("Page.frameClearedScheduledNavigation", S.Struct({ "frameId": S.suspend(() => Page.FrameIdSchema) })),
    frameDetached: cdpEvent<{ "frameId": Page.FrameId; "reason": "remove" | "swap" }>("Page.frameDetached", S.Struct({ "frameId": S.suspend(() => Page.FrameIdSchema), "reason": S.Literals(["remove","swap"]) })),
    frameSubtreeWillBeDetached: cdpEvent<{ "frameId": Page.FrameId }>("Page.frameSubtreeWillBeDetached", S.Struct({ "frameId": S.suspend(() => Page.FrameIdSchema) })),
    frameNavigated: cdpEvent<{ "frame": Page.Frame; "type": Page.NavigationType }>("Page.frameNavigated", S.Struct({ "frame": S.suspend(() => Page.FrameSchema), "type": S.suspend(() => Page.NavigationTypeSchema) })),
    documentOpened: cdpEvent<{ "frame": Page.Frame }>("Page.documentOpened", S.Struct({ "frame": S.suspend(() => Page.FrameSchema) })),
    frameResized: cdpEvent<{  }>("Page.frameResized", S.Struct({  })),
    frameStartedNavigating: cdpEvent<{ "frameId": Page.FrameId; "url": string; "loaderId": Network.LoaderId; "navigationType": "reload" | "reloadBypassingCache" | "restore" | "restoreWithPost" | "historySameDocument" | "historyDifferentDocument" | "sameDocument" | "differentDocument" }>("Page.frameStartedNavigating", S.Struct({ "frameId": S.suspend(() => Page.FrameIdSchema), "url": S.String, "loaderId": S.suspend(() => Network.LoaderIdSchema), "navigationType": S.Literals(["reload","reloadBypassingCache","restore","restoreWithPost","historySameDocument","historyDifferentDocument","sameDocument","differentDocument"]) })),
    frameRequestedNavigation: cdpEvent<{ "frameId": Page.FrameId; "reason": Page.ClientNavigationReason; "url": string; "disposition": Page.ClientNavigationDisposition }>("Page.frameRequestedNavigation", S.Struct({ "frameId": S.suspend(() => Page.FrameIdSchema), "reason": S.suspend(() => Page.ClientNavigationReasonSchema), "url": S.String, "disposition": S.suspend(() => Page.ClientNavigationDispositionSchema) })),
    frameScheduledNavigation: cdpEvent<{ "frameId": Page.FrameId; "delay": number; "reason": Page.ClientNavigationReason; "url": string }>("Page.frameScheduledNavigation", S.Struct({ "frameId": S.suspend(() => Page.FrameIdSchema), "delay": S.Finite, "reason": S.suspend(() => Page.ClientNavigationReasonSchema), "url": S.String })),
    frameStartedLoading: cdpEvent<{ "frameId": Page.FrameId }>("Page.frameStartedLoading", S.Struct({ "frameId": S.suspend(() => Page.FrameIdSchema) })),
    frameStoppedLoading: cdpEvent<{ "frameId": Page.FrameId }>("Page.frameStoppedLoading", S.Struct({ "frameId": S.suspend(() => Page.FrameIdSchema) })),
    downloadWillBegin: cdpEvent<{ "frameId": Page.FrameId; "guid": string; "url": string; "suggestedFilename": string }>("Page.downloadWillBegin", S.Struct({ "frameId": S.suspend(() => Page.FrameIdSchema), "guid": S.String, "url": S.String, "suggestedFilename": S.String })),
    downloadProgress: cdpEvent<{ "guid": string; "totalBytes": number; "receivedBytes": number; "state": "inProgress" | "completed" | "canceled" }>("Page.downloadProgress", S.Struct({ "guid": S.String, "totalBytes": S.Finite, "receivedBytes": S.Finite, "state": S.Literals(["inProgress","completed","canceled"]) })),
    interstitialHidden: cdpEvent<{  }>("Page.interstitialHidden", S.Struct({  })),
    interstitialShown: cdpEvent<{  }>("Page.interstitialShown", S.Struct({  })),
    javascriptDialogClosed: cdpEvent<{ "frameId": Page.FrameId; "result": boolean; "userInput": string }>("Page.javascriptDialogClosed", S.Struct({ "frameId": S.suspend(() => Page.FrameIdSchema), "result": S.Boolean, "userInput": S.String })),
    javascriptDialogOpening: cdpEvent<{ "url": string; "frameId": Page.FrameId; "message": string; "type": Page.DialogType; "hasBrowserHandler": boolean; "defaultPrompt"?: string }>("Page.javascriptDialogOpening", S.Struct({ "url": S.String, "frameId": S.suspend(() => Page.FrameIdSchema), "message": S.String, "type": S.suspend(() => Page.DialogTypeSchema), "hasBrowserHandler": S.Boolean, "defaultPrompt": S.optionalKey(S.String) })),
    lifecycleEvent: cdpEvent<{ "frameId": Page.FrameId; "loaderId": Network.LoaderId; "name": string; "timestamp": Network.MonotonicTime }>("Page.lifecycleEvent", S.Struct({ "frameId": S.suspend(() => Page.FrameIdSchema), "loaderId": S.suspend(() => Network.LoaderIdSchema), "name": S.String, "timestamp": S.suspend(() => Network.MonotonicTimeSchema) })),
    backForwardCacheNotUsed: cdpEvent<{ "loaderId": Network.LoaderId; "frameId": Page.FrameId; "notRestoredExplanations": Array<Page.BackForwardCacheNotRestoredExplanation>; "notRestoredExplanationsTree"?: Page.BackForwardCacheNotRestoredExplanationTree }>("Page.backForwardCacheNotUsed", S.Struct({ "loaderId": S.suspend(() => Network.LoaderIdSchema), "frameId": S.suspend(() => Page.FrameIdSchema), "notRestoredExplanations": S.Array(S.suspend(() => Page.BackForwardCacheNotRestoredExplanationSchema)), "notRestoredExplanationsTree": S.optionalKey(S.suspend(() => Page.BackForwardCacheNotRestoredExplanationTreeSchema)) })),
    loadEventFired: cdpEvent<{ "timestamp": Network.MonotonicTime }>("Page.loadEventFired", S.Struct({ "timestamp": S.suspend(() => Network.MonotonicTimeSchema) })),
    navigatedWithinDocument: cdpEvent<{ "frameId": Page.FrameId; "url": string; "navigationType": "fragment" | "historyApi" | "other" }>("Page.navigatedWithinDocument", S.Struct({ "frameId": S.suspend(() => Page.FrameIdSchema), "url": S.String, "navigationType": S.Literals(["fragment","historyApi","other"]) })),
    screencastFrame: cdpEvent<{ "data": string; "metadata": Page.ScreencastFrameMetadata; "sessionId": number }>("Page.screencastFrame", S.Struct({ "data": S.String, "metadata": S.suspend(() => Page.ScreencastFrameMetadataSchema), "sessionId": S.Int })),
    screencastVisibilityChanged: cdpEvent<{ "visible": boolean }>("Page.screencastVisibilityChanged", S.Struct({ "visible": S.Boolean })),
    windowOpen: cdpEvent<{ "url": string; "windowName": string; "windowFeatures": Array<string>; "userGesture": boolean }>("Page.windowOpen", S.Struct({ "url": S.String, "windowName": S.String, "windowFeatures": S.Array(S.String), "userGesture": S.Boolean })),
    compilationCacheProduced: cdpEvent<{ "url": string; "data": string }>("Page.compilationCacheProduced", S.Struct({ "url": S.String, "data": S.String })),
  };
}
export namespace Performance {
  export type Metric = { "name": string; "value": number };
  export const MetricSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "value": S.Finite });
  export function parseMetric(value: unknown): Metric { return decodeProtocol<Metric>("Performance.Metric", MetricSchema, value); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("Performance.disable", params, DisableResultSchema); }
  export type EnableParams = { "timeDomain"?: "timeTicks" | "threadTicks" };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("Performance.enable", params, EnableResultSchema); }
  export type SetTimeDomainParams = { "timeDomain": "timeTicks" | "threadTicks" };
  export type SetTimeDomainResult = {  };
  const SetTimeDomainResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setTimeDomain(params: SetTimeDomainParams): CdpCommand<SetTimeDomainResult> { return cdpCommand<SetTimeDomainResult>("Performance.setTimeDomain", params, SetTimeDomainResultSchema); }
  export type GetMetricsParams = {  };
  export type GetMetricsResult = { "metrics": Array<Performance.Metric> };
  const GetMetricsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "metrics": S.Array(S.suspend(() => Performance.MetricSchema)) });
  export function getMetrics(params: GetMetricsParams = {}): CdpCommand<GetMetricsResult> { return cdpCommand<GetMetricsResult>("Performance.getMetrics", params, GetMetricsResultSchema); }
  export const events = {
    metrics: cdpEvent<{ "metrics": Array<Performance.Metric>; "title": string }>("Performance.metrics", S.Struct({ "metrics": S.Array(S.suspend(() => Performance.MetricSchema)), "title": S.String })),
  };
}
export namespace PerformanceTimeline {
  export type LargestContentfulPaint = { "renderTime": Network.TimeSinceEpoch; "loadTime": Network.TimeSinceEpoch; "size": number; "elementId"?: string; "url"?: string; "nodeId"?: DOM.BackendNodeId };
  export const LargestContentfulPaintSchema: S.ConstraintDecoder<unknown> = S.Struct({ "renderTime": S.suspend(() => Network.TimeSinceEpochSchema), "loadTime": S.suspend(() => Network.TimeSinceEpochSchema), "size": S.Finite, "elementId": S.optionalKey(S.String), "url": S.optionalKey(S.String), "nodeId": S.optionalKey(S.suspend(() => DOM.BackendNodeIdSchema)) });
  export function parseLargestContentfulPaint(value: unknown): LargestContentfulPaint { return decodeProtocol<LargestContentfulPaint>("PerformanceTimeline.LargestContentfulPaint", LargestContentfulPaintSchema, value); }
  export type LayoutShiftAttribution = { "previousRect": DOM.Rect; "currentRect": DOM.Rect; "nodeId"?: DOM.BackendNodeId };
  export const LayoutShiftAttributionSchema: S.ConstraintDecoder<unknown> = S.Struct({ "previousRect": S.suspend(() => DOM.RectSchema), "currentRect": S.suspend(() => DOM.RectSchema), "nodeId": S.optionalKey(S.suspend(() => DOM.BackendNodeIdSchema)) });
  export function parseLayoutShiftAttribution(value: unknown): LayoutShiftAttribution { return decodeProtocol<LayoutShiftAttribution>("PerformanceTimeline.LayoutShiftAttribution", LayoutShiftAttributionSchema, value); }
  export type LayoutShift = { "value": number; "hadRecentInput": boolean; "lastInputTime": Network.TimeSinceEpoch; "sources": Array<PerformanceTimeline.LayoutShiftAttribution> };
  export const LayoutShiftSchema: S.ConstraintDecoder<unknown> = S.Struct({ "value": S.Finite, "hadRecentInput": S.Boolean, "lastInputTime": S.suspend(() => Network.TimeSinceEpochSchema), "sources": S.Array(S.suspend(() => PerformanceTimeline.LayoutShiftAttributionSchema)) });
  export function parseLayoutShift(value: unknown): LayoutShift { return decodeProtocol<LayoutShift>("PerformanceTimeline.LayoutShift", LayoutShiftSchema, value); }
  export type TimelineEvent = { "frameId": Page.FrameId; "type": string; "name": string; "time": Network.TimeSinceEpoch; "duration"?: number; "lcpDetails"?: PerformanceTimeline.LargestContentfulPaint; "layoutShiftDetails"?: PerformanceTimeline.LayoutShift };
  export const TimelineEventSchema: S.ConstraintDecoder<unknown> = S.Struct({ "frameId": S.suspend(() => Page.FrameIdSchema), "type": S.String, "name": S.String, "time": S.suspend(() => Network.TimeSinceEpochSchema), "duration": S.optionalKey(S.Finite), "lcpDetails": S.optionalKey(S.suspend(() => PerformanceTimeline.LargestContentfulPaintSchema)), "layoutShiftDetails": S.optionalKey(S.suspend(() => PerformanceTimeline.LayoutShiftSchema)) });
  export function parseTimelineEvent(value: unknown): TimelineEvent { return decodeProtocol<TimelineEvent>("PerformanceTimeline.TimelineEvent", TimelineEventSchema, value); }
  export type EnableParams = { "eventTypes": Array<string> };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("PerformanceTimeline.enable", params, EnableResultSchema); }
  export const events = {
    timelineEventAdded: cdpEvent<{ "event": PerformanceTimeline.TimelineEvent }>("PerformanceTimeline.timelineEventAdded", S.Struct({ "event": S.suspend(() => PerformanceTimeline.TimelineEventSchema) })),
  };
}
export namespace Preload {
  export type RuleSetId = string;
  export const RuleSetIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseRuleSetId(value: unknown): RuleSetId { return decodeProtocol<RuleSetId>("Preload.RuleSetId", RuleSetIdSchema, value); }
  export type RuleSet = { "id": Preload.RuleSetId; "loaderId": Network.LoaderId; "sourceText": string; "backendNodeId"?: DOM.BackendNodeId; "url"?: string; "requestId"?: Network.RequestId; "errorType"?: Preload.RuleSetErrorType; "errorMessage"?: string; "tag"?: string };
  export const RuleSetSchema: S.ConstraintDecoder<unknown> = S.Struct({ "id": S.suspend(() => Preload.RuleSetIdSchema), "loaderId": S.suspend(() => Network.LoaderIdSchema), "sourceText": S.String, "backendNodeId": S.optionalKey(S.suspend(() => DOM.BackendNodeIdSchema)), "url": S.optionalKey(S.String), "requestId": S.optionalKey(S.suspend(() => Network.RequestIdSchema)), "errorType": S.optionalKey(S.suspend(() => Preload.RuleSetErrorTypeSchema)), "errorMessage": S.optionalKey(S.String), "tag": S.optionalKey(S.String) });
  export function parseRuleSet(value: unknown): RuleSet { return decodeProtocol<RuleSet>("Preload.RuleSet", RuleSetSchema, value); }
  export type RuleSetErrorType = "SourceIsNotJsonObject" | "InvalidRulesSkipped" | "InvalidRulesetLevelTag";
  export const RuleSetErrorTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["SourceIsNotJsonObject","InvalidRulesSkipped","InvalidRulesetLevelTag"]);
  export function parseRuleSetErrorType(value: unknown): RuleSetErrorType { return decodeProtocol<RuleSetErrorType>("Preload.RuleSetErrorType", RuleSetErrorTypeSchema, value); }
  export type SpeculationAction = "Prefetch" | "Prerender" | "PrerenderUntilScript";
  export const SpeculationActionSchema: S.ConstraintDecoder<unknown> = S.Literals(["Prefetch","Prerender","PrerenderUntilScript"]);
  export function parseSpeculationAction(value: unknown): SpeculationAction { return decodeProtocol<SpeculationAction>("Preload.SpeculationAction", SpeculationActionSchema, value); }
  export type SpeculationTargetHint = "Blank" | "Self";
  export const SpeculationTargetHintSchema: S.ConstraintDecoder<unknown> = S.Literals(["Blank","Self"]);
  export function parseSpeculationTargetHint(value: unknown): SpeculationTargetHint { return decodeProtocol<SpeculationTargetHint>("Preload.SpeculationTargetHint", SpeculationTargetHintSchema, value); }
  export type PreloadingAttemptKey = { "loaderId": Network.LoaderId; "action": Preload.SpeculationAction; "url": string; "targetHint"?: Preload.SpeculationTargetHint };
  export const PreloadingAttemptKeySchema: S.ConstraintDecoder<unknown> = S.Struct({ "loaderId": S.suspend(() => Network.LoaderIdSchema), "action": S.suspend(() => Preload.SpeculationActionSchema), "url": S.String, "targetHint": S.optionalKey(S.suspend(() => Preload.SpeculationTargetHintSchema)) });
  export function parsePreloadingAttemptKey(value: unknown): PreloadingAttemptKey { return decodeProtocol<PreloadingAttemptKey>("Preload.PreloadingAttemptKey", PreloadingAttemptKeySchema, value); }
  export type PreloadingAttemptSource = { "key": Preload.PreloadingAttemptKey; "ruleSetIds": Array<Preload.RuleSetId>; "nodeIds": Array<DOM.BackendNodeId> };
  export const PreloadingAttemptSourceSchema: S.ConstraintDecoder<unknown> = S.Struct({ "key": S.suspend(() => Preload.PreloadingAttemptKeySchema), "ruleSetIds": S.Array(S.suspend(() => Preload.RuleSetIdSchema)), "nodeIds": S.Array(S.suspend(() => DOM.BackendNodeIdSchema)) });
  export function parsePreloadingAttemptSource(value: unknown): PreloadingAttemptSource { return decodeProtocol<PreloadingAttemptSource>("Preload.PreloadingAttemptSource", PreloadingAttemptSourceSchema, value); }
  export type PreloadPipelineId = string;
  export const PreloadPipelineIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parsePreloadPipelineId(value: unknown): PreloadPipelineId { return decodeProtocol<PreloadPipelineId>("Preload.PreloadPipelineId", PreloadPipelineIdSchema, value); }
  export type PrerenderFinalStatus = "Activated" | "Destroyed" | "LowEndDevice" | "InvalidSchemeRedirect" | "InvalidSchemeNavigation" | "NavigationRequestBlockedByCsp" | "MojoBinderPolicy" | "RendererProcessCrashed" | "RendererProcessKilled" | "Download" | "TriggerDestroyed" | "NavigationNotCommitted" | "NavigationBadHttpStatus" | "ClientCertRequested" | "NavigationRequestNetworkError" | "CancelAllHostsForTesting" | "DidFailLoad" | "Stop" | "SslCertificateError" | "LoginAuthRequested" | "UaChangeRequiresReload" | "BlockedByClient" | "AudioOutputDeviceRequested" | "MixedContent" | "TriggerBackgrounded" | "MemoryLimitExceeded" | "DataSaverEnabled" | "TriggerUrlHasEffectiveUrl" | "ActivatedBeforeStarted" | "InactivePageRestriction" | "StartFailed" | "TimeoutBackgrounded" | "CrossSiteRedirectInInitialNavigation" | "CrossSiteNavigationInInitialNavigation" | "SameSiteCrossOriginRedirectNotOptInInInitialNavigation" | "SameSiteCrossOriginNavigationNotOptInInInitialNavigation" | "ActivationNavigationParameterMismatch" | "ActivatedInBackground" | "EmbedderHostDisallowed" | "ActivationNavigationDestroyedBeforeSuccess" | "TabClosedByUserGesture" | "TabClosedWithoutUserGesture" | "PrimaryMainFrameRendererProcessCrashed" | "PrimaryMainFrameRendererProcessKilled" | "ActivationFramePolicyNotCompatible" | "PreloadingDisabled" | "BatterySaverEnabled" | "ActivatedDuringMainFrameNavigation" | "PreloadingUnsupportedByWebContents" | "CrossSiteRedirectInMainFrameNavigation" | "CrossSiteNavigationInMainFrameNavigation" | "SameSiteCrossOriginRedirectNotOptInInMainFrameNavigation" | "SameSiteCrossOriginNavigationNotOptInInMainFrameNavigation" | "MemoryPressureOnTrigger" | "MemoryPressureAfterTriggered" | "PrerenderingDisabledByDevTools" | "SpeculationRuleRemoved" | "ActivatedWithAuxiliaryBrowsingContexts" | "MaxNumOfRunningEagerPrerendersExceeded" | "MaxNumOfRunningNonEagerPrerendersExceeded" | "MaxNumOfRunningEmbedderPrerendersExceeded" | "PrerenderingUrlHasEffectiveUrl" | "RedirectedPrerenderingUrlHasEffectiveUrl" | "ActivationUrlHasEffectiveUrl" | "JavaScriptInterfaceAdded" | "JavaScriptInterfaceRemoved" | "AllPrerenderingCanceled" | "WindowClosed" | "SlowNetwork" | "OtherPrerenderedPageActivated" | "V8OptimizerDisabled" | "PrerenderFailedDuringPrefetch" | "BrowsingDataRemoved" | "PrerenderHostReused";
  export const PrerenderFinalStatusSchema: S.ConstraintDecoder<unknown> = S.Literals(["Activated","Destroyed","LowEndDevice","InvalidSchemeRedirect","InvalidSchemeNavigation","NavigationRequestBlockedByCsp","MojoBinderPolicy","RendererProcessCrashed","RendererProcessKilled","Download","TriggerDestroyed","NavigationNotCommitted","NavigationBadHttpStatus","ClientCertRequested","NavigationRequestNetworkError","CancelAllHostsForTesting","DidFailLoad","Stop","SslCertificateError","LoginAuthRequested","UaChangeRequiresReload","BlockedByClient","AudioOutputDeviceRequested","MixedContent","TriggerBackgrounded","MemoryLimitExceeded","DataSaverEnabled","TriggerUrlHasEffectiveUrl","ActivatedBeforeStarted","InactivePageRestriction","StartFailed","TimeoutBackgrounded","CrossSiteRedirectInInitialNavigation","CrossSiteNavigationInInitialNavigation","SameSiteCrossOriginRedirectNotOptInInInitialNavigation","SameSiteCrossOriginNavigationNotOptInInInitialNavigation","ActivationNavigationParameterMismatch","ActivatedInBackground","EmbedderHostDisallowed","ActivationNavigationDestroyedBeforeSuccess","TabClosedByUserGesture","TabClosedWithoutUserGesture","PrimaryMainFrameRendererProcessCrashed","PrimaryMainFrameRendererProcessKilled","ActivationFramePolicyNotCompatible","PreloadingDisabled","BatterySaverEnabled","ActivatedDuringMainFrameNavigation","PreloadingUnsupportedByWebContents","CrossSiteRedirectInMainFrameNavigation","CrossSiteNavigationInMainFrameNavigation","SameSiteCrossOriginRedirectNotOptInInMainFrameNavigation","SameSiteCrossOriginNavigationNotOptInInMainFrameNavigation","MemoryPressureOnTrigger","MemoryPressureAfterTriggered","PrerenderingDisabledByDevTools","SpeculationRuleRemoved","ActivatedWithAuxiliaryBrowsingContexts","MaxNumOfRunningEagerPrerendersExceeded","MaxNumOfRunningNonEagerPrerendersExceeded","MaxNumOfRunningEmbedderPrerendersExceeded","PrerenderingUrlHasEffectiveUrl","RedirectedPrerenderingUrlHasEffectiveUrl","ActivationUrlHasEffectiveUrl","JavaScriptInterfaceAdded","JavaScriptInterfaceRemoved","AllPrerenderingCanceled","WindowClosed","SlowNetwork","OtherPrerenderedPageActivated","V8OptimizerDisabled","PrerenderFailedDuringPrefetch","BrowsingDataRemoved","PrerenderHostReused"]);
  export function parsePrerenderFinalStatus(value: unknown): PrerenderFinalStatus { return decodeProtocol<PrerenderFinalStatus>("Preload.PrerenderFinalStatus", PrerenderFinalStatusSchema, value); }
  export type PreloadingStatus = "Pending" | "Running" | "Ready" | "Success" | "Failure" | "NotSupported";
  export const PreloadingStatusSchema: S.ConstraintDecoder<unknown> = S.Literals(["Pending","Running","Ready","Success","Failure","NotSupported"]);
  export function parsePreloadingStatus(value: unknown): PreloadingStatus { return decodeProtocol<PreloadingStatus>("Preload.PreloadingStatus", PreloadingStatusSchema, value); }
  export type PrefetchStatus = "PrefetchAllowed" | "PrefetchFailedIneligibleRedirect" | "PrefetchFailedInvalidRedirect" | "PrefetchFailedMIMENotSupported" | "PrefetchFailedNetError" | "PrefetchFailedNon2XX" | "PrefetchEvictedAfterBrowsingDataRemoved" | "PrefetchEvictedAfterCandidateRemoved" | "PrefetchEvictedForNewerPrefetch" | "PrefetchHeldback" | "PrefetchIneligibleRetryAfter" | "PrefetchIsPrivacyDecoy" | "PrefetchIsStale" | "PrefetchNotEligibleBrowserContextOffTheRecord" | "PrefetchNotEligibleDataSaverEnabled" | "PrefetchNotEligibleExistingProxy" | "PrefetchNotEligibleHostIsNonUnique" | "PrefetchNotEligibleNonDefaultStoragePartition" | "PrefetchNotEligibleSameSiteCrossOriginPrefetchRequiredProxy" | "PrefetchNotEligibleSchemeIsNotHttps" | "PrefetchNotEligibleUserHasCookies" | "PrefetchNotEligibleUserHasServiceWorker" | "PrefetchNotEligibleUserHasServiceWorkerNoFetchHandler" | "PrefetchNotEligibleRedirectFromServiceWorker" | "PrefetchNotEligibleRedirectToServiceWorker" | "PrefetchNotEligibleBatterySaverEnabled" | "PrefetchNotEligiblePreloadingDisabled" | "PrefetchNotFinishedInTime" | "PrefetchNotStarted" | "PrefetchNotUsedCookiesChanged" | "PrefetchProxyNotAvailable" | "PrefetchResponseUsed" | "PrefetchSuccessfulButNotUsed" | "PrefetchNotUsedProbeFailed";
  export const PrefetchStatusSchema: S.ConstraintDecoder<unknown> = S.Literals(["PrefetchAllowed","PrefetchFailedIneligibleRedirect","PrefetchFailedInvalidRedirect","PrefetchFailedMIMENotSupported","PrefetchFailedNetError","PrefetchFailedNon2XX","PrefetchEvictedAfterBrowsingDataRemoved","PrefetchEvictedAfterCandidateRemoved","PrefetchEvictedForNewerPrefetch","PrefetchHeldback","PrefetchIneligibleRetryAfter","PrefetchIsPrivacyDecoy","PrefetchIsStale","PrefetchNotEligibleBrowserContextOffTheRecord","PrefetchNotEligibleDataSaverEnabled","PrefetchNotEligibleExistingProxy","PrefetchNotEligibleHostIsNonUnique","PrefetchNotEligibleNonDefaultStoragePartition","PrefetchNotEligibleSameSiteCrossOriginPrefetchRequiredProxy","PrefetchNotEligibleSchemeIsNotHttps","PrefetchNotEligibleUserHasCookies","PrefetchNotEligibleUserHasServiceWorker","PrefetchNotEligibleUserHasServiceWorkerNoFetchHandler","PrefetchNotEligibleRedirectFromServiceWorker","PrefetchNotEligibleRedirectToServiceWorker","PrefetchNotEligibleBatterySaverEnabled","PrefetchNotEligiblePreloadingDisabled","PrefetchNotFinishedInTime","PrefetchNotStarted","PrefetchNotUsedCookiesChanged","PrefetchProxyNotAvailable","PrefetchResponseUsed","PrefetchSuccessfulButNotUsed","PrefetchNotUsedProbeFailed"]);
  export function parsePrefetchStatus(value: unknown): PrefetchStatus { return decodeProtocol<PrefetchStatus>("Preload.PrefetchStatus", PrefetchStatusSchema, value); }
  export type PrerenderMismatchedHeaders = { "headerName": string; "initialValue"?: string; "activationValue"?: string };
  export const PrerenderMismatchedHeadersSchema: S.ConstraintDecoder<unknown> = S.Struct({ "headerName": S.String, "initialValue": S.optionalKey(S.String), "activationValue": S.optionalKey(S.String) });
  export function parsePrerenderMismatchedHeaders(value: unknown): PrerenderMismatchedHeaders { return decodeProtocol<PrerenderMismatchedHeaders>("Preload.PrerenderMismatchedHeaders", PrerenderMismatchedHeadersSchema, value); }
  export type EnableParams = {  };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("Preload.enable", params, EnableResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("Preload.disable", params, DisableResultSchema); }
  export const events = {
    ruleSetUpdated: cdpEvent<{ "ruleSet": Preload.RuleSet }>("Preload.ruleSetUpdated", S.Struct({ "ruleSet": S.suspend(() => Preload.RuleSetSchema) })),
    ruleSetRemoved: cdpEvent<{ "id": Preload.RuleSetId }>("Preload.ruleSetRemoved", S.Struct({ "id": S.suspend(() => Preload.RuleSetIdSchema) })),
    preloadEnabledStateUpdated: cdpEvent<{ "disabledByPreference": boolean; "disabledByDataSaver": boolean; "disabledByBatterySaver": boolean; "disabledByHoldbackPrefetchSpeculationRules": boolean; "disabledByHoldbackPrerenderSpeculationRules": boolean }>("Preload.preloadEnabledStateUpdated", S.Struct({ "disabledByPreference": S.Boolean, "disabledByDataSaver": S.Boolean, "disabledByBatterySaver": S.Boolean, "disabledByHoldbackPrefetchSpeculationRules": S.Boolean, "disabledByHoldbackPrerenderSpeculationRules": S.Boolean })),
    prefetchStatusUpdated: cdpEvent<{ "key": Preload.PreloadingAttemptKey; "pipelineId": Preload.PreloadPipelineId; "initiatingFrameId": Page.FrameId; "prefetchUrl": string; "status": Preload.PreloadingStatus; "prefetchStatus": Preload.PrefetchStatus; "requestId": Network.RequestId }>("Preload.prefetchStatusUpdated", S.Struct({ "key": S.suspend(() => Preload.PreloadingAttemptKeySchema), "pipelineId": S.suspend(() => Preload.PreloadPipelineIdSchema), "initiatingFrameId": S.suspend(() => Page.FrameIdSchema), "prefetchUrl": S.String, "status": S.suspend(() => Preload.PreloadingStatusSchema), "prefetchStatus": S.suspend(() => Preload.PrefetchStatusSchema), "requestId": S.suspend(() => Network.RequestIdSchema) })),
    prerenderStatusUpdated: cdpEvent<{ "key": Preload.PreloadingAttemptKey; "pipelineId": Preload.PreloadPipelineId; "status": Preload.PreloadingStatus; "prerenderStatus"?: Preload.PrerenderFinalStatus; "disallowedMojoInterface"?: string; "mismatchedHeaders"?: Array<Preload.PrerenderMismatchedHeaders> }>("Preload.prerenderStatusUpdated", S.Struct({ "key": S.suspend(() => Preload.PreloadingAttemptKeySchema), "pipelineId": S.suspend(() => Preload.PreloadPipelineIdSchema), "status": S.suspend(() => Preload.PreloadingStatusSchema), "prerenderStatus": S.optionalKey(S.suspend(() => Preload.PrerenderFinalStatusSchema)), "disallowedMojoInterface": S.optionalKey(S.String), "mismatchedHeaders": S.optionalKey(S.Array(S.suspend(() => Preload.PrerenderMismatchedHeadersSchema))) })),
    preloadingAttemptSourcesUpdated: cdpEvent<{ "loaderId": Network.LoaderId; "preloadingAttemptSources": Array<Preload.PreloadingAttemptSource> }>("Preload.preloadingAttemptSourcesUpdated", S.Struct({ "loaderId": S.suspend(() => Network.LoaderIdSchema), "preloadingAttemptSources": S.Array(S.suspend(() => Preload.PreloadingAttemptSourceSchema)) })),
  };
}
export namespace Security {
  export type CertificateId = number;
  export const CertificateIdSchema: S.ConstraintDecoder<unknown> = S.Int;
  export function parseCertificateId(value: unknown): CertificateId { return decodeProtocol<CertificateId>("Security.CertificateId", CertificateIdSchema, value); }
  export type MixedContentType = "blockable" | "optionally-blockable" | "none";
  export const MixedContentTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["blockable","optionally-blockable","none"]);
  export function parseMixedContentType(value: unknown): MixedContentType { return decodeProtocol<MixedContentType>("Security.MixedContentType", MixedContentTypeSchema, value); }
  export type SecurityState = "unknown" | "neutral" | "insecure" | "secure" | "info" | "insecure-broken";
  export const SecurityStateSchema: S.ConstraintDecoder<unknown> = S.Literals(["unknown","neutral","insecure","secure","info","insecure-broken"]);
  export function parseSecurityState(value: unknown): SecurityState { return decodeProtocol<SecurityState>("Security.SecurityState", SecurityStateSchema, value); }
  export type CertificateSecurityState = { "protocol": string; "keyExchange": string; "keyExchangeGroup"?: string; "cipher": string; "mac"?: string; "certificate": Array<string>; "subjectName": string; "issuer": string; "validFrom": Network.TimeSinceEpoch; "validTo": Network.TimeSinceEpoch; "certificateNetworkError"?: string; "certificateHasWeakSignature": boolean; "certificateHasSha1Signature": boolean; "modernSSL": boolean; "obsoleteSslProtocol": boolean; "obsoleteSslKeyExchange": boolean; "obsoleteSslCipher": boolean; "obsoleteSslSignature": boolean };
  export const CertificateSecurityStateSchema: S.ConstraintDecoder<unknown> = S.Struct({ "protocol": S.String, "keyExchange": S.String, "keyExchangeGroup": S.optionalKey(S.String), "cipher": S.String, "mac": S.optionalKey(S.String), "certificate": S.Array(S.String), "subjectName": S.String, "issuer": S.String, "validFrom": S.suspend(() => Network.TimeSinceEpochSchema), "validTo": S.suspend(() => Network.TimeSinceEpochSchema), "certificateNetworkError": S.optionalKey(S.String), "certificateHasWeakSignature": S.Boolean, "certificateHasSha1Signature": S.Boolean, "modernSSL": S.Boolean, "obsoleteSslProtocol": S.Boolean, "obsoleteSslKeyExchange": S.Boolean, "obsoleteSslCipher": S.Boolean, "obsoleteSslSignature": S.Boolean });
  export function parseCertificateSecurityState(value: unknown): CertificateSecurityState { return decodeProtocol<CertificateSecurityState>("Security.CertificateSecurityState", CertificateSecurityStateSchema, value); }
  export type SafetyTipStatus = "badReputation" | "lookalike";
  export const SafetyTipStatusSchema: S.ConstraintDecoder<unknown> = S.Literals(["badReputation","lookalike"]);
  export function parseSafetyTipStatus(value: unknown): SafetyTipStatus { return decodeProtocol<SafetyTipStatus>("Security.SafetyTipStatus", SafetyTipStatusSchema, value); }
  export type SafetyTipInfo = { "safetyTipStatus": Security.SafetyTipStatus; "safeUrl"?: string };
  export const SafetyTipInfoSchema: S.ConstraintDecoder<unknown> = S.Struct({ "safetyTipStatus": S.suspend(() => Security.SafetyTipStatusSchema), "safeUrl": S.optionalKey(S.String) });
  export function parseSafetyTipInfo(value: unknown): SafetyTipInfo { return decodeProtocol<SafetyTipInfo>("Security.SafetyTipInfo", SafetyTipInfoSchema, value); }
  export type VisibleSecurityState = { "securityState": Security.SecurityState; "certificateSecurityState"?: Security.CertificateSecurityState; "safetyTipInfo"?: Security.SafetyTipInfo; "securityStateIssueIds": Array<string> };
  export const VisibleSecurityStateSchema: S.ConstraintDecoder<unknown> = S.Struct({ "securityState": S.suspend(() => Security.SecurityStateSchema), "certificateSecurityState": S.optionalKey(S.suspend(() => Security.CertificateSecurityStateSchema)), "safetyTipInfo": S.optionalKey(S.suspend(() => Security.SafetyTipInfoSchema)), "securityStateIssueIds": S.Array(S.String) });
  export function parseVisibleSecurityState(value: unknown): VisibleSecurityState { return decodeProtocol<VisibleSecurityState>("Security.VisibleSecurityState", VisibleSecurityStateSchema, value); }
  export type SecurityStateExplanation = { "securityState": Security.SecurityState; "title": string; "summary": string; "description": string; "mixedContentType": Security.MixedContentType; "certificate": Array<string>; "recommendations"?: Array<string> };
  export const SecurityStateExplanationSchema: S.ConstraintDecoder<unknown> = S.Struct({ "securityState": S.suspend(() => Security.SecurityStateSchema), "title": S.String, "summary": S.String, "description": S.String, "mixedContentType": S.suspend(() => Security.MixedContentTypeSchema), "certificate": S.Array(S.String), "recommendations": S.optionalKey(S.Array(S.String)) });
  export function parseSecurityStateExplanation(value: unknown): SecurityStateExplanation { return decodeProtocol<SecurityStateExplanation>("Security.SecurityStateExplanation", SecurityStateExplanationSchema, value); }
  export type InsecureContentStatus = { "ranMixedContent": boolean; "displayedMixedContent": boolean; "containedMixedForm": boolean; "ranContentWithCertErrors": boolean; "displayedContentWithCertErrors": boolean; "ranInsecureContentStyle": Security.SecurityState; "displayedInsecureContentStyle": Security.SecurityState };
  export const InsecureContentStatusSchema: S.ConstraintDecoder<unknown> = S.Struct({ "ranMixedContent": S.Boolean, "displayedMixedContent": S.Boolean, "containedMixedForm": S.Boolean, "ranContentWithCertErrors": S.Boolean, "displayedContentWithCertErrors": S.Boolean, "ranInsecureContentStyle": S.suspend(() => Security.SecurityStateSchema), "displayedInsecureContentStyle": S.suspend(() => Security.SecurityStateSchema) });
  export function parseInsecureContentStatus(value: unknown): InsecureContentStatus { return decodeProtocol<InsecureContentStatus>("Security.InsecureContentStatus", InsecureContentStatusSchema, value); }
  export type CertificateErrorAction = "continue" | "cancel";
  export const CertificateErrorActionSchema: S.ConstraintDecoder<unknown> = S.Literals(["continue","cancel"]);
  export function parseCertificateErrorAction(value: unknown): CertificateErrorAction { return decodeProtocol<CertificateErrorAction>("Security.CertificateErrorAction", CertificateErrorActionSchema, value); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("Security.disable", params, DisableResultSchema); }
  export type EnableParams = {  };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("Security.enable", params, EnableResultSchema); }
  export type SetIgnoreCertificateErrorsParams = { "ignore": boolean };
  export type SetIgnoreCertificateErrorsResult = {  };
  const SetIgnoreCertificateErrorsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setIgnoreCertificateErrors(params: SetIgnoreCertificateErrorsParams): CdpCommand<SetIgnoreCertificateErrorsResult> { return cdpCommand<SetIgnoreCertificateErrorsResult>("Security.setIgnoreCertificateErrors", params, SetIgnoreCertificateErrorsResultSchema); }
  export type HandleCertificateErrorParams = { "eventId": number; "action": Security.CertificateErrorAction };
  export type HandleCertificateErrorResult = {  };
  const HandleCertificateErrorResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function handleCertificateError(params: HandleCertificateErrorParams): CdpCommand<HandleCertificateErrorResult> { return cdpCommand<HandleCertificateErrorResult>("Security.handleCertificateError", params, HandleCertificateErrorResultSchema); }
  export type SetOverrideCertificateErrorsParams = { "override": boolean };
  export type SetOverrideCertificateErrorsResult = {  };
  const SetOverrideCertificateErrorsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setOverrideCertificateErrors(params: SetOverrideCertificateErrorsParams): CdpCommand<SetOverrideCertificateErrorsResult> { return cdpCommand<SetOverrideCertificateErrorsResult>("Security.setOverrideCertificateErrors", params, SetOverrideCertificateErrorsResultSchema); }
  export const events = {
    certificateError: cdpEvent<{ "eventId": number; "errorType": string; "requestURL": string }>("Security.certificateError", S.Struct({ "eventId": S.Int, "errorType": S.String, "requestURL": S.String })),
    visibleSecurityStateChanged: cdpEvent<{ "visibleSecurityState": Security.VisibleSecurityState }>("Security.visibleSecurityStateChanged", S.Struct({ "visibleSecurityState": S.suspend(() => Security.VisibleSecurityStateSchema) })),
    securityStateChanged: cdpEvent<{ "securityState": Security.SecurityState; "schemeIsCryptographic": boolean; "explanations": Array<Security.SecurityStateExplanation>; "insecureContentStatus": Security.InsecureContentStatus; "summary"?: string }>("Security.securityStateChanged", S.Struct({ "securityState": S.suspend(() => Security.SecurityStateSchema), "schemeIsCryptographic": S.Boolean, "explanations": S.Array(S.suspend(() => Security.SecurityStateExplanationSchema)), "insecureContentStatus": S.suspend(() => Security.InsecureContentStatusSchema), "summary": S.optionalKey(S.String) })),
  };
}
export namespace ServiceWorker {
  export type RegistrationID = string;
  export const RegistrationIDSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseRegistrationID(value: unknown): RegistrationID { return decodeProtocol<RegistrationID>("ServiceWorker.RegistrationID", RegistrationIDSchema, value); }
  export type ServiceWorkerRegistration = { "registrationId": ServiceWorker.RegistrationID; "scopeURL": string; "isDeleted": boolean };
  export const ServiceWorkerRegistrationSchema: S.ConstraintDecoder<unknown> = S.Struct({ "registrationId": S.suspend(() => ServiceWorker.RegistrationIDSchema), "scopeURL": S.String, "isDeleted": S.Boolean });
  export function parseServiceWorkerRegistration(value: unknown): ServiceWorkerRegistration { return decodeProtocol<ServiceWorkerRegistration>("ServiceWorker.ServiceWorkerRegistration", ServiceWorkerRegistrationSchema, value); }
  export type ServiceWorkerVersionRunningStatus = "stopped" | "starting" | "running" | "stopping";
  export const ServiceWorkerVersionRunningStatusSchema: S.ConstraintDecoder<unknown> = S.Literals(["stopped","starting","running","stopping"]);
  export function parseServiceWorkerVersionRunningStatus(value: unknown): ServiceWorkerVersionRunningStatus { return decodeProtocol<ServiceWorkerVersionRunningStatus>("ServiceWorker.ServiceWorkerVersionRunningStatus", ServiceWorkerVersionRunningStatusSchema, value); }
  export type ServiceWorkerVersionStatus = "new" | "installing" | "installed" | "activating" | "activated" | "redundant";
  export const ServiceWorkerVersionStatusSchema: S.ConstraintDecoder<unknown> = S.Literals(["new","installing","installed","activating","activated","redundant"]);
  export function parseServiceWorkerVersionStatus(value: unknown): ServiceWorkerVersionStatus { return decodeProtocol<ServiceWorkerVersionStatus>("ServiceWorker.ServiceWorkerVersionStatus", ServiceWorkerVersionStatusSchema, value); }
  export type ServiceWorkerVersion = { "versionId": string; "registrationId": ServiceWorker.RegistrationID; "scriptURL": string; "runningStatus": ServiceWorker.ServiceWorkerVersionRunningStatus; "status": ServiceWorker.ServiceWorkerVersionStatus; "scriptLastModified"?: number; "scriptResponseTime"?: number; "controlledClients"?: Array<Target.TargetID>; "targetId"?: Target.TargetID; "routerRules"?: string };
  export const ServiceWorkerVersionSchema: S.ConstraintDecoder<unknown> = S.Struct({ "versionId": S.String, "registrationId": S.suspend(() => ServiceWorker.RegistrationIDSchema), "scriptURL": S.String, "runningStatus": S.suspend(() => ServiceWorker.ServiceWorkerVersionRunningStatusSchema), "status": S.suspend(() => ServiceWorker.ServiceWorkerVersionStatusSchema), "scriptLastModified": S.optionalKey(S.Finite), "scriptResponseTime": S.optionalKey(S.Finite), "controlledClients": S.optionalKey(S.Array(S.suspend(() => Target.TargetIDSchema))), "targetId": S.optionalKey(S.suspend(() => Target.TargetIDSchema)), "routerRules": S.optionalKey(S.String) });
  export function parseServiceWorkerVersion(value: unknown): ServiceWorkerVersion { return decodeProtocol<ServiceWorkerVersion>("ServiceWorker.ServiceWorkerVersion", ServiceWorkerVersionSchema, value); }
  export type ServiceWorkerErrorMessage = { "errorMessage": string; "registrationId": ServiceWorker.RegistrationID; "versionId": string; "sourceURL": string; "lineNumber": number; "columnNumber": number };
  export const ServiceWorkerErrorMessageSchema: S.ConstraintDecoder<unknown> = S.Struct({ "errorMessage": S.String, "registrationId": S.suspend(() => ServiceWorker.RegistrationIDSchema), "versionId": S.String, "sourceURL": S.String, "lineNumber": S.Int, "columnNumber": S.Int });
  export function parseServiceWorkerErrorMessage(value: unknown): ServiceWorkerErrorMessage { return decodeProtocol<ServiceWorkerErrorMessage>("ServiceWorker.ServiceWorkerErrorMessage", ServiceWorkerErrorMessageSchema, value); }
  export type DeliverPushMessageParams = { "origin": string; "registrationId": ServiceWorker.RegistrationID; "data": string };
  export type DeliverPushMessageResult = {  };
  const DeliverPushMessageResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function deliverPushMessage(params: DeliverPushMessageParams): CdpCommand<DeliverPushMessageResult> { return cdpCommand<DeliverPushMessageResult>("ServiceWorker.deliverPushMessage", params, DeliverPushMessageResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("ServiceWorker.disable", params, DisableResultSchema); }
  export type DispatchSyncEventParams = { "origin": string; "registrationId": ServiceWorker.RegistrationID; "tag": string; "lastChance": boolean };
  export type DispatchSyncEventResult = {  };
  const DispatchSyncEventResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function dispatchSyncEvent(params: DispatchSyncEventParams): CdpCommand<DispatchSyncEventResult> { return cdpCommand<DispatchSyncEventResult>("ServiceWorker.dispatchSyncEvent", params, DispatchSyncEventResultSchema); }
  export type DispatchPeriodicSyncEventParams = { "origin": string; "registrationId": ServiceWorker.RegistrationID; "tag": string };
  export type DispatchPeriodicSyncEventResult = {  };
  const DispatchPeriodicSyncEventResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function dispatchPeriodicSyncEvent(params: DispatchPeriodicSyncEventParams): CdpCommand<DispatchPeriodicSyncEventResult> { return cdpCommand<DispatchPeriodicSyncEventResult>("ServiceWorker.dispatchPeriodicSyncEvent", params, DispatchPeriodicSyncEventResultSchema); }
  export type EnableParams = {  };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("ServiceWorker.enable", params, EnableResultSchema); }
  export type SetForceUpdateOnPageLoadParams = { "forceUpdateOnPageLoad": boolean };
  export type SetForceUpdateOnPageLoadResult = {  };
  const SetForceUpdateOnPageLoadResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setForceUpdateOnPageLoad(params: SetForceUpdateOnPageLoadParams): CdpCommand<SetForceUpdateOnPageLoadResult> { return cdpCommand<SetForceUpdateOnPageLoadResult>("ServiceWorker.setForceUpdateOnPageLoad", params, SetForceUpdateOnPageLoadResultSchema); }
  export type SkipWaitingParams = { "scopeURL": string };
  export type SkipWaitingResult = {  };
  const SkipWaitingResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function skipWaiting(params: SkipWaitingParams): CdpCommand<SkipWaitingResult> { return cdpCommand<SkipWaitingResult>("ServiceWorker.skipWaiting", params, SkipWaitingResultSchema); }
  export type StartWorkerParams = { "scopeURL": string };
  export type StartWorkerResult = {  };
  const StartWorkerResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function startWorker(params: StartWorkerParams): CdpCommand<StartWorkerResult> { return cdpCommand<StartWorkerResult>("ServiceWorker.startWorker", params, StartWorkerResultSchema); }
  export type StopAllWorkersParams = {  };
  export type StopAllWorkersResult = {  };
  const StopAllWorkersResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function stopAllWorkers(params: StopAllWorkersParams = {}): CdpCommand<StopAllWorkersResult> { return cdpCommand<StopAllWorkersResult>("ServiceWorker.stopAllWorkers", params, StopAllWorkersResultSchema); }
  export type StopWorkerParams = { "versionId": string };
  export type StopWorkerResult = {  };
  const StopWorkerResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function stopWorker(params: StopWorkerParams): CdpCommand<StopWorkerResult> { return cdpCommand<StopWorkerResult>("ServiceWorker.stopWorker", params, StopWorkerResultSchema); }
  export type UnregisterParams = { "scopeURL": string };
  export type UnregisterResult = {  };
  const UnregisterResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function unregister(params: UnregisterParams): CdpCommand<UnregisterResult> { return cdpCommand<UnregisterResult>("ServiceWorker.unregister", params, UnregisterResultSchema); }
  export type UpdateRegistrationParams = { "scopeURL": string };
  export type UpdateRegistrationResult = {  };
  const UpdateRegistrationResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function updateRegistration(params: UpdateRegistrationParams): CdpCommand<UpdateRegistrationResult> { return cdpCommand<UpdateRegistrationResult>("ServiceWorker.updateRegistration", params, UpdateRegistrationResultSchema); }
  export const events = {
    workerErrorReported: cdpEvent<{ "errorMessage": ServiceWorker.ServiceWorkerErrorMessage }>("ServiceWorker.workerErrorReported", S.Struct({ "errorMessage": S.suspend(() => ServiceWorker.ServiceWorkerErrorMessageSchema) })),
    workerRegistrationUpdated: cdpEvent<{ "registrations": Array<ServiceWorker.ServiceWorkerRegistration> }>("ServiceWorker.workerRegistrationUpdated", S.Struct({ "registrations": S.Array(S.suspend(() => ServiceWorker.ServiceWorkerRegistrationSchema)) })),
    workerVersionUpdated: cdpEvent<{ "versions": Array<ServiceWorker.ServiceWorkerVersion> }>("ServiceWorker.workerVersionUpdated", S.Struct({ "versions": S.Array(S.suspend(() => ServiceWorker.ServiceWorkerVersionSchema)) })),
  };
}
export namespace SmartCardEmulation {
  export type ResultCode = "success" | "removed-card" | "reset-card" | "unpowered-card" | "unresponsive-card" | "unsupported-card" | "reader-unavailable" | "sharing-violation" | "not-transacted" | "no-smartcard" | "proto-mismatch" | "system-cancelled" | "not-ready" | "cancelled" | "insufficient-buffer" | "invalid-handle" | "invalid-parameter" | "invalid-value" | "no-memory" | "timeout" | "unknown-reader" | "unsupported-feature" | "no-readers-available" | "service-stopped" | "no-service" | "comm-error" | "internal-error" | "server-too-busy" | "unexpected" | "shutdown" | "unknown-card" | "unknown";
  export const ResultCodeSchema: S.ConstraintDecoder<unknown> = S.Literals(["success","removed-card","reset-card","unpowered-card","unresponsive-card","unsupported-card","reader-unavailable","sharing-violation","not-transacted","no-smartcard","proto-mismatch","system-cancelled","not-ready","cancelled","insufficient-buffer","invalid-handle","invalid-parameter","invalid-value","no-memory","timeout","unknown-reader","unsupported-feature","no-readers-available","service-stopped","no-service","comm-error","internal-error","server-too-busy","unexpected","shutdown","unknown-card","unknown"]);
  export function parseResultCode(value: unknown): ResultCode { return decodeProtocol<ResultCode>("SmartCardEmulation.ResultCode", ResultCodeSchema, value); }
  export type ShareMode = "shared" | "exclusive" | "direct";
  export const ShareModeSchema: S.ConstraintDecoder<unknown> = S.Literals(["shared","exclusive","direct"]);
  export function parseShareMode(value: unknown): ShareMode { return decodeProtocol<ShareMode>("SmartCardEmulation.ShareMode", ShareModeSchema, value); }
  export type Disposition = "leave-card" | "reset-card" | "unpower-card" | "eject-card";
  export const DispositionSchema: S.ConstraintDecoder<unknown> = S.Literals(["leave-card","reset-card","unpower-card","eject-card"]);
  export function parseDisposition(value: unknown): Disposition { return decodeProtocol<Disposition>("SmartCardEmulation.Disposition", DispositionSchema, value); }
  export type ConnectionState = "absent" | "present" | "swallowed" | "powered" | "negotiable" | "specific";
  export const ConnectionStateSchema: S.ConstraintDecoder<unknown> = S.Literals(["absent","present","swallowed","powered","negotiable","specific"]);
  export function parseConnectionState(value: unknown): ConnectionState { return decodeProtocol<ConnectionState>("SmartCardEmulation.ConnectionState", ConnectionStateSchema, value); }
  export type ReaderStateFlags = { "unaware"?: boolean; "ignore"?: boolean; "changed"?: boolean; "unknown"?: boolean; "unavailable"?: boolean; "empty"?: boolean; "present"?: boolean; "exclusive"?: boolean; "inuse"?: boolean; "mute"?: boolean; "unpowered"?: boolean };
  export const ReaderStateFlagsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "unaware": S.optionalKey(S.Boolean), "ignore": S.optionalKey(S.Boolean), "changed": S.optionalKey(S.Boolean), "unknown": S.optionalKey(S.Boolean), "unavailable": S.optionalKey(S.Boolean), "empty": S.optionalKey(S.Boolean), "present": S.optionalKey(S.Boolean), "exclusive": S.optionalKey(S.Boolean), "inuse": S.optionalKey(S.Boolean), "mute": S.optionalKey(S.Boolean), "unpowered": S.optionalKey(S.Boolean) });
  export function parseReaderStateFlags(value: unknown): ReaderStateFlags { return decodeProtocol<ReaderStateFlags>("SmartCardEmulation.ReaderStateFlags", ReaderStateFlagsSchema, value); }
  export type ProtocolSet = { "t0"?: boolean; "t1"?: boolean; "raw"?: boolean };
  export const ProtocolSetSchema: S.ConstraintDecoder<unknown> = S.Struct({ "t0": S.optionalKey(S.Boolean), "t1": S.optionalKey(S.Boolean), "raw": S.optionalKey(S.Boolean) });
  export function parseProtocolSet(value: unknown): ProtocolSet { return decodeProtocol<ProtocolSet>("SmartCardEmulation.ProtocolSet", ProtocolSetSchema, value); }
  export type Protocol = "t0" | "t1" | "raw";
  export const ProtocolSchema: S.ConstraintDecoder<unknown> = S.Literals(["t0","t1","raw"]);
  export function parseProtocol(value: unknown): Protocol { return decodeProtocol<Protocol>("SmartCardEmulation.Protocol", ProtocolSchema, value); }
  export type ReaderStateIn = { "reader": string; "currentState": SmartCardEmulation.ReaderStateFlags; "currentInsertionCount": number };
  export const ReaderStateInSchema: S.ConstraintDecoder<unknown> = S.Struct({ "reader": S.String, "currentState": S.suspend(() => SmartCardEmulation.ReaderStateFlagsSchema), "currentInsertionCount": S.Int });
  export function parseReaderStateIn(value: unknown): ReaderStateIn { return decodeProtocol<ReaderStateIn>("SmartCardEmulation.ReaderStateIn", ReaderStateInSchema, value); }
  export type ReaderStateOut = { "reader": string; "eventState": SmartCardEmulation.ReaderStateFlags; "eventCount": number; "atr": string };
  export const ReaderStateOutSchema: S.ConstraintDecoder<unknown> = S.Struct({ "reader": S.String, "eventState": S.suspend(() => SmartCardEmulation.ReaderStateFlagsSchema), "eventCount": S.Int, "atr": S.String });
  export function parseReaderStateOut(value: unknown): ReaderStateOut { return decodeProtocol<ReaderStateOut>("SmartCardEmulation.ReaderStateOut", ReaderStateOutSchema, value); }
  export type EnableParams = {  };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("SmartCardEmulation.enable", params, EnableResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("SmartCardEmulation.disable", params, DisableResultSchema); }
  export type ReportEstablishContextResultParams = { "requestId": string; "contextId": number };
  export type ReportEstablishContextResultResult = {  };
  const ReportEstablishContextResultResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function reportEstablishContextResult(params: ReportEstablishContextResultParams): CdpCommand<ReportEstablishContextResultResult> { return cdpCommand<ReportEstablishContextResultResult>("SmartCardEmulation.reportEstablishContextResult", params, ReportEstablishContextResultResultSchema); }
  export type ReportReleaseContextResultParams = { "requestId": string };
  export type ReportReleaseContextResultResult = {  };
  const ReportReleaseContextResultResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function reportReleaseContextResult(params: ReportReleaseContextResultParams): CdpCommand<ReportReleaseContextResultResult> { return cdpCommand<ReportReleaseContextResultResult>("SmartCardEmulation.reportReleaseContextResult", params, ReportReleaseContextResultResultSchema); }
  export type ReportListReadersResultParams = { "requestId": string; "readers": Array<string> };
  export type ReportListReadersResultResult = {  };
  const ReportListReadersResultResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function reportListReadersResult(params: ReportListReadersResultParams): CdpCommand<ReportListReadersResultResult> { return cdpCommand<ReportListReadersResultResult>("SmartCardEmulation.reportListReadersResult", params, ReportListReadersResultResultSchema); }
  export type ReportGetStatusChangeResultParams = { "requestId": string; "readerStates": Array<SmartCardEmulation.ReaderStateOut> };
  export type ReportGetStatusChangeResultResult = {  };
  const ReportGetStatusChangeResultResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function reportGetStatusChangeResult(params: ReportGetStatusChangeResultParams): CdpCommand<ReportGetStatusChangeResultResult> { return cdpCommand<ReportGetStatusChangeResultResult>("SmartCardEmulation.reportGetStatusChangeResult", params, ReportGetStatusChangeResultResultSchema); }
  export type ReportBeginTransactionResultParams = { "requestId": string; "handle": number };
  export type ReportBeginTransactionResultResult = {  };
  const ReportBeginTransactionResultResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function reportBeginTransactionResult(params: ReportBeginTransactionResultParams): CdpCommand<ReportBeginTransactionResultResult> { return cdpCommand<ReportBeginTransactionResultResult>("SmartCardEmulation.reportBeginTransactionResult", params, ReportBeginTransactionResultResultSchema); }
  export type ReportPlainResultParams = { "requestId": string };
  export type ReportPlainResultResult = {  };
  const ReportPlainResultResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function reportPlainResult(params: ReportPlainResultParams): CdpCommand<ReportPlainResultResult> { return cdpCommand<ReportPlainResultResult>("SmartCardEmulation.reportPlainResult", params, ReportPlainResultResultSchema); }
  export type ReportConnectResultParams = { "requestId": string; "handle": number; "activeProtocol"?: SmartCardEmulation.Protocol };
  export type ReportConnectResultResult = {  };
  const ReportConnectResultResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function reportConnectResult(params: ReportConnectResultParams): CdpCommand<ReportConnectResultResult> { return cdpCommand<ReportConnectResultResult>("SmartCardEmulation.reportConnectResult", params, ReportConnectResultResultSchema); }
  export type ReportDataResultParams = { "requestId": string; "data": string };
  export type ReportDataResultResult = {  };
  const ReportDataResultResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function reportDataResult(params: ReportDataResultParams): CdpCommand<ReportDataResultResult> { return cdpCommand<ReportDataResultResult>("SmartCardEmulation.reportDataResult", params, ReportDataResultResultSchema); }
  export type ReportStatusResultParams = { "requestId": string; "readerName": string; "state": SmartCardEmulation.ConnectionState; "atr": string; "protocol"?: SmartCardEmulation.Protocol };
  export type ReportStatusResultResult = {  };
  const ReportStatusResultResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function reportStatusResult(params: ReportStatusResultParams): CdpCommand<ReportStatusResultResult> { return cdpCommand<ReportStatusResultResult>("SmartCardEmulation.reportStatusResult", params, ReportStatusResultResultSchema); }
  export type ReportErrorParams = { "requestId": string; "resultCode": SmartCardEmulation.ResultCode };
  export type ReportErrorResult = {  };
  const ReportErrorResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function reportError(params: ReportErrorParams): CdpCommand<ReportErrorResult> { return cdpCommand<ReportErrorResult>("SmartCardEmulation.reportError", params, ReportErrorResultSchema); }
  export const events = {
    establishContextRequested: cdpEvent<{ "requestId": string }>("SmartCardEmulation.establishContextRequested", S.Struct({ "requestId": S.String })),
    releaseContextRequested: cdpEvent<{ "requestId": string; "contextId": number }>("SmartCardEmulation.releaseContextRequested", S.Struct({ "requestId": S.String, "contextId": S.Int })),
    listReadersRequested: cdpEvent<{ "requestId": string; "contextId": number }>("SmartCardEmulation.listReadersRequested", S.Struct({ "requestId": S.String, "contextId": S.Int })),
    getStatusChangeRequested: cdpEvent<{ "requestId": string; "contextId": number; "readerStates": Array<SmartCardEmulation.ReaderStateIn>; "timeout"?: number }>("SmartCardEmulation.getStatusChangeRequested", S.Struct({ "requestId": S.String, "contextId": S.Int, "readerStates": S.Array(S.suspend(() => SmartCardEmulation.ReaderStateInSchema)), "timeout": S.optionalKey(S.Int) })),
    cancelRequested: cdpEvent<{ "requestId": string; "contextId": number }>("SmartCardEmulation.cancelRequested", S.Struct({ "requestId": S.String, "contextId": S.Int })),
    connectRequested: cdpEvent<{ "requestId": string; "contextId": number; "reader": string; "shareMode": SmartCardEmulation.ShareMode; "preferredProtocols": SmartCardEmulation.ProtocolSet }>("SmartCardEmulation.connectRequested", S.Struct({ "requestId": S.String, "contextId": S.Int, "reader": S.String, "shareMode": S.suspend(() => SmartCardEmulation.ShareModeSchema), "preferredProtocols": S.suspend(() => SmartCardEmulation.ProtocolSetSchema) })),
    disconnectRequested: cdpEvent<{ "requestId": string; "handle": number; "disposition": SmartCardEmulation.Disposition }>("SmartCardEmulation.disconnectRequested", S.Struct({ "requestId": S.String, "handle": S.Int, "disposition": S.suspend(() => SmartCardEmulation.DispositionSchema) })),
    transmitRequested: cdpEvent<{ "requestId": string; "handle": number; "data": string; "protocol"?: SmartCardEmulation.Protocol }>("SmartCardEmulation.transmitRequested", S.Struct({ "requestId": S.String, "handle": S.Int, "data": S.String, "protocol": S.optionalKey(S.suspend(() => SmartCardEmulation.ProtocolSchema)) })),
    controlRequested: cdpEvent<{ "requestId": string; "handle": number; "controlCode": number; "data": string }>("SmartCardEmulation.controlRequested", S.Struct({ "requestId": S.String, "handle": S.Int, "controlCode": S.Int, "data": S.String })),
    getAttribRequested: cdpEvent<{ "requestId": string; "handle": number; "attribId": number }>("SmartCardEmulation.getAttribRequested", S.Struct({ "requestId": S.String, "handle": S.Int, "attribId": S.Int })),
    setAttribRequested: cdpEvent<{ "requestId": string; "handle": number; "attribId": number; "data": string }>("SmartCardEmulation.setAttribRequested", S.Struct({ "requestId": S.String, "handle": S.Int, "attribId": S.Int, "data": S.String })),
    statusRequested: cdpEvent<{ "requestId": string; "handle": number }>("SmartCardEmulation.statusRequested", S.Struct({ "requestId": S.String, "handle": S.Int })),
    beginTransactionRequested: cdpEvent<{ "requestId": string; "handle": number }>("SmartCardEmulation.beginTransactionRequested", S.Struct({ "requestId": S.String, "handle": S.Int })),
    endTransactionRequested: cdpEvent<{ "requestId": string; "handle": number; "disposition": SmartCardEmulation.Disposition }>("SmartCardEmulation.endTransactionRequested", S.Struct({ "requestId": S.String, "handle": S.Int, "disposition": S.suspend(() => SmartCardEmulation.DispositionSchema) })),
  };
}
export namespace Storage {
  export type SerializedStorageKey = string;
  export const SerializedStorageKeySchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseSerializedStorageKey(value: unknown): SerializedStorageKey { return decodeProtocol<SerializedStorageKey>("Storage.SerializedStorageKey", SerializedStorageKeySchema, value); }
  export type StorageType = "cookies" | "file_systems" | "indexeddb" | "local_storage" | "shader_cache" | "websql" | "service_workers" | "cache_storage" | "interest_groups" | "shared_storage" | "storage_buckets" | "all" | "other";
  export const StorageTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["cookies","file_systems","indexeddb","local_storage","shader_cache","websql","service_workers","cache_storage","interest_groups","shared_storage","storage_buckets","all","other"]);
  export function parseStorageType(value: unknown): StorageType { return decodeProtocol<StorageType>("Storage.StorageType", StorageTypeSchema, value); }
  export type UsageForType = { "storageType": Storage.StorageType; "usage": number };
  export const UsageForTypeSchema: S.ConstraintDecoder<unknown> = S.Struct({ "storageType": S.suspend(() => Storage.StorageTypeSchema), "usage": S.Finite });
  export function parseUsageForType(value: unknown): UsageForType { return decodeProtocol<UsageForType>("Storage.UsageForType", UsageForTypeSchema, value); }
  export type TrustTokens = { "issuerOrigin": string; "count": number };
  export const TrustTokensSchema: S.ConstraintDecoder<unknown> = S.Struct({ "issuerOrigin": S.String, "count": S.Finite });
  export function parseTrustTokens(value: unknown): TrustTokens { return decodeProtocol<TrustTokens>("Storage.TrustTokens", TrustTokensSchema, value); }
  export type InterestGroupAuctionId = string;
  export const InterestGroupAuctionIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseInterestGroupAuctionId(value: unknown): InterestGroupAuctionId { return decodeProtocol<InterestGroupAuctionId>("Storage.InterestGroupAuctionId", InterestGroupAuctionIdSchema, value); }
  export type InterestGroupAccessType = "join" | "leave" | "update" | "loaded" | "bid" | "win" | "additionalBid" | "additionalBidWin" | "topLevelBid" | "topLevelAdditionalBid" | "clear";
  export const InterestGroupAccessTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["join","leave","update","loaded","bid","win","additionalBid","additionalBidWin","topLevelBid","topLevelAdditionalBid","clear"]);
  export function parseInterestGroupAccessType(value: unknown): InterestGroupAccessType { return decodeProtocol<InterestGroupAccessType>("Storage.InterestGroupAccessType", InterestGroupAccessTypeSchema, value); }
  export type InterestGroupAuctionEventType = "started" | "configResolved";
  export const InterestGroupAuctionEventTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["started","configResolved"]);
  export function parseInterestGroupAuctionEventType(value: unknown): InterestGroupAuctionEventType { return decodeProtocol<InterestGroupAuctionEventType>("Storage.InterestGroupAuctionEventType", InterestGroupAuctionEventTypeSchema, value); }
  export type InterestGroupAuctionFetchType = "bidderJs" | "bidderWasm" | "sellerJs" | "bidderTrustedSignals" | "sellerTrustedSignals";
  export const InterestGroupAuctionFetchTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["bidderJs","bidderWasm","sellerJs","bidderTrustedSignals","sellerTrustedSignals"]);
  export function parseInterestGroupAuctionFetchType(value: unknown): InterestGroupAuctionFetchType { return decodeProtocol<InterestGroupAuctionFetchType>("Storage.InterestGroupAuctionFetchType", InterestGroupAuctionFetchTypeSchema, value); }
  export type SharedStorageAccessScope = "window" | "sharedStorageWorklet" | "protectedAudienceWorklet" | "header";
  export const SharedStorageAccessScopeSchema: S.ConstraintDecoder<unknown> = S.Literals(["window","sharedStorageWorklet","protectedAudienceWorklet","header"]);
  export function parseSharedStorageAccessScope(value: unknown): SharedStorageAccessScope { return decodeProtocol<SharedStorageAccessScope>("Storage.SharedStorageAccessScope", SharedStorageAccessScopeSchema, value); }
  export type SharedStorageAccessMethod = "addModule" | "createWorklet" | "selectURL" | "run" | "batchUpdate" | "set" | "append" | "delete" | "clear" | "get" | "keys" | "values" | "entries" | "length" | "remainingBudget";
  export const SharedStorageAccessMethodSchema: S.ConstraintDecoder<unknown> = S.Literals(["addModule","createWorklet","selectURL","run","batchUpdate","set","append","delete","clear","get","keys","values","entries","length","remainingBudget"]);
  export function parseSharedStorageAccessMethod(value: unknown): SharedStorageAccessMethod { return decodeProtocol<SharedStorageAccessMethod>("Storage.SharedStorageAccessMethod", SharedStorageAccessMethodSchema, value); }
  export type SharedStorageEntry = { "key": string; "value": string };
  export const SharedStorageEntrySchema: S.ConstraintDecoder<unknown> = S.Struct({ "key": S.String, "value": S.String });
  export function parseSharedStorageEntry(value: unknown): SharedStorageEntry { return decodeProtocol<SharedStorageEntry>("Storage.SharedStorageEntry", SharedStorageEntrySchema, value); }
  export type SharedStorageMetadata = { "creationTime": Network.TimeSinceEpoch; "length": number; "remainingBudget": number; "bytesUsed": number };
  export const SharedStorageMetadataSchema: S.ConstraintDecoder<unknown> = S.Struct({ "creationTime": S.suspend(() => Network.TimeSinceEpochSchema), "length": S.Int, "remainingBudget": S.Finite, "bytesUsed": S.Int });
  export function parseSharedStorageMetadata(value: unknown): SharedStorageMetadata { return decodeProtocol<SharedStorageMetadata>("Storage.SharedStorageMetadata", SharedStorageMetadataSchema, value); }
  export type SharedStoragePrivateAggregationConfig = { "aggregationCoordinatorOrigin"?: string; "contextId"?: string; "filteringIdMaxBytes": number; "maxContributions"?: number };
  export const SharedStoragePrivateAggregationConfigSchema: S.ConstraintDecoder<unknown> = S.Struct({ "aggregationCoordinatorOrigin": S.optionalKey(S.String), "contextId": S.optionalKey(S.String), "filteringIdMaxBytes": S.Int, "maxContributions": S.optionalKey(S.Int) });
  export function parseSharedStoragePrivateAggregationConfig(value: unknown): SharedStoragePrivateAggregationConfig { return decodeProtocol<SharedStoragePrivateAggregationConfig>("Storage.SharedStoragePrivateAggregationConfig", SharedStoragePrivateAggregationConfigSchema, value); }
  export type SharedStorageReportingMetadata = { "eventType": string; "reportingUrl": string };
  export const SharedStorageReportingMetadataSchema: S.ConstraintDecoder<unknown> = S.Struct({ "eventType": S.String, "reportingUrl": S.String });
  export function parseSharedStorageReportingMetadata(value: unknown): SharedStorageReportingMetadata { return decodeProtocol<SharedStorageReportingMetadata>("Storage.SharedStorageReportingMetadata", SharedStorageReportingMetadataSchema, value); }
  export type SharedStorageUrlWithMetadata = { "url": string; "reportingMetadata": Array<Storage.SharedStorageReportingMetadata> };
  export const SharedStorageUrlWithMetadataSchema: S.ConstraintDecoder<unknown> = S.Struct({ "url": S.String, "reportingMetadata": S.Array(S.suspend(() => Storage.SharedStorageReportingMetadataSchema)) });
  export function parseSharedStorageUrlWithMetadata(value: unknown): SharedStorageUrlWithMetadata { return decodeProtocol<SharedStorageUrlWithMetadata>("Storage.SharedStorageUrlWithMetadata", SharedStorageUrlWithMetadataSchema, value); }
  export type SharedStorageAccessParams = { "scriptSourceUrl"?: string; "dataOrigin"?: string; "operationName"?: string; "operationId"?: string; "keepAlive"?: boolean; "privateAggregationConfig"?: Storage.SharedStoragePrivateAggregationConfig; "serializedData"?: string; "urlsWithMetadata"?: Array<Storage.SharedStorageUrlWithMetadata>; "urnUuid"?: string; "key"?: string; "value"?: string; "ignoreIfPresent"?: boolean; "workletOrdinal"?: number; "workletTargetId"?: Target.TargetID; "withLock"?: string; "batchUpdateId"?: string; "batchSize"?: number };
  export const SharedStorageAccessParamsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "scriptSourceUrl": S.optionalKey(S.String), "dataOrigin": S.optionalKey(S.String), "operationName": S.optionalKey(S.String), "operationId": S.optionalKey(S.String), "keepAlive": S.optionalKey(S.Boolean), "privateAggregationConfig": S.optionalKey(S.suspend(() => Storage.SharedStoragePrivateAggregationConfigSchema)), "serializedData": S.optionalKey(S.String), "urlsWithMetadata": S.optionalKey(S.Array(S.suspend(() => Storage.SharedStorageUrlWithMetadataSchema))), "urnUuid": S.optionalKey(S.String), "key": S.optionalKey(S.String), "value": S.optionalKey(S.String), "ignoreIfPresent": S.optionalKey(S.Boolean), "workletOrdinal": S.optionalKey(S.Int), "workletTargetId": S.optionalKey(S.suspend(() => Target.TargetIDSchema)), "withLock": S.optionalKey(S.String), "batchUpdateId": S.optionalKey(S.String), "batchSize": S.optionalKey(S.Int) });
  export function parseSharedStorageAccessParams(value: unknown): SharedStorageAccessParams { return decodeProtocol<SharedStorageAccessParams>("Storage.SharedStorageAccessParams", SharedStorageAccessParamsSchema, value); }
  export type StorageBucketsDurability = "relaxed" | "strict";
  export const StorageBucketsDurabilitySchema: S.ConstraintDecoder<unknown> = S.Literals(["relaxed","strict"]);
  export function parseStorageBucketsDurability(value: unknown): StorageBucketsDurability { return decodeProtocol<StorageBucketsDurability>("Storage.StorageBucketsDurability", StorageBucketsDurabilitySchema, value); }
  export type StorageBucket = { "storageKey": Storage.SerializedStorageKey; "name"?: string };
  export const StorageBucketSchema: S.ConstraintDecoder<unknown> = S.Struct({ "storageKey": S.suspend(() => Storage.SerializedStorageKeySchema), "name": S.optionalKey(S.String) });
  export function parseStorageBucket(value: unknown): StorageBucket { return decodeProtocol<StorageBucket>("Storage.StorageBucket", StorageBucketSchema, value); }
  export type StorageBucketInfo = { "bucket": Storage.StorageBucket; "id": string; "expiration": Network.TimeSinceEpoch; "quota": number; "persistent": boolean; "durability": Storage.StorageBucketsDurability };
  export const StorageBucketInfoSchema: S.ConstraintDecoder<unknown> = S.Struct({ "bucket": S.suspend(() => Storage.StorageBucketSchema), "id": S.String, "expiration": S.suspend(() => Network.TimeSinceEpochSchema), "quota": S.Finite, "persistent": S.Boolean, "durability": S.suspend(() => Storage.StorageBucketsDurabilitySchema) });
  export function parseStorageBucketInfo(value: unknown): StorageBucketInfo { return decodeProtocol<StorageBucketInfo>("Storage.StorageBucketInfo", StorageBucketInfoSchema, value); }
  export type AttributionReportingSourceType = "navigation" | "event";
  export const AttributionReportingSourceTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["navigation","event"]);
  export function parseAttributionReportingSourceType(value: unknown): AttributionReportingSourceType { return decodeProtocol<AttributionReportingSourceType>("Storage.AttributionReportingSourceType", AttributionReportingSourceTypeSchema, value); }
  export type UnsignedInt64AsBase10 = string;
  export const UnsignedInt64AsBase10Schema: S.ConstraintDecoder<unknown> = S.String;
  export function parseUnsignedInt64AsBase10(value: unknown): UnsignedInt64AsBase10 { return decodeProtocol<UnsignedInt64AsBase10>("Storage.UnsignedInt64AsBase10", UnsignedInt64AsBase10Schema, value); }
  export type UnsignedInt128AsBase16 = string;
  export const UnsignedInt128AsBase16Schema: S.ConstraintDecoder<unknown> = S.String;
  export function parseUnsignedInt128AsBase16(value: unknown): UnsignedInt128AsBase16 { return decodeProtocol<UnsignedInt128AsBase16>("Storage.UnsignedInt128AsBase16", UnsignedInt128AsBase16Schema, value); }
  export type SignedInt64AsBase10 = string;
  export const SignedInt64AsBase10Schema: S.ConstraintDecoder<unknown> = S.String;
  export function parseSignedInt64AsBase10(value: unknown): SignedInt64AsBase10 { return decodeProtocol<SignedInt64AsBase10>("Storage.SignedInt64AsBase10", SignedInt64AsBase10Schema, value); }
  export type AttributionReportingFilterDataEntry = { "key": string; "values": Array<string> };
  export const AttributionReportingFilterDataEntrySchema: S.ConstraintDecoder<unknown> = S.Struct({ "key": S.String, "values": S.Array(S.String) });
  export function parseAttributionReportingFilterDataEntry(value: unknown): AttributionReportingFilterDataEntry { return decodeProtocol<AttributionReportingFilterDataEntry>("Storage.AttributionReportingFilterDataEntry", AttributionReportingFilterDataEntrySchema, value); }
  export type AttributionReportingFilterConfig = { "filterValues": Array<Storage.AttributionReportingFilterDataEntry>; "lookbackWindow"?: number };
  export const AttributionReportingFilterConfigSchema: S.ConstraintDecoder<unknown> = S.Struct({ "filterValues": S.Array(S.suspend(() => Storage.AttributionReportingFilterDataEntrySchema)), "lookbackWindow": S.optionalKey(S.Int) });
  export function parseAttributionReportingFilterConfig(value: unknown): AttributionReportingFilterConfig { return decodeProtocol<AttributionReportingFilterConfig>("Storage.AttributionReportingFilterConfig", AttributionReportingFilterConfigSchema, value); }
  export type AttributionReportingFilterPair = { "filters": Array<Storage.AttributionReportingFilterConfig>; "notFilters": Array<Storage.AttributionReportingFilterConfig> };
  export const AttributionReportingFilterPairSchema: S.ConstraintDecoder<unknown> = S.Struct({ "filters": S.Array(S.suspend(() => Storage.AttributionReportingFilterConfigSchema)), "notFilters": S.Array(S.suspend(() => Storage.AttributionReportingFilterConfigSchema)) });
  export function parseAttributionReportingFilterPair(value: unknown): AttributionReportingFilterPair { return decodeProtocol<AttributionReportingFilterPair>("Storage.AttributionReportingFilterPair", AttributionReportingFilterPairSchema, value); }
  export type AttributionReportingAggregationKeysEntry = { "key": string; "value": Storage.UnsignedInt128AsBase16 };
  export const AttributionReportingAggregationKeysEntrySchema: S.ConstraintDecoder<unknown> = S.Struct({ "key": S.String, "value": S.suspend(() => Storage.UnsignedInt128AsBase16Schema) });
  export function parseAttributionReportingAggregationKeysEntry(value: unknown): AttributionReportingAggregationKeysEntry { return decodeProtocol<AttributionReportingAggregationKeysEntry>("Storage.AttributionReportingAggregationKeysEntry", AttributionReportingAggregationKeysEntrySchema, value); }
  export type AttributionReportingEventReportWindows = { "start": number; "ends": Array<number> };
  export const AttributionReportingEventReportWindowsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "start": S.Int, "ends": S.Array(S.Int) });
  export function parseAttributionReportingEventReportWindows(value: unknown): AttributionReportingEventReportWindows { return decodeProtocol<AttributionReportingEventReportWindows>("Storage.AttributionReportingEventReportWindows", AttributionReportingEventReportWindowsSchema, value); }
  export type AttributionReportingTriggerDataMatching = "exact" | "modulus";
  export const AttributionReportingTriggerDataMatchingSchema: S.ConstraintDecoder<unknown> = S.Literals(["exact","modulus"]);
  export function parseAttributionReportingTriggerDataMatching(value: unknown): AttributionReportingTriggerDataMatching { return decodeProtocol<AttributionReportingTriggerDataMatching>("Storage.AttributionReportingTriggerDataMatching", AttributionReportingTriggerDataMatchingSchema, value); }
  export type AttributionReportingAggregatableDebugReportingData = { "keyPiece": Storage.UnsignedInt128AsBase16; "value": number; "types": Array<string> };
  export const AttributionReportingAggregatableDebugReportingDataSchema: S.ConstraintDecoder<unknown> = S.Struct({ "keyPiece": S.suspend(() => Storage.UnsignedInt128AsBase16Schema), "value": S.Finite, "types": S.Array(S.String) });
  export function parseAttributionReportingAggregatableDebugReportingData(value: unknown): AttributionReportingAggregatableDebugReportingData { return decodeProtocol<AttributionReportingAggregatableDebugReportingData>("Storage.AttributionReportingAggregatableDebugReportingData", AttributionReportingAggregatableDebugReportingDataSchema, value); }
  export type AttributionReportingAggregatableDebugReportingConfig = { "budget"?: number; "keyPiece": Storage.UnsignedInt128AsBase16; "debugData": Array<Storage.AttributionReportingAggregatableDebugReportingData>; "aggregationCoordinatorOrigin"?: string };
  export const AttributionReportingAggregatableDebugReportingConfigSchema: S.ConstraintDecoder<unknown> = S.Struct({ "budget": S.optionalKey(S.Finite), "keyPiece": S.suspend(() => Storage.UnsignedInt128AsBase16Schema), "debugData": S.Array(S.suspend(() => Storage.AttributionReportingAggregatableDebugReportingDataSchema)), "aggregationCoordinatorOrigin": S.optionalKey(S.String) });
  export function parseAttributionReportingAggregatableDebugReportingConfig(value: unknown): AttributionReportingAggregatableDebugReportingConfig { return decodeProtocol<AttributionReportingAggregatableDebugReportingConfig>("Storage.AttributionReportingAggregatableDebugReportingConfig", AttributionReportingAggregatableDebugReportingConfigSchema, value); }
  export type AttributionScopesData = { "values": Array<string>; "limit": number; "maxEventStates": number };
  export const AttributionScopesDataSchema: S.ConstraintDecoder<unknown> = S.Struct({ "values": S.Array(S.String), "limit": S.Finite, "maxEventStates": S.Finite });
  export function parseAttributionScopesData(value: unknown): AttributionScopesData { return decodeProtocol<AttributionScopesData>("Storage.AttributionScopesData", AttributionScopesDataSchema, value); }
  export type AttributionReportingNamedBudgetDef = { "name": string; "budget": number };
  export const AttributionReportingNamedBudgetDefSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "budget": S.Int });
  export function parseAttributionReportingNamedBudgetDef(value: unknown): AttributionReportingNamedBudgetDef { return decodeProtocol<AttributionReportingNamedBudgetDef>("Storage.AttributionReportingNamedBudgetDef", AttributionReportingNamedBudgetDefSchema, value); }
  export type AttributionReportingSourceRegistration = { "time": Network.TimeSinceEpoch; "expiry": number; "triggerData": Array<number>; "eventReportWindows": Storage.AttributionReportingEventReportWindows; "aggregatableReportWindow": number; "type": Storage.AttributionReportingSourceType; "sourceOrigin": string; "reportingOrigin": string; "destinationSites": Array<string>; "eventId": Storage.UnsignedInt64AsBase10; "priority": Storage.SignedInt64AsBase10; "filterData": Array<Storage.AttributionReportingFilterDataEntry>; "aggregationKeys": Array<Storage.AttributionReportingAggregationKeysEntry>; "debugKey"?: Storage.UnsignedInt64AsBase10; "triggerDataMatching": Storage.AttributionReportingTriggerDataMatching; "destinationLimitPriority": Storage.SignedInt64AsBase10; "aggregatableDebugReportingConfig": Storage.AttributionReportingAggregatableDebugReportingConfig; "scopesData"?: Storage.AttributionScopesData; "maxEventLevelReports": number; "namedBudgets": Array<Storage.AttributionReportingNamedBudgetDef>; "debugReporting": boolean; "eventLevelEpsilon": number };
  export const AttributionReportingSourceRegistrationSchema: S.ConstraintDecoder<unknown> = S.Struct({ "time": S.suspend(() => Network.TimeSinceEpochSchema), "expiry": S.Int, "triggerData": S.Array(S.Finite), "eventReportWindows": S.suspend(() => Storage.AttributionReportingEventReportWindowsSchema), "aggregatableReportWindow": S.Int, "type": S.suspend(() => Storage.AttributionReportingSourceTypeSchema), "sourceOrigin": S.String, "reportingOrigin": S.String, "destinationSites": S.Array(S.String), "eventId": S.suspend(() => Storage.UnsignedInt64AsBase10Schema), "priority": S.suspend(() => Storage.SignedInt64AsBase10Schema), "filterData": S.Array(S.suspend(() => Storage.AttributionReportingFilterDataEntrySchema)), "aggregationKeys": S.Array(S.suspend(() => Storage.AttributionReportingAggregationKeysEntrySchema)), "debugKey": S.optionalKey(S.suspend(() => Storage.UnsignedInt64AsBase10Schema)), "triggerDataMatching": S.suspend(() => Storage.AttributionReportingTriggerDataMatchingSchema), "destinationLimitPriority": S.suspend(() => Storage.SignedInt64AsBase10Schema), "aggregatableDebugReportingConfig": S.suspend(() => Storage.AttributionReportingAggregatableDebugReportingConfigSchema), "scopesData": S.optionalKey(S.suspend(() => Storage.AttributionScopesDataSchema)), "maxEventLevelReports": S.Int, "namedBudgets": S.Array(S.suspend(() => Storage.AttributionReportingNamedBudgetDefSchema)), "debugReporting": S.Boolean, "eventLevelEpsilon": S.Finite });
  export function parseAttributionReportingSourceRegistration(value: unknown): AttributionReportingSourceRegistration { return decodeProtocol<AttributionReportingSourceRegistration>("Storage.AttributionReportingSourceRegistration", AttributionReportingSourceRegistrationSchema, value); }
  export type AttributionReportingSourceRegistrationResult = "success" | "internalError" | "insufficientSourceCapacity" | "insufficientUniqueDestinationCapacity" | "excessiveReportingOrigins" | "prohibitedByBrowserPolicy" | "successNoised" | "destinationReportingLimitReached" | "destinationGlobalLimitReached" | "destinationBothLimitsReached" | "reportingOriginsPerSiteLimitReached" | "exceedsMaxChannelCapacity" | "exceedsMaxScopesChannelCapacity" | "exceedsMaxTriggerStateCardinality" | "exceedsMaxEventStatesLimit" | "destinationPerDayReportingLimitReached";
  export const AttributionReportingSourceRegistrationResultSchema: S.ConstraintDecoder<unknown> = S.Literals(["success","internalError","insufficientSourceCapacity","insufficientUniqueDestinationCapacity","excessiveReportingOrigins","prohibitedByBrowserPolicy","successNoised","destinationReportingLimitReached","destinationGlobalLimitReached","destinationBothLimitsReached","reportingOriginsPerSiteLimitReached","exceedsMaxChannelCapacity","exceedsMaxScopesChannelCapacity","exceedsMaxTriggerStateCardinality","exceedsMaxEventStatesLimit","destinationPerDayReportingLimitReached"]);
  export function parseAttributionReportingSourceRegistrationResult(value: unknown): AttributionReportingSourceRegistrationResult { return decodeProtocol<AttributionReportingSourceRegistrationResult>("Storage.AttributionReportingSourceRegistrationResult", AttributionReportingSourceRegistrationResultSchema, value); }
  export type AttributionReportingSourceRegistrationTimeConfig = "include" | "exclude";
  export const AttributionReportingSourceRegistrationTimeConfigSchema: S.ConstraintDecoder<unknown> = S.Literals(["include","exclude"]);
  export function parseAttributionReportingSourceRegistrationTimeConfig(value: unknown): AttributionReportingSourceRegistrationTimeConfig { return decodeProtocol<AttributionReportingSourceRegistrationTimeConfig>("Storage.AttributionReportingSourceRegistrationTimeConfig", AttributionReportingSourceRegistrationTimeConfigSchema, value); }
  export type AttributionReportingAggregatableValueDictEntry = { "key": string; "value": number; "filteringId": Storage.UnsignedInt64AsBase10 };
  export const AttributionReportingAggregatableValueDictEntrySchema: S.ConstraintDecoder<unknown> = S.Struct({ "key": S.String, "value": S.Finite, "filteringId": S.suspend(() => Storage.UnsignedInt64AsBase10Schema) });
  export function parseAttributionReportingAggregatableValueDictEntry(value: unknown): AttributionReportingAggregatableValueDictEntry { return decodeProtocol<AttributionReportingAggregatableValueDictEntry>("Storage.AttributionReportingAggregatableValueDictEntry", AttributionReportingAggregatableValueDictEntrySchema, value); }
  export type AttributionReportingAggregatableValueEntry = { "values": Array<Storage.AttributionReportingAggregatableValueDictEntry>; "filters": Storage.AttributionReportingFilterPair };
  export const AttributionReportingAggregatableValueEntrySchema: S.ConstraintDecoder<unknown> = S.Struct({ "values": S.Array(S.suspend(() => Storage.AttributionReportingAggregatableValueDictEntrySchema)), "filters": S.suspend(() => Storage.AttributionReportingFilterPairSchema) });
  export function parseAttributionReportingAggregatableValueEntry(value: unknown): AttributionReportingAggregatableValueEntry { return decodeProtocol<AttributionReportingAggregatableValueEntry>("Storage.AttributionReportingAggregatableValueEntry", AttributionReportingAggregatableValueEntrySchema, value); }
  export type AttributionReportingEventTriggerData = { "data": Storage.UnsignedInt64AsBase10; "priority": Storage.SignedInt64AsBase10; "dedupKey"?: Storage.UnsignedInt64AsBase10; "filters": Storage.AttributionReportingFilterPair };
  export const AttributionReportingEventTriggerDataSchema: S.ConstraintDecoder<unknown> = S.Struct({ "data": S.suspend(() => Storage.UnsignedInt64AsBase10Schema), "priority": S.suspend(() => Storage.SignedInt64AsBase10Schema), "dedupKey": S.optionalKey(S.suspend(() => Storage.UnsignedInt64AsBase10Schema)), "filters": S.suspend(() => Storage.AttributionReportingFilterPairSchema) });
  export function parseAttributionReportingEventTriggerData(value: unknown): AttributionReportingEventTriggerData { return decodeProtocol<AttributionReportingEventTriggerData>("Storage.AttributionReportingEventTriggerData", AttributionReportingEventTriggerDataSchema, value); }
  export type AttributionReportingAggregatableTriggerData = { "keyPiece": Storage.UnsignedInt128AsBase16; "sourceKeys": Array<string>; "filters": Storage.AttributionReportingFilterPair };
  export const AttributionReportingAggregatableTriggerDataSchema: S.ConstraintDecoder<unknown> = S.Struct({ "keyPiece": S.suspend(() => Storage.UnsignedInt128AsBase16Schema), "sourceKeys": S.Array(S.String), "filters": S.suspend(() => Storage.AttributionReportingFilterPairSchema) });
  export function parseAttributionReportingAggregatableTriggerData(value: unknown): AttributionReportingAggregatableTriggerData { return decodeProtocol<AttributionReportingAggregatableTriggerData>("Storage.AttributionReportingAggregatableTriggerData", AttributionReportingAggregatableTriggerDataSchema, value); }
  export type AttributionReportingAggregatableDedupKey = { "dedupKey"?: Storage.UnsignedInt64AsBase10; "filters": Storage.AttributionReportingFilterPair };
  export const AttributionReportingAggregatableDedupKeySchema: S.ConstraintDecoder<unknown> = S.Struct({ "dedupKey": S.optionalKey(S.suspend(() => Storage.UnsignedInt64AsBase10Schema)), "filters": S.suspend(() => Storage.AttributionReportingFilterPairSchema) });
  export function parseAttributionReportingAggregatableDedupKey(value: unknown): AttributionReportingAggregatableDedupKey { return decodeProtocol<AttributionReportingAggregatableDedupKey>("Storage.AttributionReportingAggregatableDedupKey", AttributionReportingAggregatableDedupKeySchema, value); }
  export type AttributionReportingNamedBudgetCandidate = { "name"?: string; "filters": Storage.AttributionReportingFilterPair };
  export const AttributionReportingNamedBudgetCandidateSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.optionalKey(S.String), "filters": S.suspend(() => Storage.AttributionReportingFilterPairSchema) });
  export function parseAttributionReportingNamedBudgetCandidate(value: unknown): AttributionReportingNamedBudgetCandidate { return decodeProtocol<AttributionReportingNamedBudgetCandidate>("Storage.AttributionReportingNamedBudgetCandidate", AttributionReportingNamedBudgetCandidateSchema, value); }
  export type AttributionReportingTriggerRegistration = { "filters": Storage.AttributionReportingFilterPair; "debugKey"?: Storage.UnsignedInt64AsBase10; "aggregatableDedupKeys": Array<Storage.AttributionReportingAggregatableDedupKey>; "eventTriggerData": Array<Storage.AttributionReportingEventTriggerData>; "aggregatableTriggerData": Array<Storage.AttributionReportingAggregatableTriggerData>; "aggregatableValues": Array<Storage.AttributionReportingAggregatableValueEntry>; "aggregatableFilteringIdMaxBytes": number; "debugReporting": boolean; "aggregationCoordinatorOrigin"?: string; "sourceRegistrationTimeConfig": Storage.AttributionReportingSourceRegistrationTimeConfig; "triggerContextId"?: string; "aggregatableDebugReportingConfig": Storage.AttributionReportingAggregatableDebugReportingConfig; "scopes": Array<string>; "namedBudgets": Array<Storage.AttributionReportingNamedBudgetCandidate> };
  export const AttributionReportingTriggerRegistrationSchema: S.ConstraintDecoder<unknown> = S.Struct({ "filters": S.suspend(() => Storage.AttributionReportingFilterPairSchema), "debugKey": S.optionalKey(S.suspend(() => Storage.UnsignedInt64AsBase10Schema)), "aggregatableDedupKeys": S.Array(S.suspend(() => Storage.AttributionReportingAggregatableDedupKeySchema)), "eventTriggerData": S.Array(S.suspend(() => Storage.AttributionReportingEventTriggerDataSchema)), "aggregatableTriggerData": S.Array(S.suspend(() => Storage.AttributionReportingAggregatableTriggerDataSchema)), "aggregatableValues": S.Array(S.suspend(() => Storage.AttributionReportingAggregatableValueEntrySchema)), "aggregatableFilteringIdMaxBytes": S.Int, "debugReporting": S.Boolean, "aggregationCoordinatorOrigin": S.optionalKey(S.String), "sourceRegistrationTimeConfig": S.suspend(() => Storage.AttributionReportingSourceRegistrationTimeConfigSchema), "triggerContextId": S.optionalKey(S.String), "aggregatableDebugReportingConfig": S.suspend(() => Storage.AttributionReportingAggregatableDebugReportingConfigSchema), "scopes": S.Array(S.String), "namedBudgets": S.Array(S.suspend(() => Storage.AttributionReportingNamedBudgetCandidateSchema)) });
  export function parseAttributionReportingTriggerRegistration(value: unknown): AttributionReportingTriggerRegistration { return decodeProtocol<AttributionReportingTriggerRegistration>("Storage.AttributionReportingTriggerRegistration", AttributionReportingTriggerRegistrationSchema, value); }
  export type AttributionReportingEventLevelResult = "success" | "successDroppedLowerPriority" | "internalError" | "noCapacityForAttributionDestination" | "noMatchingSources" | "deduplicated" | "excessiveAttributions" | "priorityTooLow" | "neverAttributedSource" | "excessiveReportingOrigins" | "noMatchingSourceFilterData" | "prohibitedByBrowserPolicy" | "noMatchingConfigurations" | "excessiveReports" | "falselyAttributedSource" | "reportWindowPassed" | "notRegistered" | "reportWindowNotStarted" | "noMatchingTriggerData";
  export const AttributionReportingEventLevelResultSchema: S.ConstraintDecoder<unknown> = S.Literals(["success","successDroppedLowerPriority","internalError","noCapacityForAttributionDestination","noMatchingSources","deduplicated","excessiveAttributions","priorityTooLow","neverAttributedSource","excessiveReportingOrigins","noMatchingSourceFilterData","prohibitedByBrowserPolicy","noMatchingConfigurations","excessiveReports","falselyAttributedSource","reportWindowPassed","notRegistered","reportWindowNotStarted","noMatchingTriggerData"]);
  export function parseAttributionReportingEventLevelResult(value: unknown): AttributionReportingEventLevelResult { return decodeProtocol<AttributionReportingEventLevelResult>("Storage.AttributionReportingEventLevelResult", AttributionReportingEventLevelResultSchema, value); }
  export type AttributionReportingAggregatableResult = "success" | "internalError" | "noCapacityForAttributionDestination" | "noMatchingSources" | "excessiveAttributions" | "excessiveReportingOrigins" | "noHistograms" | "insufficientBudget" | "insufficientNamedBudget" | "noMatchingSourceFilterData" | "notRegistered" | "prohibitedByBrowserPolicy" | "deduplicated" | "reportWindowPassed" | "excessiveReports";
  export const AttributionReportingAggregatableResultSchema: S.ConstraintDecoder<unknown> = S.Literals(["success","internalError","noCapacityForAttributionDestination","noMatchingSources","excessiveAttributions","excessiveReportingOrigins","noHistograms","insufficientBudget","insufficientNamedBudget","noMatchingSourceFilterData","notRegistered","prohibitedByBrowserPolicy","deduplicated","reportWindowPassed","excessiveReports"]);
  export function parseAttributionReportingAggregatableResult(value: unknown): AttributionReportingAggregatableResult { return decodeProtocol<AttributionReportingAggregatableResult>("Storage.AttributionReportingAggregatableResult", AttributionReportingAggregatableResultSchema, value); }
  export type AttributionReportingReportResult = "sent" | "prohibited" | "failedToAssemble" | "expired";
  export const AttributionReportingReportResultSchema: S.ConstraintDecoder<unknown> = S.Literals(["sent","prohibited","failedToAssemble","expired"]);
  export function parseAttributionReportingReportResult(value: unknown): AttributionReportingReportResult { return decodeProtocol<AttributionReportingReportResult>("Storage.AttributionReportingReportResult", AttributionReportingReportResultSchema, value); }
  export type RelatedWebsiteSet = { "primarySites": Array<string>; "associatedSites": Array<string>; "serviceSites": Array<string> };
  export const RelatedWebsiteSetSchema: S.ConstraintDecoder<unknown> = S.Struct({ "primarySites": S.Array(S.String), "associatedSites": S.Array(S.String), "serviceSites": S.Array(S.String) });
  export function parseRelatedWebsiteSet(value: unknown): RelatedWebsiteSet { return decodeProtocol<RelatedWebsiteSet>("Storage.RelatedWebsiteSet", RelatedWebsiteSetSchema, value); }
  export type GetStorageKeyForFrameParams = { "frameId": Page.FrameId };
  export type GetStorageKeyForFrameResult = { "storageKey": Storage.SerializedStorageKey };
  const GetStorageKeyForFrameResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "storageKey": S.suspend(() => Storage.SerializedStorageKeySchema) });
  export function getStorageKeyForFrame(params: GetStorageKeyForFrameParams): CdpCommand<GetStorageKeyForFrameResult> { return cdpCommand<GetStorageKeyForFrameResult>("Storage.getStorageKeyForFrame", params, GetStorageKeyForFrameResultSchema); }
  export type GetStorageKeyParams = { "frameId"?: Page.FrameId };
  export type GetStorageKeyResult = { "storageKey": Storage.SerializedStorageKey };
  const GetStorageKeyResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "storageKey": S.suspend(() => Storage.SerializedStorageKeySchema) });
  export function getStorageKey(params: GetStorageKeyParams = {}): CdpCommand<GetStorageKeyResult> { return cdpCommand<GetStorageKeyResult>("Storage.getStorageKey", params, GetStorageKeyResultSchema); }
  export type ClearDataForOriginParams = { "origin": string; "storageTypes": string };
  export type ClearDataForOriginResult = {  };
  const ClearDataForOriginResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function clearDataForOrigin(params: ClearDataForOriginParams): CdpCommand<ClearDataForOriginResult> { return cdpCommand<ClearDataForOriginResult>("Storage.clearDataForOrigin", params, ClearDataForOriginResultSchema); }
  export type ClearDataForStorageKeyParams = { "storageKey": string; "storageTypes": string };
  export type ClearDataForStorageKeyResult = {  };
  const ClearDataForStorageKeyResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function clearDataForStorageKey(params: ClearDataForStorageKeyParams): CdpCommand<ClearDataForStorageKeyResult> { return cdpCommand<ClearDataForStorageKeyResult>("Storage.clearDataForStorageKey", params, ClearDataForStorageKeyResultSchema); }
  export type GetCookiesParams = { "browserContextId"?: Browser.BrowserContextID };
  export type GetCookiesResult = { "cookies": Array<Network.Cookie> };
  const GetCookiesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "cookies": S.Array(S.suspend(() => Network.CookieSchema)) });
  export function getCookies(params: GetCookiesParams = {}): CdpCommand<GetCookiesResult> { return cdpCommand<GetCookiesResult>("Storage.getCookies", params, GetCookiesResultSchema); }
  export type SetCookiesParams = { "cookies": Array<Network.CookieParam>; "browserContextId"?: Browser.BrowserContextID };
  export type SetCookiesResult = {  };
  const SetCookiesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setCookies(params: SetCookiesParams): CdpCommand<SetCookiesResult> { return cdpCommand<SetCookiesResult>("Storage.setCookies", params, SetCookiesResultSchema); }
  export type ClearCookiesParams = { "browserContextId"?: Browser.BrowserContextID };
  export type ClearCookiesResult = {  };
  const ClearCookiesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function clearCookies(params: ClearCookiesParams = {}): CdpCommand<ClearCookiesResult> { return cdpCommand<ClearCookiesResult>("Storage.clearCookies", params, ClearCookiesResultSchema); }
  export type GetUsageAndQuotaParams = { "origin": string };
  export type GetUsageAndQuotaResult = { "usage": number; "quota": number; "overrideActive": boolean; "usageBreakdown": Array<Storage.UsageForType> };
  const GetUsageAndQuotaResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "usage": S.Finite, "quota": S.Finite, "overrideActive": S.Boolean, "usageBreakdown": S.Array(S.suspend(() => Storage.UsageForTypeSchema)) });
  export function getUsageAndQuota(params: GetUsageAndQuotaParams): CdpCommand<GetUsageAndQuotaResult> { return cdpCommand<GetUsageAndQuotaResult>("Storage.getUsageAndQuota", params, GetUsageAndQuotaResultSchema); }
  export type OverrideQuotaForOriginParams = { "origin": string; "quotaSize"?: number };
  export type OverrideQuotaForOriginResult = {  };
  const OverrideQuotaForOriginResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function overrideQuotaForOrigin(params: OverrideQuotaForOriginParams): CdpCommand<OverrideQuotaForOriginResult> { return cdpCommand<OverrideQuotaForOriginResult>("Storage.overrideQuotaForOrigin", params, OverrideQuotaForOriginResultSchema); }
  export type TrackCacheStorageForOriginParams = { "origin": string };
  export type TrackCacheStorageForOriginResult = {  };
  const TrackCacheStorageForOriginResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function trackCacheStorageForOrigin(params: TrackCacheStorageForOriginParams): CdpCommand<TrackCacheStorageForOriginResult> { return cdpCommand<TrackCacheStorageForOriginResult>("Storage.trackCacheStorageForOrigin", params, TrackCacheStorageForOriginResultSchema); }
  export type TrackCacheStorageForStorageKeyParams = { "storageKey": string };
  export type TrackCacheStorageForStorageKeyResult = {  };
  const TrackCacheStorageForStorageKeyResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function trackCacheStorageForStorageKey(params: TrackCacheStorageForStorageKeyParams): CdpCommand<TrackCacheStorageForStorageKeyResult> { return cdpCommand<TrackCacheStorageForStorageKeyResult>("Storage.trackCacheStorageForStorageKey", params, TrackCacheStorageForStorageKeyResultSchema); }
  export type TrackIndexedDBForOriginParams = { "origin": string };
  export type TrackIndexedDBForOriginResult = {  };
  const TrackIndexedDBForOriginResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function trackIndexedDBForOrigin(params: TrackIndexedDBForOriginParams): CdpCommand<TrackIndexedDBForOriginResult> { return cdpCommand<TrackIndexedDBForOriginResult>("Storage.trackIndexedDBForOrigin", params, TrackIndexedDBForOriginResultSchema); }
  export type TrackIndexedDBForStorageKeyParams = { "storageKey": string };
  export type TrackIndexedDBForStorageKeyResult = {  };
  const TrackIndexedDBForStorageKeyResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function trackIndexedDBForStorageKey(params: TrackIndexedDBForStorageKeyParams): CdpCommand<TrackIndexedDBForStorageKeyResult> { return cdpCommand<TrackIndexedDBForStorageKeyResult>("Storage.trackIndexedDBForStorageKey", params, TrackIndexedDBForStorageKeyResultSchema); }
  export type UntrackCacheStorageForOriginParams = { "origin": string };
  export type UntrackCacheStorageForOriginResult = {  };
  const UntrackCacheStorageForOriginResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function untrackCacheStorageForOrigin(params: UntrackCacheStorageForOriginParams): CdpCommand<UntrackCacheStorageForOriginResult> { return cdpCommand<UntrackCacheStorageForOriginResult>("Storage.untrackCacheStorageForOrigin", params, UntrackCacheStorageForOriginResultSchema); }
  export type UntrackCacheStorageForStorageKeyParams = { "storageKey": string };
  export type UntrackCacheStorageForStorageKeyResult = {  };
  const UntrackCacheStorageForStorageKeyResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function untrackCacheStorageForStorageKey(params: UntrackCacheStorageForStorageKeyParams): CdpCommand<UntrackCacheStorageForStorageKeyResult> { return cdpCommand<UntrackCacheStorageForStorageKeyResult>("Storage.untrackCacheStorageForStorageKey", params, UntrackCacheStorageForStorageKeyResultSchema); }
  export type UntrackIndexedDBForOriginParams = { "origin": string };
  export type UntrackIndexedDBForOriginResult = {  };
  const UntrackIndexedDBForOriginResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function untrackIndexedDBForOrigin(params: UntrackIndexedDBForOriginParams): CdpCommand<UntrackIndexedDBForOriginResult> { return cdpCommand<UntrackIndexedDBForOriginResult>("Storage.untrackIndexedDBForOrigin", params, UntrackIndexedDBForOriginResultSchema); }
  export type UntrackIndexedDBForStorageKeyParams = { "storageKey": string };
  export type UntrackIndexedDBForStorageKeyResult = {  };
  const UntrackIndexedDBForStorageKeyResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function untrackIndexedDBForStorageKey(params: UntrackIndexedDBForStorageKeyParams): CdpCommand<UntrackIndexedDBForStorageKeyResult> { return cdpCommand<UntrackIndexedDBForStorageKeyResult>("Storage.untrackIndexedDBForStorageKey", params, UntrackIndexedDBForStorageKeyResultSchema); }
  export type GetTrustTokensParams = {  };
  export type GetTrustTokensResult = { "tokens": Array<Storage.TrustTokens> };
  const GetTrustTokensResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "tokens": S.Array(S.suspend(() => Storage.TrustTokensSchema)) });
  export function getTrustTokens(params: GetTrustTokensParams = {}): CdpCommand<GetTrustTokensResult> { return cdpCommand<GetTrustTokensResult>("Storage.getTrustTokens", params, GetTrustTokensResultSchema); }
  export type ClearTrustTokensParams = { "issuerOrigin": string };
  export type ClearTrustTokensResult = { "didDeleteTokens": boolean };
  const ClearTrustTokensResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "didDeleteTokens": S.Boolean });
  export function clearTrustTokens(params: ClearTrustTokensParams): CdpCommand<ClearTrustTokensResult> { return cdpCommand<ClearTrustTokensResult>("Storage.clearTrustTokens", params, ClearTrustTokensResultSchema); }
  export type GetInterestGroupDetailsParams = { "ownerOrigin": string; "name": string };
  export type GetInterestGroupDetailsResult = { "details": Record<string, JSONValue> };
  const GetInterestGroupDetailsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "details": S.Record(S.String, S.MutableJson) });
  export function getInterestGroupDetails(params: GetInterestGroupDetailsParams): CdpCommand<GetInterestGroupDetailsResult> { return cdpCommand<GetInterestGroupDetailsResult>("Storage.getInterestGroupDetails", params, GetInterestGroupDetailsResultSchema); }
  export type SetInterestGroupTrackingParams = { "enable": boolean };
  export type SetInterestGroupTrackingResult = {  };
  const SetInterestGroupTrackingResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setInterestGroupTracking(params: SetInterestGroupTrackingParams): CdpCommand<SetInterestGroupTrackingResult> { return cdpCommand<SetInterestGroupTrackingResult>("Storage.setInterestGroupTracking", params, SetInterestGroupTrackingResultSchema); }
  export type SetInterestGroupAuctionTrackingParams = { "enable": boolean };
  export type SetInterestGroupAuctionTrackingResult = {  };
  const SetInterestGroupAuctionTrackingResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setInterestGroupAuctionTracking(params: SetInterestGroupAuctionTrackingParams): CdpCommand<SetInterestGroupAuctionTrackingResult> { return cdpCommand<SetInterestGroupAuctionTrackingResult>("Storage.setInterestGroupAuctionTracking", params, SetInterestGroupAuctionTrackingResultSchema); }
  export type GetSharedStorageMetadataParams = { "ownerOrigin": string };
  export type GetSharedStorageMetadataResult = { "metadata": Storage.SharedStorageMetadata };
  const GetSharedStorageMetadataResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "metadata": S.suspend(() => Storage.SharedStorageMetadataSchema) });
  export function getSharedStorageMetadata(params: GetSharedStorageMetadataParams): CdpCommand<GetSharedStorageMetadataResult> { return cdpCommand<GetSharedStorageMetadataResult>("Storage.getSharedStorageMetadata", params, GetSharedStorageMetadataResultSchema); }
  export type GetSharedStorageEntriesParams = { "ownerOrigin": string };
  export type GetSharedStorageEntriesResult = { "entries": Array<Storage.SharedStorageEntry> };
  const GetSharedStorageEntriesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "entries": S.Array(S.suspend(() => Storage.SharedStorageEntrySchema)) });
  export function getSharedStorageEntries(params: GetSharedStorageEntriesParams): CdpCommand<GetSharedStorageEntriesResult> { return cdpCommand<GetSharedStorageEntriesResult>("Storage.getSharedStorageEntries", params, GetSharedStorageEntriesResultSchema); }
  export type SetSharedStorageEntryParams = { "ownerOrigin": string; "key": string; "value": string; "ignoreIfPresent"?: boolean };
  export type SetSharedStorageEntryResult = {  };
  const SetSharedStorageEntryResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setSharedStorageEntry(params: SetSharedStorageEntryParams): CdpCommand<SetSharedStorageEntryResult> { return cdpCommand<SetSharedStorageEntryResult>("Storage.setSharedStorageEntry", params, SetSharedStorageEntryResultSchema); }
  export type DeleteSharedStorageEntryParams = { "ownerOrigin": string; "key": string };
  export type DeleteSharedStorageEntryResult = {  };
  const DeleteSharedStorageEntryResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function deleteSharedStorageEntry(params: DeleteSharedStorageEntryParams): CdpCommand<DeleteSharedStorageEntryResult> { return cdpCommand<DeleteSharedStorageEntryResult>("Storage.deleteSharedStorageEntry", params, DeleteSharedStorageEntryResultSchema); }
  export type ClearSharedStorageEntriesParams = { "ownerOrigin": string };
  export type ClearSharedStorageEntriesResult = {  };
  const ClearSharedStorageEntriesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function clearSharedStorageEntries(params: ClearSharedStorageEntriesParams): CdpCommand<ClearSharedStorageEntriesResult> { return cdpCommand<ClearSharedStorageEntriesResult>("Storage.clearSharedStorageEntries", params, ClearSharedStorageEntriesResultSchema); }
  export type ResetSharedStorageBudgetParams = { "ownerOrigin": string };
  export type ResetSharedStorageBudgetResult = {  };
  const ResetSharedStorageBudgetResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function resetSharedStorageBudget(params: ResetSharedStorageBudgetParams): CdpCommand<ResetSharedStorageBudgetResult> { return cdpCommand<ResetSharedStorageBudgetResult>("Storage.resetSharedStorageBudget", params, ResetSharedStorageBudgetResultSchema); }
  export type SetSharedStorageTrackingParams = { "enable": boolean };
  export type SetSharedStorageTrackingResult = {  };
  const SetSharedStorageTrackingResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setSharedStorageTracking(params: SetSharedStorageTrackingParams): CdpCommand<SetSharedStorageTrackingResult> { return cdpCommand<SetSharedStorageTrackingResult>("Storage.setSharedStorageTracking", params, SetSharedStorageTrackingResultSchema); }
  export type SetStorageBucketTrackingParams = { "storageKey": string; "enable": boolean };
  export type SetStorageBucketTrackingResult = {  };
  const SetStorageBucketTrackingResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setStorageBucketTracking(params: SetStorageBucketTrackingParams): CdpCommand<SetStorageBucketTrackingResult> { return cdpCommand<SetStorageBucketTrackingResult>("Storage.setStorageBucketTracking", params, SetStorageBucketTrackingResultSchema); }
  export type DeleteStorageBucketParams = { "bucket": Storage.StorageBucket };
  export type DeleteStorageBucketResult = {  };
  const DeleteStorageBucketResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function deleteStorageBucket(params: DeleteStorageBucketParams): CdpCommand<DeleteStorageBucketResult> { return cdpCommand<DeleteStorageBucketResult>("Storage.deleteStorageBucket", params, DeleteStorageBucketResultSchema); }
  export type RunBounceTrackingMitigationsParams = {  };
  export type RunBounceTrackingMitigationsResult = { "deletedSites": Array<string> };
  const RunBounceTrackingMitigationsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "deletedSites": S.Array(S.String) });
  export function runBounceTrackingMitigations(params: RunBounceTrackingMitigationsParams = {}): CdpCommand<RunBounceTrackingMitigationsResult> { return cdpCommand<RunBounceTrackingMitigationsResult>("Storage.runBounceTrackingMitigations", params, RunBounceTrackingMitigationsResultSchema); }
  export type SetAttributionReportingLocalTestingModeParams = { "enabled": boolean };
  export type SetAttributionReportingLocalTestingModeResult = {  };
  const SetAttributionReportingLocalTestingModeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setAttributionReportingLocalTestingMode(params: SetAttributionReportingLocalTestingModeParams): CdpCommand<SetAttributionReportingLocalTestingModeResult> { return cdpCommand<SetAttributionReportingLocalTestingModeResult>("Storage.setAttributionReportingLocalTestingMode", params, SetAttributionReportingLocalTestingModeResultSchema); }
  export type SetAttributionReportingTrackingParams = { "enable": boolean };
  export type SetAttributionReportingTrackingResult = {  };
  const SetAttributionReportingTrackingResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setAttributionReportingTracking(params: SetAttributionReportingTrackingParams): CdpCommand<SetAttributionReportingTrackingResult> { return cdpCommand<SetAttributionReportingTrackingResult>("Storage.setAttributionReportingTracking", params, SetAttributionReportingTrackingResultSchema); }
  export type SendPendingAttributionReportsParams = {  };
  export type SendPendingAttributionReportsResult = { "numSent": number };
  const SendPendingAttributionReportsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "numSent": S.Int });
  export function sendPendingAttributionReports(params: SendPendingAttributionReportsParams = {}): CdpCommand<SendPendingAttributionReportsResult> { return cdpCommand<SendPendingAttributionReportsResult>("Storage.sendPendingAttributionReports", params, SendPendingAttributionReportsResultSchema); }
  export type GetRelatedWebsiteSetsParams = {  };
  export type GetRelatedWebsiteSetsResult = { "sets": Array<Storage.RelatedWebsiteSet> };
  const GetRelatedWebsiteSetsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "sets": S.Array(S.suspend(() => Storage.RelatedWebsiteSetSchema)) });
  export function getRelatedWebsiteSets(params: GetRelatedWebsiteSetsParams = {}): CdpCommand<GetRelatedWebsiteSetsResult> { return cdpCommand<GetRelatedWebsiteSetsResult>("Storage.getRelatedWebsiteSets", params, GetRelatedWebsiteSetsResultSchema); }
  export type GetAffectedUrlsForThirdPartyCookieMetadataParams = { "firstPartyUrl": string; "thirdPartyUrls": Array<string> };
  export type GetAffectedUrlsForThirdPartyCookieMetadataResult = { "matchedUrls": Array<string> };
  const GetAffectedUrlsForThirdPartyCookieMetadataResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "matchedUrls": S.Array(S.String) });
  export function getAffectedUrlsForThirdPartyCookieMetadata(params: GetAffectedUrlsForThirdPartyCookieMetadataParams): CdpCommand<GetAffectedUrlsForThirdPartyCookieMetadataResult> { return cdpCommand<GetAffectedUrlsForThirdPartyCookieMetadataResult>("Storage.getAffectedUrlsForThirdPartyCookieMetadata", params, GetAffectedUrlsForThirdPartyCookieMetadataResultSchema); }
  export type SetProtectedAudienceKAnonymityParams = { "owner": string; "name": string; "hashes": Array<string> };
  export type SetProtectedAudienceKAnonymityResult = {  };
  const SetProtectedAudienceKAnonymityResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setProtectedAudienceKAnonymity(params: SetProtectedAudienceKAnonymityParams): CdpCommand<SetProtectedAudienceKAnonymityResult> { return cdpCommand<SetProtectedAudienceKAnonymityResult>("Storage.setProtectedAudienceKAnonymity", params, SetProtectedAudienceKAnonymityResultSchema); }
  export const events = {
    cacheStorageContentUpdated: cdpEvent<{ "origin": string; "storageKey": string; "bucketId": string; "cacheName": string }>("Storage.cacheStorageContentUpdated", S.Struct({ "origin": S.String, "storageKey": S.String, "bucketId": S.String, "cacheName": S.String })),
    cacheStorageListUpdated: cdpEvent<{ "origin": string; "storageKey": string; "bucketId": string }>("Storage.cacheStorageListUpdated", S.Struct({ "origin": S.String, "storageKey": S.String, "bucketId": S.String })),
    indexedDBContentUpdated: cdpEvent<{ "origin": string; "storageKey": string; "bucketId": string; "databaseName": string; "objectStoreName": string }>("Storage.indexedDBContentUpdated", S.Struct({ "origin": S.String, "storageKey": S.String, "bucketId": S.String, "databaseName": S.String, "objectStoreName": S.String })),
    indexedDBListUpdated: cdpEvent<{ "origin": string; "storageKey": string; "bucketId": string }>("Storage.indexedDBListUpdated", S.Struct({ "origin": S.String, "storageKey": S.String, "bucketId": S.String })),
    interestGroupAccessed: cdpEvent<{ "accessTime": Network.TimeSinceEpoch; "type": Storage.InterestGroupAccessType; "ownerOrigin": string; "name": string; "componentSellerOrigin"?: string; "bid"?: number; "bidCurrency"?: string; "uniqueAuctionId"?: Storage.InterestGroupAuctionId }>("Storage.interestGroupAccessed", S.Struct({ "accessTime": S.suspend(() => Network.TimeSinceEpochSchema), "type": S.suspend(() => Storage.InterestGroupAccessTypeSchema), "ownerOrigin": S.String, "name": S.String, "componentSellerOrigin": S.optionalKey(S.String), "bid": S.optionalKey(S.Finite), "bidCurrency": S.optionalKey(S.String), "uniqueAuctionId": S.optionalKey(S.suspend(() => Storage.InterestGroupAuctionIdSchema)) })),
    interestGroupAuctionEventOccurred: cdpEvent<{ "eventTime": Network.TimeSinceEpoch; "type": Storage.InterestGroupAuctionEventType; "uniqueAuctionId": Storage.InterestGroupAuctionId; "parentAuctionId"?: Storage.InterestGroupAuctionId; "auctionConfig"?: Record<string, JSONValue> }>("Storage.interestGroupAuctionEventOccurred", S.Struct({ "eventTime": S.suspend(() => Network.TimeSinceEpochSchema), "type": S.suspend(() => Storage.InterestGroupAuctionEventTypeSchema), "uniqueAuctionId": S.suspend(() => Storage.InterestGroupAuctionIdSchema), "parentAuctionId": S.optionalKey(S.suspend(() => Storage.InterestGroupAuctionIdSchema)), "auctionConfig": S.optionalKey(S.Record(S.String, S.MutableJson)) })),
    interestGroupAuctionNetworkRequestCreated: cdpEvent<{ "type": Storage.InterestGroupAuctionFetchType; "requestId": Network.RequestId; "auctions": Array<Storage.InterestGroupAuctionId> }>("Storage.interestGroupAuctionNetworkRequestCreated", S.Struct({ "type": S.suspend(() => Storage.InterestGroupAuctionFetchTypeSchema), "requestId": S.suspend(() => Network.RequestIdSchema), "auctions": S.Array(S.suspend(() => Storage.InterestGroupAuctionIdSchema)) })),
    sharedStorageAccessed: cdpEvent<{ "accessTime": Network.TimeSinceEpoch; "scope": Storage.SharedStorageAccessScope; "method": Storage.SharedStorageAccessMethod; "mainFrameId": Page.FrameId; "ownerOrigin": string; "ownerSite": string; "params": Storage.SharedStorageAccessParams }>("Storage.sharedStorageAccessed", S.Struct({ "accessTime": S.suspend(() => Network.TimeSinceEpochSchema), "scope": S.suspend(() => Storage.SharedStorageAccessScopeSchema), "method": S.suspend(() => Storage.SharedStorageAccessMethodSchema), "mainFrameId": S.suspend(() => Page.FrameIdSchema), "ownerOrigin": S.String, "ownerSite": S.String, "params": S.suspend(() => Storage.SharedStorageAccessParamsSchema) })),
    sharedStorageWorkletOperationExecutionFinished: cdpEvent<{ "finishedTime": Network.TimeSinceEpoch; "executionTime": number; "method": Storage.SharedStorageAccessMethod; "operationId": string; "workletTargetId": Target.TargetID; "mainFrameId": Page.FrameId; "ownerOrigin": string }>("Storage.sharedStorageWorkletOperationExecutionFinished", S.Struct({ "finishedTime": S.suspend(() => Network.TimeSinceEpochSchema), "executionTime": S.Int, "method": S.suspend(() => Storage.SharedStorageAccessMethodSchema), "operationId": S.String, "workletTargetId": S.suspend(() => Target.TargetIDSchema), "mainFrameId": S.suspend(() => Page.FrameIdSchema), "ownerOrigin": S.String })),
    storageBucketCreatedOrUpdated: cdpEvent<{ "bucketInfo": Storage.StorageBucketInfo }>("Storage.storageBucketCreatedOrUpdated", S.Struct({ "bucketInfo": S.suspend(() => Storage.StorageBucketInfoSchema) })),
    storageBucketDeleted: cdpEvent<{ "bucketId": string }>("Storage.storageBucketDeleted", S.Struct({ "bucketId": S.String })),
    attributionReportingSourceRegistered: cdpEvent<{ "registration": Storage.AttributionReportingSourceRegistration; "result": Storage.AttributionReportingSourceRegistrationResult }>("Storage.attributionReportingSourceRegistered", S.Struct({ "registration": S.suspend(() => Storage.AttributionReportingSourceRegistrationSchema), "result": S.suspend(() => Storage.AttributionReportingSourceRegistrationResultSchema) })),
    attributionReportingTriggerRegistered: cdpEvent<{ "registration": Storage.AttributionReportingTriggerRegistration; "eventLevel": Storage.AttributionReportingEventLevelResult; "aggregatable": Storage.AttributionReportingAggregatableResult }>("Storage.attributionReportingTriggerRegistered", S.Struct({ "registration": S.suspend(() => Storage.AttributionReportingTriggerRegistrationSchema), "eventLevel": S.suspend(() => Storage.AttributionReportingEventLevelResultSchema), "aggregatable": S.suspend(() => Storage.AttributionReportingAggregatableResultSchema) })),
    attributionReportingReportSent: cdpEvent<{ "url": string; "body": Record<string, JSONValue>; "result": Storage.AttributionReportingReportResult; "netError"?: number; "netErrorName"?: string; "httpStatusCode"?: number }>("Storage.attributionReportingReportSent", S.Struct({ "url": S.String, "body": S.Record(S.String, S.MutableJson), "result": S.suspend(() => Storage.AttributionReportingReportResultSchema), "netError": S.optionalKey(S.Int), "netErrorName": S.optionalKey(S.String), "httpStatusCode": S.optionalKey(S.Int) })),
    attributionReportingVerboseDebugReportSent: cdpEvent<{ "url": string; "body"?: Array<Record<string, JSONValue>>; "netError"?: number; "netErrorName"?: string; "httpStatusCode"?: number }>("Storage.attributionReportingVerboseDebugReportSent", S.Struct({ "url": S.String, "body": S.optionalKey(S.Array(S.Record(S.String, S.MutableJson))), "netError": S.optionalKey(S.Int), "netErrorName": S.optionalKey(S.String), "httpStatusCode": S.optionalKey(S.Int) })),
  };
}
export namespace SystemInfo {
  export type GPUDevice = { "vendorId": number; "deviceId": number; "subSysId"?: number; "revision"?: number; "vendorString": string; "deviceString": string; "driverVendor": string; "driverVersion": string };
  export const GPUDeviceSchema: S.ConstraintDecoder<unknown> = S.Struct({ "vendorId": S.Finite, "deviceId": S.Finite, "subSysId": S.optionalKey(S.Finite), "revision": S.optionalKey(S.Finite), "vendorString": S.String, "deviceString": S.String, "driverVendor": S.String, "driverVersion": S.String });
  export function parseGPUDevice(value: unknown): GPUDevice { return decodeProtocol<GPUDevice>("SystemInfo.GPUDevice", GPUDeviceSchema, value); }
  export type Size = { "width": number; "height": number };
  export const SizeSchema: S.ConstraintDecoder<unknown> = S.Struct({ "width": S.Int, "height": S.Int });
  export function parseSize(value: unknown): Size { return decodeProtocol<Size>("SystemInfo.Size", SizeSchema, value); }
  export type VideoDecodeAcceleratorCapability = { "profile": string; "maxResolution": SystemInfo.Size; "minResolution": SystemInfo.Size };
  export const VideoDecodeAcceleratorCapabilitySchema: S.ConstraintDecoder<unknown> = S.Struct({ "profile": S.String, "maxResolution": S.suspend(() => SystemInfo.SizeSchema), "minResolution": S.suspend(() => SystemInfo.SizeSchema) });
  export function parseVideoDecodeAcceleratorCapability(value: unknown): VideoDecodeAcceleratorCapability { return decodeProtocol<VideoDecodeAcceleratorCapability>("SystemInfo.VideoDecodeAcceleratorCapability", VideoDecodeAcceleratorCapabilitySchema, value); }
  export type VideoEncodeAcceleratorCapability = { "profile": string; "maxResolution": SystemInfo.Size; "maxFramerateNumerator": number; "maxFramerateDenominator": number };
  export const VideoEncodeAcceleratorCapabilitySchema: S.ConstraintDecoder<unknown> = S.Struct({ "profile": S.String, "maxResolution": S.suspend(() => SystemInfo.SizeSchema), "maxFramerateNumerator": S.Int, "maxFramerateDenominator": S.Int });
  export function parseVideoEncodeAcceleratorCapability(value: unknown): VideoEncodeAcceleratorCapability { return decodeProtocol<VideoEncodeAcceleratorCapability>("SystemInfo.VideoEncodeAcceleratorCapability", VideoEncodeAcceleratorCapabilitySchema, value); }
  export type SubsamplingFormat = "yuv420" | "yuv422" | "yuv444";
  export const SubsamplingFormatSchema: S.ConstraintDecoder<unknown> = S.Literals(["yuv420","yuv422","yuv444"]);
  export function parseSubsamplingFormat(value: unknown): SubsamplingFormat { return decodeProtocol<SubsamplingFormat>("SystemInfo.SubsamplingFormat", SubsamplingFormatSchema, value); }
  export type ImageType = "jpeg" | "webp" | "unknown";
  export const ImageTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["jpeg","webp","unknown"]);
  export function parseImageType(value: unknown): ImageType { return decodeProtocol<ImageType>("SystemInfo.ImageType", ImageTypeSchema, value); }
  export type GPUInfo = { "devices": Array<SystemInfo.GPUDevice>; "auxAttributes"?: Record<string, JSONValue>; "featureStatus"?: Record<string, JSONValue>; "driverBugWorkarounds": Array<string>; "videoDecoding": Array<SystemInfo.VideoDecodeAcceleratorCapability>; "videoEncoding": Array<SystemInfo.VideoEncodeAcceleratorCapability> };
  export const GPUInfoSchema: S.ConstraintDecoder<unknown> = S.Struct({ "devices": S.Array(S.suspend(() => SystemInfo.GPUDeviceSchema)), "auxAttributes": S.optionalKey(S.Record(S.String, S.MutableJson)), "featureStatus": S.optionalKey(S.Record(S.String, S.MutableJson)), "driverBugWorkarounds": S.Array(S.String), "videoDecoding": S.Array(S.suspend(() => SystemInfo.VideoDecodeAcceleratorCapabilitySchema)), "videoEncoding": S.Array(S.suspend(() => SystemInfo.VideoEncodeAcceleratorCapabilitySchema)) });
  export function parseGPUInfo(value: unknown): GPUInfo { return decodeProtocol<GPUInfo>("SystemInfo.GPUInfo", GPUInfoSchema, value); }
  export type ProcessInfo = { "type": string; "id": number; "cpuTime": number };
  export const ProcessInfoSchema: S.ConstraintDecoder<unknown> = S.Struct({ "type": S.String, "id": S.Int, "cpuTime": S.Finite });
  export function parseProcessInfo(value: unknown): ProcessInfo { return decodeProtocol<ProcessInfo>("SystemInfo.ProcessInfo", ProcessInfoSchema, value); }
  export type GetInfoParams = {  };
  export type GetInfoResult = { "gpu": SystemInfo.GPUInfo; "modelName": string; "modelVersion": string; "commandLine": string };
  const GetInfoResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "gpu": S.suspend(() => SystemInfo.GPUInfoSchema), "modelName": S.String, "modelVersion": S.String, "commandLine": S.String });
  export function getInfo(params: GetInfoParams = {}): CdpCommand<GetInfoResult> { return cdpCommand<GetInfoResult>("SystemInfo.getInfo", params, GetInfoResultSchema); }
  export type GetFeatureStateParams = { "featureState": string };
  export type GetFeatureStateResult = { "featureEnabled": boolean };
  const GetFeatureStateResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "featureEnabled": S.Boolean });
  export function getFeatureState(params: GetFeatureStateParams): CdpCommand<GetFeatureStateResult> { return cdpCommand<GetFeatureStateResult>("SystemInfo.getFeatureState", params, GetFeatureStateResultSchema); }
  export type GetProcessInfoParams = {  };
  export type GetProcessInfoResult = { "processInfo": Array<SystemInfo.ProcessInfo> };
  const GetProcessInfoResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "processInfo": S.Array(S.suspend(() => SystemInfo.ProcessInfoSchema)) });
  export function getProcessInfo(params: GetProcessInfoParams = {}): CdpCommand<GetProcessInfoResult> { return cdpCommand<GetProcessInfoResult>("SystemInfo.getProcessInfo", params, GetProcessInfoResultSchema); }
  export const events = {
  };
}
export namespace Target {
  export type TargetID = string;
  export const TargetIDSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseTargetID(value: unknown): TargetID { return decodeProtocol<TargetID>("Target.TargetID", TargetIDSchema, value); }
  export type SessionID = string;
  export const SessionIDSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseSessionID(value: unknown): SessionID { return decodeProtocol<SessionID>("Target.SessionID", SessionIDSchema, value); }
  export type TargetInfo = { "targetId": Target.TargetID; "type": string; "title": string; "url": string; "attached": boolean; "openerId"?: Target.TargetID; "canAccessOpener": boolean; "openerFrameId"?: Page.FrameId; "parentFrameId"?: Page.FrameId; "browserContextId"?: Browser.BrowserContextID; "subtype"?: string };
  export const TargetInfoSchema: S.ConstraintDecoder<unknown> = S.Struct({ "targetId": S.suspend(() => Target.TargetIDSchema), "type": S.String, "title": S.String, "url": S.String, "attached": S.Boolean, "openerId": S.optionalKey(S.suspend(() => Target.TargetIDSchema)), "canAccessOpener": S.Boolean, "openerFrameId": S.optionalKey(S.suspend(() => Page.FrameIdSchema)), "parentFrameId": S.optionalKey(S.suspend(() => Page.FrameIdSchema)), "browserContextId": S.optionalKey(S.suspend(() => Browser.BrowserContextIDSchema)), "subtype": S.optionalKey(S.String) });
  export function parseTargetInfo(value: unknown): TargetInfo { return decodeProtocol<TargetInfo>("Target.TargetInfo", TargetInfoSchema, value); }
  export type FilterEntry = { "exclude"?: boolean; "type"?: string };
  export const FilterEntrySchema: S.ConstraintDecoder<unknown> = S.Struct({ "exclude": S.optionalKey(S.Boolean), "type": S.optionalKey(S.String) });
  export function parseFilterEntry(value: unknown): FilterEntry { return decodeProtocol<FilterEntry>("Target.FilterEntry", FilterEntrySchema, value); }
  export type TargetFilter = Array<Target.FilterEntry>;
  export const TargetFilterSchema: S.ConstraintDecoder<unknown> = S.Array(S.suspend(() => Target.FilterEntrySchema));
  export function parseTargetFilter(value: unknown): TargetFilter { return decodeProtocol<TargetFilter>("Target.TargetFilter", TargetFilterSchema, value); }
  export type RemoteLocation = { "host": string; "port": number };
  export const RemoteLocationSchema: S.ConstraintDecoder<unknown> = S.Struct({ "host": S.String, "port": S.Int });
  export function parseRemoteLocation(value: unknown): RemoteLocation { return decodeProtocol<RemoteLocation>("Target.RemoteLocation", RemoteLocationSchema, value); }
  export type WindowState = "normal" | "minimized" | "maximized" | "fullscreen";
  export const WindowStateSchema: S.ConstraintDecoder<unknown> = S.Literals(["normal","minimized","maximized","fullscreen"]);
  export function parseWindowState(value: unknown): WindowState { return decodeProtocol<WindowState>("Target.WindowState", WindowStateSchema, value); }
  export type ActivateTargetParams = { "targetId": Target.TargetID };
  export type ActivateTargetResult = {  };
  const ActivateTargetResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function activateTarget(params: ActivateTargetParams): CdpCommand<ActivateTargetResult> { return cdpCommand<ActivateTargetResult>("Target.activateTarget", params, ActivateTargetResultSchema); }
  export type AttachToTargetParams = { "targetId": Target.TargetID; "flatten"?: boolean };
  export type AttachToTargetResult = { "sessionId": Target.SessionID };
  const AttachToTargetResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "sessionId": S.suspend(() => Target.SessionIDSchema) });
  export function attachToTarget(params: AttachToTargetParams): CdpCommand<AttachToTargetResult> { return cdpCommand<AttachToTargetResult>("Target.attachToTarget", params, AttachToTargetResultSchema); }
  export type AttachToBrowserTargetParams = {  };
  export type AttachToBrowserTargetResult = { "sessionId": Target.SessionID };
  const AttachToBrowserTargetResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "sessionId": S.suspend(() => Target.SessionIDSchema) });
  export function attachToBrowserTarget(params: AttachToBrowserTargetParams = {}): CdpCommand<AttachToBrowserTargetResult> { return cdpCommand<AttachToBrowserTargetResult>("Target.attachToBrowserTarget", params, AttachToBrowserTargetResultSchema); }
  export type CloseTargetParams = { "targetId": Target.TargetID };
  export type CloseTargetResult = { "success": boolean };
  const CloseTargetResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "success": S.Boolean });
  export function closeTarget(params: CloseTargetParams): CdpCommand<CloseTargetResult> { return cdpCommand<CloseTargetResult>("Target.closeTarget", params, CloseTargetResultSchema); }
  export type ExposeDevToolsProtocolParams = { "targetId": Target.TargetID; "bindingName"?: string; "inheritPermissions"?: boolean };
  export type ExposeDevToolsProtocolResult = {  };
  const ExposeDevToolsProtocolResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function exposeDevToolsProtocol(params: ExposeDevToolsProtocolParams): CdpCommand<ExposeDevToolsProtocolResult> { return cdpCommand<ExposeDevToolsProtocolResult>("Target.exposeDevToolsProtocol", params, ExposeDevToolsProtocolResultSchema); }
  export type CreateBrowserContextParams = { "disposeOnDetach"?: boolean; "proxyServer"?: string; "proxyBypassList"?: string; "originsWithUniversalNetworkAccess"?: Array<string> };
  export type CreateBrowserContextResult = { "browserContextId": Browser.BrowserContextID };
  const CreateBrowserContextResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "browserContextId": S.suspend(() => Browser.BrowserContextIDSchema) });
  export function createBrowserContext(params: CreateBrowserContextParams = {}): CdpCommand<CreateBrowserContextResult> { return cdpCommand<CreateBrowserContextResult>("Target.createBrowserContext", params, CreateBrowserContextResultSchema); }
  export type GetBrowserContextsParams = {  };
  export type GetBrowserContextsResult = { "browserContextIds": Array<Browser.BrowserContextID>; "defaultBrowserContextId"?: Browser.BrowserContextID };
  const GetBrowserContextsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "browserContextIds": S.Array(S.suspend(() => Browser.BrowserContextIDSchema)), "defaultBrowserContextId": S.optionalKey(S.suspend(() => Browser.BrowserContextIDSchema)) });
  export function getBrowserContexts(params: GetBrowserContextsParams = {}): CdpCommand<GetBrowserContextsResult> { return cdpCommand<GetBrowserContextsResult>("Target.getBrowserContexts", params, GetBrowserContextsResultSchema); }
  export type CreateTargetParams = { "url": string; "left"?: number; "top"?: number; "width"?: number; "height"?: number; "windowState"?: Target.WindowState; "browserContextId"?: Browser.BrowserContextID; "enableBeginFrameControl"?: boolean; "newWindow"?: boolean; "background"?: boolean; "forTab"?: boolean; "hidden"?: boolean; "focus"?: boolean };
  export type CreateTargetResult = { "targetId": Target.TargetID };
  const CreateTargetResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "targetId": S.suspend(() => Target.TargetIDSchema) });
  export function createTarget(params: CreateTargetParams): CdpCommand<CreateTargetResult> { return cdpCommand<CreateTargetResult>("Target.createTarget", params, CreateTargetResultSchema); }
  export type DetachFromTargetParams = { "sessionId"?: Target.SessionID; "targetId"?: Target.TargetID };
  export type DetachFromTargetResult = {  };
  const DetachFromTargetResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function detachFromTarget(params: DetachFromTargetParams = {}): CdpCommand<DetachFromTargetResult> { return cdpCommand<DetachFromTargetResult>("Target.detachFromTarget", params, DetachFromTargetResultSchema); }
  export type DisposeBrowserContextParams = { "browserContextId": Browser.BrowserContextID };
  export type DisposeBrowserContextResult = {  };
  const DisposeBrowserContextResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disposeBrowserContext(params: DisposeBrowserContextParams): CdpCommand<DisposeBrowserContextResult> { return cdpCommand<DisposeBrowserContextResult>("Target.disposeBrowserContext", params, DisposeBrowserContextResultSchema); }
  export type GetTargetInfoParams = { "targetId"?: Target.TargetID };
  export type GetTargetInfoResult = { "targetInfo": Target.TargetInfo };
  const GetTargetInfoResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "targetInfo": S.suspend(() => Target.TargetInfoSchema) });
  export function getTargetInfo(params: GetTargetInfoParams = {}): CdpCommand<GetTargetInfoResult> { return cdpCommand<GetTargetInfoResult>("Target.getTargetInfo", params, GetTargetInfoResultSchema); }
  export type GetTargetsParams = { "filter"?: Target.TargetFilter };
  export type GetTargetsResult = { "targetInfos": Array<Target.TargetInfo> };
  const GetTargetsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "targetInfos": S.Array(S.suspend(() => Target.TargetInfoSchema)) });
  export function getTargets(params: GetTargetsParams = {}): CdpCommand<GetTargetsResult> { return cdpCommand<GetTargetsResult>("Target.getTargets", params, GetTargetsResultSchema); }
  export type SendMessageToTargetParams = { "message": string; "sessionId"?: Target.SessionID; "targetId"?: Target.TargetID };
  export type SendMessageToTargetResult = {  };
  const SendMessageToTargetResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function sendMessageToTarget(params: SendMessageToTargetParams): CdpCommand<SendMessageToTargetResult> { return cdpCommand<SendMessageToTargetResult>("Target.sendMessageToTarget", params, SendMessageToTargetResultSchema); }
  export type SetAutoAttachParams = { "autoAttach": boolean; "waitForDebuggerOnStart": boolean; "flatten"?: boolean; "filter"?: Target.TargetFilter };
  export type SetAutoAttachResult = {  };
  const SetAutoAttachResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setAutoAttach(params: SetAutoAttachParams): CdpCommand<SetAutoAttachResult> { return cdpCommand<SetAutoAttachResult>("Target.setAutoAttach", params, SetAutoAttachResultSchema); }
  export type AutoAttachRelatedParams = { "targetId": Target.TargetID; "waitForDebuggerOnStart": boolean; "filter"?: Target.TargetFilter };
  export type AutoAttachRelatedResult = {  };
  const AutoAttachRelatedResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function autoAttachRelated(params: AutoAttachRelatedParams): CdpCommand<AutoAttachRelatedResult> { return cdpCommand<AutoAttachRelatedResult>("Target.autoAttachRelated", params, AutoAttachRelatedResultSchema); }
  export type SetDiscoverTargetsParams = { "discover": boolean; "filter"?: Target.TargetFilter };
  export type SetDiscoverTargetsResult = {  };
  const SetDiscoverTargetsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setDiscoverTargets(params: SetDiscoverTargetsParams): CdpCommand<SetDiscoverTargetsResult> { return cdpCommand<SetDiscoverTargetsResult>("Target.setDiscoverTargets", params, SetDiscoverTargetsResultSchema); }
  export type SetRemoteLocationsParams = { "locations": Array<Target.RemoteLocation> };
  export type SetRemoteLocationsResult = {  };
  const SetRemoteLocationsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setRemoteLocations(params: SetRemoteLocationsParams): CdpCommand<SetRemoteLocationsResult> { return cdpCommand<SetRemoteLocationsResult>("Target.setRemoteLocations", params, SetRemoteLocationsResultSchema); }
  export type GetDevToolsTargetParams = { "targetId": Target.TargetID };
  export type GetDevToolsTargetResult = { "targetId"?: Target.TargetID };
  const GetDevToolsTargetResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "targetId": S.optionalKey(S.suspend(() => Target.TargetIDSchema)) });
  export function getDevToolsTarget(params: GetDevToolsTargetParams): CdpCommand<GetDevToolsTargetResult> { return cdpCommand<GetDevToolsTargetResult>("Target.getDevToolsTarget", params, GetDevToolsTargetResultSchema); }
  export type OpenDevToolsParams = { "targetId": Target.TargetID; "panelId"?: string };
  export type OpenDevToolsResult = { "targetId": Target.TargetID };
  const OpenDevToolsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "targetId": S.suspend(() => Target.TargetIDSchema) });
  export function openDevTools(params: OpenDevToolsParams): CdpCommand<OpenDevToolsResult> { return cdpCommand<OpenDevToolsResult>("Target.openDevTools", params, OpenDevToolsResultSchema); }
  export const events = {
    attachedToTarget: cdpEvent<{ "sessionId": Target.SessionID; "targetInfo": Target.TargetInfo; "waitingForDebugger": boolean }>("Target.attachedToTarget", S.Struct({ "sessionId": S.suspend(() => Target.SessionIDSchema), "targetInfo": S.suspend(() => Target.TargetInfoSchema), "waitingForDebugger": S.Boolean })),
    detachedFromTarget: cdpEvent<{ "sessionId": Target.SessionID; "targetId"?: Target.TargetID }>("Target.detachedFromTarget", S.Struct({ "sessionId": S.suspend(() => Target.SessionIDSchema), "targetId": S.optionalKey(S.suspend(() => Target.TargetIDSchema)) })),
    receivedMessageFromTarget: cdpEvent<{ "sessionId": Target.SessionID; "message": string; "targetId"?: Target.TargetID }>("Target.receivedMessageFromTarget", S.Struct({ "sessionId": S.suspend(() => Target.SessionIDSchema), "message": S.String, "targetId": S.optionalKey(S.suspend(() => Target.TargetIDSchema)) })),
    targetCreated: cdpEvent<{ "targetInfo": Target.TargetInfo }>("Target.targetCreated", S.Struct({ "targetInfo": S.suspend(() => Target.TargetInfoSchema) })),
    targetDestroyed: cdpEvent<{ "targetId": Target.TargetID }>("Target.targetDestroyed", S.Struct({ "targetId": S.suspend(() => Target.TargetIDSchema) })),
    targetCrashed: cdpEvent<{ "targetId": Target.TargetID; "status": string; "errorCode": number }>("Target.targetCrashed", S.Struct({ "targetId": S.suspend(() => Target.TargetIDSchema), "status": S.String, "errorCode": S.Int })),
    targetInfoChanged: cdpEvent<{ "targetInfo": Target.TargetInfo }>("Target.targetInfoChanged", S.Struct({ "targetInfo": S.suspend(() => Target.TargetInfoSchema) })),
  };
}
export namespace Tethering {
  export type BindParams = { "port": number };
  export type BindResult = {  };
  const BindResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function bind(params: BindParams): CdpCommand<BindResult> { return cdpCommand<BindResult>("Tethering.bind", params, BindResultSchema); }
  export type UnbindParams = { "port": number };
  export type UnbindResult = {  };
  const UnbindResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function unbind(params: UnbindParams): CdpCommand<UnbindResult> { return cdpCommand<UnbindResult>("Tethering.unbind", params, UnbindResultSchema); }
  export const events = {
    accepted: cdpEvent<{ "port": number; "connectionId": string }>("Tethering.accepted", S.Struct({ "port": S.Int, "connectionId": S.String })),
  };
}
export namespace Tracing {
  export type MemoryDumpConfig = Record<string, JSONValue>;
  export const MemoryDumpConfigSchema: S.ConstraintDecoder<unknown> = S.Record(S.String, S.MutableJson);
  export function parseMemoryDumpConfig(value: unknown): MemoryDumpConfig { return decodeProtocol<MemoryDumpConfig>("Tracing.MemoryDumpConfig", MemoryDumpConfigSchema, value); }
  export type TraceConfig = { "recordMode"?: "recordUntilFull" | "recordContinuously" | "recordAsMuchAsPossible" | "echoToConsole"; "traceBufferSizeInKb"?: number; "enableSampling"?: boolean; "enableSystrace"?: boolean; "enableArgumentFilter"?: boolean; "includedCategories"?: Array<string>; "excludedCategories"?: Array<string>; "syntheticDelays"?: Array<string>; "memoryDumpConfig"?: Tracing.MemoryDumpConfig };
  export const TraceConfigSchema: S.ConstraintDecoder<unknown> = S.Struct({ "recordMode": S.optionalKey(S.Literals(["recordUntilFull","recordContinuously","recordAsMuchAsPossible","echoToConsole"])), "traceBufferSizeInKb": S.optionalKey(S.Finite), "enableSampling": S.optionalKey(S.Boolean), "enableSystrace": S.optionalKey(S.Boolean), "enableArgumentFilter": S.optionalKey(S.Boolean), "includedCategories": S.optionalKey(S.Array(S.String)), "excludedCategories": S.optionalKey(S.Array(S.String)), "syntheticDelays": S.optionalKey(S.Array(S.String)), "memoryDumpConfig": S.optionalKey(S.suspend(() => Tracing.MemoryDumpConfigSchema)) });
  export function parseTraceConfig(value: unknown): TraceConfig { return decodeProtocol<TraceConfig>("Tracing.TraceConfig", TraceConfigSchema, value); }
  export type StreamFormat = "json" | "proto";
  export const StreamFormatSchema: S.ConstraintDecoder<unknown> = S.Literals(["json","proto"]);
  export function parseStreamFormat(value: unknown): StreamFormat { return decodeProtocol<StreamFormat>("Tracing.StreamFormat", StreamFormatSchema, value); }
  export type StreamCompression = "none" | "gzip";
  export const StreamCompressionSchema: S.ConstraintDecoder<unknown> = S.Literals(["none","gzip"]);
  export function parseStreamCompression(value: unknown): StreamCompression { return decodeProtocol<StreamCompression>("Tracing.StreamCompression", StreamCompressionSchema, value); }
  export type MemoryDumpLevelOfDetail = "background" | "light" | "detailed";
  export const MemoryDumpLevelOfDetailSchema: S.ConstraintDecoder<unknown> = S.Literals(["background","light","detailed"]);
  export function parseMemoryDumpLevelOfDetail(value: unknown): MemoryDumpLevelOfDetail { return decodeProtocol<MemoryDumpLevelOfDetail>("Tracing.MemoryDumpLevelOfDetail", MemoryDumpLevelOfDetailSchema, value); }
  export type TracingBackend = "auto" | "chrome" | "system";
  export const TracingBackendSchema: S.ConstraintDecoder<unknown> = S.Literals(["auto","chrome","system"]);
  export function parseTracingBackend(value: unknown): TracingBackend { return decodeProtocol<TracingBackend>("Tracing.TracingBackend", TracingBackendSchema, value); }
  export type EndParams = {  };
  export type EndResult = {  };
  const EndResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function end(params: EndParams = {}): CdpCommand<EndResult> { return cdpCommand<EndResult>("Tracing.end", params, EndResultSchema); }
  export type GetCategoriesParams = {  };
  export type GetCategoriesResult = { "categories": Array<string> };
  const GetCategoriesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "categories": S.Array(S.String) });
  export function getCategories(params: GetCategoriesParams = {}): CdpCommand<GetCategoriesResult> { return cdpCommand<GetCategoriesResult>("Tracing.getCategories", params, GetCategoriesResultSchema); }
  export type GetTrackEventDescriptorParams = {  };
  export type GetTrackEventDescriptorResult = { "descriptor": string };
  const GetTrackEventDescriptorResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "descriptor": S.String });
  export function getTrackEventDescriptor(params: GetTrackEventDescriptorParams = {}): CdpCommand<GetTrackEventDescriptorResult> { return cdpCommand<GetTrackEventDescriptorResult>("Tracing.getTrackEventDescriptor", params, GetTrackEventDescriptorResultSchema); }
  export type RecordClockSyncMarkerParams = { "syncId": string };
  export type RecordClockSyncMarkerResult = {  };
  const RecordClockSyncMarkerResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function recordClockSyncMarker(params: RecordClockSyncMarkerParams): CdpCommand<RecordClockSyncMarkerResult> { return cdpCommand<RecordClockSyncMarkerResult>("Tracing.recordClockSyncMarker", params, RecordClockSyncMarkerResultSchema); }
  export type RequestMemoryDumpParams = { "deterministic"?: boolean; "levelOfDetail"?: Tracing.MemoryDumpLevelOfDetail };
  export type RequestMemoryDumpResult = { "dumpGuid": string; "success": boolean };
  const RequestMemoryDumpResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "dumpGuid": S.String, "success": S.Boolean });
  export function requestMemoryDump(params: RequestMemoryDumpParams = {}): CdpCommand<RequestMemoryDumpResult> { return cdpCommand<RequestMemoryDumpResult>("Tracing.requestMemoryDump", params, RequestMemoryDumpResultSchema); }
  export type StartParams = { "categories"?: string; "options"?: string; "bufferUsageReportingInterval"?: number; "transferMode"?: "ReportEvents" | "ReturnAsStream"; "streamFormat"?: Tracing.StreamFormat; "streamCompression"?: Tracing.StreamCompression; "traceConfig"?: Tracing.TraceConfig; "perfettoConfig"?: string; "tracingBackend"?: Tracing.TracingBackend };
  export type StartResult = {  };
  const StartResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function start(params: StartParams = {}): CdpCommand<StartResult> { return cdpCommand<StartResult>("Tracing.start", params, StartResultSchema); }
  export const events = {
    bufferUsage: cdpEvent<{ "percentFull"?: number; "eventCount"?: number; "value"?: number }>("Tracing.bufferUsage", S.Struct({ "percentFull": S.optionalKey(S.Finite), "eventCount": S.optionalKey(S.Finite), "value": S.optionalKey(S.Finite) })),
    dataCollected: cdpEvent<{ "value": Array<Record<string, JSONValue>> }>("Tracing.dataCollected", S.Struct({ "value": S.Array(S.Record(S.String, S.MutableJson)) })),
    tracingComplete: cdpEvent<{ "dataLossOccurred": boolean; "stream"?: IO.StreamHandle; "traceFormat"?: Tracing.StreamFormat; "streamCompression"?: Tracing.StreamCompression }>("Tracing.tracingComplete", S.Struct({ "dataLossOccurred": S.Boolean, "stream": S.optionalKey(S.suspend(() => IO.StreamHandleSchema)), "traceFormat": S.optionalKey(S.suspend(() => Tracing.StreamFormatSchema)), "streamCompression": S.optionalKey(S.suspend(() => Tracing.StreamCompressionSchema)) })),
  };
}
export namespace WebAudio {
  export type GraphObjectId = string;
  export const GraphObjectIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseGraphObjectId(value: unknown): GraphObjectId { return decodeProtocol<GraphObjectId>("WebAudio.GraphObjectId", GraphObjectIdSchema, value); }
  export type ContextType = "realtime" | "offline";
  export const ContextTypeSchema: S.ConstraintDecoder<unknown> = S.Literals(["realtime","offline"]);
  export function parseContextType(value: unknown): ContextType { return decodeProtocol<ContextType>("WebAudio.ContextType", ContextTypeSchema, value); }
  export type ContextState = "suspended" | "running" | "closed" | "interrupted";
  export const ContextStateSchema: S.ConstraintDecoder<unknown> = S.Literals(["suspended","running","closed","interrupted"]);
  export function parseContextState(value: unknown): ContextState { return decodeProtocol<ContextState>("WebAudio.ContextState", ContextStateSchema, value); }
  export type NodeType = string;
  export const NodeTypeSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseNodeType(value: unknown): NodeType { return decodeProtocol<NodeType>("WebAudio.NodeType", NodeTypeSchema, value); }
  export type ChannelCountMode = "clamped-max" | "explicit" | "max";
  export const ChannelCountModeSchema: S.ConstraintDecoder<unknown> = S.Literals(["clamped-max","explicit","max"]);
  export function parseChannelCountMode(value: unknown): ChannelCountMode { return decodeProtocol<ChannelCountMode>("WebAudio.ChannelCountMode", ChannelCountModeSchema, value); }
  export type ChannelInterpretation = "discrete" | "speakers";
  export const ChannelInterpretationSchema: S.ConstraintDecoder<unknown> = S.Literals(["discrete","speakers"]);
  export function parseChannelInterpretation(value: unknown): ChannelInterpretation { return decodeProtocol<ChannelInterpretation>("WebAudio.ChannelInterpretation", ChannelInterpretationSchema, value); }
  export type ParamType = string;
  export const ParamTypeSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseParamType(value: unknown): ParamType { return decodeProtocol<ParamType>("WebAudio.ParamType", ParamTypeSchema, value); }
  export type AutomationRate = "a-rate" | "k-rate";
  export const AutomationRateSchema: S.ConstraintDecoder<unknown> = S.Literals(["a-rate","k-rate"]);
  export function parseAutomationRate(value: unknown): AutomationRate { return decodeProtocol<AutomationRate>("WebAudio.AutomationRate", AutomationRateSchema, value); }
  export type ContextRealtimeData = { "currentTime": number; "renderCapacity": number; "callbackIntervalMean": number; "callbackIntervalVariance": number };
  export const ContextRealtimeDataSchema: S.ConstraintDecoder<unknown> = S.Struct({ "currentTime": S.Finite, "renderCapacity": S.Finite, "callbackIntervalMean": S.Finite, "callbackIntervalVariance": S.Finite });
  export function parseContextRealtimeData(value: unknown): ContextRealtimeData { return decodeProtocol<ContextRealtimeData>("WebAudio.ContextRealtimeData", ContextRealtimeDataSchema, value); }
  export type BaseAudioContext = { "contextId": WebAudio.GraphObjectId; "contextType": WebAudio.ContextType; "contextState": WebAudio.ContextState; "realtimeData"?: WebAudio.ContextRealtimeData; "callbackBufferSize": number; "maxOutputChannelCount": number; "sampleRate": number };
  export const BaseAudioContextSchema: S.ConstraintDecoder<unknown> = S.Struct({ "contextId": S.suspend(() => WebAudio.GraphObjectIdSchema), "contextType": S.suspend(() => WebAudio.ContextTypeSchema), "contextState": S.suspend(() => WebAudio.ContextStateSchema), "realtimeData": S.optionalKey(S.suspend(() => WebAudio.ContextRealtimeDataSchema)), "callbackBufferSize": S.Finite, "maxOutputChannelCount": S.Finite, "sampleRate": S.Finite });
  export function parseBaseAudioContext(value: unknown): BaseAudioContext { return decodeProtocol<BaseAudioContext>("WebAudio.BaseAudioContext", BaseAudioContextSchema, value); }
  export type AudioListener = { "listenerId": WebAudio.GraphObjectId; "contextId": WebAudio.GraphObjectId };
  export const AudioListenerSchema: S.ConstraintDecoder<unknown> = S.Struct({ "listenerId": S.suspend(() => WebAudio.GraphObjectIdSchema), "contextId": S.suspend(() => WebAudio.GraphObjectIdSchema) });
  export function parseAudioListener(value: unknown): AudioListener { return decodeProtocol<AudioListener>("WebAudio.AudioListener", AudioListenerSchema, value); }
  export type AudioNode = { "nodeId": WebAudio.GraphObjectId; "contextId": WebAudio.GraphObjectId; "nodeType": WebAudio.NodeType; "numberOfInputs": number; "numberOfOutputs": number; "channelCount": number; "channelCountMode": WebAudio.ChannelCountMode; "channelInterpretation": WebAudio.ChannelInterpretation };
  export const AudioNodeSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodeId": S.suspend(() => WebAudio.GraphObjectIdSchema), "contextId": S.suspend(() => WebAudio.GraphObjectIdSchema), "nodeType": S.suspend(() => WebAudio.NodeTypeSchema), "numberOfInputs": S.Finite, "numberOfOutputs": S.Finite, "channelCount": S.Finite, "channelCountMode": S.suspend(() => WebAudio.ChannelCountModeSchema), "channelInterpretation": S.suspend(() => WebAudio.ChannelInterpretationSchema) });
  export function parseAudioNode(value: unknown): AudioNode { return decodeProtocol<AudioNode>("WebAudio.AudioNode", AudioNodeSchema, value); }
  export type AudioParam = { "paramId": WebAudio.GraphObjectId; "nodeId": WebAudio.GraphObjectId; "contextId": WebAudio.GraphObjectId; "paramType": WebAudio.ParamType; "rate": WebAudio.AutomationRate; "defaultValue": number; "minValue": number; "maxValue": number };
  export const AudioParamSchema: S.ConstraintDecoder<unknown> = S.Struct({ "paramId": S.suspend(() => WebAudio.GraphObjectIdSchema), "nodeId": S.suspend(() => WebAudio.GraphObjectIdSchema), "contextId": S.suspend(() => WebAudio.GraphObjectIdSchema), "paramType": S.suspend(() => WebAudio.ParamTypeSchema), "rate": S.suspend(() => WebAudio.AutomationRateSchema), "defaultValue": S.Finite, "minValue": S.Finite, "maxValue": S.Finite });
  export function parseAudioParam(value: unknown): AudioParam { return decodeProtocol<AudioParam>("WebAudio.AudioParam", AudioParamSchema, value); }
  export type EnableParams = {  };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("WebAudio.enable", params, EnableResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("WebAudio.disable", params, DisableResultSchema); }
  export type GetRealtimeDataParams = { "contextId": WebAudio.GraphObjectId };
  export type GetRealtimeDataResult = { "realtimeData": WebAudio.ContextRealtimeData };
  const GetRealtimeDataResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "realtimeData": S.suspend(() => WebAudio.ContextRealtimeDataSchema) });
  export function getRealtimeData(params: GetRealtimeDataParams): CdpCommand<GetRealtimeDataResult> { return cdpCommand<GetRealtimeDataResult>("WebAudio.getRealtimeData", params, GetRealtimeDataResultSchema); }
  export const events = {
    contextCreated: cdpEvent<{ "context": WebAudio.BaseAudioContext }>("WebAudio.contextCreated", S.Struct({ "context": S.suspend(() => WebAudio.BaseAudioContextSchema) })),
    contextWillBeDestroyed: cdpEvent<{ "contextId": WebAudio.GraphObjectId }>("WebAudio.contextWillBeDestroyed", S.Struct({ "contextId": S.suspend(() => WebAudio.GraphObjectIdSchema) })),
    contextChanged: cdpEvent<{ "context": WebAudio.BaseAudioContext }>("WebAudio.contextChanged", S.Struct({ "context": S.suspend(() => WebAudio.BaseAudioContextSchema) })),
    audioListenerCreated: cdpEvent<{ "listener": WebAudio.AudioListener }>("WebAudio.audioListenerCreated", S.Struct({ "listener": S.suspend(() => WebAudio.AudioListenerSchema) })),
    audioListenerWillBeDestroyed: cdpEvent<{ "contextId": WebAudio.GraphObjectId; "listenerId": WebAudio.GraphObjectId }>("WebAudio.audioListenerWillBeDestroyed", S.Struct({ "contextId": S.suspend(() => WebAudio.GraphObjectIdSchema), "listenerId": S.suspend(() => WebAudio.GraphObjectIdSchema) })),
    audioNodeCreated: cdpEvent<{ "node": WebAudio.AudioNode }>("WebAudio.audioNodeCreated", S.Struct({ "node": S.suspend(() => WebAudio.AudioNodeSchema) })),
    audioNodeWillBeDestroyed: cdpEvent<{ "contextId": WebAudio.GraphObjectId; "nodeId": WebAudio.GraphObjectId }>("WebAudio.audioNodeWillBeDestroyed", S.Struct({ "contextId": S.suspend(() => WebAudio.GraphObjectIdSchema), "nodeId": S.suspend(() => WebAudio.GraphObjectIdSchema) })),
    audioParamCreated: cdpEvent<{ "param": WebAudio.AudioParam }>("WebAudio.audioParamCreated", S.Struct({ "param": S.suspend(() => WebAudio.AudioParamSchema) })),
    audioParamWillBeDestroyed: cdpEvent<{ "contextId": WebAudio.GraphObjectId; "nodeId": WebAudio.GraphObjectId; "paramId": WebAudio.GraphObjectId }>("WebAudio.audioParamWillBeDestroyed", S.Struct({ "contextId": S.suspend(() => WebAudio.GraphObjectIdSchema), "nodeId": S.suspend(() => WebAudio.GraphObjectIdSchema), "paramId": S.suspend(() => WebAudio.GraphObjectIdSchema) })),
    nodesConnected: cdpEvent<{ "contextId": WebAudio.GraphObjectId; "sourceId": WebAudio.GraphObjectId; "destinationId": WebAudio.GraphObjectId; "sourceOutputIndex"?: number; "destinationInputIndex"?: number }>("WebAudio.nodesConnected", S.Struct({ "contextId": S.suspend(() => WebAudio.GraphObjectIdSchema), "sourceId": S.suspend(() => WebAudio.GraphObjectIdSchema), "destinationId": S.suspend(() => WebAudio.GraphObjectIdSchema), "sourceOutputIndex": S.optionalKey(S.Finite), "destinationInputIndex": S.optionalKey(S.Finite) })),
    nodesDisconnected: cdpEvent<{ "contextId": WebAudio.GraphObjectId; "sourceId": WebAudio.GraphObjectId; "destinationId": WebAudio.GraphObjectId; "sourceOutputIndex"?: number; "destinationInputIndex"?: number }>("WebAudio.nodesDisconnected", S.Struct({ "contextId": S.suspend(() => WebAudio.GraphObjectIdSchema), "sourceId": S.suspend(() => WebAudio.GraphObjectIdSchema), "destinationId": S.suspend(() => WebAudio.GraphObjectIdSchema), "sourceOutputIndex": S.optionalKey(S.Finite), "destinationInputIndex": S.optionalKey(S.Finite) })),
    nodeParamConnected: cdpEvent<{ "contextId": WebAudio.GraphObjectId; "sourceId": WebAudio.GraphObjectId; "destinationId": WebAudio.GraphObjectId; "sourceOutputIndex"?: number }>("WebAudio.nodeParamConnected", S.Struct({ "contextId": S.suspend(() => WebAudio.GraphObjectIdSchema), "sourceId": S.suspend(() => WebAudio.GraphObjectIdSchema), "destinationId": S.suspend(() => WebAudio.GraphObjectIdSchema), "sourceOutputIndex": S.optionalKey(S.Finite) })),
    nodeParamDisconnected: cdpEvent<{ "contextId": WebAudio.GraphObjectId; "sourceId": WebAudio.GraphObjectId; "destinationId": WebAudio.GraphObjectId; "sourceOutputIndex"?: number }>("WebAudio.nodeParamDisconnected", S.Struct({ "contextId": S.suspend(() => WebAudio.GraphObjectIdSchema), "sourceId": S.suspend(() => WebAudio.GraphObjectIdSchema), "destinationId": S.suspend(() => WebAudio.GraphObjectIdSchema), "sourceOutputIndex": S.optionalKey(S.Finite) })),
  };
}
export namespace WebAuthn {
  export type AuthenticatorId = string;
  export const AuthenticatorIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseAuthenticatorId(value: unknown): AuthenticatorId { return decodeProtocol<AuthenticatorId>("WebAuthn.AuthenticatorId", AuthenticatorIdSchema, value); }
  export type AuthenticatorProtocol = "u2f" | "ctap2";
  export const AuthenticatorProtocolSchema: S.ConstraintDecoder<unknown> = S.Literals(["u2f","ctap2"]);
  export function parseAuthenticatorProtocol(value: unknown): AuthenticatorProtocol { return decodeProtocol<AuthenticatorProtocol>("WebAuthn.AuthenticatorProtocol", AuthenticatorProtocolSchema, value); }
  export type Ctap2Version = "ctap2_0" | "ctap2_1";
  export const Ctap2VersionSchema: S.ConstraintDecoder<unknown> = S.Literals(["ctap2_0","ctap2_1"]);
  export function parseCtap2Version(value: unknown): Ctap2Version { return decodeProtocol<Ctap2Version>("WebAuthn.Ctap2Version", Ctap2VersionSchema, value); }
  export type AuthenticatorTransport = "usb" | "nfc" | "ble" | "cable" | "internal";
  export const AuthenticatorTransportSchema: S.ConstraintDecoder<unknown> = S.Literals(["usb","nfc","ble","cable","internal"]);
  export function parseAuthenticatorTransport(value: unknown): AuthenticatorTransport { return decodeProtocol<AuthenticatorTransport>("WebAuthn.AuthenticatorTransport", AuthenticatorTransportSchema, value); }
  export type VirtualAuthenticatorOptions = { "protocol": WebAuthn.AuthenticatorProtocol; "ctap2Version"?: WebAuthn.Ctap2Version; "transport": WebAuthn.AuthenticatorTransport; "hasResidentKey"?: boolean; "hasUserVerification"?: boolean; "hasLargeBlob"?: boolean; "hasCredBlob"?: boolean; "hasMinPinLength"?: boolean; "hasPrf"?: boolean; "automaticPresenceSimulation"?: boolean; "isUserVerified"?: boolean; "defaultBackupEligibility"?: boolean; "defaultBackupState"?: boolean };
  export const VirtualAuthenticatorOptionsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "protocol": S.suspend(() => WebAuthn.AuthenticatorProtocolSchema), "ctap2Version": S.optionalKey(S.suspend(() => WebAuthn.Ctap2VersionSchema)), "transport": S.suspend(() => WebAuthn.AuthenticatorTransportSchema), "hasResidentKey": S.optionalKey(S.Boolean), "hasUserVerification": S.optionalKey(S.Boolean), "hasLargeBlob": S.optionalKey(S.Boolean), "hasCredBlob": S.optionalKey(S.Boolean), "hasMinPinLength": S.optionalKey(S.Boolean), "hasPrf": S.optionalKey(S.Boolean), "automaticPresenceSimulation": S.optionalKey(S.Boolean), "isUserVerified": S.optionalKey(S.Boolean), "defaultBackupEligibility": S.optionalKey(S.Boolean), "defaultBackupState": S.optionalKey(S.Boolean) });
  export function parseVirtualAuthenticatorOptions(value: unknown): VirtualAuthenticatorOptions { return decodeProtocol<VirtualAuthenticatorOptions>("WebAuthn.VirtualAuthenticatorOptions", VirtualAuthenticatorOptionsSchema, value); }
  export type Credential = { "credentialId": string; "isResidentCredential": boolean; "rpId"?: string; "privateKey": string; "userHandle"?: string; "signCount": number; "largeBlob"?: string; "backupEligibility"?: boolean; "backupState"?: boolean; "userName"?: string; "userDisplayName"?: string };
  export const CredentialSchema: S.ConstraintDecoder<unknown> = S.Struct({ "credentialId": S.String, "isResidentCredential": S.Boolean, "rpId": S.optionalKey(S.String), "privateKey": S.String, "userHandle": S.optionalKey(S.String), "signCount": S.Int, "largeBlob": S.optionalKey(S.String), "backupEligibility": S.optionalKey(S.Boolean), "backupState": S.optionalKey(S.Boolean), "userName": S.optionalKey(S.String), "userDisplayName": S.optionalKey(S.String) });
  export function parseCredential(value: unknown): Credential { return decodeProtocol<Credential>("WebAuthn.Credential", CredentialSchema, value); }
  export type EnableParams = { "enableUI"?: boolean };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("WebAuthn.enable", params, EnableResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("WebAuthn.disable", params, DisableResultSchema); }
  export type AddVirtualAuthenticatorParams = { "options": WebAuthn.VirtualAuthenticatorOptions };
  export type AddVirtualAuthenticatorResult = { "authenticatorId": WebAuthn.AuthenticatorId };
  const AddVirtualAuthenticatorResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "authenticatorId": S.suspend(() => WebAuthn.AuthenticatorIdSchema) });
  export function addVirtualAuthenticator(params: AddVirtualAuthenticatorParams): CdpCommand<AddVirtualAuthenticatorResult> { return cdpCommand<AddVirtualAuthenticatorResult>("WebAuthn.addVirtualAuthenticator", params, AddVirtualAuthenticatorResultSchema); }
  export type SetResponseOverrideBitsParams = { "authenticatorId": WebAuthn.AuthenticatorId; "isBogusSignature"?: boolean; "isBadUV"?: boolean; "isBadUP"?: boolean };
  export type SetResponseOverrideBitsResult = {  };
  const SetResponseOverrideBitsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setResponseOverrideBits(params: SetResponseOverrideBitsParams): CdpCommand<SetResponseOverrideBitsResult> { return cdpCommand<SetResponseOverrideBitsResult>("WebAuthn.setResponseOverrideBits", params, SetResponseOverrideBitsResultSchema); }
  export type RemoveVirtualAuthenticatorParams = { "authenticatorId": WebAuthn.AuthenticatorId };
  export type RemoveVirtualAuthenticatorResult = {  };
  const RemoveVirtualAuthenticatorResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function removeVirtualAuthenticator(params: RemoveVirtualAuthenticatorParams): CdpCommand<RemoveVirtualAuthenticatorResult> { return cdpCommand<RemoveVirtualAuthenticatorResult>("WebAuthn.removeVirtualAuthenticator", params, RemoveVirtualAuthenticatorResultSchema); }
  export type AddCredentialParams = { "authenticatorId": WebAuthn.AuthenticatorId; "credential": WebAuthn.Credential };
  export type AddCredentialResult = {  };
  const AddCredentialResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function addCredential(params: AddCredentialParams): CdpCommand<AddCredentialResult> { return cdpCommand<AddCredentialResult>("WebAuthn.addCredential", params, AddCredentialResultSchema); }
  export type GetCredentialParams = { "authenticatorId": WebAuthn.AuthenticatorId; "credentialId": string };
  export type GetCredentialResult = { "credential": WebAuthn.Credential };
  const GetCredentialResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "credential": S.suspend(() => WebAuthn.CredentialSchema) });
  export function getCredential(params: GetCredentialParams): CdpCommand<GetCredentialResult> { return cdpCommand<GetCredentialResult>("WebAuthn.getCredential", params, GetCredentialResultSchema); }
  export type GetCredentialsParams = { "authenticatorId": WebAuthn.AuthenticatorId };
  export type GetCredentialsResult = { "credentials": Array<WebAuthn.Credential> };
  const GetCredentialsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "credentials": S.Array(S.suspend(() => WebAuthn.CredentialSchema)) });
  export function getCredentials(params: GetCredentialsParams): CdpCommand<GetCredentialsResult> { return cdpCommand<GetCredentialsResult>("WebAuthn.getCredentials", params, GetCredentialsResultSchema); }
  export type RemoveCredentialParams = { "authenticatorId": WebAuthn.AuthenticatorId; "credentialId": string };
  export type RemoveCredentialResult = {  };
  const RemoveCredentialResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function removeCredential(params: RemoveCredentialParams): CdpCommand<RemoveCredentialResult> { return cdpCommand<RemoveCredentialResult>("WebAuthn.removeCredential", params, RemoveCredentialResultSchema); }
  export type ClearCredentialsParams = { "authenticatorId": WebAuthn.AuthenticatorId };
  export type ClearCredentialsResult = {  };
  const ClearCredentialsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function clearCredentials(params: ClearCredentialsParams): CdpCommand<ClearCredentialsResult> { return cdpCommand<ClearCredentialsResult>("WebAuthn.clearCredentials", params, ClearCredentialsResultSchema); }
  export type SetUserVerifiedParams = { "authenticatorId": WebAuthn.AuthenticatorId; "isUserVerified": boolean };
  export type SetUserVerifiedResult = {  };
  const SetUserVerifiedResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setUserVerified(params: SetUserVerifiedParams): CdpCommand<SetUserVerifiedResult> { return cdpCommand<SetUserVerifiedResult>("WebAuthn.setUserVerified", params, SetUserVerifiedResultSchema); }
  export type SetAutomaticPresenceSimulationParams = { "authenticatorId": WebAuthn.AuthenticatorId; "enabled": boolean };
  export type SetAutomaticPresenceSimulationResult = {  };
  const SetAutomaticPresenceSimulationResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setAutomaticPresenceSimulation(params: SetAutomaticPresenceSimulationParams): CdpCommand<SetAutomaticPresenceSimulationResult> { return cdpCommand<SetAutomaticPresenceSimulationResult>("WebAuthn.setAutomaticPresenceSimulation", params, SetAutomaticPresenceSimulationResultSchema); }
  export type SetCredentialPropertiesParams = { "authenticatorId": WebAuthn.AuthenticatorId; "credentialId": string; "backupEligibility"?: boolean; "backupState"?: boolean };
  export type SetCredentialPropertiesResult = {  };
  const SetCredentialPropertiesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setCredentialProperties(params: SetCredentialPropertiesParams): CdpCommand<SetCredentialPropertiesResult> { return cdpCommand<SetCredentialPropertiesResult>("WebAuthn.setCredentialProperties", params, SetCredentialPropertiesResultSchema); }
  export const events = {
    credentialAdded: cdpEvent<{ "authenticatorId": WebAuthn.AuthenticatorId; "credential": WebAuthn.Credential }>("WebAuthn.credentialAdded", S.Struct({ "authenticatorId": S.suspend(() => WebAuthn.AuthenticatorIdSchema), "credential": S.suspend(() => WebAuthn.CredentialSchema) })),
    credentialDeleted: cdpEvent<{ "authenticatorId": WebAuthn.AuthenticatorId; "credentialId": string }>("WebAuthn.credentialDeleted", S.Struct({ "authenticatorId": S.suspend(() => WebAuthn.AuthenticatorIdSchema), "credentialId": S.String })),
    credentialUpdated: cdpEvent<{ "authenticatorId": WebAuthn.AuthenticatorId; "credential": WebAuthn.Credential }>("WebAuthn.credentialUpdated", S.Struct({ "authenticatorId": S.suspend(() => WebAuthn.AuthenticatorIdSchema), "credential": S.suspend(() => WebAuthn.CredentialSchema) })),
    credentialAsserted: cdpEvent<{ "authenticatorId": WebAuthn.AuthenticatorId; "credential": WebAuthn.Credential }>("WebAuthn.credentialAsserted", S.Struct({ "authenticatorId": S.suspend(() => WebAuthn.AuthenticatorIdSchema), "credential": S.suspend(() => WebAuthn.CredentialSchema) })),
  };
}
export namespace Console {
  export type ConsoleMessage = { "source": "xml" | "javascript" | "network" | "console-api" | "storage" | "appcache" | "rendering" | "security" | "other" | "deprecation" | "worker"; "level": "log" | "warning" | "error" | "debug" | "info"; "text": string; "url"?: string; "line"?: number; "column"?: number };
  export const ConsoleMessageSchema: S.ConstraintDecoder<unknown> = S.Struct({ "source": S.Literals(["xml","javascript","network","console-api","storage","appcache","rendering","security","other","deprecation","worker"]), "level": S.Literals(["log","warning","error","debug","info"]), "text": S.String, "url": S.optionalKey(S.String), "line": S.optionalKey(S.Int), "column": S.optionalKey(S.Int) });
  export function parseConsoleMessage(value: unknown): ConsoleMessage { return decodeProtocol<ConsoleMessage>("Console.ConsoleMessage", ConsoleMessageSchema, value); }
  export type ClearMessagesParams = {  };
  export type ClearMessagesResult = {  };
  const ClearMessagesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function clearMessages(params: ClearMessagesParams = {}): CdpCommand<ClearMessagesResult> { return cdpCommand<ClearMessagesResult>("Console.clearMessages", params, ClearMessagesResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("Console.disable", params, DisableResultSchema); }
  export type EnableParams = {  };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("Console.enable", params, EnableResultSchema); }
  export const events = {
    messageAdded: cdpEvent<{ "message": Console.ConsoleMessage }>("Console.messageAdded", S.Struct({ "message": S.suspend(() => Console.ConsoleMessageSchema) })),
  };
}
export namespace Debugger {
  export type BreakpointId = string;
  export const BreakpointIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseBreakpointId(value: unknown): BreakpointId { return decodeProtocol<BreakpointId>("Debugger.BreakpointId", BreakpointIdSchema, value); }
  export type CallFrameId = string;
  export const CallFrameIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseCallFrameId(value: unknown): CallFrameId { return decodeProtocol<CallFrameId>("Debugger.CallFrameId", CallFrameIdSchema, value); }
  export type Location = { "scriptId": Runtime.ScriptId; "lineNumber": number; "columnNumber"?: number };
  export const LocationSchema: S.ConstraintDecoder<unknown> = S.Struct({ "scriptId": S.suspend(() => Runtime.ScriptIdSchema), "lineNumber": S.Int, "columnNumber": S.optionalKey(S.Int) });
  export function parseLocation(value: unknown): Location { return decodeProtocol<Location>("Debugger.Location", LocationSchema, value); }
  export type ScriptPosition = { "lineNumber": number; "columnNumber": number };
  export const ScriptPositionSchema: S.ConstraintDecoder<unknown> = S.Struct({ "lineNumber": S.Int, "columnNumber": S.Int });
  export function parseScriptPosition(value: unknown): ScriptPosition { return decodeProtocol<ScriptPosition>("Debugger.ScriptPosition", ScriptPositionSchema, value); }
  export type LocationRange = { "scriptId": Runtime.ScriptId; "start": Debugger.ScriptPosition; "end": Debugger.ScriptPosition };
  export const LocationRangeSchema: S.ConstraintDecoder<unknown> = S.Struct({ "scriptId": S.suspend(() => Runtime.ScriptIdSchema), "start": S.suspend(() => Debugger.ScriptPositionSchema), "end": S.suspend(() => Debugger.ScriptPositionSchema) });
  export function parseLocationRange(value: unknown): LocationRange { return decodeProtocol<LocationRange>("Debugger.LocationRange", LocationRangeSchema, value); }
  export type CallFrame = { "callFrameId": Debugger.CallFrameId; "functionName": string; "functionLocation"?: Debugger.Location; "location": Debugger.Location; "url": string; "scopeChain": Array<Debugger.Scope>; "this": Runtime.RemoteObject; "returnValue"?: Runtime.RemoteObject; "canBeRestarted"?: boolean };
  export const CallFrameSchema: S.ConstraintDecoder<unknown> = S.Struct({ "callFrameId": S.suspend(() => Debugger.CallFrameIdSchema), "functionName": S.String, "functionLocation": S.optionalKey(S.suspend(() => Debugger.LocationSchema)), "location": S.suspend(() => Debugger.LocationSchema), "url": S.String, "scopeChain": S.Array(S.suspend(() => Debugger.ScopeSchema)), "this": S.suspend(() => Runtime.RemoteObjectSchema), "returnValue": S.optionalKey(S.suspend(() => Runtime.RemoteObjectSchema)), "canBeRestarted": S.optionalKey(S.Boolean) });
  export function parseCallFrame(value: unknown): CallFrame { return decodeProtocol<CallFrame>("Debugger.CallFrame", CallFrameSchema, value); }
  export type Scope = { "type": "global" | "local" | "with" | "closure" | "catch" | "block" | "script" | "eval" | "module" | "wasm-expression-stack"; "object": Runtime.RemoteObject; "name"?: string; "startLocation"?: Debugger.Location; "endLocation"?: Debugger.Location };
  export const ScopeSchema: S.ConstraintDecoder<unknown> = S.Struct({ "type": S.Literals(["global","local","with","closure","catch","block","script","eval","module","wasm-expression-stack"]), "object": S.suspend(() => Runtime.RemoteObjectSchema), "name": S.optionalKey(S.String), "startLocation": S.optionalKey(S.suspend(() => Debugger.LocationSchema)), "endLocation": S.optionalKey(S.suspend(() => Debugger.LocationSchema)) });
  export function parseScope(value: unknown): Scope { return decodeProtocol<Scope>("Debugger.Scope", ScopeSchema, value); }
  export type SearchMatch = { "lineNumber": number; "lineContent": string };
  export const SearchMatchSchema: S.ConstraintDecoder<unknown> = S.Struct({ "lineNumber": S.Finite, "lineContent": S.String });
  export function parseSearchMatch(value: unknown): SearchMatch { return decodeProtocol<SearchMatch>("Debugger.SearchMatch", SearchMatchSchema, value); }
  export type BreakLocation = { "scriptId": Runtime.ScriptId; "lineNumber": number; "columnNumber"?: number; "type"?: "debuggerStatement" | "call" | "return" };
  export const BreakLocationSchema: S.ConstraintDecoder<unknown> = S.Struct({ "scriptId": S.suspend(() => Runtime.ScriptIdSchema), "lineNumber": S.Int, "columnNumber": S.optionalKey(S.Int), "type": S.optionalKey(S.Literals(["debuggerStatement","call","return"])) });
  export function parseBreakLocation(value: unknown): BreakLocation { return decodeProtocol<BreakLocation>("Debugger.BreakLocation", BreakLocationSchema, value); }
  export type WasmDisassemblyChunk = { "lines": Array<string>; "bytecodeOffsets": Array<number> };
  export const WasmDisassemblyChunkSchema: S.ConstraintDecoder<unknown> = S.Struct({ "lines": S.Array(S.String), "bytecodeOffsets": S.Array(S.Int) });
  export function parseWasmDisassemblyChunk(value: unknown): WasmDisassemblyChunk { return decodeProtocol<WasmDisassemblyChunk>("Debugger.WasmDisassemblyChunk", WasmDisassemblyChunkSchema, value); }
  export type ScriptLanguage = "JavaScript" | "WebAssembly";
  export const ScriptLanguageSchema: S.ConstraintDecoder<unknown> = S.Literals(["JavaScript","WebAssembly"]);
  export function parseScriptLanguage(value: unknown): ScriptLanguage { return decodeProtocol<ScriptLanguage>("Debugger.ScriptLanguage", ScriptLanguageSchema, value); }
  export type DebugSymbols = { "type": "SourceMap" | "EmbeddedDWARF" | "ExternalDWARF"; "externalURL"?: string };
  export const DebugSymbolsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "type": S.Literals(["SourceMap","EmbeddedDWARF","ExternalDWARF"]), "externalURL": S.optionalKey(S.String) });
  export function parseDebugSymbols(value: unknown): DebugSymbols { return decodeProtocol<DebugSymbols>("Debugger.DebugSymbols", DebugSymbolsSchema, value); }
  export type ResolvedBreakpoint = { "breakpointId": Debugger.BreakpointId; "location": Debugger.Location };
  export const ResolvedBreakpointSchema: S.ConstraintDecoder<unknown> = S.Struct({ "breakpointId": S.suspend(() => Debugger.BreakpointIdSchema), "location": S.suspend(() => Debugger.LocationSchema) });
  export function parseResolvedBreakpoint(value: unknown): ResolvedBreakpoint { return decodeProtocol<ResolvedBreakpoint>("Debugger.ResolvedBreakpoint", ResolvedBreakpointSchema, value); }
  export type ContinueToLocationParams = { "location": Debugger.Location; "targetCallFrames"?: "any" | "current" };
  export type ContinueToLocationResult = {  };
  const ContinueToLocationResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function continueToLocation(params: ContinueToLocationParams): CdpCommand<ContinueToLocationResult> { return cdpCommand<ContinueToLocationResult>("Debugger.continueToLocation", params, ContinueToLocationResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("Debugger.disable", params, DisableResultSchema); }
  export type EnableParams = { "maxScriptsCacheSize"?: number };
  export type EnableResult = { "debuggerId": Runtime.UniqueDebuggerId };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "debuggerId": S.suspend(() => Runtime.UniqueDebuggerIdSchema) });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("Debugger.enable", params, EnableResultSchema); }
  export type EvaluateOnCallFrameParams = { "callFrameId": Debugger.CallFrameId; "expression": string; "objectGroup"?: string; "includeCommandLineAPI"?: boolean; "silent"?: boolean; "returnByValue"?: boolean; "generatePreview"?: boolean; "throwOnSideEffect"?: boolean; "timeout"?: Runtime.TimeDelta };
  export type EvaluateOnCallFrameResult = { "result": Runtime.RemoteObject; "exceptionDetails"?: Runtime.ExceptionDetails };
  const EvaluateOnCallFrameResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "result": S.suspend(() => Runtime.RemoteObjectSchema), "exceptionDetails": S.optionalKey(S.suspend(() => Runtime.ExceptionDetailsSchema)) });
  export function evaluateOnCallFrame(params: EvaluateOnCallFrameParams): CdpCommand<EvaluateOnCallFrameResult> { return cdpCommand<EvaluateOnCallFrameResult>("Debugger.evaluateOnCallFrame", params, EvaluateOnCallFrameResultSchema); }
  export type GetPossibleBreakpointsParams = { "start": Debugger.Location; "end"?: Debugger.Location; "restrictToFunction"?: boolean };
  export type GetPossibleBreakpointsResult = { "locations": Array<Debugger.BreakLocation> };
  const GetPossibleBreakpointsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "locations": S.Array(S.suspend(() => Debugger.BreakLocationSchema)) });
  export function getPossibleBreakpoints(params: GetPossibleBreakpointsParams): CdpCommand<GetPossibleBreakpointsResult> { return cdpCommand<GetPossibleBreakpointsResult>("Debugger.getPossibleBreakpoints", params, GetPossibleBreakpointsResultSchema); }
  export type GetScriptSourceParams = { "scriptId": Runtime.ScriptId };
  export type GetScriptSourceResult = { "scriptSource": string; "bytecode"?: string };
  const GetScriptSourceResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "scriptSource": S.String, "bytecode": S.optionalKey(S.String) });
  export function getScriptSource(params: GetScriptSourceParams): CdpCommand<GetScriptSourceResult> { return cdpCommand<GetScriptSourceResult>("Debugger.getScriptSource", params, GetScriptSourceResultSchema); }
  export type DisassembleWasmModuleParams = { "scriptId": Runtime.ScriptId };
  export type DisassembleWasmModuleResult = { "streamId"?: string; "totalNumberOfLines": number; "functionBodyOffsets": Array<number>; "chunk": Debugger.WasmDisassemblyChunk };
  const DisassembleWasmModuleResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "streamId": S.optionalKey(S.String), "totalNumberOfLines": S.Int, "functionBodyOffsets": S.Array(S.Int), "chunk": S.suspend(() => Debugger.WasmDisassemblyChunkSchema) });
  export function disassembleWasmModule(params: DisassembleWasmModuleParams): CdpCommand<DisassembleWasmModuleResult> { return cdpCommand<DisassembleWasmModuleResult>("Debugger.disassembleWasmModule", params, DisassembleWasmModuleResultSchema); }
  export type NextWasmDisassemblyChunkParams = { "streamId": string };
  export type NextWasmDisassemblyChunkResult = { "chunk": Debugger.WasmDisassemblyChunk };
  const NextWasmDisassemblyChunkResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "chunk": S.suspend(() => Debugger.WasmDisassemblyChunkSchema) });
  export function nextWasmDisassemblyChunk(params: NextWasmDisassemblyChunkParams): CdpCommand<NextWasmDisassemblyChunkResult> { return cdpCommand<NextWasmDisassemblyChunkResult>("Debugger.nextWasmDisassemblyChunk", params, NextWasmDisassemblyChunkResultSchema); }
  export type GetWasmBytecodeParams = { "scriptId": Runtime.ScriptId };
  export type GetWasmBytecodeResult = { "bytecode": string };
  const GetWasmBytecodeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "bytecode": S.String });
  export function getWasmBytecode(params: GetWasmBytecodeParams): CdpCommand<GetWasmBytecodeResult> { return cdpCommand<GetWasmBytecodeResult>("Debugger.getWasmBytecode", params, GetWasmBytecodeResultSchema); }
  export type GetStackTraceParams = { "stackTraceId": Runtime.StackTraceId };
  export type GetStackTraceResult = { "stackTrace": Runtime.StackTrace };
  const GetStackTraceResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "stackTrace": S.suspend(() => Runtime.StackTraceSchema) });
  export function getStackTrace(params: GetStackTraceParams): CdpCommand<GetStackTraceResult> { return cdpCommand<GetStackTraceResult>("Debugger.getStackTrace", params, GetStackTraceResultSchema); }
  export type PauseParams = {  };
  export type PauseResult = {  };
  const PauseResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function pause(params: PauseParams = {}): CdpCommand<PauseResult> { return cdpCommand<PauseResult>("Debugger.pause", params, PauseResultSchema); }
  export type PauseOnAsyncCallParams = { "parentStackTraceId": Runtime.StackTraceId };
  export type PauseOnAsyncCallResult = {  };
  const PauseOnAsyncCallResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function pauseOnAsyncCall(params: PauseOnAsyncCallParams): CdpCommand<PauseOnAsyncCallResult> { return cdpCommand<PauseOnAsyncCallResult>("Debugger.pauseOnAsyncCall", params, PauseOnAsyncCallResultSchema); }
  export type RemoveBreakpointParams = { "breakpointId": Debugger.BreakpointId };
  export type RemoveBreakpointResult = {  };
  const RemoveBreakpointResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function removeBreakpoint(params: RemoveBreakpointParams): CdpCommand<RemoveBreakpointResult> { return cdpCommand<RemoveBreakpointResult>("Debugger.removeBreakpoint", params, RemoveBreakpointResultSchema); }
  export type RestartFrameParams = { "callFrameId": Debugger.CallFrameId; "mode"?: "StepInto" };
  export type RestartFrameResult = { "callFrames": Array<Debugger.CallFrame>; "asyncStackTrace"?: Runtime.StackTrace; "asyncStackTraceId"?: Runtime.StackTraceId };
  const RestartFrameResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "callFrames": S.Array(S.suspend(() => Debugger.CallFrameSchema)), "asyncStackTrace": S.optionalKey(S.suspend(() => Runtime.StackTraceSchema)), "asyncStackTraceId": S.optionalKey(S.suspend(() => Runtime.StackTraceIdSchema)) });
  export function restartFrame(params: RestartFrameParams): CdpCommand<RestartFrameResult> { return cdpCommand<RestartFrameResult>("Debugger.restartFrame", params, RestartFrameResultSchema); }
  export type ResumeParams = { "terminateOnResume"?: boolean };
  export type ResumeResult = {  };
  const ResumeResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function resume(params: ResumeParams = {}): CdpCommand<ResumeResult> { return cdpCommand<ResumeResult>("Debugger.resume", params, ResumeResultSchema); }
  export type SearchInContentParams = { "scriptId": Runtime.ScriptId; "query": string; "caseSensitive"?: boolean; "isRegex"?: boolean };
  export type SearchInContentResult = { "result": Array<Debugger.SearchMatch> };
  const SearchInContentResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "result": S.Array(S.suspend(() => Debugger.SearchMatchSchema)) });
  export function searchInContent(params: SearchInContentParams): CdpCommand<SearchInContentResult> { return cdpCommand<SearchInContentResult>("Debugger.searchInContent", params, SearchInContentResultSchema); }
  export type SetAsyncCallStackDepthParams = { "maxDepth": number };
  export type SetAsyncCallStackDepthResult = {  };
  const SetAsyncCallStackDepthResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setAsyncCallStackDepth(params: SetAsyncCallStackDepthParams): CdpCommand<SetAsyncCallStackDepthResult> { return cdpCommand<SetAsyncCallStackDepthResult>("Debugger.setAsyncCallStackDepth", params, SetAsyncCallStackDepthResultSchema); }
  export type SetBlackboxExecutionContextsParams = { "uniqueIds": Array<string> };
  export type SetBlackboxExecutionContextsResult = {  };
  const SetBlackboxExecutionContextsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setBlackboxExecutionContexts(params: SetBlackboxExecutionContextsParams): CdpCommand<SetBlackboxExecutionContextsResult> { return cdpCommand<SetBlackboxExecutionContextsResult>("Debugger.setBlackboxExecutionContexts", params, SetBlackboxExecutionContextsResultSchema); }
  export type SetBlackboxPatternsParams = { "patterns": Array<string>; "skipAnonymous"?: boolean };
  export type SetBlackboxPatternsResult = {  };
  const SetBlackboxPatternsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setBlackboxPatterns(params: SetBlackboxPatternsParams): CdpCommand<SetBlackboxPatternsResult> { return cdpCommand<SetBlackboxPatternsResult>("Debugger.setBlackboxPatterns", params, SetBlackboxPatternsResultSchema); }
  export type SetBlackboxedRangesParams = { "scriptId": Runtime.ScriptId; "positions": Array<Debugger.ScriptPosition> };
  export type SetBlackboxedRangesResult = {  };
  const SetBlackboxedRangesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setBlackboxedRanges(params: SetBlackboxedRangesParams): CdpCommand<SetBlackboxedRangesResult> { return cdpCommand<SetBlackboxedRangesResult>("Debugger.setBlackboxedRanges", params, SetBlackboxedRangesResultSchema); }
  export type SetBreakpointParams = { "location": Debugger.Location; "condition"?: string };
  export type SetBreakpointResult = { "breakpointId": Debugger.BreakpointId; "actualLocation": Debugger.Location };
  const SetBreakpointResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "breakpointId": S.suspend(() => Debugger.BreakpointIdSchema), "actualLocation": S.suspend(() => Debugger.LocationSchema) });
  export function setBreakpoint(params: SetBreakpointParams): CdpCommand<SetBreakpointResult> { return cdpCommand<SetBreakpointResult>("Debugger.setBreakpoint", params, SetBreakpointResultSchema); }
  export type SetInstrumentationBreakpointParams = { "instrumentation": "beforeScriptExecution" | "beforeScriptWithSourceMapExecution" };
  export type SetInstrumentationBreakpointResult = { "breakpointId": Debugger.BreakpointId };
  const SetInstrumentationBreakpointResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "breakpointId": S.suspend(() => Debugger.BreakpointIdSchema) });
  export function setInstrumentationBreakpoint(params: SetInstrumentationBreakpointParams): CdpCommand<SetInstrumentationBreakpointResult> { return cdpCommand<SetInstrumentationBreakpointResult>("Debugger.setInstrumentationBreakpoint", params, SetInstrumentationBreakpointResultSchema); }
  export type SetBreakpointByUrlParams = { "lineNumber": number; "url"?: string; "urlRegex"?: string; "scriptHash"?: string; "columnNumber"?: number; "condition"?: string };
  export type SetBreakpointByUrlResult = { "breakpointId": Debugger.BreakpointId; "locations": Array<Debugger.Location> };
  const SetBreakpointByUrlResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "breakpointId": S.suspend(() => Debugger.BreakpointIdSchema), "locations": S.Array(S.suspend(() => Debugger.LocationSchema)) });
  export function setBreakpointByUrl(params: SetBreakpointByUrlParams): CdpCommand<SetBreakpointByUrlResult> { return cdpCommand<SetBreakpointByUrlResult>("Debugger.setBreakpointByUrl", params, SetBreakpointByUrlResultSchema); }
  export type SetBreakpointOnFunctionCallParams = { "objectId": Runtime.RemoteObjectId; "condition"?: string };
  export type SetBreakpointOnFunctionCallResult = { "breakpointId": Debugger.BreakpointId };
  const SetBreakpointOnFunctionCallResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "breakpointId": S.suspend(() => Debugger.BreakpointIdSchema) });
  export function setBreakpointOnFunctionCall(params: SetBreakpointOnFunctionCallParams): CdpCommand<SetBreakpointOnFunctionCallResult> { return cdpCommand<SetBreakpointOnFunctionCallResult>("Debugger.setBreakpointOnFunctionCall", params, SetBreakpointOnFunctionCallResultSchema); }
  export type SetBreakpointsActiveParams = { "active": boolean };
  export type SetBreakpointsActiveResult = {  };
  const SetBreakpointsActiveResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setBreakpointsActive(params: SetBreakpointsActiveParams): CdpCommand<SetBreakpointsActiveResult> { return cdpCommand<SetBreakpointsActiveResult>("Debugger.setBreakpointsActive", params, SetBreakpointsActiveResultSchema); }
  export type SetPauseOnExceptionsParams = { "state": "none" | "caught" | "uncaught" | "all" };
  export type SetPauseOnExceptionsResult = {  };
  const SetPauseOnExceptionsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setPauseOnExceptions(params: SetPauseOnExceptionsParams): CdpCommand<SetPauseOnExceptionsResult> { return cdpCommand<SetPauseOnExceptionsResult>("Debugger.setPauseOnExceptions", params, SetPauseOnExceptionsResultSchema); }
  export type SetReturnValueParams = { "newValue": Runtime.CallArgument };
  export type SetReturnValueResult = {  };
  const SetReturnValueResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setReturnValue(params: SetReturnValueParams): CdpCommand<SetReturnValueResult> { return cdpCommand<SetReturnValueResult>("Debugger.setReturnValue", params, SetReturnValueResultSchema); }
  export type SetScriptSourceParams = { "scriptId": Runtime.ScriptId; "scriptSource": string; "dryRun"?: boolean; "allowTopFrameEditing"?: boolean };
  export type SetScriptSourceResult = { "callFrames"?: Array<Debugger.CallFrame>; "stackChanged"?: boolean; "asyncStackTrace"?: Runtime.StackTrace; "asyncStackTraceId"?: Runtime.StackTraceId; "status": "Ok" | "CompileError" | "BlockedByActiveGenerator" | "BlockedByActiveFunction" | "BlockedByTopLevelEsModuleChange"; "exceptionDetails"?: Runtime.ExceptionDetails };
  const SetScriptSourceResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "callFrames": S.optionalKey(S.Array(S.suspend(() => Debugger.CallFrameSchema))), "stackChanged": S.optionalKey(S.Boolean), "asyncStackTrace": S.optionalKey(S.suspend(() => Runtime.StackTraceSchema)), "asyncStackTraceId": S.optionalKey(S.suspend(() => Runtime.StackTraceIdSchema)), "status": S.Literals(["Ok","CompileError","BlockedByActiveGenerator","BlockedByActiveFunction","BlockedByTopLevelEsModuleChange"]), "exceptionDetails": S.optionalKey(S.suspend(() => Runtime.ExceptionDetailsSchema)) });
  export function setScriptSource(params: SetScriptSourceParams): CdpCommand<SetScriptSourceResult> { return cdpCommand<SetScriptSourceResult>("Debugger.setScriptSource", params, SetScriptSourceResultSchema); }
  export type SetSkipAllPausesParams = { "skip": boolean };
  export type SetSkipAllPausesResult = {  };
  const SetSkipAllPausesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setSkipAllPauses(params: SetSkipAllPausesParams): CdpCommand<SetSkipAllPausesResult> { return cdpCommand<SetSkipAllPausesResult>("Debugger.setSkipAllPauses", params, SetSkipAllPausesResultSchema); }
  export type SetVariableValueParams = { "scopeNumber": number; "variableName": string; "newValue": Runtime.CallArgument; "callFrameId": Debugger.CallFrameId };
  export type SetVariableValueResult = {  };
  const SetVariableValueResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setVariableValue(params: SetVariableValueParams): CdpCommand<SetVariableValueResult> { return cdpCommand<SetVariableValueResult>("Debugger.setVariableValue", params, SetVariableValueResultSchema); }
  export type StepIntoParams = { "breakOnAsyncCall"?: boolean; "skipList"?: Array<Debugger.LocationRange> };
  export type StepIntoResult = {  };
  const StepIntoResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function stepInto(params: StepIntoParams = {}): CdpCommand<StepIntoResult> { return cdpCommand<StepIntoResult>("Debugger.stepInto", params, StepIntoResultSchema); }
  export type StepOutParams = {  };
  export type StepOutResult = {  };
  const StepOutResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function stepOut(params: StepOutParams = {}): CdpCommand<StepOutResult> { return cdpCommand<StepOutResult>("Debugger.stepOut", params, StepOutResultSchema); }
  export type StepOverParams = { "skipList"?: Array<Debugger.LocationRange> };
  export type StepOverResult = {  };
  const StepOverResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function stepOver(params: StepOverParams = {}): CdpCommand<StepOverResult> { return cdpCommand<StepOverResult>("Debugger.stepOver", params, StepOverResultSchema); }
  export const events = {
    breakpointResolved: cdpEvent<{ "breakpointId": Debugger.BreakpointId; "location": Debugger.Location }>("Debugger.breakpointResolved", S.Struct({ "breakpointId": S.suspend(() => Debugger.BreakpointIdSchema), "location": S.suspend(() => Debugger.LocationSchema) })),
    paused: cdpEvent<{ "callFrames": Array<Debugger.CallFrame>; "reason": "ambiguous" | "assert" | "CSPViolation" | "debugCommand" | "DOM" | "EventListener" | "exception" | "instrumentation" | "OOM" | "other" | "promiseRejection" | "XHR" | "step"; "data"?: Record<string, JSONValue>; "hitBreakpoints"?: Array<string>; "asyncStackTrace"?: Runtime.StackTrace; "asyncStackTraceId"?: Runtime.StackTraceId; "asyncCallStackTraceId"?: Runtime.StackTraceId }>("Debugger.paused", S.Struct({ "callFrames": S.Array(S.suspend(() => Debugger.CallFrameSchema)), "reason": S.Literals(["ambiguous","assert","CSPViolation","debugCommand","DOM","EventListener","exception","instrumentation","OOM","other","promiseRejection","XHR","step"]), "data": S.optionalKey(S.Record(S.String, S.MutableJson)), "hitBreakpoints": S.optionalKey(S.Array(S.String)), "asyncStackTrace": S.optionalKey(S.suspend(() => Runtime.StackTraceSchema)), "asyncStackTraceId": S.optionalKey(S.suspend(() => Runtime.StackTraceIdSchema)), "asyncCallStackTraceId": S.optionalKey(S.suspend(() => Runtime.StackTraceIdSchema)) })),
    resumed: cdpEvent<{  }>("Debugger.resumed", S.Struct({  })),
    scriptFailedToParse: cdpEvent<{ "scriptId": Runtime.ScriptId; "url": string; "startLine": number; "startColumn": number; "endLine": number; "endColumn": number; "executionContextId": Runtime.ExecutionContextId; "hash": string; "buildId": string; "executionContextAuxData"?: Record<string, JSONValue>; "sourceMapURL"?: string; "hasSourceURL"?: boolean; "isModule"?: boolean; "length"?: number; "stackTrace"?: Runtime.StackTrace; "codeOffset"?: number; "scriptLanguage"?: Debugger.ScriptLanguage; "embedderName"?: string }>("Debugger.scriptFailedToParse", S.Struct({ "scriptId": S.suspend(() => Runtime.ScriptIdSchema), "url": S.String, "startLine": S.Int, "startColumn": S.Int, "endLine": S.Int, "endColumn": S.Int, "executionContextId": S.suspend(() => Runtime.ExecutionContextIdSchema), "hash": S.String, "buildId": S.String, "executionContextAuxData": S.optionalKey(S.Record(S.String, S.MutableJson)), "sourceMapURL": S.optionalKey(S.String), "hasSourceURL": S.optionalKey(S.Boolean), "isModule": S.optionalKey(S.Boolean), "length": S.optionalKey(S.Int), "stackTrace": S.optionalKey(S.suspend(() => Runtime.StackTraceSchema)), "codeOffset": S.optionalKey(S.Int), "scriptLanguage": S.optionalKey(S.suspend(() => Debugger.ScriptLanguageSchema)), "embedderName": S.optionalKey(S.String) })),
    scriptParsed: cdpEvent<{ "scriptId": Runtime.ScriptId; "url": string; "startLine": number; "startColumn": number; "endLine": number; "endColumn": number; "executionContextId": Runtime.ExecutionContextId; "hash": string; "buildId": string; "executionContextAuxData"?: Record<string, JSONValue>; "isLiveEdit"?: boolean; "sourceMapURL"?: string; "hasSourceURL"?: boolean; "isModule"?: boolean; "length"?: number; "stackTrace"?: Runtime.StackTrace; "codeOffset"?: number; "scriptLanguage"?: Debugger.ScriptLanguage; "debugSymbols"?: Array<Debugger.DebugSymbols>; "embedderName"?: string; "resolvedBreakpoints"?: Array<Debugger.ResolvedBreakpoint> }>("Debugger.scriptParsed", S.Struct({ "scriptId": S.suspend(() => Runtime.ScriptIdSchema), "url": S.String, "startLine": S.Int, "startColumn": S.Int, "endLine": S.Int, "endColumn": S.Int, "executionContextId": S.suspend(() => Runtime.ExecutionContextIdSchema), "hash": S.String, "buildId": S.String, "executionContextAuxData": S.optionalKey(S.Record(S.String, S.MutableJson)), "isLiveEdit": S.optionalKey(S.Boolean), "sourceMapURL": S.optionalKey(S.String), "hasSourceURL": S.optionalKey(S.Boolean), "isModule": S.optionalKey(S.Boolean), "length": S.optionalKey(S.Int), "stackTrace": S.optionalKey(S.suspend(() => Runtime.StackTraceSchema)), "codeOffset": S.optionalKey(S.Int), "scriptLanguage": S.optionalKey(S.suspend(() => Debugger.ScriptLanguageSchema)), "debugSymbols": S.optionalKey(S.Array(S.suspend(() => Debugger.DebugSymbolsSchema))), "embedderName": S.optionalKey(S.String), "resolvedBreakpoints": S.optionalKey(S.Array(S.suspend(() => Debugger.ResolvedBreakpointSchema))) })),
  };
}
export namespace HeapProfiler {
  export type HeapSnapshotObjectId = string;
  export const HeapSnapshotObjectIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseHeapSnapshotObjectId(value: unknown): HeapSnapshotObjectId { return decodeProtocol<HeapSnapshotObjectId>("HeapProfiler.HeapSnapshotObjectId", HeapSnapshotObjectIdSchema, value); }
  export type SamplingHeapProfileNode = { "callFrame": Runtime.CallFrame; "selfSize": number; "id": number; "children": Array<HeapProfiler.SamplingHeapProfileNode> };
  export const SamplingHeapProfileNodeSchema: S.ConstraintDecoder<unknown> = S.Struct({ "callFrame": S.suspend(() => Runtime.CallFrameSchema), "selfSize": S.Finite, "id": S.Int, "children": S.Array(S.suspend(() => HeapProfiler.SamplingHeapProfileNodeSchema)) });
  export function parseSamplingHeapProfileNode(value: unknown): SamplingHeapProfileNode { return decodeProtocol<SamplingHeapProfileNode>("HeapProfiler.SamplingHeapProfileNode", SamplingHeapProfileNodeSchema, value); }
  export type SamplingHeapProfileSample = { "size": number; "nodeId": number; "ordinal": number };
  export const SamplingHeapProfileSampleSchema: S.ConstraintDecoder<unknown> = S.Struct({ "size": S.Finite, "nodeId": S.Int, "ordinal": S.Finite });
  export function parseSamplingHeapProfileSample(value: unknown): SamplingHeapProfileSample { return decodeProtocol<SamplingHeapProfileSample>("HeapProfiler.SamplingHeapProfileSample", SamplingHeapProfileSampleSchema, value); }
  export type SamplingHeapProfile = { "head": HeapProfiler.SamplingHeapProfileNode; "samples": Array<HeapProfiler.SamplingHeapProfileSample> };
  export const SamplingHeapProfileSchema: S.ConstraintDecoder<unknown> = S.Struct({ "head": S.suspend(() => HeapProfiler.SamplingHeapProfileNodeSchema), "samples": S.Array(S.suspend(() => HeapProfiler.SamplingHeapProfileSampleSchema)) });
  export function parseSamplingHeapProfile(value: unknown): SamplingHeapProfile { return decodeProtocol<SamplingHeapProfile>("HeapProfiler.SamplingHeapProfile", SamplingHeapProfileSchema, value); }
  export type AddInspectedHeapObjectParams = { "heapObjectId": HeapProfiler.HeapSnapshotObjectId };
  export type AddInspectedHeapObjectResult = {  };
  const AddInspectedHeapObjectResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function addInspectedHeapObject(params: AddInspectedHeapObjectParams): CdpCommand<AddInspectedHeapObjectResult> { return cdpCommand<AddInspectedHeapObjectResult>("HeapProfiler.addInspectedHeapObject", params, AddInspectedHeapObjectResultSchema); }
  export type CollectGarbageParams = {  };
  export type CollectGarbageResult = {  };
  const CollectGarbageResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function collectGarbage(params: CollectGarbageParams = {}): CdpCommand<CollectGarbageResult> { return cdpCommand<CollectGarbageResult>("HeapProfiler.collectGarbage", params, CollectGarbageResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("HeapProfiler.disable", params, DisableResultSchema); }
  export type EnableParams = {  };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("HeapProfiler.enable", params, EnableResultSchema); }
  export type GetHeapObjectIdParams = { "objectId": Runtime.RemoteObjectId };
  export type GetHeapObjectIdResult = { "heapSnapshotObjectId": HeapProfiler.HeapSnapshotObjectId };
  const GetHeapObjectIdResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "heapSnapshotObjectId": S.suspend(() => HeapProfiler.HeapSnapshotObjectIdSchema) });
  export function getHeapObjectId(params: GetHeapObjectIdParams): CdpCommand<GetHeapObjectIdResult> { return cdpCommand<GetHeapObjectIdResult>("HeapProfiler.getHeapObjectId", params, GetHeapObjectIdResultSchema); }
  export type GetObjectByHeapObjectIdParams = { "objectId": HeapProfiler.HeapSnapshotObjectId; "objectGroup"?: string };
  export type GetObjectByHeapObjectIdResult = { "result": Runtime.RemoteObject };
  const GetObjectByHeapObjectIdResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "result": S.suspend(() => Runtime.RemoteObjectSchema) });
  export function getObjectByHeapObjectId(params: GetObjectByHeapObjectIdParams): CdpCommand<GetObjectByHeapObjectIdResult> { return cdpCommand<GetObjectByHeapObjectIdResult>("HeapProfiler.getObjectByHeapObjectId", params, GetObjectByHeapObjectIdResultSchema); }
  export type GetSamplingProfileParams = {  };
  export type GetSamplingProfileResult = { "profile": HeapProfiler.SamplingHeapProfile };
  const GetSamplingProfileResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "profile": S.suspend(() => HeapProfiler.SamplingHeapProfileSchema) });
  export function getSamplingProfile(params: GetSamplingProfileParams = {}): CdpCommand<GetSamplingProfileResult> { return cdpCommand<GetSamplingProfileResult>("HeapProfiler.getSamplingProfile", params, GetSamplingProfileResultSchema); }
  export type StartSamplingParams = { "samplingInterval"?: number; "stackDepth"?: number; "includeObjectsCollectedByMajorGC"?: boolean; "includeObjectsCollectedByMinorGC"?: boolean };
  export type StartSamplingResult = {  };
  const StartSamplingResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function startSampling(params: StartSamplingParams = {}): CdpCommand<StartSamplingResult> { return cdpCommand<StartSamplingResult>("HeapProfiler.startSampling", params, StartSamplingResultSchema); }
  export type StartTrackingHeapObjectsParams = { "trackAllocations"?: boolean };
  export type StartTrackingHeapObjectsResult = {  };
  const StartTrackingHeapObjectsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function startTrackingHeapObjects(params: StartTrackingHeapObjectsParams = {}): CdpCommand<StartTrackingHeapObjectsResult> { return cdpCommand<StartTrackingHeapObjectsResult>("HeapProfiler.startTrackingHeapObjects", params, StartTrackingHeapObjectsResultSchema); }
  export type StopSamplingParams = {  };
  export type StopSamplingResult = { "profile": HeapProfiler.SamplingHeapProfile };
  const StopSamplingResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "profile": S.suspend(() => HeapProfiler.SamplingHeapProfileSchema) });
  export function stopSampling(params: StopSamplingParams = {}): CdpCommand<StopSamplingResult> { return cdpCommand<StopSamplingResult>("HeapProfiler.stopSampling", params, StopSamplingResultSchema); }
  export type StopTrackingHeapObjectsParams = { "reportProgress"?: boolean; "treatGlobalObjectsAsRoots"?: boolean; "captureNumericValue"?: boolean; "exposeInternals"?: boolean };
  export type StopTrackingHeapObjectsResult = {  };
  const StopTrackingHeapObjectsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function stopTrackingHeapObjects(params: StopTrackingHeapObjectsParams = {}): CdpCommand<StopTrackingHeapObjectsResult> { return cdpCommand<StopTrackingHeapObjectsResult>("HeapProfiler.stopTrackingHeapObjects", params, StopTrackingHeapObjectsResultSchema); }
  export type TakeHeapSnapshotParams = { "reportProgress"?: boolean; "treatGlobalObjectsAsRoots"?: boolean; "captureNumericValue"?: boolean; "exposeInternals"?: boolean };
  export type TakeHeapSnapshotResult = {  };
  const TakeHeapSnapshotResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function takeHeapSnapshot(params: TakeHeapSnapshotParams = {}): CdpCommand<TakeHeapSnapshotResult> { return cdpCommand<TakeHeapSnapshotResult>("HeapProfiler.takeHeapSnapshot", params, TakeHeapSnapshotResultSchema); }
  export const events = {
    addHeapSnapshotChunk: cdpEvent<{ "chunk": string }>("HeapProfiler.addHeapSnapshotChunk", S.Struct({ "chunk": S.String })),
    heapStatsUpdate: cdpEvent<{ "statsUpdate": Array<number> }>("HeapProfiler.heapStatsUpdate", S.Struct({ "statsUpdate": S.Array(S.Int) })),
    lastSeenObjectId: cdpEvent<{ "lastSeenObjectId": number; "timestamp": number }>("HeapProfiler.lastSeenObjectId", S.Struct({ "lastSeenObjectId": S.Int, "timestamp": S.Finite })),
    reportHeapSnapshotProgress: cdpEvent<{ "done": number; "total": number; "finished"?: boolean }>("HeapProfiler.reportHeapSnapshotProgress", S.Struct({ "done": S.Int, "total": S.Int, "finished": S.optionalKey(S.Boolean) })),
    resetProfiles: cdpEvent<{  }>("HeapProfiler.resetProfiles", S.Struct({  })),
  };
}
export namespace Profiler {
  export type ProfileNode = { "id": number; "callFrame": Runtime.CallFrame; "hitCount"?: number; "children"?: Array<number>; "deoptReason"?: string; "positionTicks"?: Array<Profiler.PositionTickInfo> };
  export const ProfileNodeSchema: S.ConstraintDecoder<unknown> = S.Struct({ "id": S.Int, "callFrame": S.suspend(() => Runtime.CallFrameSchema), "hitCount": S.optionalKey(S.Int), "children": S.optionalKey(S.Array(S.Int)), "deoptReason": S.optionalKey(S.String), "positionTicks": S.optionalKey(S.Array(S.suspend(() => Profiler.PositionTickInfoSchema))) });
  export function parseProfileNode(value: unknown): ProfileNode { return decodeProtocol<ProfileNode>("Profiler.ProfileNode", ProfileNodeSchema, value); }
  export type Profile = { "nodes": Array<Profiler.ProfileNode>; "startTime": number; "endTime": number; "samples"?: Array<number>; "timeDeltas"?: Array<number> };
  export const ProfileSchema: S.ConstraintDecoder<unknown> = S.Struct({ "nodes": S.Array(S.suspend(() => Profiler.ProfileNodeSchema)), "startTime": S.Finite, "endTime": S.Finite, "samples": S.optionalKey(S.Array(S.Int)), "timeDeltas": S.optionalKey(S.Array(S.Int)) });
  export function parseProfile(value: unknown): Profile { return decodeProtocol<Profile>("Profiler.Profile", ProfileSchema, value); }
  export type PositionTickInfo = { "line": number; "ticks": number };
  export const PositionTickInfoSchema: S.ConstraintDecoder<unknown> = S.Struct({ "line": S.Int, "ticks": S.Int });
  export function parsePositionTickInfo(value: unknown): PositionTickInfo { return decodeProtocol<PositionTickInfo>("Profiler.PositionTickInfo", PositionTickInfoSchema, value); }
  export type CoverageRange = { "startOffset": number; "endOffset": number; "count": number };
  export const CoverageRangeSchema: S.ConstraintDecoder<unknown> = S.Struct({ "startOffset": S.Int, "endOffset": S.Int, "count": S.Int });
  export function parseCoverageRange(value: unknown): CoverageRange { return decodeProtocol<CoverageRange>("Profiler.CoverageRange", CoverageRangeSchema, value); }
  export type FunctionCoverage = { "functionName": string; "ranges": Array<Profiler.CoverageRange>; "isBlockCoverage": boolean };
  export const FunctionCoverageSchema: S.ConstraintDecoder<unknown> = S.Struct({ "functionName": S.String, "ranges": S.Array(S.suspend(() => Profiler.CoverageRangeSchema)), "isBlockCoverage": S.Boolean });
  export function parseFunctionCoverage(value: unknown): FunctionCoverage { return decodeProtocol<FunctionCoverage>("Profiler.FunctionCoverage", FunctionCoverageSchema, value); }
  export type ScriptCoverage = { "scriptId": Runtime.ScriptId; "url": string; "functions": Array<Profiler.FunctionCoverage> };
  export const ScriptCoverageSchema: S.ConstraintDecoder<unknown> = S.Struct({ "scriptId": S.suspend(() => Runtime.ScriptIdSchema), "url": S.String, "functions": S.Array(S.suspend(() => Profiler.FunctionCoverageSchema)) });
  export function parseScriptCoverage(value: unknown): ScriptCoverage { return decodeProtocol<ScriptCoverage>("Profiler.ScriptCoverage", ScriptCoverageSchema, value); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("Profiler.disable", params, DisableResultSchema); }
  export type EnableParams = {  };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("Profiler.enable", params, EnableResultSchema); }
  export type GetBestEffortCoverageParams = {  };
  export type GetBestEffortCoverageResult = { "result": Array<Profiler.ScriptCoverage> };
  const GetBestEffortCoverageResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "result": S.Array(S.suspend(() => Profiler.ScriptCoverageSchema)) });
  export function getBestEffortCoverage(params: GetBestEffortCoverageParams = {}): CdpCommand<GetBestEffortCoverageResult> { return cdpCommand<GetBestEffortCoverageResult>("Profiler.getBestEffortCoverage", params, GetBestEffortCoverageResultSchema); }
  export type SetSamplingIntervalParams = { "interval": number };
  export type SetSamplingIntervalResult = {  };
  const SetSamplingIntervalResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setSamplingInterval(params: SetSamplingIntervalParams): CdpCommand<SetSamplingIntervalResult> { return cdpCommand<SetSamplingIntervalResult>("Profiler.setSamplingInterval", params, SetSamplingIntervalResultSchema); }
  export type StartParams = {  };
  export type StartResult = {  };
  const StartResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function start(params: StartParams = {}): CdpCommand<StartResult> { return cdpCommand<StartResult>("Profiler.start", params, StartResultSchema); }
  export type StartPreciseCoverageParams = { "callCount"?: boolean; "detailed"?: boolean; "allowTriggeredUpdates"?: boolean };
  export type StartPreciseCoverageResult = { "timestamp": number };
  const StartPreciseCoverageResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "timestamp": S.Finite });
  export function startPreciseCoverage(params: StartPreciseCoverageParams = {}): CdpCommand<StartPreciseCoverageResult> { return cdpCommand<StartPreciseCoverageResult>("Profiler.startPreciseCoverage", params, StartPreciseCoverageResultSchema); }
  export type StopParams = {  };
  export type StopResult = { "profile": Profiler.Profile };
  const StopResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "profile": S.suspend(() => Profiler.ProfileSchema) });
  export function stop(params: StopParams = {}): CdpCommand<StopResult> { return cdpCommand<StopResult>("Profiler.stop", params, StopResultSchema); }
  export type StopPreciseCoverageParams = {  };
  export type StopPreciseCoverageResult = {  };
  const StopPreciseCoverageResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function stopPreciseCoverage(params: StopPreciseCoverageParams = {}): CdpCommand<StopPreciseCoverageResult> { return cdpCommand<StopPreciseCoverageResult>("Profiler.stopPreciseCoverage", params, StopPreciseCoverageResultSchema); }
  export type TakePreciseCoverageParams = {  };
  export type TakePreciseCoverageResult = { "result": Array<Profiler.ScriptCoverage>; "timestamp": number };
  const TakePreciseCoverageResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "result": S.Array(S.suspend(() => Profiler.ScriptCoverageSchema)), "timestamp": S.Finite });
  export function takePreciseCoverage(params: TakePreciseCoverageParams = {}): CdpCommand<TakePreciseCoverageResult> { return cdpCommand<TakePreciseCoverageResult>("Profiler.takePreciseCoverage", params, TakePreciseCoverageResultSchema); }
  export const events = {
    consoleProfileFinished: cdpEvent<{ "id": string; "location": Debugger.Location; "profile": Profiler.Profile; "title"?: string }>("Profiler.consoleProfileFinished", S.Struct({ "id": S.String, "location": S.suspend(() => Debugger.LocationSchema), "profile": S.suspend(() => Profiler.ProfileSchema), "title": S.optionalKey(S.String) })),
    consoleProfileStarted: cdpEvent<{ "id": string; "location": Debugger.Location; "title"?: string }>("Profiler.consoleProfileStarted", S.Struct({ "id": S.String, "location": S.suspend(() => Debugger.LocationSchema), "title": S.optionalKey(S.String) })),
    preciseCoverageDeltaUpdate: cdpEvent<{ "timestamp": number; "occasion": string; "result": Array<Profiler.ScriptCoverage> }>("Profiler.preciseCoverageDeltaUpdate", S.Struct({ "timestamp": S.Finite, "occasion": S.String, "result": S.Array(S.suspend(() => Profiler.ScriptCoverageSchema)) })),
  };
}
export namespace Runtime {
  export type ScriptId = string;
  export const ScriptIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseScriptId(value: unknown): ScriptId { return decodeProtocol<ScriptId>("Runtime.ScriptId", ScriptIdSchema, value); }
  export type SerializationOptions = { "serialization": "deep" | "json" | "idOnly"; "maxDepth"?: number; "additionalParameters"?: Record<string, JSONValue> };
  export const SerializationOptionsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "serialization": S.Literals(["deep","json","idOnly"]), "maxDepth": S.optionalKey(S.Int), "additionalParameters": S.optionalKey(S.Record(S.String, S.MutableJson)) });
  export function parseSerializationOptions(value: unknown): SerializationOptions { return decodeProtocol<SerializationOptions>("Runtime.SerializationOptions", SerializationOptionsSchema, value); }
  export type DeepSerializedValue = { "type": "undefined" | "null" | "string" | "number" | "boolean" | "bigint" | "regexp" | "date" | "symbol" | "array" | "object" | "function" | "map" | "set" | "weakmap" | "weakset" | "error" | "proxy" | "promise" | "typedarray" | "arraybuffer" | "node" | "window" | "generator"; "value"?: JSONValue; "objectId"?: string; "weakLocalObjectReference"?: number };
  export const DeepSerializedValueSchema: S.ConstraintDecoder<unknown> = S.Struct({ "type": S.Literals(["undefined","null","string","number","boolean","bigint","regexp","date","symbol","array","object","function","map","set","weakmap","weakset","error","proxy","promise","typedarray","arraybuffer","node","window","generator"]), "value": S.optionalKey(S.MutableJson), "objectId": S.optionalKey(S.String), "weakLocalObjectReference": S.optionalKey(S.Int) });
  export function parseDeepSerializedValue(value: unknown): DeepSerializedValue { return decodeProtocol<DeepSerializedValue>("Runtime.DeepSerializedValue", DeepSerializedValueSchema, value); }
  export type RemoteObjectId = string;
  export const RemoteObjectIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseRemoteObjectId(value: unknown): RemoteObjectId { return decodeProtocol<RemoteObjectId>("Runtime.RemoteObjectId", RemoteObjectIdSchema, value); }
  export type UnserializableValue = string;
  export const UnserializableValueSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseUnserializableValue(value: unknown): UnserializableValue { return decodeProtocol<UnserializableValue>("Runtime.UnserializableValue", UnserializableValueSchema, value); }
  export type RemoteObject = { "type": "object" | "function" | "undefined" | "string" | "number" | "boolean" | "symbol" | "bigint"; "subtype"?: "array" | "null" | "node" | "regexp" | "date" | "map" | "set" | "weakmap" | "weakset" | "iterator" | "generator" | "error" | "proxy" | "promise" | "typedarray" | "arraybuffer" | "dataview" | "webassemblymemory" | "wasmvalue" | "trustedtype"; "className"?: string; "value"?: JSONValue; "unserializableValue"?: Runtime.UnserializableValue; "description"?: string; "deepSerializedValue"?: Runtime.DeepSerializedValue; "objectId"?: Runtime.RemoteObjectId; "preview"?: Runtime.ObjectPreview; "customPreview"?: Runtime.CustomPreview };
  export const RemoteObjectSchema: S.ConstraintDecoder<unknown> = S.Struct({ "type": S.Literals(["object","function","undefined","string","number","boolean","symbol","bigint"]), "subtype": S.optionalKey(S.Literals(["array","null","node","regexp","date","map","set","weakmap","weakset","iterator","generator","error","proxy","promise","typedarray","arraybuffer","dataview","webassemblymemory","wasmvalue","trustedtype"])), "className": S.optionalKey(S.String), "value": S.optionalKey(S.MutableJson), "unserializableValue": S.optionalKey(S.suspend(() => Runtime.UnserializableValueSchema)), "description": S.optionalKey(S.String), "deepSerializedValue": S.optionalKey(S.suspend(() => Runtime.DeepSerializedValueSchema)), "objectId": S.optionalKey(S.suspend(() => Runtime.RemoteObjectIdSchema)), "preview": S.optionalKey(S.suspend(() => Runtime.ObjectPreviewSchema)), "customPreview": S.optionalKey(S.suspend(() => Runtime.CustomPreviewSchema)) });
  export function parseRemoteObject(value: unknown): RemoteObject { return decodeProtocol<RemoteObject>("Runtime.RemoteObject", RemoteObjectSchema, value); }
  export type CustomPreview = { "header": string; "bodyGetterId"?: Runtime.RemoteObjectId };
  export const CustomPreviewSchema: S.ConstraintDecoder<unknown> = S.Struct({ "header": S.String, "bodyGetterId": S.optionalKey(S.suspend(() => Runtime.RemoteObjectIdSchema)) });
  export function parseCustomPreview(value: unknown): CustomPreview { return decodeProtocol<CustomPreview>("Runtime.CustomPreview", CustomPreviewSchema, value); }
  export type ObjectPreview = { "type": "object" | "function" | "undefined" | "string" | "number" | "boolean" | "symbol" | "bigint"; "subtype"?: "array" | "null" | "node" | "regexp" | "date" | "map" | "set" | "weakmap" | "weakset" | "iterator" | "generator" | "error" | "proxy" | "promise" | "typedarray" | "arraybuffer" | "dataview" | "webassemblymemory" | "wasmvalue" | "trustedtype"; "description"?: string; "overflow": boolean; "properties": Array<Runtime.PropertyPreview>; "entries"?: Array<Runtime.EntryPreview> };
  export const ObjectPreviewSchema: S.ConstraintDecoder<unknown> = S.Struct({ "type": S.Literals(["object","function","undefined","string","number","boolean","symbol","bigint"]), "subtype": S.optionalKey(S.Literals(["array","null","node","regexp","date","map","set","weakmap","weakset","iterator","generator","error","proxy","promise","typedarray","arraybuffer","dataview","webassemblymemory","wasmvalue","trustedtype"])), "description": S.optionalKey(S.String), "overflow": S.Boolean, "properties": S.Array(S.suspend(() => Runtime.PropertyPreviewSchema)), "entries": S.optionalKey(S.Array(S.suspend(() => Runtime.EntryPreviewSchema))) });
  export function parseObjectPreview(value: unknown): ObjectPreview { return decodeProtocol<ObjectPreview>("Runtime.ObjectPreview", ObjectPreviewSchema, value); }
  export type PropertyPreview = { "name": string; "type": "object" | "function" | "undefined" | "string" | "number" | "boolean" | "symbol" | "accessor" | "bigint"; "value"?: string; "valuePreview"?: Runtime.ObjectPreview; "subtype"?: "array" | "null" | "node" | "regexp" | "date" | "map" | "set" | "weakmap" | "weakset" | "iterator" | "generator" | "error" | "proxy" | "promise" | "typedarray" | "arraybuffer" | "dataview" | "webassemblymemory" | "wasmvalue" | "trustedtype" };
  export const PropertyPreviewSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "type": S.Literals(["object","function","undefined","string","number","boolean","symbol","accessor","bigint"]), "value": S.optionalKey(S.String), "valuePreview": S.optionalKey(S.suspend(() => Runtime.ObjectPreviewSchema)), "subtype": S.optionalKey(S.Literals(["array","null","node","regexp","date","map","set","weakmap","weakset","iterator","generator","error","proxy","promise","typedarray","arraybuffer","dataview","webassemblymemory","wasmvalue","trustedtype"])) });
  export function parsePropertyPreview(value: unknown): PropertyPreview { return decodeProtocol<PropertyPreview>("Runtime.PropertyPreview", PropertyPreviewSchema, value); }
  export type EntryPreview = { "key"?: Runtime.ObjectPreview; "value": Runtime.ObjectPreview };
  export const EntryPreviewSchema: S.ConstraintDecoder<unknown> = S.Struct({ "key": S.optionalKey(S.suspend(() => Runtime.ObjectPreviewSchema)), "value": S.suspend(() => Runtime.ObjectPreviewSchema) });
  export function parseEntryPreview(value: unknown): EntryPreview { return decodeProtocol<EntryPreview>("Runtime.EntryPreview", EntryPreviewSchema, value); }
  export type PropertyDescriptor = { "name": string; "value"?: Runtime.RemoteObject; "writable"?: boolean; "get"?: Runtime.RemoteObject; "set"?: Runtime.RemoteObject; "configurable": boolean; "enumerable": boolean; "wasThrown"?: boolean; "isOwn"?: boolean; "symbol"?: Runtime.RemoteObject };
  export const PropertyDescriptorSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "value": S.optionalKey(S.suspend(() => Runtime.RemoteObjectSchema)), "writable": S.optionalKey(S.Boolean), "get": S.optionalKey(S.suspend(() => Runtime.RemoteObjectSchema)), "set": S.optionalKey(S.suspend(() => Runtime.RemoteObjectSchema)), "configurable": S.Boolean, "enumerable": S.Boolean, "wasThrown": S.optionalKey(S.Boolean), "isOwn": S.optionalKey(S.Boolean), "symbol": S.optionalKey(S.suspend(() => Runtime.RemoteObjectSchema)) });
  export function parsePropertyDescriptor(value: unknown): PropertyDescriptor { return decodeProtocol<PropertyDescriptor>("Runtime.PropertyDescriptor", PropertyDescriptorSchema, value); }
  export type InternalPropertyDescriptor = { "name": string; "value"?: Runtime.RemoteObject };
  export const InternalPropertyDescriptorSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "value": S.optionalKey(S.suspend(() => Runtime.RemoteObjectSchema)) });
  export function parseInternalPropertyDescriptor(value: unknown): InternalPropertyDescriptor { return decodeProtocol<InternalPropertyDescriptor>("Runtime.InternalPropertyDescriptor", InternalPropertyDescriptorSchema, value); }
  export type PrivatePropertyDescriptor = { "name": string; "value"?: Runtime.RemoteObject; "get"?: Runtime.RemoteObject; "set"?: Runtime.RemoteObject };
  export const PrivatePropertyDescriptorSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "value": S.optionalKey(S.suspend(() => Runtime.RemoteObjectSchema)), "get": S.optionalKey(S.suspend(() => Runtime.RemoteObjectSchema)), "set": S.optionalKey(S.suspend(() => Runtime.RemoteObjectSchema)) });
  export function parsePrivatePropertyDescriptor(value: unknown): PrivatePropertyDescriptor { return decodeProtocol<PrivatePropertyDescriptor>("Runtime.PrivatePropertyDescriptor", PrivatePropertyDescriptorSchema, value); }
  export type CallArgument = { "value"?: JSONValue; "unserializableValue"?: Runtime.UnserializableValue; "objectId"?: Runtime.RemoteObjectId };
  export const CallArgumentSchema: S.ConstraintDecoder<unknown> = S.Struct({ "value": S.optionalKey(S.MutableJson), "unserializableValue": S.optionalKey(S.suspend(() => Runtime.UnserializableValueSchema)), "objectId": S.optionalKey(S.suspend(() => Runtime.RemoteObjectIdSchema)) });
  export function parseCallArgument(value: unknown): CallArgument { return decodeProtocol<CallArgument>("Runtime.CallArgument", CallArgumentSchema, value); }
  export type ExecutionContextId = number;
  export const ExecutionContextIdSchema: S.ConstraintDecoder<unknown> = S.Int;
  export function parseExecutionContextId(value: unknown): ExecutionContextId { return decodeProtocol<ExecutionContextId>("Runtime.ExecutionContextId", ExecutionContextIdSchema, value); }
  export type ExecutionContextDescription = { "id": Runtime.ExecutionContextId; "origin": string; "name": string; "uniqueId": string; "auxData"?: Record<string, JSONValue> };
  export const ExecutionContextDescriptionSchema: S.ConstraintDecoder<unknown> = S.Struct({ "id": S.suspend(() => Runtime.ExecutionContextIdSchema), "origin": S.String, "name": S.String, "uniqueId": S.String, "auxData": S.optionalKey(S.Record(S.String, S.MutableJson)) });
  export function parseExecutionContextDescription(value: unknown): ExecutionContextDescription { return decodeProtocol<ExecutionContextDescription>("Runtime.ExecutionContextDescription", ExecutionContextDescriptionSchema, value); }
  export type ExceptionDetails = { "exceptionId": number; "text": string; "lineNumber": number; "columnNumber": number; "scriptId"?: Runtime.ScriptId; "url"?: string; "stackTrace"?: Runtime.StackTrace; "exception"?: Runtime.RemoteObject; "executionContextId"?: Runtime.ExecutionContextId; "exceptionMetaData"?: Record<string, JSONValue> };
  export const ExceptionDetailsSchema: S.ConstraintDecoder<unknown> = S.Struct({ "exceptionId": S.Int, "text": S.String, "lineNumber": S.Int, "columnNumber": S.Int, "scriptId": S.optionalKey(S.suspend(() => Runtime.ScriptIdSchema)), "url": S.optionalKey(S.String), "stackTrace": S.optionalKey(S.suspend(() => Runtime.StackTraceSchema)), "exception": S.optionalKey(S.suspend(() => Runtime.RemoteObjectSchema)), "executionContextId": S.optionalKey(S.suspend(() => Runtime.ExecutionContextIdSchema)), "exceptionMetaData": S.optionalKey(S.Record(S.String, S.MutableJson)) });
  export function parseExceptionDetails(value: unknown): ExceptionDetails { return decodeProtocol<ExceptionDetails>("Runtime.ExceptionDetails", ExceptionDetailsSchema, value); }
  export type Timestamp = number;
  export const TimestampSchema: S.ConstraintDecoder<unknown> = S.Finite;
  export function parseTimestamp(value: unknown): Timestamp { return decodeProtocol<Timestamp>("Runtime.Timestamp", TimestampSchema, value); }
  export type TimeDelta = number;
  export const TimeDeltaSchema: S.ConstraintDecoder<unknown> = S.Finite;
  export function parseTimeDelta(value: unknown): TimeDelta { return decodeProtocol<TimeDelta>("Runtime.TimeDelta", TimeDeltaSchema, value); }
  export type CallFrame = { "functionName": string; "scriptId": Runtime.ScriptId; "url": string; "lineNumber": number; "columnNumber": number };
  export const CallFrameSchema: S.ConstraintDecoder<unknown> = S.Struct({ "functionName": S.String, "scriptId": S.suspend(() => Runtime.ScriptIdSchema), "url": S.String, "lineNumber": S.Int, "columnNumber": S.Int });
  export function parseCallFrame(value: unknown): CallFrame { return decodeProtocol<CallFrame>("Runtime.CallFrame", CallFrameSchema, value); }
  export type StackTrace = { "description"?: string; "callFrames": Array<Runtime.CallFrame>; "parent"?: Runtime.StackTrace; "parentId"?: Runtime.StackTraceId };
  export const StackTraceSchema: S.ConstraintDecoder<unknown> = S.Struct({ "description": S.optionalKey(S.String), "callFrames": S.Array(S.suspend(() => Runtime.CallFrameSchema)), "parent": S.optionalKey(S.suspend(() => Runtime.StackTraceSchema)), "parentId": S.optionalKey(S.suspend(() => Runtime.StackTraceIdSchema)) });
  export function parseStackTrace(value: unknown): StackTrace { return decodeProtocol<StackTrace>("Runtime.StackTrace", StackTraceSchema, value); }
  export type UniqueDebuggerId = string;
  export const UniqueDebuggerIdSchema: S.ConstraintDecoder<unknown> = S.String;
  export function parseUniqueDebuggerId(value: unknown): UniqueDebuggerId { return decodeProtocol<UniqueDebuggerId>("Runtime.UniqueDebuggerId", UniqueDebuggerIdSchema, value); }
  export type StackTraceId = { "id": string; "debuggerId"?: Runtime.UniqueDebuggerId };
  export const StackTraceIdSchema: S.ConstraintDecoder<unknown> = S.Struct({ "id": S.String, "debuggerId": S.optionalKey(S.suspend(() => Runtime.UniqueDebuggerIdSchema)) });
  export function parseStackTraceId(value: unknown): StackTraceId { return decodeProtocol<StackTraceId>("Runtime.StackTraceId", StackTraceIdSchema, value); }
  export type AwaitPromiseParams = { "promiseObjectId": Runtime.RemoteObjectId; "returnByValue"?: boolean; "generatePreview"?: boolean };
  export type AwaitPromiseResult = { "result": Runtime.RemoteObject; "exceptionDetails"?: Runtime.ExceptionDetails };
  const AwaitPromiseResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "result": S.suspend(() => Runtime.RemoteObjectSchema), "exceptionDetails": S.optionalKey(S.suspend(() => Runtime.ExceptionDetailsSchema)) });
  export function awaitPromise(params: AwaitPromiseParams): CdpCommand<AwaitPromiseResult> { return cdpCommand<AwaitPromiseResult>("Runtime.awaitPromise", params, AwaitPromiseResultSchema); }
  export type CallFunctionOnParams = { "functionDeclaration": string; "objectId"?: Runtime.RemoteObjectId; "arguments"?: Array<Runtime.CallArgument>; "silent"?: boolean; "returnByValue"?: boolean; "generatePreview"?: boolean; "userGesture"?: boolean; "awaitPromise"?: boolean; "executionContextId"?: Runtime.ExecutionContextId; "objectGroup"?: string; "throwOnSideEffect"?: boolean; "uniqueContextId"?: string; "serializationOptions"?: Runtime.SerializationOptions };
  export type CallFunctionOnResult = { "result": Runtime.RemoteObject; "exceptionDetails"?: Runtime.ExceptionDetails };
  const CallFunctionOnResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "result": S.suspend(() => Runtime.RemoteObjectSchema), "exceptionDetails": S.optionalKey(S.suspend(() => Runtime.ExceptionDetailsSchema)) });
  export function callFunctionOn(params: CallFunctionOnParams): CdpCommand<CallFunctionOnResult> { return cdpCommand<CallFunctionOnResult>("Runtime.callFunctionOn", params, CallFunctionOnResultSchema); }
  export type CompileScriptParams = { "expression": string; "sourceURL": string; "persistScript": boolean; "executionContextId"?: Runtime.ExecutionContextId };
  export type CompileScriptResult = { "scriptId"?: Runtime.ScriptId; "exceptionDetails"?: Runtime.ExceptionDetails };
  const CompileScriptResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "scriptId": S.optionalKey(S.suspend(() => Runtime.ScriptIdSchema)), "exceptionDetails": S.optionalKey(S.suspend(() => Runtime.ExceptionDetailsSchema)) });
  export function compileScript(params: CompileScriptParams): CdpCommand<CompileScriptResult> { return cdpCommand<CompileScriptResult>("Runtime.compileScript", params, CompileScriptResultSchema); }
  export type DisableParams = {  };
  export type DisableResult = {  };
  const DisableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function disable(params: DisableParams = {}): CdpCommand<DisableResult> { return cdpCommand<DisableResult>("Runtime.disable", params, DisableResultSchema); }
  export type DiscardConsoleEntriesParams = {  };
  export type DiscardConsoleEntriesResult = {  };
  const DiscardConsoleEntriesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function discardConsoleEntries(params: DiscardConsoleEntriesParams = {}): CdpCommand<DiscardConsoleEntriesResult> { return cdpCommand<DiscardConsoleEntriesResult>("Runtime.discardConsoleEntries", params, DiscardConsoleEntriesResultSchema); }
  export type EnableParams = {  };
  export type EnableResult = {  };
  const EnableResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function enable(params: EnableParams = {}): CdpCommand<EnableResult> { return cdpCommand<EnableResult>("Runtime.enable", params, EnableResultSchema); }
  export type EvaluateParams = { "expression": string; "objectGroup"?: string; "includeCommandLineAPI"?: boolean; "silent"?: boolean; "contextId"?: Runtime.ExecutionContextId; "returnByValue"?: boolean; "generatePreview"?: boolean; "userGesture"?: boolean; "awaitPromise"?: boolean; "throwOnSideEffect"?: boolean; "timeout"?: Runtime.TimeDelta; "disableBreaks"?: boolean; "replMode"?: boolean; "allowUnsafeEvalBlockedByCSP"?: boolean; "uniqueContextId"?: string; "serializationOptions"?: Runtime.SerializationOptions };
  export type EvaluateResult = { "result": Runtime.RemoteObject; "exceptionDetails"?: Runtime.ExceptionDetails };
  const EvaluateResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "result": S.suspend(() => Runtime.RemoteObjectSchema), "exceptionDetails": S.optionalKey(S.suspend(() => Runtime.ExceptionDetailsSchema)) });
  export function evaluate(params: EvaluateParams): CdpCommand<EvaluateResult> { return cdpCommand<EvaluateResult>("Runtime.evaluate", params, EvaluateResultSchema); }
  export type GetIsolateIdParams = {  };
  export type GetIsolateIdResult = { "id": string };
  const GetIsolateIdResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "id": S.String });
  export function getIsolateId(params: GetIsolateIdParams = {}): CdpCommand<GetIsolateIdResult> { return cdpCommand<GetIsolateIdResult>("Runtime.getIsolateId", params, GetIsolateIdResultSchema); }
  export type GetHeapUsageParams = {  };
  export type GetHeapUsageResult = { "usedSize": number; "totalSize": number; "embedderHeapUsedSize": number; "backingStorageSize": number };
  const GetHeapUsageResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "usedSize": S.Finite, "totalSize": S.Finite, "embedderHeapUsedSize": S.Finite, "backingStorageSize": S.Finite });
  export function getHeapUsage(params: GetHeapUsageParams = {}): CdpCommand<GetHeapUsageResult> { return cdpCommand<GetHeapUsageResult>("Runtime.getHeapUsage", params, GetHeapUsageResultSchema); }
  export type GetPropertiesParams = { "objectId": Runtime.RemoteObjectId; "ownProperties"?: boolean; "accessorPropertiesOnly"?: boolean; "generatePreview"?: boolean; "nonIndexedPropertiesOnly"?: boolean };
  export type GetPropertiesResult = { "result": Array<Runtime.PropertyDescriptor>; "internalProperties"?: Array<Runtime.InternalPropertyDescriptor>; "privateProperties"?: Array<Runtime.PrivatePropertyDescriptor>; "exceptionDetails"?: Runtime.ExceptionDetails };
  const GetPropertiesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "result": S.Array(S.suspend(() => Runtime.PropertyDescriptorSchema)), "internalProperties": S.optionalKey(S.Array(S.suspend(() => Runtime.InternalPropertyDescriptorSchema))), "privateProperties": S.optionalKey(S.Array(S.suspend(() => Runtime.PrivatePropertyDescriptorSchema))), "exceptionDetails": S.optionalKey(S.suspend(() => Runtime.ExceptionDetailsSchema)) });
  export function getProperties(params: GetPropertiesParams): CdpCommand<GetPropertiesResult> { return cdpCommand<GetPropertiesResult>("Runtime.getProperties", params, GetPropertiesResultSchema); }
  export type GlobalLexicalScopeNamesParams = { "executionContextId"?: Runtime.ExecutionContextId };
  export type GlobalLexicalScopeNamesResult = { "names": Array<string> };
  const GlobalLexicalScopeNamesResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "names": S.Array(S.String) });
  export function globalLexicalScopeNames(params: GlobalLexicalScopeNamesParams = {}): CdpCommand<GlobalLexicalScopeNamesResult> { return cdpCommand<GlobalLexicalScopeNamesResult>("Runtime.globalLexicalScopeNames", params, GlobalLexicalScopeNamesResultSchema); }
  export type QueryObjectsParams = { "prototypeObjectId": Runtime.RemoteObjectId; "objectGroup"?: string };
  export type QueryObjectsResult = { "objects": Runtime.RemoteObject };
  const QueryObjectsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "objects": S.suspend(() => Runtime.RemoteObjectSchema) });
  export function queryObjects(params: QueryObjectsParams): CdpCommand<QueryObjectsResult> { return cdpCommand<QueryObjectsResult>("Runtime.queryObjects", params, QueryObjectsResultSchema); }
  export type ReleaseObjectParams = { "objectId": Runtime.RemoteObjectId };
  export type ReleaseObjectResult = {  };
  const ReleaseObjectResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function releaseObject(params: ReleaseObjectParams): CdpCommand<ReleaseObjectResult> { return cdpCommand<ReleaseObjectResult>("Runtime.releaseObject", params, ReleaseObjectResultSchema); }
  export type ReleaseObjectGroupParams = { "objectGroup": string };
  export type ReleaseObjectGroupResult = {  };
  const ReleaseObjectGroupResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function releaseObjectGroup(params: ReleaseObjectGroupParams): CdpCommand<ReleaseObjectGroupResult> { return cdpCommand<ReleaseObjectGroupResult>("Runtime.releaseObjectGroup", params, ReleaseObjectGroupResultSchema); }
  export type RunIfWaitingForDebuggerParams = {  };
  export type RunIfWaitingForDebuggerResult = {  };
  const RunIfWaitingForDebuggerResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function runIfWaitingForDebugger(params: RunIfWaitingForDebuggerParams = {}): CdpCommand<RunIfWaitingForDebuggerResult> { return cdpCommand<RunIfWaitingForDebuggerResult>("Runtime.runIfWaitingForDebugger", params, RunIfWaitingForDebuggerResultSchema); }
  export type RunScriptParams = { "scriptId": Runtime.ScriptId; "executionContextId"?: Runtime.ExecutionContextId; "objectGroup"?: string; "silent"?: boolean; "includeCommandLineAPI"?: boolean; "returnByValue"?: boolean; "generatePreview"?: boolean; "awaitPromise"?: boolean };
  export type RunScriptResult = { "result": Runtime.RemoteObject; "exceptionDetails"?: Runtime.ExceptionDetails };
  const RunScriptResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "result": S.suspend(() => Runtime.RemoteObjectSchema), "exceptionDetails": S.optionalKey(S.suspend(() => Runtime.ExceptionDetailsSchema)) });
  export function runScript(params: RunScriptParams): CdpCommand<RunScriptResult> { return cdpCommand<RunScriptResult>("Runtime.runScript", params, RunScriptResultSchema); }
  export type SetAsyncCallStackDepthParams = { "maxDepth": number };
  export type SetAsyncCallStackDepthResult = {  };
  const SetAsyncCallStackDepthResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setAsyncCallStackDepth(params: SetAsyncCallStackDepthParams): CdpCommand<SetAsyncCallStackDepthResult> { return cdpCommand<SetAsyncCallStackDepthResult>("Runtime.setAsyncCallStackDepth", params, SetAsyncCallStackDepthResultSchema); }
  export type SetCustomObjectFormatterEnabledParams = { "enabled": boolean };
  export type SetCustomObjectFormatterEnabledResult = {  };
  const SetCustomObjectFormatterEnabledResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setCustomObjectFormatterEnabled(params: SetCustomObjectFormatterEnabledParams): CdpCommand<SetCustomObjectFormatterEnabledResult> { return cdpCommand<SetCustomObjectFormatterEnabledResult>("Runtime.setCustomObjectFormatterEnabled", params, SetCustomObjectFormatterEnabledResultSchema); }
  export type SetMaxCallStackSizeToCaptureParams = { "size": number };
  export type SetMaxCallStackSizeToCaptureResult = {  };
  const SetMaxCallStackSizeToCaptureResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function setMaxCallStackSizeToCapture(params: SetMaxCallStackSizeToCaptureParams): CdpCommand<SetMaxCallStackSizeToCaptureResult> { return cdpCommand<SetMaxCallStackSizeToCaptureResult>("Runtime.setMaxCallStackSizeToCapture", params, SetMaxCallStackSizeToCaptureResultSchema); }
  export type TerminateExecutionParams = {  };
  export type TerminateExecutionResult = {  };
  const TerminateExecutionResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function terminateExecution(params: TerminateExecutionParams = {}): CdpCommand<TerminateExecutionResult> { return cdpCommand<TerminateExecutionResult>("Runtime.terminateExecution", params, TerminateExecutionResultSchema); }
  export type AddBindingParams = { "name": string; "executionContextId"?: Runtime.ExecutionContextId; "executionContextName"?: string };
  export type AddBindingResult = {  };
  const AddBindingResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function addBinding(params: AddBindingParams): CdpCommand<AddBindingResult> { return cdpCommand<AddBindingResult>("Runtime.addBinding", params, AddBindingResultSchema); }
  export type RemoveBindingParams = { "name": string };
  export type RemoveBindingResult = {  };
  const RemoveBindingResultSchema: S.ConstraintDecoder<unknown> = S.Struct({  });
  export function removeBinding(params: RemoveBindingParams): CdpCommand<RemoveBindingResult> { return cdpCommand<RemoveBindingResult>("Runtime.removeBinding", params, RemoveBindingResultSchema); }
  export type GetExceptionDetailsParams = { "errorObjectId": Runtime.RemoteObjectId };
  export type GetExceptionDetailsResult = { "exceptionDetails"?: Runtime.ExceptionDetails };
  const GetExceptionDetailsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "exceptionDetails": S.optionalKey(S.suspend(() => Runtime.ExceptionDetailsSchema)) });
  export function getExceptionDetails(params: GetExceptionDetailsParams): CdpCommand<GetExceptionDetailsResult> { return cdpCommand<GetExceptionDetailsResult>("Runtime.getExceptionDetails", params, GetExceptionDetailsResultSchema); }
  export const events = {
    bindingCalled: cdpEvent<{ "name": string; "payload": string; "executionContextId": Runtime.ExecutionContextId }>("Runtime.bindingCalled", S.Struct({ "name": S.String, "payload": S.String, "executionContextId": S.suspend(() => Runtime.ExecutionContextIdSchema) })),
    consoleAPICalled: cdpEvent<{ "type": "log" | "debug" | "info" | "error" | "warning" | "dir" | "dirxml" | "table" | "trace" | "clear" | "startGroup" | "startGroupCollapsed" | "endGroup" | "assert" | "profile" | "profileEnd" | "count" | "timeEnd"; "args": Array<Runtime.RemoteObject>; "executionContextId": Runtime.ExecutionContextId; "timestamp": Runtime.Timestamp; "stackTrace"?: Runtime.StackTrace; "context"?: string }>("Runtime.consoleAPICalled", S.Struct({ "type": S.Literals(["log","debug","info","error","warning","dir","dirxml","table","trace","clear","startGroup","startGroupCollapsed","endGroup","assert","profile","profileEnd","count","timeEnd"]), "args": S.Array(S.suspend(() => Runtime.RemoteObjectSchema)), "executionContextId": S.suspend(() => Runtime.ExecutionContextIdSchema), "timestamp": S.suspend(() => Runtime.TimestampSchema), "stackTrace": S.optionalKey(S.suspend(() => Runtime.StackTraceSchema)), "context": S.optionalKey(S.String) })),
    exceptionRevoked: cdpEvent<{ "reason": string; "exceptionId": number }>("Runtime.exceptionRevoked", S.Struct({ "reason": S.String, "exceptionId": S.Int })),
    exceptionThrown: cdpEvent<{ "timestamp": Runtime.Timestamp; "exceptionDetails": Runtime.ExceptionDetails }>("Runtime.exceptionThrown", S.Struct({ "timestamp": S.suspend(() => Runtime.TimestampSchema), "exceptionDetails": S.suspend(() => Runtime.ExceptionDetailsSchema) })),
    executionContextCreated: cdpEvent<{ "context": Runtime.ExecutionContextDescription }>("Runtime.executionContextCreated", S.Struct({ "context": S.suspend(() => Runtime.ExecutionContextDescriptionSchema) })),
    executionContextDestroyed: cdpEvent<{ "executionContextId": Runtime.ExecutionContextId; "executionContextUniqueId": string }>("Runtime.executionContextDestroyed", S.Struct({ "executionContextId": S.suspend(() => Runtime.ExecutionContextIdSchema), "executionContextUniqueId": S.String })),
    executionContextsCleared: cdpEvent<{  }>("Runtime.executionContextsCleared", S.Struct({  })),
    inspectRequested: cdpEvent<{ "object": Runtime.RemoteObject; "hints": Record<string, JSONValue>; "executionContextId"?: Runtime.ExecutionContextId }>("Runtime.inspectRequested", S.Struct({ "object": S.suspend(() => Runtime.RemoteObjectSchema), "hints": S.Record(S.String, S.MutableJson), "executionContextId": S.optionalKey(S.suspend(() => Runtime.ExecutionContextIdSchema)) })),
  };
}
export namespace Schema {
  export type Domain = { "name": string; "version": string };
  export const DomainSchema: S.ConstraintDecoder<unknown> = S.Struct({ "name": S.String, "version": S.String });
  export function parseDomain(value: unknown): Domain { return decodeProtocol<Domain>("Schema.Domain", DomainSchema, value); }
  export type GetDomainsParams = {  };
  export type GetDomainsResult = { "domains": Array<Schema.Domain> };
  const GetDomainsResultSchema: S.ConstraintDecoder<unknown> = S.Struct({ "domains": S.Array(S.suspend(() => Schema.DomainSchema)) });
  export function getDomains(params: GetDomainsParams = {}): CdpCommand<GetDomainsResult> { return cdpCommand<GetDomainsResult>("Schema.getDomains", params, GetDomainsResultSchema); }
  export const events = {
  };
}
