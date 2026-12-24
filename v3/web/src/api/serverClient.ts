import type { OutboxAssessmentPayload } from "../offline/outbox";

export interface ServerHealthResponse {
  status: string;
  safety_kernel: string;
  inference_port: string;
  persistence: string;
  auth_mode?: string;
  pqc_audit: string;
  audit_entries: number;
  audit_intact: boolean;
}

export interface ServerEvaluateResponse {
  outcome: string;
  alarm_suppressed: boolean;
  artifact_code: string | null;
  model_id: string | null;
  conformal_set: string[];
  ambiguous: boolean;
  abstained_ood: boolean;
  next_best_check: string | null;
  open_alerts_for_patient: number;
  audit_seq: number;
  idempotent_replay?: boolean;
}

export interface ServerResolveAlertsResponse {
  patient_id: string;
  previous_open_alerts: number;
  open_alerts: number;
  audit_seq: number;
}

export interface ServerDischargeResponse {
  patient_id: string;
  discharged: boolean;
  open_alerts: number;
  message: string;
  audit_seq: number;
}

export interface ServerAuditVerification {
  intact: boolean;
  checked_entries: number;
  algorithms: string;
  ed25519_public_key_hex: string;
  ml_dsa_65_public_key_sha256: string;
}

export interface FhirBundleSummary {
  resourceType: string;
  id?: string;
  type?: string;
  entry?: Array<{ resource?: { resourceType?: string } }>;
}

export interface CycloneDxCbomSummary {
  bomFormat: string;
  specVersion: string;
  components?: Array<{ type?: string; name?: string }>;
}

function authHeaders(
  bearerToken?: string,
  extra: Record<string, string> = {},
): Record<string, string> {
  const headers: Record<string, string> = { ...extra };
  const trimmed = bearerToken?.trim();
  if (trimmed) {
    headers.Authorization = `Bearer ${trimmed}`;
  }
  return headers;
}

export async function fetchServerHealth(baseUrl = ""): Promise<ServerHealthResponse> {
  const res = await fetch(`${baseUrl}/health`);
  if (!res.ok) throw new Error(`Health check failed (HTTP ${res.status})`);
  return (await res.json()) as ServerHealthResponse;
}

export async function postServerAssessment(
  payload: OutboxAssessmentPayload,
  idempotencyKey: string,
  bearerToken?: string,
  baseUrl = "",
): Promise<ServerEvaluateResponse> {
  const res = await fetch(`${baseUrl}/v3/assessments/evaluate`, {
    method: "POST",
    headers: authHeaders(bearerToken, {
      "Content-Type": "application/json",
      "Idempotency-Key": idempotencyKey,
    }),
    body: JSON.stringify(payload),
  });
  if (!res.ok) throw new Error(`Server evaluation failed (HTTP ${res.status})`);
  const parsed = (await res.json()) as ServerEvaluateResponse;
  return {
    ...parsed,
    idempotent_replay: res.headers.get("x-idempotent-replay") === "true",
  };
}

export async function postResolvePatientAlerts(
  patientId: string,
  actorId: string,
  clinicalNote: string,
  bearerToken?: string,
  baseUrl = "",
): Promise<ServerResolveAlertsResponse> {
  const res = await fetch(`${baseUrl}/v3/patients/${encodeURIComponent(patientId)}/alerts/resolve`, {
    method: "POST",
    headers: authHeaders(bearerToken, { "Content-Type": "application/json" }),
    body: JSON.stringify({ actor_id: actorId, clinical_note: clinicalNote }),
  });
  if (!res.ok) throw new Error(`Resolve alerts failed (HTTP ${res.status})`);
  return (await res.json()) as ServerResolveAlertsResponse;
}

export async function postServerDischarge(
  patientId: string,
  actorId: string,
  bearerToken?: string,
  baseUrl = "",
): Promise<{ status: number; body: ServerDischargeResponse }> {
  const res = await fetch(`${baseUrl}/v3/patients/${encodeURIComponent(patientId)}/discharge`, {
    method: "POST",
    headers: authHeaders(bearerToken, { "Content-Type": "application/json" }),
    body: JSON.stringify({ actor_id: actorId }),
  });
  const body = (await res.json()) as ServerDischargeResponse;
  return { status: res.status, body };
}

export async function fetchAuditVerification(
  bearerToken?: string,
  baseUrl = "",
): Promise<ServerAuditVerification> {
  const res = await fetch(`${baseUrl}/v3/audit/verify`, {
    headers: authHeaders(bearerToken),
  });
  if (!res.ok) throw new Error(`Audit verify failed (HTTP ${res.status})`);
  return (await res.json()) as ServerAuditVerification;
}

export async function fetchPatientFhirBundle(
  patientId: string,
  bearerToken?: string,
  baseUrl = "",
): Promise<FhirBundleSummary | null> {
  const res = await fetch(
    `${baseUrl}/fhir/Patient/${encodeURIComponent(patientId)}/$perfusion-bundle`,
    { headers: authHeaders(bearerToken) },
  );
  if (res.status === 404) return null;
  if (!res.ok) throw new Error(`FHIR bundle fetch failed (HTTP ${res.status})`);
  return (await res.json()) as FhirBundleSummary;
}

export async function fetchCycloneDxCbom(
  bearerToken?: string,
  baseUrl = "",
): Promise<CycloneDxCbomSummary> {
  const res = await fetch(`${baseUrl}/v3/compliance/cbom`, {
    headers: authHeaders(bearerToken),
  });
  if (!res.ok) throw new Error(`CBOM fetch failed (HTTP ${res.status})`);
  return (await res.json()) as CycloneDxCbomSummary;
}
