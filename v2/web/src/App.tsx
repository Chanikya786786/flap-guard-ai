import React, { useEffect, useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Activity,
  Bell,
  ClipboardList,
  FlaskConical,
  LogOut,
  Moon,
  Plus,
  ShieldCheck,
  Sun,
  Users,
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
import { PatientWorkspace } from "./components/PatientWorkspace";
import { formatClinicianName, formatHoursPostOp } from "./utils/clinical";

type NavTab = "ward" | "alerts" | "handoff" | "governance";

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
  const [tab, setTab] = useState<NavTab>("ward");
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
      const resolvedFlap =
        flapPreset === "Other / Custom" ? customFlap.trim() : flapPreset;
      if (resolvedFlap.length < 2) {
        throw new Error("Enter a custom free-flap name (e.g. DIEP, Scapular).");
      }
      return api.enrollPatient({
        mrn: mrn.trim(),
        full_name: pName.trim(),
        age: Number.parseInt(pAge, 10),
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
      void qc.invalidateQueries({ queryKey: ["patients"] });
    },
    onError: (err) => setEnrollErr(err instanceof Error ? err.message : "Enrollment failed."),
  });

  const seedMut = useMutation({
    mutationFn: () => api.seedSandbox(),
    onSuccess: () => void qc.invalidateQueries({ queryKey: ["patients"] }),
  });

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
          setTab("ward");
        }}
      />
    );
  }

  const patients: Patient[] = patientsQuery.data ?? [];
  const activePatient =
    patients.find((p) => p.id === selectedPatientId) ?? patients[0] ?? null;
  const openAlertCount = openAlertsQuery.data?.length ?? 0;

  return (
    <div className="app-shell">
      <header className="topbar">
        <div className="topbar-left">
          <img src="/logo.svg" alt="FlapGuard" className="brand-mark-sm" />
          <div>
            <div className="title-inline">
              <strong>FlapGuard</strong>
              <span className={`env-pill ${user.is_sandbox ? "sandbox" : "clinical"}`}>
                {user.is_sandbox ? "SANDBOX" : user.ward_name}
              </span>
            </div>
            <span className="muted-xs">
              {formatClinicianName(user.full_name)} &middot; {user.role}
            </span>
          </div>
        </div>

        <nav className="topbar-nav" aria-label="Primary">
          <button
            type="button"
            className={`nav-btn ${tab === "ward" ? "active" : ""}`}
            onClick={() => setTab("ward")}
          >
            <Users size={15} /> Ward
          </button>
          <button
            type="button"
            className={`nav-btn ${tab === "alerts" ? "active" : ""}`}
            onClick={() => setTab("alerts")}
          >
            <Bell size={15} /> Alerts
            {openAlertCount > 0 && <span className="badge-count">{openAlertCount}</span>}
          </button>
          <button
            type="button"
            className={`nav-btn ${tab === "handoff" ? "active" : ""}`}
            onClick={() => setTab("handoff")}
          >
            <ClipboardList size={15} /> SBAR
          </button>
          <button
            type="button"
            className={`nav-btn ${tab === "governance" ? "active" : ""}`}
            onClick={() => setTab("governance")}
          >
            <ShieldCheck size={15} /> Audit &amp; ML
          </button>
        </nav>

        <div className="topbar-right">
          <button
            type="button"
            className="icon-btn"
            title={theme === "dark" ? "Switch to Daylight Mode" : "Switch to OLED ICU Night Mode"}
            onClick={() => setTheme((t) => (t === "dark" ? "light" : "dark"))}
          >
            {theme === "dark" ? <Sun size={16} /> : <Moon size={16} />}
          </button>
          <button
            type="button"
            className="icon-btn"
            title="Sign Out"
            onClick={() => {
              void api.logout();
              setUser(null);
              qc.clear();
            }}
          >
            <LogOut size={16} />
          </button>
        </div>
      </header>

      <main className="main-content">
        {tab === "ward" && (
          <div className="ward-grid">
            <aside className="ward-sidebar panel">
              <div className="panel-head-row">
                <h3 className="panel-title">Ward ({patients.length})</h3>
                <button
                  type="button"
                  className="btn-primary-sm"
                  onClick={() => setShowEnroll(true)}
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
                  <FlaskConical size={14} /> Seed Synthetic Sandbox Cases
                </button>
              )}

              {patients.length === 0 ? (
                <div className="empty-state">
                  <Activity size={22} />
                  <p>No active free-flap patients in {user.ward_name}.</p>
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

            <section className="ward-detail">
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

        {tab === "alerts" && <AlertsPanel />}
        {tab === "handoff" && <HandoffPanel user={user} />}
        {tab === "governance" && <GovernancePanel user={user} />}
      </main>

      <footer className="app-footer">
        FlapGuard v2.0 &middot; Research Prototype (Not CDSCO/FDA/CE Cleared) &middot; MIT License &middot; Confirm all findings clinically at bedside.
      </footer>

      {showEnroll && (
        <div className="modal-backdrop" role="dialog" aria-modal="true" aria-label="Enroll Patient">
          <div className="modal-card">
            <h3>Enroll Free-Flap Patient</h3>
            <form
              className="stack-sm"
              onSubmit={(e) => {
                e.preventDefault();
                enrollMut.mutate();
              }}
            >
              <div className="grid-2">
                <label className="field">
                  <span>MRN / Hospital ID</span>
                  <input required minLength={2} value={mrn} onChange={(e) => setMrn(e.target.value)} placeholder="MRN-2026-105" />
                </label>
                <label className="field">
                  <span>Patient Full Name</span>
                  <input required minLength={2} value={pName} onChange={(e) => setPName(e.target.value)} placeholder="Full Name" />
                </label>
              </div>
              <div className="grid-3">
                <label className="field">
                  <span>Age (yrs)</span>
                  <input type="number" min={0} max={120} required value={pAge} onChange={(e) => setPAge(e.target.value)} />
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
                    required
                    minLength={2}
                    value={customFlap}
                    onChange={(e) => setCustomFlap(e.target.value)}
                    placeholder="e.g. DIEP, Latissimus Dorsi, Scapular"
                  />
                </label>
              )}
              <label className="field">
                <span>Reconstruction Site</span>
                <input
                  required
                  minLength={2}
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
