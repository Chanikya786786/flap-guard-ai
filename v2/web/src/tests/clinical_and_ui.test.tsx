import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { ProfilePanel } from "../components/ProfilePanel";
import { AuthGate } from "../components/AuthGate";
import { VisionReticleCapture } from "../components/VisionReticleCapture";
import { describe, expect, it, vi, afterEach } from "vitest";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import type { Assessment, ClinicalAlert } from "../api/types";
import {
  buildFhirR4PatientBundle,
  buildTimeScaledProjection,
  computeLiveDeltaT,
  formatClinicianName,
  derivePatientStatus,
  escapeCsvCell,
  getInitials,
  previewProbeArtifactWarning,
} from "../utils/clinical";
import { TimeScaledTrendChart } from "../components/TimeScaledTrendChart";
import { AlertAckModal } from "../components/AlertsPanel";
import {
  __setMemoryAccessTokenForTest,
  api,
  clearSessionTokens,
  setSessionTokens,
} from "../api/client";

afterEach(() => {
  cleanup();
  clearSessionTokens();
  vi.restoreAllMocks();
});

function makeAssessment(overrides: Partial<Assessment>): Assessment {
  return {
    id: overrides.id ?? "a1",
    patient_id: "p1",
    recorded_by_id: "u1",
    recorded_at: overrides.recorded_at ?? "2026-12-01T00:00:00Z",
    flap_temp_c: 36.1,
    control_temp_c: 36.5,
    temp_delta_c: 0.4,
    tissue_spo2_pct: 95.0,
    doppler_flow_cms: 20.0,
    is_artifact: false,
    artifact_reason: null,
    classification: "Normal",
    conformal_set: ["Normal"],
    risk_band: "normal",
    risk_score: 0.08,
    risk_interval_low: 0.02,
    risk_interval_high: 0.22,
    reliability: "High",
    drivers: [],
    entered_in_error: false,
    void_reason: null,
    calibration_basis: "Synthetic test",
    ...overrides,
  };
}

describe("True time-scaled chart math & clinical guards", () => {
  it("spaces points proportionally by real elapsed hours and excludes artifacts from Y-axis", () => {
    const data: Assessment[] = [
      makeAssessment({ id: "t0", recorded_at: "2026-12-01T00:00:00Z", tissue_spo2_pct: 96.0 }),
      makeAssessment({ id: "t1", recorded_at: "2026-12-01T00:02:00Z", tissue_spo2_pct: 95.5 }),
      makeAssessment({
        id: "art",
        recorded_at: "2026-12-02T00:00:00Z",
        tissue_spo2_pct: 15.0,
        is_artifact: true,
        artifact_reason: "Detached NIRS probe",
      }),
      makeAssessment({ id: "t2", recorded_at: "2026-12-03T00:00:00Z", tissue_spo2_pct: 80.0 }),
    ];

    const proj = buildTimeScaledProjection(data, "spo2", {
      left: 0,
      top: 0,
      width: 1000,
      height: 200,
    });

    expect(proj.points).toHaveLength(3);
    expect(proj.excluded).toHaveLength(1);
    expect(proj.excluded[0].kind).toBe("artifact");
    expect(proj.points[1].x).toBeLessThan(2);
    expect(Math.round(proj.excluded[0].x)).toBe(500);
    expect(proj.yMin).toBe(60);
  });

  it("computes live delta-T, flags probe artifacts, and title-cases ALL CAPS names", () => {
    expect(computeLiveDeltaT("34.5", "36.5")).toBe(2.0);
    expect(previewProbeArtifactWarning({ spo2: 22 })).toMatch(/detachment/i);
    expect(previewProbeArtifactWarning({ deltaT: 1.1, spo2: 95, doppler: 20 })).toBeNull();
    expect(formatClinicianName("MYSUR CHANIKYA")).toBe("Mysur Chanikya");
  });
});

describe("Interactive clinical UI components", () => {
  it("renders conformal uncertainty ribbon on Risk tab and toggles excluded artifact markers", () => {
    const data = [
      makeAssessment({
        id: "a1",
        recorded_at: "2026-12-01T00:00:00Z",
        risk_score: 0.12,
        risk_interval_low: 0.04,
        risk_interval_high: 0.25,
      }),
      makeAssessment({
        id: "art1",
        recorded_at: "2026-12-01T06:00:00Z",
        is_artifact: true,
        risk_score: null,
      }),
      makeAssessment({
        id: "a2",
        recorded_at: "2026-12-01T12:00:00Z",
        classification: "Venous Compromise",
        risk_band: "critical",
        risk_score: 0.84,
        risk_interval_low: 0.68,
        risk_interval_high: 0.96,
      }),
    ];

    render(<TimeScaledTrendChart assessments={data} />);
    expect(screen.queryByTestId("excluded-marker")).not.toBeInTheDocument();

    fireEvent.click(screen.getByRole("checkbox"));
    expect(screen.getAllByTestId("excluded-marker")).toHaveLength(1);

    fireEvent.click(screen.getByRole("tab", { name: "Conformal Risk" }));
    expect(screen.getByTestId("conformal-ribbon")).toBeInTheDocument();
    expect(screen.getByTestId("chart-readout").textContent).toContain("84%");
    expect(screen.getByTestId("chart-readout").textContent).toContain("68");
  });

  it("blocks alert acknowledgement until a structured action_code is chosen", () => {
    const alert: ClinicalAlert = {
      id: "al-1",
      patient_id: "p1",
      latest_assessment_id: "a2",
      severity: "critical",
      etiology: "Venous Compromise",
      summary: "Venous Compromise suspected (84%)",
      status: "open",
      occurrence_count: 2,
      first_triggered_at: "2026-12-01T12:00:00Z",
      last_triggered_at: "2026-12-01T12:05:00Z",
      acknowledged_by_id: null,
      acknowledged_at: null,
      action_code: null,
      action_note: null,
    };
    const onConfirm = vi.fn();

    render(
      <AlertAckModal alert={alert} pending={false} onCancel={vi.fn()} onConfirm={onConfirm} />
    );

    const confirmBtn = screen.getByRole("button", { name: /Confirm Acknowledgement/i });
    expect(confirmBtn).toBeDisabled();

    fireEvent.change(screen.getByLabelText(/Mandatory Bedside Action Code/i), {
      target: { value: "attending_notified" },
    });
    expect(confirmBtn).not.toBeDisabled();

    fireEvent.click(confirmBtn);
    expect(onConfirm).toHaveBeenCalledWith("attending_notified", "");
  });
});

describe("API client single-flight refresh rotation", () => {
  it("rotates refresh token automatically on 401 and retries request once", async () => {
    setSessionTokens({
      access_token: "expired-access",
      refresh_token: "rt-1",
      token_type: "bearer",
      expires_in: 900,
      user: {
        id: "u1",
        ward_id: "w1",
        ward_name: "ICU",
        is_sandbox: false,
        full_name: "Dr. Test",
        email: "doc@hospital.org",
        role: "Surgeon",
        phone_number: null,
      },
    });
    __setMemoryAccessTokenForTest("expired-access");

    const fetchMock = vi
      .spyOn(globalThis, "fetch")
      .mockResolvedValueOnce(new Response(JSON.stringify({ detail: "Expired" }), { status: 401 }))
      .mockResolvedValueOnce(
        new Response(
          JSON.stringify({
            access_token: "fresh-access",
            refresh_token: "rt-2",
            token_type: "bearer",
            expires_in: 900,
            user: {
              id: "u1",
              ward_id: "w1",
              ward_name: "ICU",
              is_sandbox: false,
              full_name: "Dr. Test",
              email: "doc@hospital.org",
              role: "Surgeon",
              phone_number: null,
            },
          }),
          { status: 200 }
        )
      )
      .mockResolvedValueOnce(new Response(JSON.stringify([]), { status: 200 }));

    const patients = await api.listPatients();
    expect(patients).toEqual([]);
    expect(fetchMock).toHaveBeenCalledTimes(3);
  });
});

describe("AuthGate isolated forms & password toggle", () => {
  it("uses current-password without minLength on Sign In and toggles visibility cleanly", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(JSON.stringify({ status: "ok", version: "2.0.0-alpha.1" }), {
        status: 200,
        headers: { "Content-Type": "application/json" },
      })
    );
    try {
      render(<AuthGate onAuthenticated={() => {}} />);
      const pwdInput = screen.getByPlaceholderText("Enter your password") as HTMLInputElement;
      expect(pwdInput.getAttribute("autocomplete")).toBe("current-password");
      expect(pwdInput.hasAttribute("minlength")).toBe(false);
      expect(pwdInput.type).toBe("password");

      fireEvent.click(screen.getByRole("button", { name: "Show password" }));
      expect(pwdInput.type).toBe("text");

      fireEvent.click(screen.getByRole("button", { name: /Create New Ward/i }));
      expect(screen.getByRole("dialog")).toBeInTheDocument();
      expect(screen.getByPlaceholderText("Enter your password")).toBeInTheDocument();
      const newPwd = screen.getByPlaceholderText("Minimum 12 characters") as HTMLInputElement;
      expect(newPwd.getAttribute("autocomplete")).toBe("new-password");
      expect(newPwd.getAttribute("minlength")).toBe("12");
      fireEvent.click(screen.getByRole("button", { name: "Close" }));
      expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    } finally {
      fetchSpy.mockRestore();
    }
  });
});

describe("ProfilePanel validation & appearance switch", () => {
  it("blocks mismatched password change and invokes theme toggle", async () => {
    vi.spyOn(api, "listSessions").mockResolvedValue([]);
    const onTheme = vi.fn();
    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    render(
      <QueryClientProvider client={qc}>
        <ProfilePanel
          user={{
            id: "u1",
            ward_id: "w1",
            ward_name: "OMFS ICU",
            is_sandbox: true,
            full_name: "MYSUR CHANIKYA",
            email: "admin@ward.org",
            role: "Admin",
            phone_number: null,
          }}
          theme="light"
          onThemeChange={onTheme}
          onProfileUpdated={vi.fn()}
          onSignOut={vi.fn()}
        />
      </QueryClientProvider>
    );

    expect(screen.getByDisplayValue("Mysur Chanikya")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: /OLED ICU Night/i }));
    expect(onTheme).toHaveBeenCalledWith("dark");

    fireEvent.change(screen.getByPlaceholderText("Enter current password"), {
      target: { value: "CurrentPass#2026" },
    });
    fireEvent.change(screen.getByPlaceholderText("Minimum 12 characters"), {
      target: { value: "NewStrongPass#2026" },
    });
    fireEvent.change(screen.getByPlaceholderText("Repeat new password"), {
      target: { value: "DifferentPass#2026" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Update Password" }));

    expect(await screen.findByText(/do not match/i)).toBeInTheDocument();
  });
});

describe("Milestone 9 clinical utilities", () => {
  it("computes two-word initials, accurate zero-reading status, and safe CSV cells", () => {
    expect(getInitials("Mysur Chanikya")).toBe("MC");
    expect(getInitials("Dr. Meera Nair")).toBe("MN");

    const awaiting = derivePatientStatus({
      id: "p1",
      ward_id: "w1",
      mrn: "SBX-1",
      full_name: "Case A",
      age: 50,
      flap_type: "ALT",
      reconstruction_site: "Jaw",
      surgery_completed_at: "2026-12-09T00:00:00Z",
      check_interval_hours: 1,
      is_discharged: false,
      latest_assessment_at: null,
      open_alert_count: 0,
    });
    expect(awaiting.key).toBe("baseline");
    expect(awaiting.label).toBe("Awaiting Baseline");

    const overdue = derivePatientStatus({
      id: "p2",
      ward_id: "w1",
      mrn: "SBX-2",
      full_name: "Case B",
      age: 50,
      flap_type: "ALT",
      reconstruction_site: "Jaw",
      surgery_completed_at: "2026-12-09T00:00:00Z",
      check_interval_hours: 1,
      is_discharged: false,
      latest_assessment_at: "2026-12-09T01:00:00Z",
      latest_risk_band: "normal",
      is_overdue: true,
      open_alert_count: 0,
    });
    expect(overdue.key).toBe("overdue");
    expect(escapeCsvCell("=SUM(A1:A2)")).toBe("'=SUM(A1:A2)");
  });
});

describe("VisionReticleCapture clinical USB camera selector", () => {
  it("renders camera source selector and plain-English controls", () => {
    render(<VisionReticleCapture onVisionPassed={vi.fn()} />);
    expect(screen.getByLabelText("Camera Source")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Open Camera/i })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Detect USB Cameras/i })).toBeInTheDocument();
  });
});

describe("HL7 FHIR R4 Bundle export", () => {
  it("exports Patient and Observation resources with entered-in-error mapping", () => {
    const bundle = buildFhirR4PatientBundle(
      {
        id: "p1",
        ward_id: "w1",
        mrn: "MRN-101",
        full_name: "Test Patient",
        age: 54,
        flap_type: "Radial Forearm Free Flap",
        reconstruction_site: "Left Buccal Mucosa",
        surgery_completed_at: "2026-12-10T00:00:00Z",
        check_interval_hours: 1,
        is_discharged: false,
        latest_assessment_at: "2026-12-10T02:00:00Z",
        open_alert_count: 0,
      },
      [
        makeAssessment({ id: "a1", tissue_spo2_pct: 95.0, entered_in_error: false }),
        makeAssessment({ id: "a2", entered_in_error: true, void_reason: "Typo entry" }),
      ]
    ) as { resourceType: string; type: string; entry: Array<{ resource: Record<string, unknown> }> };

    expect(bundle.resourceType).toBe("Bundle");
    expect(bundle.type).toBe("collection");
    expect(bundle.entry).toHaveLength(3);
    expect(bundle.entry[0].resource.resourceType).toBe("Patient");
    expect(bundle.entry[1].resource.status).toBe("final");
    expect(bundle.entry[2].resource.status).toBe("entered-in-error");
  });
});

describe("ProfilePanel Delete Account modal guard", () => {
  it("requires password and DELETE confirmation before calling deleteAccount", async () => {
    vi.spyOn(api, "listSessions").mockResolvedValue([]);
    const delSpy = vi
      .spyOn(api, "deleteAccount")
      .mockResolvedValue({ deleted: true, revoked_sessions: 1, audit_preserved: true });
    const onSignOut = vi.fn();
    const qc = new QueryClient({ defaultOptions: { queries: { retry: false } } });

    render(
      <QueryClientProvider client={qc}>
        <ProfilePanel
          user={{
            id: "u1",
            ward_id: "w1",
            ward_name: "OMFS ICU",
            is_sandbox: true,
            full_name: "Dr. Test",
            email: "admin@ward.org",
            role: "Admin",
            phone_number: null,
          }}
          theme="light"
          onThemeChange={vi.fn()}
          onProfileUpdated={vi.fn()}
          onSignOut={onSignOut}
        />
      </QueryClientProvider>
    );

    fireEvent.click(screen.getByRole("button", { name: /^Delete Account$/i }));
    const confirmBtn = screen.getByRole("button", { name: /Permanently Delete Account/i });
    expect(confirmBtn).toBeDisabled();

    fireEvent.change(screen.getByPlaceholderText("Confirm your password"), {
      target: { value: "StrongPass#2026" },
    });
    expect(confirmBtn).toBeDisabled();

    fireEvent.change(screen.getByPlaceholderText("DELETE"), {
      target: { value: "DELETE" },
    });
    expect(confirmBtn).not.toBeDisabled();

    fireEvent.click(confirmBtn);
    await vi.waitFor(() => {
      expect(delSpy).toHaveBeenCalledWith("StrongPass#2026");
      expect(onSignOut).toHaveBeenCalled();
    });
  });
});

