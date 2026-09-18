(async function() {
    const res = await fetch(__SHADOWDRIVER_FETCH_URL__, {
        cache: "force-cache",
        credentials: "omit",
        mode: "cors"
    });
    if (!res.ok) throw new Error("HTTP " + res.status);
    const buf = await res.arrayBuffer();
    const bytes = new Uint8Array(buf);
    let binary = "";
    const chunk = 0x8000;
    for (let i = 0; i < bytes.length; i += chunk) {
        binary += String.fromCharCode.apply(null, bytes.subarray(i, i + chunk));
    }
    return btoa(binary);
})()
