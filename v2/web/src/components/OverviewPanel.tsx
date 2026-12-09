import React from "react";
import { useQuery } from "@tanstack/react-query";
import {
  Activity,
  ArrowRight,
  Bell,
  CheckCircle2,
  FlaskConical,
  Plus,
  ShieldCheck,
  Users,
} from "lucide-react";
import { api } from "../api/client";
import type { ClinicalAlert, Patient, UserProfile } from "../api/types";
import { formatClinicianName, formatHoursPostOp } from "../utils/clinical";

interface Props {
  user: UserProfile;
  patients: Patient[];
  openAlerts: ClinicalAlert[];
  onOpenPatient: (patientId: string) => void;
  onOpenAlerts: () => void;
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
  onOpenEnroll,
  onSeedSandbox,
  seeding,
}) => {
  const membersQuery = useQuery({
    queryKey: ["ward-members"],
    queryFn: () => api.listMembers(),
  });

  const auditQuery = useQuery({
    queryKey: ["audit-verify"],
    queryFn: () => api.verifyAudit(),
    enabled: user.role === "Admin" || user.role === "Surgeon",
  });

  const activeMembers = (membersQuery.data ?? []).filter((m) => m.is_active).length;
  const alertByPatient = new Map<string, ClinicalAlert>();
  for (const al of openAlerts) {
    if (!alertByPatient.has(al.patient_id)) {
      alertByPatient.set(al.patient_id, al);
    }
  }

  return (
    <div className="page-stack">
      <div className="page-header">
        <div>
          <div className="title-inline">
            <h1 className="page-title">Ward Overview</h1>
            <span className={`env-pill ${user.is_sandbox ? "sandbox" : "clinical"}`}>
              {user.is_sandbox ? "SANDBOX" : "CLINICAL"}
            </span>
          </div>
          <p className="muted-sm">
            {user.ward_name} &middot; Signed in as {formatClinicianName(user.full_name)} ({user.role})
          </p>
        </div>

        <div className="row-actions">
          {user.is_sandbox && (user.role === "Admin" || user.role === "Surgeon") && (
            <button
              type="button"
              className="btn-secondary"
              disabled={seeding}
              onClick={onSeedSandbox}
            >
              <FlaskConical size={15} /> {seeding ? "Seeding..." : "Seed Sandbox Cases"}
            </button>
          )}
          <button type="button" className="btn-primary" onClick={onOpenEnroll}>
            <Plus size={15} /> Enroll Patient
          </button>
        </div>
      </div>

      <div className="kpi-grid">
        <div className="kpi-card">
          <div className="kpi-icon blue"><Activity size={18} /></div>
          <div>
            <div className="kpi-value tabular">{patients.length}</div>
            <div className="kpi-label">Active Monitored Flaps</div>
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
          <div className="kpi-icon slate"><Users size={18} /></div>
          <div>
            <div className="kpi-value tabular">{activeMembers || 1}</div>
            <div className="kpi-label">Active Ward Clinicians</div>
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
                ? `${auditQuery.data.checked_events} SHA-256 Audit Events`
                : "Tenant-Isolated Ward"}
            </div>
          </div>
        </div>
      </div>

      <div className="panel stack-md">
        <div className="panel-head-row">
          <div>
            <h2 className="panel-title">Active Free-Flap Patients</h2>
            <p className="muted-sm">Select a patient to view trends, record a bedside check, or review history.</p>
          </div>
        </div>

        {patients.length === 0 ? (
          <div className="empty-state">
            <Activity size={26} />
            <p>No active patients enrolled in {user.ward_name} yet.</p>
            <button type="button" className="btn-primary" onClick={onOpenEnroll}>
              <Plus size={15} /> Enroll First Patient
            </button>
          </div>
        ) : (
          <div className="clean-table-wrap">
            <table className="clean-table">
              <thead>
                <tr>
                  <th>Patient</th>
                  <th>Flap &amp; Site</th>
                  <th>Post-Op</th>
                  <th>Schedule</th>
                  <th>Status</th>
                  <th />
                </tr>
              </thead>
              <tbody>
                {patients.map((p) => {
                  const al = alertByPatient.get(p.id);
                  return (
                    <tr key={p.id}>
                      <td>
                        <strong>{p.full_name}</strong>
                        <div className="muted-xs tabular">
                          {p.mrn} &middot; {p.age}y
                        </div>
                      </td>
                      <td>
                        <div>{p.flap_type}</div>
                        <div className="muted-xs">{p.reconstruction_site}</div>
                      </td>
                      <td className="tabular">{formatHoursPostOp(p.surgery_completed_at)}</td>
                      <td className="tabular">Q{p.check_interval_hours}h</td>
                      <td>
                        {al ? (
                          <span className={`pill pill-${al.severity}`}>
                            {al.etiology}
                          </span>
                        ) : (
                          <span className="pill pill-normal">
                            <CheckCircle2 size={12} /> Stable / Monitoring
                          </span>
                        )}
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
