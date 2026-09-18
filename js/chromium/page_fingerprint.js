(() => {
    const raw = document.body ? document.body.innerText : '';
    const text = raw.replace(/\s+/g, ' ').trim();
    const limit = __SHADOWDRIVER_FINGERPRINT_LIMIT__;
    return JSON.stringify({
        text: text.slice(0, limit),
        textTruncated: text.length > limit,
        elementCount: document.getElementsByTagName('*').length,
        linkCount: document.links.length,
        imageCount: document.images.length,
        loadedImageCount: Array.from(document.images).filter(
            (image) => image.complete && image.naturalWidth > 0
        ).length,
        stylesheetCount: document.styleSheets.length,
        controlCount: document.querySelectorAll('input,select,textarea,button').length,
        documentWidth: Math.max(
            document.documentElement.scrollWidth,
            document.body ? document.body.scrollWidth : 0
        ),
        documentHeight: Math.max(
            document.documentElement.scrollHeight,
            document.body ? document.body.scrollHeight : 0
        ),
        viewportWidth: window.innerWidth,
        viewportHeight: window.innerHeight
    });
})()
