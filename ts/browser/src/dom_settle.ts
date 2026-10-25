const __shadowdriverDomSettle = (stabilityMs: number, maxMs: number): Promise<void> =>
  new Promise<void>((resolve) => {
    let settleTimer = 0;
    let maxTimer = 0;
    function done(): void {
      if (settleTimer !== 0) {
        window.clearTimeout(settleTimer);
        settleTimer = 0;
      }
      if (maxTimer !== 0) {
        window.clearTimeout(maxTimer);
        maxTimer = 0;
      }
      observer.disconnect();
      resolve();
    }
    function scheduleSettle(): void {
      if (settleTimer !== 0) {
        window.clearTimeout(settleTimer);
      }
      settleTimer = window.setTimeout(done, stabilityMs);
    }
    const observer = new MutationObserver(scheduleSettle);
    observer.observe(document.documentElement, {
      attributes: true,
      childList: true,
      subtree: true,
    });
    scheduleSettle();
    maxTimer = window.setTimeout(done, maxMs);
  });
