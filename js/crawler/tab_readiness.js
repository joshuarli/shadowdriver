(() => {
    const state = window.__grabReadinessSnapshot ? window.__grabReadinessSnapshot() : {};
    return {
        documentReady: document.readyState === "complete",
        pendingTimers: state.pendingTimers || 0,
        pendingAnimationFrames: state.pendingAnimationFrames || 0,
        pendingNetwork: state.pendingNetwork || 0,
        pendingXhr: state.pendingXhr || 0,
        lastMutation: state.lastMutation || 0
    };
})()
