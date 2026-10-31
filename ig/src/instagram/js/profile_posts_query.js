async function (docId, variables) {
  const token = (name) => {
    try {
      const value = require(name);
      return value && typeof value === "object" ? value.token || null : null;
    } catch {
      return null;
    }
  };
  const dtsg = token("DTSGInitData");
  const lsd = token("LSD");
  const csrf = (document.cookie.match(/(?:^|; )csrftoken=([^;]*)/) || [])[1] || null;
  if (!dtsg || !lsd || !csrf) {
    return { status: 0, error: "Instagram page tokens are unavailable" };
  }
  const body = new URLSearchParams({
    doc_id: docId,
    variables: JSON.stringify(variables),
    fb_api_caller_class: "RelayModern",
    fb_api_req_friendly_name: "PolarisProfilePostsQuery",
    server_timestamps: "true",
    fb_dtsg: dtsg,
    lsd,
  });
  try {
    const response = await fetch("/api/graphql", {
      method: "POST",
      credentials: "include",
      headers: {
        "Content-Type": "application/x-www-form-urlencoded",
        "X-CSRFToken": csrf,
        "X-FB-Friendly-Name": "PolarisProfilePostsQuery",
        "X-FB-LSD": lsd,
        "X-IG-App-ID": "936619743392459",
        "X-ASBD-ID": "359341",
      },
      body,
    });
    const text = await response.text();
    if (!response.ok) {
      return {
        status: response.status,
        error: text.slice(0, 500),
        retryAfter: response.headers.get("retry-after"),
      };
    }
    const payload = JSON.parse(text);
    return {
      status: response.status,
      data: payload.data || null,
      errors: payload.errors || [],
      errorSummary: payload.errorSummary || null,
    };
  } catch (error) {
    return { status: 0, error: String(error) };
  }
}
