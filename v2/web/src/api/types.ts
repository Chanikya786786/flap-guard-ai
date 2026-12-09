export type Role = "Admin" | "Surgeon" | "Nurse" | "Resident";

export type ActionCode =
  | "bedside_normal"
  | "probe_repositioned"
  | "attending_notified"
  | "or_takeback_initiated"
  | "anticoagulation_adjusted"
  | "other";

export type CapillaryRefill = "1-3s" | "<1s Brisk" | ">3s Slow" | "Absent";
export type FlapTurgor = "Soft" | "Tense" | "Flaccid";
export type PinprickBleeding = "Bright Red" | "Dark Rapid" | "Minimal";
export type ArterialDoppler = "Tri" | "Bi" | "Weak" | "Ven Only" | "Absent";

export interface UserProfile {
  id: string;
  ward_id: string;
  ward_name: string;
  ward_specialty?: string;
  is_sandbox: boolean;
  full_name: string;
  email: string;
  role: Role;
  phone_number: string | null;
  avatar_data_url?: string | null;
}

export interface TokenPairResponse {
  access_token: string;
  refresh_token: string;
  token_type: "bearer";
  expires_in: number;
  session_family_id?: string | null;
  user: UserProfile;
}

export interface InviteResponse {
  invite_id: string;
  invite_token: string;
  role: Role;
  expires_at: string;
}

export interface Patient {
  id: string;
  ward_id: string;
  mrn: string;
  full_name: string;
  age: number;
  flap_type: string;
  reconstruction_site: string;
  surgery_completed_at: string;
  check_interval_hours: number;
  is_discharged: boolean;
  latest_assessment_at?: string | null;
  latest_classification?: string | null;
  latest_risk_band?: string | null;
  latest_risk_score?: number | null;
  is_overdue?: boolean;
  open_alert_count?: number;
}

export interface Assessment {
  id: string;
  patient_id: string;
  recorded_by_id: string;
  recorded_at: string;
  flap_temp_c: number | null;
  control_temp_c: number | null;
  temp_delta_c: number | null;
  tissue_spo2_pct: number | null;
  doppler_flow_cms: number | null;
  is_artifact: boolean;
  artifact_reason: string | null;
  classification: string;
  conformal_set: string[];
  risk_band: string;
  risk_score: number | null;
  risk_interval_low: number | null;
  risk_interval_high: number | null;
  reliability: string;
  drivers: string[];
  entered_in_error: boolean;
  void_reason: string | null;
  calibration_basis: string;
}

export interface CreateAssessmentPayload {
  flap_temp_c?: number | null;
  control_temp_c?: number | null;
  tissue_spo2_pct?: number | null;
  doppler_flow_cms?: number | null;
  capillary_refill?: CapillaryRefill | null;
  flap_turgor?: FlapTurgor | null;
  pinprick_bleeding?: PinprickBleeding | null;
  arterial_doppler?: ArterialDoppler | null;
  visual_delta_a?: number | null;
  visual_delta_l?: number | null;
}

export interface ClinicalAlert {
  id: string;
  patient_id: string;
  latest_assessment_id: string;
  severity: string;
  etiology: string;
  summary: string;
  status: "open" | "acknowledged";
  occurrence_count: number;
  first_triggered_at: string;
  last_triggered_at: string;
  acknowledged_by_id: string | null;
  acknowledged_at: string | null;
  action_code: ActionCode | null;
  action_note: string | null;
}

export interface ShiftHandoff {
  id: string;
  ward_id: string;
  outgoing_user_id: string;
  incoming_user_id: string | null;
  created_at: string;
  acknowledged_at: string | null;
  sbar_text: string;
}

export interface VisionAnalyzeResponse {
  quality_passed: boolean;
  quality_issues: string[];
  width: number;
  height: number;
  blur_score: number;
  glare_pct: number;
  underexposed_pct: number;
  control_skin_used: boolean;
  flap_lab: { L: number; a: number; b: number } | null;
  control_lab: { L: number; a: number; b: number } | null;
  delta_l: number | null;
  delta_a: number | null;
  delta_b: number | null;
  delta_e_76: number | null;
  congestion_index: number | null;
  pallor_index: number | null;
  advisory: string;
}

export interface OutcomeRecord {
  id: string;
  patient_id: string;
  assessment_id: string | null;
  confirmed_diagnosis: "Normal" | "Venous Compromise" | "Arterial Compromise";
  verification_method: "bedside_exam" | "or_reexploration" | "doppler_confirm" | "discharge_viable";
  notes: string;
  recorded_by_id: string;
  recorded_at: string;
}

export interface ModelStatus {
  model_version: string;
  dataset_basis: string;
  calibration_n: number;
  test_n: number;
  nominal_coverage: number;
  empirical_coverage_90: number;
  mean_conformal_set_size: number;
  test_accuracy: number;
  test_brier_compromise: number;
  verified_clinical_outcomes_count: number;
  regulatory_notice: string;
}

export interface AuditVerifyResult {
  ward_id: string;
  valid: boolean;
  checked_events: number;
  broken_seq: number | null;
}

export interface AuditEventRow {
  seq: number;
  occurred_at_iso: string;
  actor_user_id: string | null;
  action: string;
  resource_type: string;
  resource_id: string;
  detail: string;
  event_hash: string;
}

export interface SessionInfo {
  family_id: string;
  device_label: string;
  created_at: string;
  expires_at: string;
}

export interface WardMember {
  id: string;
  full_name: string;
  email: string;
  role: Role;
  phone_number: string | null;
  avatar_data_url?: string | null;
  is_active: boolean;
  created_at: string;
}

export interface InviteSummary {
  id: string;
  role: Role;
  created_at: string;
  expires_at: string;
  consumed_at: string | null;
  status: "active" | "used" | "expired";
}

export interface WardSettings {
  id: string;
  name: string;
  specialty: string;
  is_sandbox: boolean;
}
