"use strict";
const __shadowdriverFetchBytes = async (url) => {
    const response = await fetch(url, {
        cache: "force-cache",
        credentials: "omit",
        mode: "cors",
    });
    if (!response.ok) {
        throw new Error(`HTTP ${response.status}`);
    }
    const buffer = await response.arrayBuffer();
    const bytes = new Uint8Array(buffer);
    let binary = "";
    const chunkSize = 32_768;
    for (let index = 0; index < bytes.length; index += chunkSize) {
        const chunk = [...bytes.subarray(index, index + chunkSize)];
        // oxlint-disable-next-line unicorn/prefer-code-point -- binary bytes 0-255, not Unicode code points
        binary += String.fromCharCode(...chunk);
    }
    return btoa(binary);
};
