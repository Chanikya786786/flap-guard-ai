import React, { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { CheckCircle2, ClipboardList, Copy } from "lucide-react";
import { api } from "../api/client";
import type { UserProfile } from "../api/types";
import { formatShortTimestamp } from "../utils/clinical";

interface Props {
  user: UserProfile;
}

export const HandoffPanel: React.FC<Props> = ({ user }) => {
  const qc = useQueryClient();
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [errMsg, setErrMsg] = useState<string | null>(null);

  const listQuery = useQuery({
    queryKey: ["handoffs"],
    queryFn: () => api.listHandoffs(),
  });

  const createMut = useMutation({
    mutationFn: () => api.createHandoff(),
    onSuccess: () => {
      setErrMsg(null);
      void qc.invalidateQueries({ queryKey: ["handoffs"] });
    },
    onError: (err) => setErrMsg(err instanceof Error ? err.message : "Failed to create handoff."),
  });

  const signOffMut = useMutation({
    mutationFn: (id: string) => api.signOffHandoff(id),
    onSuccess: () => {
      setErrMsg(null);
      void qc.invalidateQueries({ queryKey: ["handoffs"] });
    },
    onError: (err) => setErrMsg(err instanceof Error ? err.message : "Sign-off failed."),
  });

  const handoffs = listQuery.data ?? [];

  const copySbar = async (id: string, text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      setCopiedId(id);
      setTimeout(() => setCopiedId(null), 2000);
    } catch {
      // ignore clipboard restriction
    }
  };

  return (
    <div className="panel stack-md">
      <div className="panel-head-row">
        <div>
          <h2 className="panel-title">SBAR Shift Handoff</h2>
          <p className="muted-sm">
            Locked medico-legal ward snapshot requiring incoming clinician sign-off (self-sign-off blocked).
          </p>
        </div>
        <button
          type="button"
          className="btn-primary"
          disabled={createMut.isPending}
          onClick={() => createMut.mutate()}
        >
          <ClipboardList size={15} /> {createMut.isPending ? "Locking..." : "Create SBAR Snapshot"}
        </button>
      </div>

      {errMsg && <div className="banner banner-danger">{errMsg}</div>}

      {handoffs.length === 0 ? (
        <p className="muted-sm">No shift handoff snapshots recorded yet.</p>
      ) : (
        <div className="stack-md">
          {handoffs.map((h) => {
            const isOutgoingSelf = h.outgoing_user_id === user.id;
            return (
              <div key={h.id} className="handoff-card">
                <div className="panel-head-row">
                  <div className="title-inline">
                    <span className={`pill ${h.acknowledged_at ? "pill-normal" : "pill-high"}`}>
                      {h.acknowledged_at ? "Signed Off" : "Awaiting Incoming Sign-Off"}
                    </span>
                    <span className="muted-xs tabular">{formatShortTimestamp(h.created_at)}</span>
                  </div>
                  <div className="row-actions">
                    <button
                      type="button"
                      className="btn-ghost-sm"
                      onClick={() => void copySbar(h.id, h.sbar_text)}
                    >
                      <Copy size={13} /> {copiedId === h.id ? "Copied" : "Copy SBAR"}
                    </button>
                    {!h.acknowledged_at && (
                      <button
                        type="button"
                        className="btn-primary"
                        disabled={isOutgoingSelf || signOffMut.isPending}
                        title={
                          isOutgoingSelf
                            ? "Incoming clinician must accept handoff"
                            : "Accept and sign off shift handoff"
                        }
                        onClick={() => signOffMut.mutate(h.id)}
                      >
                        <CheckCircle2 size={14} />{" "}
                        {isOutgoingSelf ? "Waiting for Incoming Clinician" : "Accept & Sign Off"}
                      </button>
                    )}
                  </div>
                </div>
                <pre className="sbar-pre">{h.sbar_text}</pre>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
};
