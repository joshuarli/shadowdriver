export type Platform = "substack" | "shopify";

export interface PlatformDetection {
  readonly platform: Platform;
  readonly detector_id: string;
  readonly evidence: string;
}

export function detect_platform(html: string): PlatformDetection | null {
  if (html.includes("data-substack-shell=") && html.includes("substack-shell-ready")) {
    return {
      platform: "substack",
      detector_id: "substack.rendered-shell-markers",
      evidence: "data-substack-shell + substack-shell-ready",
    };
  }
  if (html.includes("data-shopify-shell=") && html.includes("/shop/theme.css")) {
    return {
      platform: "shopify",
      detector_id: "shopify.rendered-shell-markers",
      evidence: "data-shopify-shell + /shop/theme.css",
    };
  }
  return null;
}
