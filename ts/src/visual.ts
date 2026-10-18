import type { Tab } from "./browser.ts";
import { Page } from "./protocol.generated.ts";
import { delay } from "./cdp.ts";
import type { ReadinessSnapshot, RenderPolicy } from "./types.ts";
import { VisualStabilityMode } from "./types.ts";

type VisualSnapshot = Pick<ReadinessSnapshot, "visual_capture_count" | "visual_stable" | "visual_width" | "visual_height" | "visual_hashes" | "visual_layout_stable" | "visual_layout_width" | "visual_layout_height">;

/** Compare encoded screenshots and device-pixel layout bounds as independent evidence. */
export async function captureVisual(tab: Tab, policy: RenderPolicy, signal: AbortSignal, onScreenshot?: (index: number, image: Uint8Array) => void | Promise<void>): Promise<VisualSnapshot> {
  const empty: VisualSnapshot = { visual_capture_count: 0, visual_stable: policy.visual_stability === VisualStabilityMode.LAYOUT_ONLY, visual_width: 0, visual_height: 0, visual_hashes: [], visual_layout_stable: false, visual_layout_width: 0, visual_layout_height: 0 };
  if (policy.visual_stability !== VisualStabilityMode.STRICT_SCREENSHOT) return empty;
  const first = await screenshot(tab);
  const firstLayout = await layout(tab);
  await delay(50, signal);
  const second = await screenshot(tab);
  const secondLayout = await layout(tab);
  const images = [first, second].filter((image): image is Uint8Array => image !== undefined);
  for (const [index, image] of images.entries()) await onScreenshot?.(index, image);
  const sizes = images.map(dimensions);
  const width = Math.max(0, ...sizes.map((size) => size[0]));
  const height = Math.max(0, ...sizes.map((size) => size[1]));
  let difference = Infinity;
  if (first !== undefined && second !== undefined) {
    difference = Math.abs(first.length - second.length);
    for (let index = 0; index < Math.min(first.length, second.length); index++) if (first[index] !== second[index]) difference++;
  }
  const layoutStable = firstLayout !== undefined && secondLayout !== undefined && firstLayout[0] === secondLayout[0] && firstLayout[1] === secondLayout[1];
  return {
    visual_capture_count: images.length, visual_stable: images.length === 2 && difference <= policy.visual_stability_tolerance_bytes && width > 0 && height > 0 && layoutStable,
    visual_width: width, visual_height: height, visual_hashes: images.map(fnv), visual_layout_stable: layoutStable,
    visual_layout_width: firstLayout?.[0] ?? 0, visual_layout_height: firstLayout?.[1] ?? 0,
  };
}

async function screenshot(tab: Tab): Promise<Uint8Array | undefined> {
  try {
    const response = await tab.send(Page.captureScreenshot({ format: "png", captureBeyondViewport: true, fromSurface: true }));
    return Uint8Array.from(atob(response.data), (character) => character.charCodeAt(0));
  } catch { return undefined; }
}

async function layout(tab: Tab): Promise<readonly [number, number] | undefined> {
  try {
    const { contentSize } = await tab.send(Page.getLayoutMetrics());
    return [contentSize.width, contentSize.height];
  } catch { return undefined; }
}

function dimensions(bytes: Uint8Array): readonly [number, number] {
  if (bytes.length < 24 || ![137, 80, 78, 71, 13, 10, 26, 10].every((byte, index) => bytes[index] === byte) || String.fromCharCode(...bytes.subarray(12, 16)) !== "IHDR") return [0, 0];
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  return [view.getUint32(16), view.getUint32(20)];
}

function fnv(bytes: Uint8Array): string {
  let hash = 0xcbf29ce484222325n;
  for (const byte of bytes) hash = BigInt.asUintN(64, (hash ^ BigInt(byte)) * 0x100000001b3n);
  return hash.toString(16).padStart(16, "0");
}
