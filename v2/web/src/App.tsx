import React, { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Activity,
  Bell,
  ChevronRight,
  ClipboardList,
  FlaskConical,
  LayoutDashboard,
  LogOut,
  Moon,
  Plus,
  ShieldCheck,
  Sun,
  UserCog,
  Users,
  X,
} from "lucide-react";
import {
  api,
  bindSessionInvalidatedHandler,
  getStoredRefreshToken,
  refreshSessionSingleFlight,
} from "./api/client";
import type { Patient, UserProfile } from "./api/types";
import { AlertsPanel } from "./components/AlertsPanel";
import { AuthGate } from "./components/AuthGate";
import { GovernancePanel } from "./components/GovernancePanel";
import { HandoffPanel } from "./components/HandoffPanel";
import { OverviewPanel } from "./components/OverviewPanel";
import { PatientWorkspace } from "./components/PatientWorkspace";
import { ProfilePanel } from "./components/ProfilePanel";
import { TeamPanel } from "./components/TeamPanel";
import { formatClinicianName, formatHoursPostOp } from "./utils/clinical";

type NavSection =
  | "overview"
  | "patients"
  | "alerts"
  | "handoffs"
  | "team"
  | "audit"
  | "profile";

const FLAP_PRESETS = [
  "Radial Forearm Free Flap",
  "Fibula Osteocutaneous Flap",
  "Anterolateral Thigh (ALT) Flap",
  "DCIA Flap",
  "Other / Custom",
];

export const App: React.FC = () => {
  const qc = useQueryClient();
  const [bootstrapping, setBootstrapping] = useState(true);
  const [user, setUser] = useState<UserProfile | null>(null);
  const [section, setSection] = useState<NavSection>("overview");
  const [selectedPatientId, setSelectedPatientId] = useState<string | null>(null);
  const [theme, setTheme] = useState<"light" | "dark">(() =>
    window.localStorage.getItem("fg_v2_theme") === "dark" ? "dark" : "light"
  );

  // Enroll Patient Modal
  const [showEnroll, setShowEnroll] = useState(false);
  const [mrn, setMrn] = useState("");
  const [pName, setPName] = useState("");
  const [pAge, setPAge] = useState("52");
  const [flapPreset, setFlapPreset] = useState(FLAP_PRESETS[0]);
  const [customFlap, setCustomFlap] = useState("");
  const [site, setSite] = useState("");
  const [hoursPostOp, setHoursPostOp] = useState("0");
  const [intervalH, setIntervalH] = useState("1");
  const [enrollErr, setEnrollErr] = useState<string | null>(null);

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
    window.localStorage.setItem("fg_v2_theme", theme);
  }, [theme]);

  useEffect(() => {
    bindSessionInvalidatedHandler(() => {
      setUser(null);
      qc.clear();
    });
    const init = async () => {
      if (getStoredRefreshToken()) {
        const pair = await refreshSessionSingleFlight();
        if (pair) setUser(pair.user);
      }
      setBootstrapping(false);
    };
    void init();
  }, [qc]);

  const patientsQuery = useQuery({
    queryKey: ["patients"],
    queryFn: () => api.listPatients(),
    enabled: Boolean(user),
  });

  const openAlertsQuery = useQuery({
    queryKey: ["alerts", "open"],
    queryFn: () => api.listAlerts("open"),
    enabled: Boolean(user),
  });

  const enrollMut = useMutation({
    mutationFn: () => {
      if (mrn.trim().length < 2) throw new Error("Enter a valid MRN / Hospital ID (at least 2 characters).");
      if (pName.trim().length < 2) throw new Error("Enter the patient's full name.");
      const ageNum = Number.parseInt(pAge, 10);
      if (!Number.isFinite(ageNum) || ageNum < 0 || ageNum > 120) {
        throw new Error("Age must be between 0 and 120.");
      }
      const resolvedFlap = flapPreset === "Other / Custom" ? customFlap.trim() : flapPreset;
      if (resolvedFlap.length < 2) {
        throw new Error("Enter a custom free-flap name (e.g. DIEP, Scapular).");
      }
      if (site.trim().length < 2) {
        throw new Error("Enter the reconstruction site.");
      }
      return api.enrollPatient({
        mrn: mrn.trim(),
        full_name: pName.trim(),
        age: ageNum,
        flap_type: resolvedFlap,
        reconstruction_site: site.trim(),
        hours_post_op: Number.parseFloat(hoursPostOp) || 0,
        check_interval_hours: Number.parseInt(intervalH, 10) || 1,
      });
    },
    onSuccess: (created) => {
      setShowEnroll(false);
      setMrn("");
      setPName("");
      setSite("");
      setCustomFlap("");
      setEnrollErr(null);
      setSelectedPatientId(created.id);
      setSection("patients");
      void qc.invalidateQueries({ queryKey: ["patients"] });
    },
    onError: (err) => setEnrollErr(err instanceof Error ? err.message : "Enrollment failed."),
  });

  const seedMut = useMutation({
    mutationFn: () => api.seedSandbox(),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["patients"] }),
  });

  const handleSignOut = () => {
    void api.logout();
    setUser(null);
    qc.clear();
  };

  if (bootstrapping) {
    return (
      <div className="auth-shell">
        <p className="muted">Restoring secure ward session...</p>
      </div>
    );
  }

  if (!user) {
    return (
      <AuthGate
        onAuthenticated={(pair) => {
          setUser(pair.user);
          setSection("overview");
        }}
      />
    );
  }

  const patients: Patient[] = patientsQuery.data ?? [];
  const activePatient =
    patients.find((p) => p.id === selectedPatientId) ?? patients[0] ?? null;
  const openAlerts = openAlertsQuery.data ?? [];

  return (
    <div className="workspace-layout">
      {/* Clean Left Clinical Sidebar */}
      <aside className="sidebar" aria-label="Ward Navigation">
        <div className="sidebar-brand">
          <img src="/logo.svg" alt="FlapGuard" className="brand-mark-sm" />
          <div className="sidebar-brand-text">
            <div className="title-inline">
              <strong>FlapGuard</strong>
              <span className={`env-pill ${user.is_sandbox ? "sandbox" : "clinical"}`}>
                {user.is_sandbox ? "SANDBOX" : "LIVE"}
              </span>
            </div>
            <span className="muted-xs truncate">{user.ward_name}</span>
          </div>
        </div>

        <nav className="sidebar-nav">
          <div className="nav-group-label">Clinical</div>
          <button
            type="button"
            className={`side-nav-btn ${section === "overview" ? "active" : ""}`}
            onClick={() => setSection("overview")}
          >
            <LayoutDashboard size={16} />
            <span>Overview</span>
          </button>
          <button
            type="button"
            className={`side-nav-btn ${section === "patients" ? "active" : ""}`}
            onClick={() => setSection("patients")}
          >
            <Users size={16} />
            <span>Patients</span>
            <span className="side-count tabular">{patients.length}</span>
          </button>
          <button
            type="button"
            className={`side-nav-btn ${section === "alerts" ? "active" : ""}`}
            onClick={() => setSection("alerts")}
          >
            <Bell size={16} />
            <span>Alerts</span>
            {openAlerts.length > 0 && (
              <span className="badge-count tabular">{openAlerts.length}</span>
            )}
          </button>
          <button
            type="button"
            className={`side-nav-btn ${section === "handoffs" ? "active" : ""}`}
            onClick={() => setSection("handoffs")}
          >
            <ClipboardList size={16} />
            <span>Shift Handoffs</span>
          </button>

          <div className="nav-group-label" style={{ marginTop: 14 }}>Ward &amp; Compliance</div>
          <button
            type="button"
            className={`side-nav-btn ${section === "team" ? "active" : ""}`}
            onClick={() => setSection("team")}
          >
            <UserCog size={16} />
            <span>Team &amp; Access</span>
          </button>
          <button
            type="button"
            className={`side-nav-btn ${section === "audit" ? "active" : ""}`}
            onClick={() => setSection("audit")}
          >
            <ShieldCheck size={16} />
            <span>Audit &amp; Model</span>
          </button>
        </nav>

        {/* Pinned Account / Profile Footer */}
        <div className="sidebar-footer">
          <button
            type="button"
            className={`profile-chip-btn ${section === "profile" ? "active" : ""}`}
            onClick={() => setSection("profile")}
          >
            <span className="avatar-circle sm">
              {formatClinicianName(user.full_name).slice(0, 2).toUpperCase()}
            </span>
            <span className="profile-chip-meta">
              <strong className="truncate">{formatClinicianName(user.full_name)}</strong>
              <span className="muted-xs">{user.role} &middot; Profile</span>
            </span>
            <ChevronRight size={15} className="muted-icon" />
          </button>

          <div className="sidebar-util-row">
            <button
              type="button"
              className="util-btn"
              title={theme === "dark" ? "Daylight Mode" : "OLED ICU Night Mode"}
              onClick={() => setTheme((t) => (t === "dark" ? "light" : "dark"))}
            >
              {theme === "dark" ? <Sun size={15} /> : <Moon size={15} />}
              <span>{theme === "dark" ? "Daylight" : "ICU Night"}</span>
            </button>
            <button
              type="button"
              className="util-btn"
              title="Sign Out"
              onClick={handleSignOut}
            >
              <LogOut size={15} />
              <span>Sign Out</span>
            </button>
          </div>
        </div>
      </aside>

      {/* Main Content Stage */}
      <div className="workspace-main">
        <main className="main-stage">
          {section === "overview" && (
            <OverviewPanel
              user={user}
              patients={patients}
              openAlerts={openAlerts}
              onOpenPatient={(id) => {
                setSelectedPatientId(id);
                setSection("patients");
              }}
              onOpenAlerts={() => setSection("alerts")}
              onOpenEnroll={() => {
                setEnrollErr(null);
                setShowEnroll(true);
              }}
              onSeedSandbox={() => seedMut.mutate()}
              seeding={seedMut.isPending}
            />
          )}

          {section === "patients" && (
            <div className="patients-split">
              <aside className="patients-rail panel">
                <div className="panel-head-row">
                  <h2 className="panel-title">Patients ({patients.length})</h2>
                  <button
                    type="button"
                    className="btn-primary-sm"
                    onClick={() => {
                      setEnrollErr(null);
                      setShowEnroll(true);
                    }}
                  >
                    <Plus size={14} /> Enroll
                  </button>
                </div>

                {user.is_sandbox && (user.role === "Admin" || user.role === "Surgeon") && (
                  <button
                    type="button"
                    className="btn-secondary full-width"
                    disabled={seedMut.isPending}
                    onClick={() => seedMut.mutate()}
                  >
                    <FlaskConical size={14} /> Seed Sandbox Cases
                  </button>
                )}

                {patients.length === 0 ? (
                  <div className="empty-state">
                    <Activity size={22} />
                    <p>No active patients.</p>
                  </div>
                ) : (
                  <div className="patient-list">
                    {patients.map((p) => (
                      <button
                        key={p.id}
                        type="button"
                        className={`patient-row ${activePatient?.id === p.id ? "active" : ""}`}
                        onClick={() => setSelectedPatientId(p.id)}
                      >
                        <div className="patient-row-top">
                          <strong>{p.full_name}</strong>
                          <span className="muted-xs tabular">{p.mrn}</span>
                        </div>
                        <span className="muted-xs">
                          {p.flap_type} &mdash; {p.reconstruction_site}
                        </span>
                        <span className="muted-xs tabular">
                          {formatHoursPostOp(p.surgery_completed_at)} &middot; Q{p.check_interval_hours}h
                        </span>
                      </button>
                    ))}
                  </div>
                )}
              </aside>

              <section className="patients-detail">
                {activePatient ? (
                  <PatientWorkspace key={activePatient.id} patient={activePatient} user={user} />
                ) : (
                  <div className="panel empty-state">
                    <p>Enroll a free-flap patient to start time-scaled monitoring.</p>
                  </div>
                )}
              </section>
            </div>
          )}

          {section === "alerts" && <AlertsPanel patients={patients} />}
          {section === "handoffs" && <HandoffPanel user={user} />}
          {section === "team" && <TeamPanel user={user} />}
          {section === "audit" && <GovernancePanel user={user} />}
          {section === "profile" && (
            <ProfilePanel
              user={user}
              theme={theme}
              onThemeChange={setTheme}
              onProfileUpdated={(next) => setUser(next)}
              onSignOut={handleSignOut}
            />
          )}
        </main>

        <footer className="app-footer">
          FlapGuard v2.0 &middot; Research Prototype (Not CDSCO/FDA/CE Cleared) &middot; MIT License &middot; Confirm all findings clinically at bedside.
        </footer>
      </div>

      {/* Clean Enroll Patient Modal with Close Button & Inline Validation */}
      {showEnroll && (
        <div
          className="modal-backdrop"
          role="dialog"
          aria-modal="true"
          aria-label="Enroll Patient"
          onClick={(e) => {
            if (e.target === e.currentTarget) setShowEnroll(false);
          }}
        >
          <div className="modal-card">
            <div className="panel-head-row">
              <h3>Enroll Free-Flap Patient</h3>
              <button
                type="button"
                className="icon-btn"
                aria-label="Close"
                onClick={() => setShowEnroll(false)}
              >
                <X size={16} />
              </button>
            </div>
            <form
              noValidate
              className="stack-sm"
              onSubmit={(e) => {
                e.preventDefault();
                setEnrollErr(null);
                enrollMut.mutate();
              }}
            >
              <div className="grid-2">
                <label className="field">
                  <span>MRN / Hospital ID</span>
                  <input
                    value={mrn}
                    onChange={(e) => setMrn(e.target.value)}
                    placeholder="MRN-2026-105"
                  />
                </label>
                <label className="field">
                  <span>Patient Full Name</span>
                  <input
                    value={pName}
                    onChange={(e) => setPName(e.target.value)}
                    placeholder="Full Name"
                  />
                </label>
              </div>
              <div className="grid-3">
                <label className="field">
                  <span>Age (yrs)</span>
                  <input type="number" min={0} max={120} value={pAge} onChange={(e) => setPAge(e.target.value)} />
                </label>
                <label className="field">
                  <span>Hours Post-Op</span>
                  <input type="number" step="0.5" min={0} max={720} value={hoursPostOp} onChange={(e) => setHoursPostOp(e.target.value)} />
                </label>
                <label className="field">
                  <span>Check Interval (h)</span>
                  <input type="number" min={1} max={24} value={intervalH} onChange={(e) => setIntervalH(e.target.value)} />
                </label>
              </div>
              <label className="field">
                <span>Free-Flap Type</span>
                <select value={flapPreset} onChange={(e) => setFlapPreset(e.target.value)}>
                  {FLAP_PRESETS.map((f) => (
                    <option key={f} value={f}>{f}</option>
                  ))}
                </select>
              </label>
              {flapPreset === "Other / Custom" && (
                <label className="field">
                  <span>Custom Free-Flap Name</span>
                  <input
                    value={customFlap}
                    onChange={(e) => setCustomFlap(e.target.value)}
                    placeholder="e.g. DIEP, Latissimus Dorsi, Scapular"
                  />
                </label>
              )}
              <label className="field">
                <span>Reconstruction Site</span>
                <input
                  value={site}
                  onChange={(e) => setSite(e.target.value)}
                  placeholder="e.g. Right Mandibular Reconstruction"
                />
              </label>
              {enrollErr && <div className="banner banner-danger">{enrollErr}</div>}
              <div className="row-actions">
                <button type="submit" className="btn-primary" disabled={enrollMut.isPending}>
                  {enrollMut.isPending ? "Enrolling..." : "Enroll Patient"}
                </button>
                <button type="button" className="btn-secondary" onClick={() => setShowEnroll(false)}>
                  Cancel
                </button>
              </div>
            </form>
          </div>
        </div>
      )}
    </div>
  );
};
