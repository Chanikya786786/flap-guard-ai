import type { OutboxAssessmentPayload } from "../offline/outbox";

export interface ServerHealthResponse {
  status: string;
  safety_kernel: string;
  inference_port: string;
  model_provenance?: string;
  clinical_deployment_eligible?: boolean;
  persistence: string;
  keystore_mode?: string;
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

export interface PatientRosterSummary {
  patient_id: string;
  open_alerts: number;
  assessment_count: number;
  latest_outcome: string | null;
  latest_conformal_set: string[];
  last_audit_seq: number;
  last_timestamp_epoch_ms: number;
}

export interface WardRosterResponse {
  total_patients: number;
  patients: PatientRosterSummary[];
}

export interface PatientAssessmentRecord {
  audit_seq: number;
  timestamp_epoch_ms: number;
  patient_id: string;
  actor_id: string;
  hours_post_op: number;
  flap_temp_c: number | null;
  control_temp_c: number | null;
  temp_delta_c: number | null;
  tissue_spo2_pct: number | null;
  doppler_flow_cms: number | null;
  outcome: string;
  artifact_code: string | null;
  model_id: string | null;
  conformal_set: string[];
  ambiguous: boolean;
  abstained_ood: boolean;
  next_best_check: string | null;
  open_alerts_after: number;
}

export interface PatientHistoryResponse {
  patient_id: string;
  open_alerts: number;
  total_assessments: number;
  assessments: PatientAssessmentRecord[];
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

export async function fetchWardRoster(
  bearerToken?: string,
  baseUrl = "",
): Promise<WardRosterResponse> {
  const res = await fetch(`${baseUrl}/v3/patients`, {
    headers: authHeaders(bearerToken),
  });
  if (!res.ok) throw new Error(`Ward roster fetch failed (HTTP ${res.status})`);
  return (await res.json()) as WardRosterResponse;
}

export async function fetchPatientHistory(
  patientId: string,
  bearerToken?: string,
  baseUrl = "",
): Promise<PatientHistoryResponse> {
  const res = await fetch(`${baseUrl}/v3/patients/${encodeURIComponent(patientId)}/assessments`, {
    headers: authHeaders(bearerToken),
  });
  if (!res.ok) throw new Error(`Patient history fetch failed (HTTP ${res.status})`);
  return (await res.json()) as PatientHistoryResponse;
}

export async function postServerAssessment(
  payload: OutboxAssessmentPayload,
  idempotencyKey: string,
  bearerToken?: string,
  baseUrl = "",
): Promise<ServerEvaluateResponse> {
  const route =
    payload.flap_image_b64 || payload.control_image_b64
      ? "/v3/assessments/evaluate-multimodal"
      : "/v3/assessments/evaluate";
  const res = await fetch(`${baseUrl}${route}`, {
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
