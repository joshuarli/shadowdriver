interface ShadowdriverElementClassifications {
  content: number;
  controls: number;
  decorative: number;
  loading: number;
  overlays: number;
}

interface ShadowdriverHiddenContentBound {
  height: number;
  selector: string;
  width: number;
  x: number;
  y: number;
}

interface ShadowdriverStylesheetDetail {
  disabled: boolean;
  media: string;
  order: number;
  readable: boolean;
  ruleCount: number;
  url: string;
}

interface ShadowdriverClosedShadowRootEntry {
  host: Element;
  root: ShadowRoot;
}

interface ShadowdriverTemporaryProperty {
  name: string;
  priority: string;
  value: string;
}

interface ShadowdriverTemporaryAttribute {
  name: string;
  value: string | null;
}

interface ShadowdriverTemporaryMutationRecord {
  attributes: ShadowdriverTemporaryAttribute[];
  element: Element;
  properties: ShadowdriverTemporaryProperty[];
}

interface ShadowdriverReadinessState {
  activityDeadlineMs: number;
  activityQuietPolls: number;
  cdpActiveRequests?: number;
  cdpOpenStreams?: number;
  cdpRequestTypes?: string[];
  cdpSeenRequests?: number;
  componentFinalizations?: number;
  customElements: Set<string>;
  detachedTargetCount?: number;
  documentAdoptedSerialized?: boolean;
  domMutations: number;
  elementClassifications: ShadowdriverElementClassifications;
  eventSources: Set<EventSource>;
  extensionTargetCount?: number;
  fonts: Set<object>;
  frameTargetCount?: number;
  frames: Set<number>;
  hiddenContent?: number;
  hiddenContentBounds: ShadowdriverHiddenContentBound[];
  hiddenContentSamples: string[];
  idleCallbacks: Set<number>;
  images: Set<object>;
  intervals: Set<number>;
  lastMutation: number;
  lastSettledDomMutations?: number;
  layoutShifts: number;
  lazyObservers: number;
  lazyStrategies: string[];
  microtasks: number;
  navigationCount?: number;
  network: Set<object>;
  networkCanceledRequests?: number;
  networkCompletedRequests?: number;
  networkFailedRequests?: number;
  networkRedirects?: number;
  pendingVideos?: number;
  policyChanges: string[];
  serviceWorkerTargetCount?: number;
  stableFrames: number;
  stylesheetCount?: number;
  stylesheetDetails: ShadowdriverStylesheetDetail[];
  stylesheetOrder: string[];
  stylesheetUrls: Set<string>;
  targetCount?: number;
  termination?: string;
  terminationReason?: string;
  timers: Set<number>;
  unreadableStylesheets?: number;
  webSockets: Set<WebSocket>;
  workerTargetCount?: number;
  xhr: Set<object>;
}

interface ShadowdriverReadinessSnapshot {
  activityDeadlineMs: number;
  activityQuietPolls: number;
  cdpActiveRequests: number;
  cdpOpenStreams: number;
  cdpRequestTypes: string[];
  cdpSeenRequests: number;
  componentFinalizations: number;
  contentElements: number;
  controlElements: number;
  decorativeElements: number;
  detachedTargetCount: number;
  domMutations: number;
  extensionTargetCount: number;
  frameTargetCount: number;
  hiddenContent: number;
  hiddenContentBounds: ShadowdriverHiddenContentBound[];
  hiddenContentSamples: string[];
  lastMutation: number;
  layoutShifts: number;
  lazyStrategies: string[];
  loadingElements: number;
  navigationCount: number;
  networkCanceledRequests: number;
  networkCompletedRequests: number;
  networkFailedRequests: number;
  networkRedirects: number;
  outstandingLazyObservers: number;
  overlayElements: number;
  pendingAnimationFrames: number;
  pendingCustomElements: number;
  pendingEventSources: number;
  pendingFonts: number;
  pendingIdleCallbacks: number;
  pendingImages: number;
  pendingIntervals: number;
  pendingMicrotasks: number;
  pendingNetwork: number;
  pendingTimers: number;
  pendingVideos: number;
  pendingWebSockets: number;
  pendingXhr: number;
  policyChanges: string[];
  serviceWorkerTargetCount: number;
  stableFrames: number;
  stylesheetCount: number;
  stylesheetDetails: ShadowdriverStylesheetDetail[];
  stylesheetOrder: string[];
  targetCount: number;
  termination: string;
  terminationReason: string;
  unreadableStylesheets: number;
  workerTargetCount: number;
}

interface ShadowdriverChromeDom {
  openOrClosedShadowRoot?: (host: Element) => ShadowRoot | null;
}

interface ShadowdriverChromePlatformInfo {
  arch: string;
  nacl_arch: string;
  os: string;
}

interface ShadowdriverChromeRuntime {
  PlatformArch?: unknown;
  PlatformNaclArch?: unknown;
  PlatformOs?: unknown;
  getPlatformInfo?: (callback: (info: ShadowdriverChromePlatformInfo) => void) => void;
}

interface ShadowdriverChrome {
  dom?: ShadowdriverChromeDom;
  runtime?: ShadowdriverChromeRuntime;
}

interface ShadowdriverNetworkInformation extends EventTarget {
  readonly downlink: number;
  readonly effectiveType: string;
  readonly rtt: number;
  readonly saveData: boolean;
  readonly type: string;
}

interface Navigator {
  readonly connection?: ShadowdriverNetworkInformation;
  readonly deviceMemory?: number;
}

interface Window {
  chrome?: ShadowdriverChrome;
  __grabClosedShadowRoots?: ShadowdriverClosedShadowRootEntry[];
  __grabDocumentStart?: boolean;
  __grabForceObservers?: () => void;
  __grabOriginalAttachShadow?: typeof Element.prototype.attachShadow;
  __grabReadinessSnapshot?: () => ShadowdriverReadinessSnapshot;
  __grabReadinessState?: ShadowdriverReadinessState;
  __grabTemporaryMutations?: ShadowdriverTemporaryMutationRecord[];
  _grabBlockStorage?: boolean;
  _grabCanvases?: string[];
  _grabCSSSheet?: boolean;
  _grabFonts?: boolean;
  _grabGBCR?: boolean;
  _grabImage?: boolean;
  _grabIO?: boolean;
  _grabSheetText?: WeakMap<CSSStyleSheet, string>;
  _grabWorklet?: boolean;
  __NEXT_DATA__?: unknown;
}

declare const chrome: ShadowdriverChrome | undefined;
