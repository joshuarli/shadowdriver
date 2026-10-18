import type { CdpStats, ReadinessSnapshot } from "./types.ts";

const max_trace_events = 1000;

export interface TraceEvent {
  readonly tsMs: number;
  readonly method: string;
  readonly sessionId?: string;
  readonly [field: string]: unknown;
}

export class RenderTrace {
  readonly #started = performance.now();
  readonly #events: TraceEvent[] = [];
  #phase = "";
  #targetId = "";
  #sessionId = "";
  #lastFrameUrl = "";
  #loadEvents = 0;
  #rootDocumentSeen = false;
  #timedOut = false;

  phase(value: string): void {
    this.#phase = value;
    this.record(value);
  }

  record(method: string, sessionId?: string, fields: Readonly<Record<string, unknown>> = {}): void {
    if (this.#events.length >= max_trace_events) return;
    this.#events.push({ tsMs: Math.floor(performance.now() - this.#started), method, ...(sessionId === undefined ? {} : { sessionId }), ...fields });
  }

  bindTarget(targetId: string, sessionId: string): void {
    this.#targetId = targetId;
    this.#sessionId = sessionId;
  }

  loadEvent(sessionId: string): void {
    this.#loadEvents++;
    this.record("Page.loadEventFired", sessionId);
  }

  frameNavigation(sessionId: string, url: string): void {
    this.#lastFrameUrl = url;
    this.record("Page.frameNavigated", sessionId, { url });
  }

  retry(attempt: number, backend: string, message: string): void {
    this.record("transient_document_retry", undefined, {
      attempt,
      error: `${backend} connection dead: ${message}`,
    });
  }

  documentSeen(): void {
    this.#rootDocumentSeen = true;
  }

  timeout(): void {
    this.#timedOut = true;
    this.record("render_timeout");
  }

  readiness(snapshot: ReadinessSnapshot): void {
    this.record("readiness_snapshot", undefined, {
      termination: snapshot.termination,
      terminationReason: snapshot.termination_reason,
      domMutations: snapshot.dom_mutations,
      lastMutationMs: snapshot.last_mutation_ms,
      pendingTimers: snapshot.pending_timers,
      pendingNetwork: snapshot.pending_network,
      activeRequests: snapshot.cdp_active_requests,
      networkCompleted: snapshot.network_completed_requests,
      networkFailed: snapshot.network_failed_requests,
      stableFrames: snapshot.stable_frames,
      layoutShifts: snapshot.layout_shifts,
      visualStable: snapshot.visual_stable,
      visualLayoutStable: snapshot.visual_layout_stable,
      visualWidth: snapshot.visual_width,
      visualHeight: snapshot.visual_height,
    });
  }

  toJSON(url: string, error: string, cdp: CdpStats, renderPolicyHash: string): Record<string, unknown> {
    return {
      backend: "chromium",
      url,
      error,
      elapsedMs: Math.floor(performance.now() - this.#started),
      events: [...this.#events],
      context: {
        phase: this.#phase,
        targetId: this.#targetId,
        sessionId: this.#sessionId,
        lastFrameUrl: this.#lastFrameUrl,
        loadEvents: this.#loadEvents,
        rootDocumentSeen: this.#rootDocumentSeen,
        timedOut: this.#timedOut,
        cdp,
        renderPolicyHash,
      },
    };
  }
}
