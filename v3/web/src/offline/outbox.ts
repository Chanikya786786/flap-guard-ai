export interface OutboxAssessmentPayload {
  patient_id: string;
  actor_id: string;
  hours_post_op: number;
  flap_temp_c: number | null;
  control_temp_c: number | null;
  tissue_spo2_pct: number | null;
  doppler_flow_cms: number | null;
}

export interface QueuedAssessment {
  idempotencyKey: string;
  createdAtMs: number;
  payload: OutboxAssessmentPayload;
}

let lastTimestampMs = 0;

/**
 * Generates an RFC 9562 UUIDv7 identifier (48-bit monotonic UTC millisecond
 * timestamp + version nibble 7 + variant 10xx + 74 random bits).
 */
export function generateUuidV7(nowMs: number = Date.now()): string {
  const ts = nowMs > lastTimestampMs ? nowMs : lastTimestampMs + 1;
  lastTimestampMs = ts;

  const bytes = new Uint8Array(16);
  if (typeof globalThis.crypto !== "undefined" && typeof globalThis.crypto.getRandomValues === "function") {
    globalThis.crypto.getRandomValues(bytes);
  } else {
    for (let i = 6; i < 16; i += 1) {
      bytes[i] = Math.floor(Math.random() * 256);
    }
  }

  // 48-bit big-endian millisecond timestamp
  bytes[0] = Math.floor(ts / 2 ** 40) & 0xff;
  bytes[1] = Math.floor(ts / 2 ** 32) & 0xff;
  bytes[2] = Math.floor(ts / 2 ** 24) & 0xff;
  bytes[3] = Math.floor(ts / 2 ** 16) & 0xff;
  bytes[4] = Math.floor(ts / 2 ** 8) & 0xff;
  bytes[5] = ts & 0xff;

  // Version 7 (0111) and RFC 4122/9562 variant (10xx)
  bytes[6] = ((bytes[6] ?? 0) & 0x0f) | 0x70;
  bytes[8] = ((bytes[8] ?? 0) & 0x3f) | 0x80;

  const hex = Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

const DB_NAME = "flapguard_v3_offline";
const STORE_NAME = "assessment_outbox";

export class ClinicalOutbox {
  private memoryFallback: QueuedAssessment[] = [];

  private hasIndexedDb(): boolean {
    return typeof globalThis.indexedDB !== "undefined";
  }

  private openDb(): Promise<IDBDatabase> {
    return new Promise((resolve, reject) => {
      const req = globalThis.indexedDB.open(DB_NAME, 1);
      req.onupgradeneeded = () => {
        const db = req.result;
        if (!db.objectStoreNames.contains(STORE_NAME)) {
          db.createObjectStore(STORE_NAME, { keyPath: "idempotencyKey" });
        }
      };
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => reject(req.error ?? new Error("IndexedDB open failed"));
    });
  }

  async enqueue(payload: OutboxAssessmentPayload): Promise<QueuedAssessment> {
    const item: QueuedAssessment = {
      idempotencyKey: generateUuidV7(),
      createdAtMs: Date.now(),
      payload,
    };
    if (!this.hasIndexedDb()) {
      this.memoryFallback.push(item);
      return item;
    }
    const db = await this.openDb();
    await new Promise<void>((resolve, reject) => {
      const tx = db.transaction(STORE_NAME, "readwrite");
      tx.objectStore(STORE_NAME).put(item);
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error ?? new Error("IndexedDB enqueue failed"));
    });
    db.close();
    return item;
  }

  async list(): Promise<QueuedAssessment[]> {
    if (!this.hasIndexedDb()) {
      return [...this.memoryFallback];
    }
    const db = await this.openDb();
    const items = await new Promise<QueuedAssessment[]>((resolve, reject) => {
      const tx = db.transaction(STORE_NAME, "readonly");
      const req = tx.objectStore(STORE_NAME).getAll();
      req.onsuccess = () => resolve((req.result as QueuedAssessment[]) ?? []);
      req.onerror = () => reject(req.error ?? new Error("IndexedDB list failed"));
    });
    db.close();
    return items.sort((a, b) => a.idempotencyKey.localeCompare(b.idempotencyKey));
  }

  async remove(idempotencyKey: string): Promise<void> {
    if (!this.hasIndexedDb()) {
      this.memoryFallback = this.memoryFallback.filter((i) => i.idempotencyKey !== idempotencyKey);
      return;
    }
    const db = await this.openDb();
    await new Promise<void>((resolve, reject) => {
      const tx = db.transaction(STORE_NAME, "readwrite");
      tx.objectStore(STORE_NAME).delete(idempotencyKey);
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error ?? new Error("IndexedDB delete failed"));
    });
    db.close();
  }

  async flush(
    sender: (item: QueuedAssessment) => Promise<boolean>,
  ): Promise<{ synced: number; remaining: number }> {
    const pending = await this.list();
    let synced = 0;
    for (const item of pending) {
      const ok = await sender(item);
      if (ok) {
        await this.remove(item.idempotencyKey);
        synced += 1;
      }
    }
    const remaining = (await this.list()).length;
    return { synced, remaining };
  }
}
