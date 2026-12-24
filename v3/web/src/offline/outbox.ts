export interface OutboxAssessmentPayload {
  patient_id: string;
  actor_id: string;
  hours_post_op: number;
  flap_temp_c: number | null;
  control_temp_c: number | null;
  tissue_spo2_pct: number | null;
  doppler_flow_cms: number | null;
  has_raw_photo?: boolean;
  has_video_rppg?: boolean;
  has_doppler_audio?: boolean;
  rppg_features?: [number, number, number, number];
  audio_features?: [number, number, number, number, number, number, number, number];
  flap_image_b64?: string;
  control_image_b64?: string;
}

export interface QueuedOutboxItem {
  idempotencyKey: string;
  createdAtMs: number;
  payload: OutboxAssessmentPayload;
}

export interface EncryptedOutboxEnvelope {
  idempotencyKey: string;
  createdAtMs: number;
  alg: "AES-256-GCM";
  ivB64: string;
  ciphertextB64: string;
}

let lastV7Ms = -1;
let seqV7 = 0;

/** Generates a strictly monotonic RFC 9562 UUIDv7 Idempotency-Key. */
export function generateUuidV7(nowMs = Date.now()): string {
  const ms = nowMs >= lastV7Ms ? nowMs : lastV7Ms;
  if (ms === lastV7Ms) {
    seqV7 = (seqV7 + 1) & 0x0fff;
  } else {
    lastV7Ms = ms;
    const randInit = new Uint16Array(1);
    globalThis.crypto.getRandomValues(randInit);
    seqV7 = (randInit[0] ?? 0) & 0x0fff;
  }

  const bytes = new Uint8Array(16);
  globalThis.crypto.getRandomValues(bytes);

  const hi = Math.floor(ms / 0x10000);
  const lo = ms % 0x10000;
  bytes[0] = (hi >>> 24) & 0xff;
  bytes[1] = (hi >>> 16) & 0xff;
  bytes[2] = (hi >>> 8) & 0xff;
  bytes[3] = hi & 0xff;
  bytes[4] = (lo >>> 8) & 0xff;
  bytes[5] = lo & 0xff;

  // Version 7 + monotonic 12-bit sub-millisecond counter
  bytes[6] = 0x70 | ((seqV7 >>> 8) & 0x0f);
  bytes[7] = seqV7 & 0xff;
  // RFC 9562 variant 10xx
  bytes[8] = 0x80 | ((bytes[8] ?? 0) & 0x3f);

  const hex = Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
}

function toBase64(bytes: Uint8Array): string {
  let bin = "";
  for (let i = 0; i < bytes.length; i += 1) {
    bin += String.fromCharCode(bytes[i] ?? 0);
  }
  return btoa(bin);
}

function fromBase64(b64: string): Uint8Array<ArrayBuffer> {
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i += 1) {
    out[i] = bin.charCodeAt(i);
  }
  return out;
}

function utf8Bytes(text: string): Uint8Array<ArrayBuffer> {
  return Uint8Array.from(new TextEncoder().encode(text));
}

const DB_NAME = "flapguard_v3_encrypted_outbox";
const STORE_ITEMS = "sealed_outbox";
const STORE_KEYS = "session_keys";
const KEY_ID = "outbox_aes_256_gcm_v1";

function openEncryptedDb(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const req = indexedDB.open(DB_NAME, 1);
    req.onupgradeneeded = () => {
      const db = req.result;
      if (!db.objectStoreNames.contains(STORE_ITEMS)) {
        db.createObjectStore(STORE_ITEMS, { keyPath: "idempotencyKey" });
      }
      if (!db.objectStoreNames.contains(STORE_KEYS)) {
        db.createObjectStore(STORE_KEYS);
      }
    };
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error ?? new Error("IndexedDB open failed"));
  });
}

async function loadOrCreateIndexedDbKey(db: IDBDatabase): Promise<CryptoKey> {
  const existing = await new Promise<CryptoKey | undefined>((resolve, reject) => {
    const tx = db.transaction(STORE_KEYS, "readonly");
    const req = tx.objectStore(STORE_KEYS).get(KEY_ID);
    req.onsuccess = () => resolve(req.result as CryptoKey | undefined);
    req.onerror = () => reject(req.error ?? new Error("Failed reading outbox CryptoKey"));
  });
  if (existing) return existing;

  // Non-extractable AES-256-GCM key stored as structured clone in browser IndexedDB
  const created = await globalThis.crypto.subtle.generateKey(
    { name: "AES-GCM", length: 256 },
    false,
    ["encrypt", "decrypt"],
  );
  await new Promise<void>((resolve, reject) => {
    const tx = db.transaction(STORE_KEYS, "readwrite");
    tx.objectStore(STORE_KEYS).put(created, KEY_ID);
    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(tx.error ?? new Error("Failed storing outbox CryptoKey"));
  });
  return created;
}

/**
 * Offline clinical outbox encrypting every queued PHI payload with Web Crypto AES-256-GCM
 * (random 96-bit IV + AAD bound to the UUIDv7 Idempotency-Key) before persistence.
 */
export class ClinicalOutbox {
  private memoryEnvelopes: EncryptedOutboxEnvelope[] = [];
  private ephemeralKeyPromise: Promise<CryptoKey> | null = null;

  private hasIndexedDb(): boolean {
    return typeof indexedDB !== "undefined";
  }

  private async getCryptoKey(): Promise<CryptoKey> {
    if (this.hasIndexedDb()) {
      const db = await openEncryptedDb();
      return loadOrCreateIndexedDbKey(db);
    }
    if (!this.ephemeralKeyPromise) {
      this.ephemeralKeyPromise = globalThis.crypto.subtle.generateKey(
        { name: "AES-GCM", length: 256 },
        false,
        ["encrypt", "decrypt"],
      );
    }
    return this.ephemeralKeyPromise;
  }

  private async sealItem(item: QueuedOutboxItem): Promise<EncryptedOutboxEnvelope> {
    const key = await this.getCryptoKey();
    const iv = new Uint8Array(12);
    globalThis.crypto.getRandomValues(iv);
    const aad = utf8Bytes(`flapguard-v3-outbox|${item.idempotencyKey}`);
    const plaintext = utf8Bytes(JSON.stringify(item.payload));
    const cipherBuf = await globalThis.crypto.subtle.encrypt(
      { name: "AES-GCM", iv, additionalData: aad },
      key,
      plaintext,
    );
    return {
      idempotencyKey: item.idempotencyKey,
      createdAtMs: item.createdAtMs,
      alg: "AES-256-GCM",
      ivB64: toBase64(iv),
      ciphertextB64: toBase64(new Uint8Array(cipherBuf)),
    };
  }

  private async unsealEnvelope(env: EncryptedOutboxEnvelope): Promise<QueuedOutboxItem> {
    const key = await this.getCryptoKey();
    const iv = fromBase64(env.ivB64);
    const ciphertext = fromBase64(env.ciphertextB64);
    const aad = utf8Bytes(`flapguard-v3-outbox|${env.idempotencyKey}`);
    const plainBuf = await globalThis.crypto.subtle.decrypt(
      { name: "AES-GCM", iv, additionalData: aad },
      key,
      ciphertext,
    );
    const jsonText = new TextDecoder("utf-8").decode(plainBuf);
    const payload = JSON.parse(jsonText) as OutboxAssessmentPayload;
    return {
      idempotencyKey: env.idempotencyKey,
      createdAtMs: env.createdAtMs,
      payload,
    };
  }

  async listRawEnvelopes(): Promise<EncryptedOutboxEnvelope[]> {
    if (!this.hasIndexedDb()) {
      return [...this.memoryEnvelopes];
    }
    const db = await openEncryptedDb();
    return new Promise((resolve, reject) => {
      const tx = db.transaction(STORE_ITEMS, "readonly");
      const req = tx.objectStore(STORE_ITEMS).getAll();
      req.onsuccess = () => {
        const rows = (req.result as EncryptedOutboxEnvelope[]).sort(
          (a, b) => a.createdAtMs - b.createdAtMs,
        );
        resolve(rows);
      };
      req.onerror = () => reject(req.error ?? new Error("Failed reading encrypted outbox"));
    });
  }

  /** Test helper to simulate 1-byte storage corruption and verify AES-GCM fail-closed detection. */
  async tamperEnvelopeForTest(idempotencyKey: string): Promise<void> {
    if (!this.hasIndexedDb()) {
      const target = this.memoryEnvelopes.find((e) => e.idempotencyKey === idempotencyKey);
      if (!target) throw new Error("Envelope not found");
      const raw = fromBase64(target.ciphertextB64);
      raw[raw.length - 1] = (raw[raw.length - 1] ?? 0) ^ 0xff;
      target.ciphertextB64 = toBase64(raw);
      return;
    }
    const db = await openEncryptedDb();
    const envelopes = await this.listRawEnvelopes();
    const target = envelopes.find((e) => e.idempotencyKey === idempotencyKey);
    if (!target) throw new Error("Envelope not found");
    const raw = fromBase64(target.ciphertextB64);
    raw[raw.length - 1] = (raw[raw.length - 1] ?? 0) ^ 0xff;
    target.ciphertextB64 = toBase64(raw);
    await new Promise<void>((resolve, reject) => {
      const tx = db.transaction(STORE_ITEMS, "readwrite");
      tx.objectStore(STORE_ITEMS).put(target);
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error ?? new Error("Tamper write failed"));
    });
  }

  async enqueue(payload: OutboxAssessmentPayload): Promise<QueuedOutboxItem> {
    const item: QueuedOutboxItem = {
      idempotencyKey: generateUuidV7(),
      createdAtMs: Date.now(),
      payload,
    };
    const envelope = await this.sealItem(item);
    if (!this.hasIndexedDb()) {
      this.memoryEnvelopes.push(envelope);
      return item;
    }
    const db = await openEncryptedDb();
    await new Promise<void>((resolve, reject) => {
      const tx = db.transaction(STORE_ITEMS, "readwrite");
      tx.objectStore(STORE_ITEMS).put(envelope);
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error ?? new Error("Failed writing encrypted outbox"));
    });
    return item;
  }

  async list(): Promise<QueuedOutboxItem[]> {
    const envelopes = await this.listRawEnvelopes();
    const out: QueuedOutboxItem[] = [];
    for (const env of envelopes) {
      out.push(await this.unsealEnvelope(env));
    }
    return out;
  }

  async remove(idempotencyKey: string): Promise<void> {
    if (!this.hasIndexedDb()) {
      this.memoryEnvelopes = this.memoryEnvelopes.filter((e) => e.idempotencyKey !== idempotencyKey);
      return;
    }
    const db = await openEncryptedDb();
    await new Promise<void>((resolve, reject) => {
      const tx = db.transaction(STORE_ITEMS, "readwrite");
      tx.objectStore(STORE_ITEMS).delete(idempotencyKey);
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(tx.error ?? new Error("Failed deleting outbox item"));
    });
  }

  async flush(
    sender: (item: QueuedOutboxItem) => Promise<boolean>,
  ): Promise<{ synced: number; remaining: number }> {
    const items = await this.list();
    let synced = 0;
    for (const item of items) {
      const ok = await sender(item);
      if (ok) {
        await this.remove(item.idempotencyKey);
        synced += 1;
      } else {
        break;
      }
    }
    const remaining = (await this.listRawEnvelopes()).length;
    return { synced, remaining };
  }
}
