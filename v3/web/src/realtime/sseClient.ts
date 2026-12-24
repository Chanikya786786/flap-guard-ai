export interface WardStreamEvent {
  event_type: string;
  patient_id: string;
  summary: string;
  audit_seq: number;
}

export type StreamStatus = "connecting" | "live" | "offline" | "unauthorized";

export interface WardStreamOptions {
  bearerToken?: string;
  reconnectDelayMs?: number;
  onResync?: (skipped: number) => void;
}

function dispatchSseBlock(
  block: string,
  onEvent: (event: WardStreamEvent) => void,
  onResync?: (skipped: number) => void,
): string | null {
  let eventName = "message";
  let lastId: string | null = null;
  const dataLines: string[] = [];

  for (const rawLine of block.split(/\r?\n/)) {
    if (rawLine === "" || rawLine.startsWith(":")) continue;
    const colon = rawLine.indexOf(":");
    const field = colon === -1 ? rawLine : rawLine.slice(0, colon);
    let value = colon === -1 ? "" : rawLine.slice(colon + 1);
    if (value.startsWith(" ")) value = value.slice(1);

    if (field === "event") {
      eventName = value;
    } else if (field === "id") {
      lastId = value;
    } else if (field === "data") {
      dataLines.push(value);
    }
  }

  if (dataLines.length === 0) return lastId;
  const data = dataLines.join("\n");

  if (eventName === "resync") {
    try {
      const parsed = JSON.parse(data) as { skipped?: number };
      onResync?.(parsed.skipped ?? 0);
    } catch {
      onResync?.(0);
    }
    return lastId;
  }

  if (
    eventName === "assessment_evaluated" ||
    eventName === "sensor_artifact" ||
    eventName === "alerts_resolved" ||
    eventName === "patient_discharged"
  ) {
    try {
      const parsed = JSON.parse(data) as WardStreamEvent;
      onEvent(parsed);
    } catch {
      // Ignore malformed frame payload
    }
  }

  return lastId;
}

/**
 * Authenticated Server-Sent Events client backed by `fetch()` + `ReadableStream`
 * so hospital LAN deployments using `StrictSmartJwt` can attach `Authorization: Bearer`
 * and `Last-Event-ID` headers without exposing tokens in URL query parameters.
 */
export function subscribeWardStream(
  url: string,
  onEvent: (event: WardStreamEvent) => void,
  onStatus: (status: StreamStatus) => void,
  options: WardStreamOptions = {},
): () => void {
  if (typeof globalThis.fetch !== "function") {
    onStatus("offline");
    return () => {};
  }

  const controller = new AbortController();
  let stopped = false;
  let retryTimer: ReturnType<typeof setTimeout> | null = null;
  let lastEventId: string | null = null;
  const reconnectMs = options.reconnectDelayMs ?? 3000;

  const scheduleReconnect = () => {
    if (stopped || reconnectMs <= 0) return;
    retryTimer = setTimeout(() => {
      void connect();
    }, reconnectMs);
  };

  const connect = async () => {
    if (stopped) return;
    onStatus("connecting");
    try {
      const headers: Record<string, string> = {
        Accept: "text/event-stream",
      };
      const trimmedToken = options.bearerToken?.trim();
      if (trimmedToken) {
        headers.Authorization = `Bearer ${trimmedToken}`;
      }
      if (lastEventId) {
        headers["Last-Event-ID"] = lastEventId;
      }

      const res = await globalThis.fetch(url, {
        method: "GET",
        headers,
        signal: controller.signal,
      });

      if (res.status === 401 || res.status === 403) {
        if (!stopped) onStatus("unauthorized");
        return;
      }
      if (!res.ok || !res.body) {
        if (!stopped) {
          onStatus("offline");
          scheduleReconnect();
        }
        return;
      }

      if (!stopped) onStatus("live");

      const reader = res.body.getReader();
      const decoder = new TextDecoder("utf-8");
      let buffer = "";

      while (!stopped) {
        const { done, value } = await reader.read();
        if (done) break;
        buffer += decoder.decode(value, { stream: true });

        let boundary = buffer.search(/\r?\n\r?\n/);
        while (boundary !== -1) {
          const block = buffer.slice(0, boundary);
          const match = buffer.slice(boundary).match(/^\r?\n\r?\n/);
          const sepLen = match ? match[0].length : 2;
          buffer = buffer.slice(boundary + sepLen);
          const id = dispatchSseBlock(block, onEvent, options.onResync);
          if (id) lastEventId = id;
          boundary = buffer.search(/\r?\n\r?\n/);
        }
      }

      if (!stopped && buffer.trim().length > 0) {
        const id = dispatchSseBlock(buffer, onEvent, options.onResync);
        if (id) lastEventId = id;
      }

      if (!stopped) {
        onStatus("offline");
        scheduleReconnect();
      }
    } catch {
      if (!stopped) {
        onStatus("offline");
        scheduleReconnect();
      }
    }
  };

  void connect();

  return () => {
    stopped = true;
    if (retryTimer !== null) {
      clearTimeout(retryTimer);
      retryTimer = null;
    }
    controller.abort();
  };
}
