import type {
  ActionCode,
  Assessment,
  AuditEventRow,
  AuditVerifyResult,
  ClinicalAlert,
  CreateAssessmentPayload,
  InviteResponse,
  InviteSummary,
  ModelStatus,
  OutcomeRecord,
  Patient,
  Role,
  SessionInfo,
  ShiftHandoff,
  TokenPairResponse,
  UserProfile,
  VisionAnalyzeResponse,
  WardMember,
  WardSettings,
} from "./types";

const REFRESH_STORAGE_KEY = "fg_v2_refresh_token";
const SESSION_FAMILY_KEY = "fg_v2_session_family";
const API_BASE = (import.meta.env.VITE_API_BASE_URL ?? "").replace(/\/$/, "");

export class ApiError extends Error {
  status: number;
  constructor(status: number, message: string) {
    super(message);
    this.status = status;
  }
}

// Keep short-lived access JWT strictly in JS memory (never localStorage)
let memoryAccessToken: string | null = null;
let refreshInFlight: Promise<TokenPairResponse | null> | null = null;
let onSessionInvalidated: (() => void) | null = null;

export function bindSessionInvalidatedHandler(cb: () => void): void {
  onSessionInvalidated = cb;
}

export function getStoredRefreshToken(): string | null {
  try {
    return window.sessionStorage.getItem(REFRESH_STORAGE_KEY);
  } catch {
    return null;
  }
}

export function getStoredSessionFamilyId(): string | null {
  try {
    return window.sessionStorage.getItem(SESSION_FAMILY_KEY);
  } catch {
    return null;
  }
}

export function setSessionTokens(pair: TokenPairResponse): void {
  memoryAccessToken = pair.access_token;
  try {
    window.sessionStorage.setItem(REFRESH_STORAGE_KEY, pair.refresh_token);
    if (pair.session_family_id) {
      window.sessionStorage.setItem(SESSION_FAMILY_KEY, pair.session_family_id);
    }
  } catch {
    // Fallback to memory-only if sessionStorage is restricted
  }
}

export function clearSessionTokens(): void {
  memoryAccessToken = null;
  try {
    window.sessionStorage.removeItem(REFRESH_STORAGE_KEY);
    window.sessionStorage.removeItem(SESSION_FAMILY_KEY);
  } catch {
    // ignore
  }
}

export function __setMemoryAccessTokenForTest(tok: string | null): void {
  memoryAccessToken = tok;
}

async function parseError(res: Response): Promise<string> {
  try {
    const data = await res.json();
    if (typeof data?.detail === "string") return data.detail;
    if (Array.isArray(data?.detail) && data.detail[0]?.msg) {
      return String(data.detail[0].msg);
    }
    return `Request failed (HTTP ${res.status})`;
  } catch {
    return `Request failed (HTTP ${res.status})`;
  }
}

export async function refreshSessionSingleFlight(): Promise<TokenPairResponse | null> {
  if (refreshInFlight) return refreshInFlight;
  const rt = getStoredRefreshToken();
  if (!rt) return null;

  refreshInFlight = (async () => {
    try {
      const res = await fetch(`${API_BASE}/api/v2/auth/refresh`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ refresh_token: rt, device_label: "FlapGuard Web" }),
      });
      if (!res.ok) {
        clearSessionTokens();
        onSessionInvalidated?.();
        return null;
      }
      const pair = (await res.json()) as TokenPairResponse;
      setSessionTokens(pair);
      return pair;
    } catch {
      return null;
    } finally {
      refreshInFlight = null;
    }
  })();

  return refreshInFlight;
}

async function apiFetch<T>(
  path: string,
  init: RequestInit = {},
  options: { auth?: boolean; retryOn401?: boolean } = {}
): Promise<T> {
  const { auth = true, retryOn401 = true } = options;
  const headers = new Headers(init.headers);
  if (init.body && !headers.has("Content-Type")) {
    headers.set("Content-Type", "application/json");
  }
  if (auth && memoryAccessToken) {
    headers.set("Authorization", `Bearer ${memoryAccessToken}`);
  }

  const res = await fetch(`${API_BASE}${path}`, { ...init, headers });

  if (res.status === 401 && auth && retryOn401) {
    const rotated = await refreshSessionSingleFlight();
    if (rotated) {
      return apiFetch<T>(path, init, { auth, retryOn401: false });
    }
    clearSessionTokens();
    onSessionInvalidated?.();
  }

  if (!res.ok) {
    throw new ApiError(res.status, await parseError(res));
  }
  return (await res.json()) as T;
}

export const api = {
  bootstrapWard(payload: {
    ward_name: string;
    specialty: string;
    is_sandbox: boolean;
    admin_full_name: string;
    admin_email: string;
    admin_password: string;
    phone_number?: string;
  }) {
    return apiFetch<TokenPairResponse>(
      "/api/v2/auth/bootstrap-ward",
      { method: "POST", body: JSON.stringify({ ...payload, device_label: "FlapGuard Web" }) },
      { auth: false }
    );
  },

  login(email: string, password: string) {
    return apiFetch<TokenPairResponse>(
      "/api/v2/auth/login",
      { method: "POST", body: JSON.stringify({ email, password, device_label: "FlapGuard Web" }) },
      { auth: false }
    );
  },

  registerWithInvite(payload: {
    invite_token: string;
    full_name: string;
    email: string;
    password: string;
    phone_number?: string;
  }) {
    return apiFetch<TokenPairResponse>(
      "/api/v2/auth/register",
      { method: "POST", body: JSON.stringify({ ...payload, device_label: "FlapGuard Web" }) },
      { auth: false }
    );
  },

  async logout() {
    const rt = getStoredRefreshToken();
    clearSessionTokens();
    if (!rt) return;
    try {
      await fetch(`${API_BASE}/api/v2/auth/logout`, {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({ refresh_token: rt, device_label: "FlapGuard Web" }),
      });
    } catch {
      // ignore network error on local logout
    }
  },

  getMe() {
    return apiFetch<UserProfile>("/api/v2/auth/me");
  },

  updateMe(payload: { full_name: string; phone_number?: string | null; avatar_data_url?: string | null; clear_avatar?: boolean }) {
    return apiFetch<UserProfile>("/api/v2/auth/me", {
      method: "PATCH",
      body: JSON.stringify(payload),
    });
  },

  changePassword(current_password: string, new_password: string) {
    return apiFetch<TokenPairResponse>("/api/v2/auth/change-password", {
      method: "POST",
      body: JSON.stringify({
        current_password,
        new_password,
        device_label: "FlapGuard Web",
      }),
    });
  },

  deleteAccount(current_password: string) {
    return apiFetch<{ deleted: boolean; revoked_sessions: number; audit_preserved: boolean }>(
      "/api/v2/auth/delete-account",
      {
        method: "POST",
        body: JSON.stringify({ current_password }),
      }
    );
  },

  listSessions() {
    return apiFetch<SessionInfo[]>("/api/v2/auth/sessions");
  },

  revokeSession(familyId: string) {
    return apiFetch<{ revoked: boolean }>(`/api/v2/auth/sessions/${familyId}/revoke`, {
      method: "POST",
    });
  },

  listMembers() {
    return apiFetch<WardMember[]>("/api/v2/auth/members");
  },

  updateMember(userId: string, payload: { role?: Role; is_active?: boolean }) {
    return apiFetch<WardMember>(`/api/v2/auth/members/${userId}`, {
      method: "PATCH",
      body: JSON.stringify(payload),
    });
  },

  revokeOtherSessions(keep_family_id: string) {
    return apiFetch<{ revoked_count: number }>("/api/v2/auth/sessions/revoke-others", {
      method: "POST",
      body: JSON.stringify({ keep_family_id }),
    });
  },

  updateWard(payload: { name: string; specialty: string }) {
    return apiFetch<WardSettings>("/api/v2/auth/ward", {
      method: "PATCH",
      body: JSON.stringify(payload),
    });
  },

  listInvites() {
    return apiFetch<InviteSummary[]>("/api/v2/auth/invites");
  },

  revokeInvite(inviteId: string) {
    return apiFetch<{ revoked: boolean }>(`/api/v2/auth/invites/${inviteId}`, {
      method: "DELETE",
    });
  },

  createInvite(role: Role, expires_in_hours = 24) {
    return apiFetch<InviteResponse>("/api/v2/auth/invites", {
      method: "POST",
      body: JSON.stringify({ role, expires_in_hours }),
    });
  },

  listPatients(includeDischarged = false) {
    const q = includeDischarged ? "?include_discharged=true" : "";
    return apiFetch<Patient[]>(`/api/v2/patients${q}`);
  },

  updatePatient(
    patientId: string,
    payload: {
      full_name?: string;
      age?: number;
      flap_type?: string;
      reconstruction_site?: string;
      check_interval_hours?: number;
      is_discharged?: boolean;
    }
  ) {
    return apiFetch<Patient>(`/api/v2/patients/${patientId}`, {
      method: "PATCH",
      body: JSON.stringify(payload),
    });
  },

  enrollPatient(payload: {
    mrn: string;
    full_name: string;
    age: number;
    flap_type: string;
    reconstruction_site: string;
    hours_post_op: number;
    check_interval_hours: number;
  }) {
    return apiFetch<Patient>("/api/v2/patients", {
      method: "POST",
      body: JSON.stringify(payload),
    });
  },

  seedSandbox() {
    return apiFetch<{ seeded: number; sandbox: boolean }>("/api/v2/patients/sandbox-seed", {
      method: "POST",
    });
  },

  getPatientSeries(patientId: string, includeExcluded = true) {
    const q = includeExcluded ? "?include_artifacts=true&include_voided=true" : "";
    return apiFetch<Assessment[]>(`/api/v2/patients/${patientId}/series${q}`);
  },

  recordAssessment(patientId: string, payload: CreateAssessmentPayload) {
    return apiFetch<Assessment>(`/api/v2/patients/${patientId}/assessments`, {
      method: "POST",
      body: JSON.stringify(payload),
    });
  },

  voidAssessment(assessmentId: string, void_reason: string) {
    return apiFetch<Assessment>(`/api/v2/assessments/${assessmentId}/void`, {
      method: "POST",
      body: JSON.stringify({ void_reason }),
    });
  },

  analyzeVision(payload: {
    flap_image_b64: string;
    control_image_b64?: string | null;
    flap_roi?: { x: number; y: number; w: number; h: number };
    control_roi?: { x: number; y: number; w: number; h: number };
  }) {
    return apiFetch<VisionAnalyzeResponse>("/api/v2/vision/analyze", {
      method: "POST",
      body: JSON.stringify(payload),
    });
  },

  listOutcomes(patientId: string) {
    return apiFetch<OutcomeRecord[]>(`/api/v2/patients/${patientId}/outcomes`);
  },

  recordOutcome(
    patientId: string,
    payload: {
      assessment_id?: string | null;
      confirmed_diagnosis: OutcomeRecord["confirmed_diagnosis"];
      verification_method: OutcomeRecord["verification_method"];
      notes: string;
    }
  ) {
    return apiFetch<OutcomeRecord>(`/api/v2/patients/${patientId}/outcomes`, {
      method: "POST",
      body: JSON.stringify(payload),
    });
  },

  listAlerts(statusFilter?: "open" | "acknowledged") {
    const q = statusFilter ? `?status=${statusFilter}` : "";
    return apiFetch<ClinicalAlert[]>(`/api/v2/alerts${q}`);
  },

  acknowledgeAlert(alertId: string, action_code: ActionCode, action_note: string) {
    return apiFetch<ClinicalAlert>(`/api/v2/alerts/${alertId}/acknowledge`, {
      method: "POST",
      body: JSON.stringify({ action_code, action_note }),
    });
  },

  listHandoffs() {
    return apiFetch<ShiftHandoff[]>("/api/v2/handoffs");
  },

  createHandoff() {
    return apiFetch<ShiftHandoff>("/api/v2/handoffs", { method: "POST" });
  },

  signOffHandoff(handoffId: string) {
    return apiFetch<ShiftHandoff>(`/api/v2/handoffs/${handoffId}/sign-off`, { method: "POST" });
  },

  verifyAudit() {
    return apiFetch<AuditVerifyResult>("/api/v2/audit/verify");
  },

  listAuditEvents() {
    return apiFetch<AuditEventRow[]>("/api/v2/audit/events");
  },

  getModelStatus() {
    return apiFetch<ModelStatus>("/api/v2/model/status");
  },
};
