JSON.stringify({
    html: document.documentElement.outerHTML,
    url: location.href,
    title: document.title,
    canvases: window._grabCanvases || [],
    readiness: window.__grabReadinessSnapshot ? window.__grabReadinessSnapshot() : {}
})
