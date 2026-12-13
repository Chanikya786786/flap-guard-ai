import React, { useMemo, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  Activity,
  AlertTriangle,
  ArrowRight,
  Bell,
  CheckCircle2,
  Clock,
  FlaskConical,
  Plus,
  Search,
  ShieldCheck,
} from "lucide-react";
import { api } from "../api/client";
import type { ClinicalAlert, Patient, UserProfile } from "../api/types";
import {
  derivePatientStatus,
  formatClinicianName,
  formatHoursPostOp,
  formatShortTimestamp,
} from "../utils/clinical";

interface Props {
  user: UserProfile;
  patients: Patient[];
  openAlerts: ClinicalAlert[];
  onOpenPatient: (patientId: string) => void;
  onOpenAlerts: () => void;
  onOpenArchived: () => void;
  onOpenEnroll: () => void;
  onSeedSandbox: () => void;
  seeding: boolean;
}

export const OverviewPanel: React.FC<Props> = ({
  user,
  patients,
  openAlerts,
  onOpenPatient,
  onOpenAlerts,
  onOpenArchived,
  onOpenEnroll,
  onSeedSandbox,
  seeding,
}) => {
  const [search, setSearch] = useState("");

  const auditQuery = useQuery({
    queryKey: ["audit-verify"],
    queryFn: () => api.verifyAudit(),
    enabled: user.role === "Admin" || user.role === "Surgeon",
  });

  const activePatients = useMemo(() => patients.filter((p) => !p.is_discharged), [patients]);
  const archivedCount = patients.length - activePatients.length;

  const attentionCount = useMemo(
    () =>
      activePatients.filter((p) => {
        const st = derivePatientStatus(p).key;
        return st === "overdue" || st === "baseline" || st === "warning" || st === "critical";
      }).length,
    [activePatients]
  );

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!q) return activePatients;
    return activePatients.filter(
      (p) =>
        p.full_name.toLowerCase().includes(q) ||
        p.mrn.toLowerCase().includes(q) ||
        p.flap_type.toLowerCase().includes(q)
    );
  }, [activePatients, search]);

  const showSeedBtn =
    user.is_sandbox &&
    (user.role === "Admin" || user.role === "Surgeon") &&
    patients.length === 0;

  return (
    <div className="page-stack">
      <div className="page-header">
        <div>
          <div className="title-inline">
            <h1 className="page-title">Ward Overview</h1>
            <span className={`env-pill ${user.is_sandbox ? "sandbox" : "clinical"}`}>
              {user.is_sandbox ? "DEMO" : "CLINICAL"}
            </span>
          </div>
          <p className="muted-sm">
            {user.ward_name} &middot; Signed in as {formatClinicianName(user.full_name)} ({user.role})
          </p>
        </div>

        <div className="row-actions">
          <button type="button" className="btn-primary" onClick={onOpenEnroll}>
            <Plus size={15} /> Enroll Patient
          </button>
        </div>
      </div>

      <div className="kpi-grid">
        <div className="kpi-card">
          <div className="kpi-icon blue"><Activity size={18} /></div>
          <div>
            <div className="kpi-value tabular">{activePatients.length}</div>
            <div className="kpi-label">Active Patients</div>
          </div>
        </div>

        <button type="button" className="kpi-card clickable" onClick={onOpenAlerts}>
          <div className={`kpi-icon ${openAlerts.length > 0 ? "red" : "green"}`}>
            <Bell size={18} />
          </div>
          <div>
            <div className="kpi-value tabular">{openAlerts.length}</div>
            <div className="kpi-label">Open Clinical Alerts</div>
          </div>
        </button>

        <div className="kpi-card">
          <div className={`kpi-icon ${attentionCount > 0 ? "amber" : "green"}`}>
            <Clock size={18} />
          </div>
          <div>
            <div className="kpi-value tabular">{attentionCount}</div>
            <div className="kpi-label">Needs Check</div>
          </div>
        </div>

        <div className="kpi-card">
          <div className="kpi-icon green"><ShieldCheck size={18} /></div>
          <div>
            <div className="kpi-value tabular">
              {auditQuery.data ? (auditQuery.data.valid ? "Intact" : "Alert") : "Protected"}
            </div>
            <div className="kpi-label">
              {auditQuery.data
                ? `${auditQuery.data.checked_events} Verified Activity ${auditQuery.data.checked_events === 1 ? "Record" : "Records"}`
                : "Private Ward Active"}
            </div>
          </div>
        </div>
      </div>

      <div className="panel stack-md">
        <div className="panel-head-row">
          <div>
            <h2 className="panel-title">Active Free-Flap Patients</h2>
            <p className="muted-sm">Current status based on each patient&rsquo;s latest check.</p>
          </div>
          {activePatients.length > 0 && (
            <div className="search-box">
              <Search size={14} />
              <input
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                placeholder="Search name, MRN, flap..."
              />
            </div>
          )}
        </div>

        {activePatients.length === 0 ? (
          <div className="empty-state">
            <Activity size={26} />
            <p>
              {archivedCount > 0
                ? `All ${archivedCount} ${archivedCount === 1 ? "patient" : "patients"} in ${user.ward_name} ${archivedCount === 1 ? "is" : "are"} currently discharged.`
                : `No patients enrolled in ${user.ward_name} yet.`}
            </p>
            <div className="row-actions">
              {archivedCount > 0 ? (
                <>
                  <button type="button" className="btn-primary" onClick={onOpenArchived}>
                    View Archived Patients ({archivedCount}) <ArrowRight size={15} />
                  </button>
                  <button type="button" className="btn-secondary" onClick={onOpenEnroll}>
                    <Plus size={15} /> Enroll Patient
                  </button>
                </>
              ) : (
                <>
                  <button type="button" className="btn-primary" onClick={onOpenEnroll}>
                    <Plus size={15} /> Enroll First Patient
                  </button>
                  {showSeedBtn && (
                    <button type="button" className="btn-secondary" disabled={seeding} onClick={onSeedSandbox}>
                      <FlaskConical size={15} /> {seeding ? "Loading..." : "Load Sample Patients"}
                    </button>
                  )}
                </>
              )}
            </div>
          </div>
        ) : filtered.length === 0 ? (
          <div className="empty-state">
            <p>No patients match &ldquo;{search}&rdquo;.</p>
          </div>
        ) : (
          <div className="clean-table-wrap">
            <table className="clean-table">
              <thead>
                <tr>
                  <th>Patient</th>
                  <th>Flap &amp; Site</th>
                  <th>Post-Op</th>
                  <th>Last Check</th>
                  <th>Status</th>
                  <th />
                </tr>
              </thead>
              <tbody>
                {filtered.map((p) => {
                  const st = derivePatientStatus(p);
                  return (
                    <tr key={p.id}>
                      <td>
                        <strong>{p.full_name}</strong>
                        <div className="muted-xs tabular">
                          {p.mrn} &middot; {p.age}y &middot; Q{p.check_interval_hours}h
                        </div>
                      </td>
                      <td>
                        <div>{p.flap_type}</div>
                        <div className="muted-xs">{p.reconstruction_site}</div>
                      </td>
                      <td className="tabular">{formatHoursPostOp(p.surgery_completed_at)}</td>
                      <td className="tabular muted-xs">
                        {p.latest_assessment_at ? formatShortTimestamp(p.latest_assessment_at) : "None yet"}
                      </td>
                      <td>
                        <span className={`pill pill-${st.tone}`}>
                          {st.key === "normal" && <CheckCircle2 size={12} />}
                          {(st.key === "overdue" || st.key === "warning" || st.key === "critical") && (
                            <AlertTriangle size={12} />
                          )}
                          {st.label}
                        </span>
                      </td>
                      <td className="text-right">
                        <button
                          type="button"
                          className="btn-secondary-sm"
                          onClick={() => onOpenPatient(p.id)}
                        >
                          Open <ArrowRight size={13} />
                        </button>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
      </div>
    </div>
  );
};
