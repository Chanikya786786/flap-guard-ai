use flapguard_core::ValidatedVitals;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const FHIR_R4_VERSION: &str = "4.0.1";
pub const LOINC_SYSTEM: &str = "http://loinc.org";
pub const UCUM_SYSTEM: &str = "http://unitsofmeasure.org";
pub const FLAPGUARD_SYSTEM: &str = "https://flapguard.clinical/fhir/CodeSystem/perfusion-v3";

// Verified active LOINC quantitative codes (loinc.org audit Dec 23, 2026)
pub const LOINC_BODY_TEMP: &str = "8310-5";
pub const LOINC_OXIMETRY_SPO2: &str = "59408-5";
pub const LOINC_DOPPLER_FLOW_VELOCITY: &str = "11692-1";

/// Input snapshot for constructing a FHIR R4 transaction Bundle from an evaluated assessment.
#[derive(Debug, Clone)]
pub struct FhirAssessmentSnapshot {
    pub patient_id: String,
    pub actor_id: String,
    pub assessment_id: String,
    pub effective_epoch_ms: u64,
    pub validated_vitals: Option<ValidatedVitals>,
    pub flap_temp_c: Option<f64>,
    pub control_temp_c: Option<f64>,
    pub artifact_code: Option<String>,
    pub conformal_set: Vec<String>,
    pub ambiguous: bool,
    pub abstained_ood: bool,
    pub next_best_check: Option<String>,
    pub model_id: Option<String>,
    pub audit_seq: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SmartConfiguration {
    pub issuer: String,
    pub jwks_uri: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub grant_types_supported: Vec<String>,
    pub code_challenge_methods_supported: Vec<String>,
    pub token_endpoint_auth_methods_supported: Vec<String>,
    pub scopes_supported: Vec<String>,
    pub response_types_supported: Vec<String>,
    pub capabilities: Vec<String>,
}

/// Builds a SMART App Launch v2.2.0 `.well-known/smart-configuration` discovery document.
pub fn build_smart_configuration(base_url: &str) -> SmartConfiguration {
    let base = base_url.trim_end_matches('/');
    SmartConfiguration {
        issuer: base.to_owned(),
        jwks_uri: format!("{base}/.well-known/jwks.json"),
        authorization_endpoint: format!("{base}/oauth2/authorize"),
        token_endpoint: format!("{base}/oauth2/token"),
        grant_types_supported: vec![
            "authorization_code".to_owned(),
            "client_credentials".to_owned(),
        ],
        code_challenge_methods_supported: vec!["S256".to_owned()],
        token_endpoint_auth_methods_supported: vec!["private_key_jwt".to_owned()],
        scopes_supported: vec![
            "openid".to_owned(),
            "fhirUser".to_owned(),
            "launch".to_owned(),
            "launch/patient".to_owned(),
            "patient/Observation.rs".to_owned(),
            "user/Observation.crus".to_owned(),
            "user/RiskAssessment.crus".to_owned(),
            "user/DetectedIssue.crus".to_owned(),
        ],
        response_types_supported: vec!["code".to_owned()],
        capabilities: vec![
            "launch-ehr".to_owned(),
            "launch-standalone".to_owned(),
            "client-confidential-asymmetric".to_owned(),
            "sso-openid-connect".to_owned(),
            "permission-patient".to_owned(),
            "permission-user".to_owned(),
            "permission-v2".to_owned(),
            "context-ehr-patient".to_owned(),
        ],
    }
}

/// Builds an HL7 FHIR R4 (`4.0.1`) `CapabilityStatement` for `GET /fhir/metadata`.
pub fn build_capability_statement(base_url: &str, software_version: &str) -> Value {
    let base = base_url.trim_end_matches('/');
    json!({
        "resourceType": "CapabilityStatement",
        "id": "flapguard-v3-fhir-r4",
        "status": "active",
        "kind": "instance",
        "fhirVersion": FHIR_R4_VERSION,
        "format": ["application/fhir+json", "json"],
        "software": {
            "name": "FlapGuard v3 Clinical Perfusion Server",
            "version": software_version
        },
        "implementation": {
            "description": "Formally verified Rust + ONNX multimodal microvascular flap perfusion FHIR R4 gateway",
            "url": format!("{base}/fhir")
        },
        "rest": [{
            "mode": "server",
            "security": {
                "cors": true,
                "service": [{
                    "coding": [{
                        "system": "http://terminology.hl7.org/CodeSystem/restful-security-service",
                        "code": "SMART-on-FHIR",
                        "display": "SMART on FHIR"
                    }]
                }],
                "extension": [{
                    "url": "http://fhir-registry.smarthealthit.org/StructureDefinition/oauth-uris",
                    "extension": [
                        { "url": "authorize", "valueUri": format!("{base}/oauth2/authorize") },
                        { "url": "token", "valueUri": format!("{base}/oauth2/token") }
                    ]
                }]
            },
            "resource": [
                {
                    "type": "Observation",
                    "interaction": [{ "code": "read" }, { "code": "create" }, { "code": "search-type" }]
                },
                {
                    "type": "RiskAssessment",
                    "interaction": [{ "code": "read" }, { "code": "create" }, { "code": "search-type" }]
                },
                {
                    "type": "DetectedIssue",
                    "interaction": [{ "code": "read" }, { "code": "create" }]
                }
            ]
        }]
    })
}

/// Constructs an HL7 FHIR R4 (`4.0.1`) transaction `Bundle` for a single bedside assessment.
///
/// - Sensor-detachment artifacts emit a `DetectedIssue` documenting alarm suppression.
/// - Verified assessments emit LOINC-coded `Observation` entries plus a `RiskAssessment`
///   linked via `basis` references and tagged with the PQC audit sequence.
pub fn build_perfusion_fhir_bundle(snapshot: &FhirAssessmentSnapshot) -> Value {
    let patient_ref = format!("Patient/{}", snapshot.patient_id);
    let performer_ref = format!("Practitioner/{}", snapshot.actor_id);
    let mut entries: Vec<Value> = Vec::new();
    let mut basis_refs: Vec<Value> = Vec::new();

    if let Some(artifact) = &snapshot.artifact_code {
        let issue_id = format!("issue-{}", snapshot.assessment_id);
        entries.push(json!({
            "fullUrl": format!("urn:uuid:{issue_id}"),
            "resource": {
                "resourceType": "DetectedIssue",
                "id": issue_id,
                "status": "final",
                "code": {
                    "coding": [{
                        "system": FLAPGUARD_SYSTEM,
                        "code": artifact,
                        "display": format!("Sensor artifact suppressed: {artifact}")
                    }]
                },
                "severity": "moderate",
                "patient": { "reference": patient_ref },
                "author": { "reference": performer_ref },
                "detail": format!(
                    "Formally verified flapguard-core physiological gate suppressed false alarm (artifact={artifact}, audit_seq={}). Verify probe contact before escalation.",
                    snapshot.audit_seq
                )
            },
            "request": {
                "method": "POST",
                "url": "DetectedIssue"
            }
        }));
    } else if let Some(vitals) = snapshot.validated_vitals {
        if let Some(dt) = vitals.temp_delta_c {
            let obs_id = format!("obs-temp-{}", snapshot.assessment_id);
            let mut components = Vec::new();
            if let Some(ft) = snapshot.flap_temp_c {
                components.push(json!({
                    "code": {
                        "coding": [{ "system": LOINC_SYSTEM, "code": LOINC_BODY_TEMP, "display": "Body temperature" }],
                        "text": "Surgical flap surface temperature"
                    },
                    "valueQuantity": { "value": ft, "unit": "Cel", "system": UCUM_SYSTEM, "code": "Cel" }
                }));
            }
            if let Some(ct) = snapshot.control_temp_c {
                components.push(json!({
                    "code": {
                        "coding": [{ "system": LOINC_SYSTEM, "code": LOINC_BODY_TEMP, "display": "Body temperature" }],
                        "text": "Contralateral control skin temperature"
                    },
                    "valueQuantity": { "value": ct, "unit": "Cel", "system": UCUM_SYSTEM, "code": "Cel" }
                }));
            }
            components.push(json!({
                "code": {
                    "coding": [{ "system": FLAPGUARD_SYSTEM, "code": "temp-delta-c", "display": "Control-minus-flap temperature gradient" }]
                },
                "valueQuantity": { "value": dt, "unit": "Cel", "system": UCUM_SYSTEM, "code": "Cel" }
            }));

            let full_url = format!("urn:uuid:{obs_id}");
            basis_refs.push(json!({ "reference": full_url }));
            entries.push(json!({
                "fullUrl": full_url,
                "resource": {
                    "resourceType": "Observation",
                    "id": obs_id,
                    "status": "final",
                    "category": [{
                        "coding": [{
                            "system": "http://terminology.hl7.org/CodeSystem/observation-category",
                            "code": "vital-signs",
                            "display": "Vital Signs"
                        }]
                    }],
                    "code": {
                        "coding": [{ "system": LOINC_SYSTEM, "code": LOINC_BODY_TEMP, "display": "Body temperature" }],
                        "text": "Bilateral surgical flap vs control skin temperature"
                    },
                    "subject": { "reference": patient_ref },
                    "performer": [{ "reference": performer_ref }],
                    "component": components
                },
                "request": { "method": "POST", "url": "Observation" }
            }));
        }

        if let Some(spo2) = vitals.tissue_spo2_pct {
            let obs_id = format!("obs-spo2-{}", snapshot.assessment_id);
            let full_url = format!("urn:uuid:{obs_id}");
            basis_refs.push(json!({ "reference": full_url }));
            entries.push(json!({
                "fullUrl": full_url,
                "resource": {
                    "resourceType": "Observation",
                    "id": obs_id,
                    "status": "final",
                    "category": [{
                        "coding": [{
                            "system": "http://terminology.hl7.org/CodeSystem/observation-category",
                            "code": "vital-signs",
                            "display": "Vital Signs"
                        }]
                    }],
                    "code": {
                        "coding": [{
                            "system": LOINC_SYSTEM,
                            "code": LOINC_OXIMETRY_SPO2,
                            "display": "Oxygen saturation in Arterial blood by Pulse oximetry"
                        }],
                        "text": "Flap tissue oxygen saturation (NIRS/oximetry)"
                    },
                    "subject": { "reference": patient_ref },
                    "performer": [{ "reference": performer_ref }],
                    "valueQuantity": {
                        "value": spo2,
                        "unit": "%",
                        "system": UCUM_SYSTEM,
                        "code": "%"
                    }
                },
                "request": { "method": "POST", "url": "Observation" }
            }));
        }

        if let Some(doppler) = vitals.doppler_flow_cms {
            let obs_id = format!("obs-doppler-{}", snapshot.assessment_id);
            let full_url = format!("urn:uuid:{obs_id}");
            basis_refs.push(json!({ "reference": full_url }));
            entries.push(json!({
                "fullUrl": full_url,
                "resource": {
                    "resourceType": "Observation",
                    "id": obs_id,
                    "status": "final",
                    "category": [{
                        "coding": [{
                            "system": "http://terminology.hl7.org/CodeSystem/observation-category",
                            "code": "exam",
                            "display": "Exam"
                        }]
                    }],
                    "code": {
                        "coding": [{
                            "system": LOINC_SYSTEM,
                            "code": LOINC_DOPPLER_FLOW_VELOCITY,
                            "display": "Circulatory system Maximum blood flow velocity mean US.doppler"
                        }],
                        "text": "Microvascular flap pedicle Doppler velocity"
                    },
                    "subject": { "reference": patient_ref },
                    "performer": [{ "reference": performer_ref }],
                    "valueQuantity": {
                        "value": doppler,
                        "unit": "cm/s",
                        "system": UCUM_SYSTEM,
                        "code": "cm/s"
                    }
                },
                "request": { "method": "POST", "url": "Observation" }
            }));
        }

        let predictions: Vec<Value> = if snapshot.abstained_ood {
            vec![json!({
                "outcome": {
                    "coding": [{
                        "system": FLAPGUARD_SYSTEM,
                        "code": "abstain-out-of-distribution",
                        "display": "Abstained (Out-of-Distribution)"
                    }]
                },
                "rationale": "Input fell outside calibrated Mondrian conformal distribution; escalate to bedside exam."
            })]
        } else {
            snapshot
                .conformal_set
                .iter()
                .map(|cls| {
                    json!({
                        "outcome": {
                            "coding": [{
                                "system": FLAPGUARD_SYSTEM,
                                "code": cls,
                                "display": cls
                            }]
                        },
                        "qualitativeRisk": {
                            "coding": [{
                                "system": "http://terminology.hl7.org/CodeSystem/risk-probability",
                                "code": if cls == "Normal" { "low" } else { "high" }
                            }]
                        }
                    })
                })
                .collect()
        };

        let ra_id = format!("risk-{}", snapshot.assessment_id);
        let mitigation = snapshot.next_best_check.as_deref().map_or_else(
            || "Continue scheduled microvascular flap surveillance.".to_owned(),
            |chk| format!("Active sensing next-best-check recommended: {chk}"),
        );

        entries.push(json!({
            "fullUrl": format!("urn:uuid:{ra_id}"),
            "resource": {
                "resourceType": "RiskAssessment",
                "id": ra_id,
                "status": "final",
                "method": {
                    "coding": [{
                        "system": FLAPGUARD_SYSTEM,
                        "code": snapshot.model_id.as_deref().unwrap_or("flapguard-core-v3"),
                        "display": "FlapGuard v3 Multimodal Mondrian Conformal Engine"
                    }]
                },
                "subject": { "reference": patient_ref },
                "performer": { "reference": performer_ref },
                "basis": basis_refs,
                "prediction": predictions,
                "mitigation": mitigation,
                "note": [{
                    "text": format!(
                        "audit_seq={} | ambiguous={} | abstained_ood={} | effective_epoch_ms={}",
                        snapshot.audit_seq,
                        snapshot.ambiguous,
                        snapshot.abstained_ood,
                        snapshot.effective_epoch_ms
                    )
                }]
            },
            "request": { "method": "POST", "url": "RiskAssessment" }
        }));
    }

    json!({
        "resourceType": "Bundle",
        "id": format!("flapguard-bundle-{}", snapshot.assessment_id),
        "type": "transaction",
        "meta": {
            "tag": [{
                "system": FLAPGUARD_SYSTEM,
                "code": "flapguard-v3-pqc-audited",
                "display": format!("PQC Audit Sequence #{}", snapshot.audit_seq)
            }]
        },
        "entry": entries
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smart_configuration_exposes_pkce_s256_and_asymmetric_jwt() {
        let cfg = build_smart_configuration("https://icu.hospital.org/flapguard/");
        assert_eq!(cfg.issuer, "https://icu.hospital.org/flapguard");
        assert!(
            cfg.code_challenge_methods_supported
                .contains(&"S256".to_owned())
        );
        assert!(
            cfg.token_endpoint_auth_methods_supported
                .contains(&"private_key_jwt".to_owned())
        );
        assert!(cfg.capabilities.contains(&"permission-v2".to_owned()));
    }

    #[test]
    fn valid_assessment_builds_loinc_coded_fhir_r4_transaction_bundle() {
        let snap = FhirAssessmentSnapshot {
            patient_id: "SBX-102".to_owned(),
            actor_id: "dr-alden".to_owned(),
            assessment_id: "assess-1".to_owned(),
            effective_epoch_ms: 1_766_500_000_000,
            validated_vitals: Some(ValidatedVitals {
                temp_delta_c: Some(2.3),
                tissue_spo2_pct: Some(78.5),
                doppler_flow_cms: Some(9.2),
                modality_count: 3,
            }),
            flap_temp_c: Some(34.2),
            control_temp_c: Some(36.5),
            artifact_code: None,
            conformal_set: vec!["VenousCompromise".to_owned()],
            ambiguous: false,
            abstained_ood: false,
            next_best_check: None,
            model_id: Some("ort-multimodal-fp32:d21c121dc77c".to_owned()),
            audit_seq: 7,
        };

        let bundle = build_perfusion_fhir_bundle(&snap);
        assert_eq!(bundle["resourceType"], "Bundle");
        assert_eq!(bundle["type"], "transaction");
        let entries = bundle["entry"].as_array().expect("entries array");
        assert_eq!(entries.len(), 4); // 3 Observations + 1 RiskAssessment
        assert_eq!(
            entries[0]["resource"]["code"]["coding"][0]["code"],
            LOINC_BODY_TEMP
        );
        assert_eq!(
            entries[1]["resource"]["code"]["coding"][0]["code"],
            LOINC_OXIMETRY_SPO2
        );
        assert_eq!(
            entries[2]["resource"]["code"]["coding"][0]["code"],
            LOINC_DOPPLER_FLOW_VELOCITY
        );
        assert_eq!(entries[3]["resource"]["resourceType"], "RiskAssessment");
        assert_eq!(
            entries[3]["resource"]["basis"]
                .as_array()
                .expect("basis")
                .len(),
            3
        );
    }

    #[test]
    fn sensor_artifact_emits_detected_issue_instead_of_false_risk_assessment() {
        let snap = FhirAssessmentSnapshot {
            patient_id: "SBX-102".to_owned(),
            actor_id: "dr-alden".to_owned(),
            assessment_id: "assess-2".to_owned(),
            effective_epoch_ms: 1_766_500_001_000,
            validated_vitals: None,
            flap_temp_c: Some(36.0),
            control_temp_c: Some(36.5),
            artifact_code: Some("probable_nirs_detachment".to_owned()),
            conformal_set: Vec::new(),
            ambiguous: false,
            abstained_ood: false,
            next_best_check: None,
            model_id: None,
            audit_seq: 8,
        };

        let bundle = build_perfusion_fhir_bundle(&snap);
        let entries = bundle["entry"].as_array().expect("entries array");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0]["resource"]["resourceType"], "DetectedIssue");
        assert_eq!(
            entries[0]["resource"]["code"]["coding"][0]["code"],
            "probable_nirs_detachment"
        );
    }
}
