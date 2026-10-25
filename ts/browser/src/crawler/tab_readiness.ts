((): {
  documentReady: boolean;
  lastMutation: number;
  pendingAnimationFrames: number;
  pendingNetwork: number;
  pendingTimers: number;
  pendingXhr: number;
} => {
  const snapshot = window.__grabReadinessSnapshot ? window.__grabReadinessSnapshot() : undefined;
  return {
    documentReady: document.readyState === "complete",
    lastMutation: snapshot?.lastMutation ?? 0,
    pendingAnimationFrames: snapshot?.pendingAnimationFrames ?? 0,
    pendingNetwork: snapshot?.pendingNetwork ?? 0,
    pendingTimers: snapshot?.pendingTimers ?? 0,
    pendingXhr: snapshot?.pendingXhr ?? 0,
  };
})();
