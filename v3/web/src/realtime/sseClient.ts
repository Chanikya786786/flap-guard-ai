export interface WardStreamEvent {
  event_type: string;
  patient_id: string;
  summary: string;
  audit_seq: number;
}

export type StreamStatus = "connecting" | "live" | "offline";

export function subscribeWardStream(
  url: string,
  onEvent: (event: WardStreamEvent) => void,
  onStatus: (status: StreamStatus) => void,
  onResync?: (skipped: number) => void,
): () => void {
  if (typeof globalThis.EventSource === "undefined") {
    onStatus("offline");
    return () => {};
  }

  onStatus("connecting");
  const source = new globalThis.EventSource(url);

  const handleNamed = (ev: MessageEvent) => {
    try {
      const parsed = JSON.parse(String(ev.data)) as WardStreamEvent;
      onEvent(parsed);
    } catch {
      // Ignore malformed frames
    }
  };

  source.onopen = () => onStatus("live");
  source.onerror = () => onStatus("offline");

  source.addEventListener("assessment_evaluated", handleNamed);
  source.addEventListener("sensor_artifact", handleNamed);
  source.addEventListener("patient_discharged", handleNamed);
  source.addEventListener("resync", (ev: MessageEvent) => {
    try {
      const parsed = JSON.parse(String(ev.data)) as { skipped?: number };
      onResync?.(parsed.skipped ?? 0);
    } catch {
      onResync?.(0);
    }
  });

  return () => {
    source.close();
  };
}
