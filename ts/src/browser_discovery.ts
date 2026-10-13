import { BackendError } from "./types.ts";

export async function resolveEndpointWithRetry(controlUrl: string, timeoutMs: number): Promise<string> {
  if (controlUrl.startsWith("ws://") || controlUrl.startsWith("wss://")) return controlUrl;
  const deadline = Date.now() + timeoutMs;
  let lastError: unknown;
  while (Date.now() < deadline) {
    try {
      const signal = AbortSignal.timeout(Math.max(1, deadline - Date.now()));
      const response = await fetch(`${controlUrl.replace(/\/$/, "")}/json/version`, { signal });
      if (response.ok) {
        const payload: unknown = await response.json();
        if (typeof payload === "object" && payload !== null) {
          const endpoint = (payload as Record<string, unknown>).webSocketDebuggerUrl;
          if (typeof endpoint === "string") return endpoint;
        }
        throw new BackendError("DevTools endpoint did not return a WebSocket URL");
      }
      lastError = new BackendError(`DevTools endpoint returned HTTP ${response.status}`);
    } catch (error) {
      lastError = error;
    }
    await new Promise((resolve) => setTimeout(resolve, Math.min(100, Math.max(0, deadline - Date.now()))));
  }
  throw new BackendError(`Chromium did not become ready: ${String(lastError ?? "timed out")}`, { cause: lastError });
}
