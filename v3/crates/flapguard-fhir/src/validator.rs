use serde_json::{Value, json};

use crate::r4::{FhirAssessmentSnapshot, build_perfusion_fhir_bundle};

/// Enriches tissue oxygenation Observations (`59408-5`) with explicit NIRS regional tissue
/// oximetry `method` and microvascular free-flap `bodySite` coding so downstream EHRs never
/// conflate flap NIRS rSO2 with systemic arterial pulse oximetry.
pub fn enrich_nirs_flap_context(bundle: &mut Value) {
    let Some(entries) = bundle.get_mut("entry").and_then(Value::as_array_mut) else {
        return;
    };
    for entry in entries {
        let Some(res) = entry.get_mut("resource").and_then(Value::as_object_mut) else {
            continue;
        };
        if res.get("resourceType").and_then(Value::as_str) != Some("Observation") {
            continue;
        }
        let is_spo2 = res
            .get("code")
            .and_then(|c| c.get("coding"))
            .and_then(Value::as_array)
            .is_some_and(|arr| {
                arr.iter()
                    .any(|coding| coding.get("code").and_then(Value::as_str) == Some("59408-5"))
            });
        if is_spo2 {
            res.insert(
                "method".to_owned(),
                json!({
                    "coding": [{
                        "system": "http://snomed.info/sct",
                        "code": "448703006",
                        "display": "Near-infrared spectroscopy (NIRS) regional tissue oximetry"
                    }],
                    "text": "Near-infrared spectroscopy (NIRS) regional tissue oxygen saturation (rSO2)"
                }),
            );
            res.insert(
                "bodySite".to_owned(),
                json!({
                    "coding": [{
                        "system": "http://snomed.info/sct",
                        "code": "119189000",
                        "display": "Free flap surgical transfer site"
                    }],
                    "text": "Microvascular free tissue transfer flap island"
                }),
            );
        }
    }
}

/// Validates structural conformance of a FlapGuard HL7 FHIR R4 (`4.0.1`) transaction Bundle,
/// enforcing required fields across `Bundle`, `Observation`, `RiskAssessment` (`ras-1`/`ras-2`),
/// and `DetectedIssue` resources.
pub fn validate_fhir_r4_bundle(bundle: &Value) -> Result<(), Vec<String>> {
    let mut errors = Vec::new();

    if bundle.get("resourceType").and_then(Value::as_str) != Some("Bundle") {
        errors.push("Root resourceType must be 'Bundle'".to_owned());
    }
    if bundle.get("type").and_then(Value::as_str) != Some("transaction") {
        errors.push("Bundle.type must be 'transaction'".to_owned());
    }

    let Some(entries) = bundle.get("entry").and_then(Value::as_array) else {
        errors.push("Bundle.entry must be a non-empty array".to_owned());
        return Err(errors);
    };
    if entries.is_empty() {
        errors.push("Bundle.entry must contain at least one resource".to_owned());
    }

    for (idx, entry) in entries.iter().enumerate() {
        let Some(req) = entry.get("request").and_then(Value::as_object) else {
            errors.push(format!("entry[{idx}] missing required transaction request"));
            continue;
        };
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        if !matches!(method, "POST" | "PUT" | "DELETE" | "GET") {
            errors.push(format!("entry[{idx}].request.method invalid: '{method}'"));
        }
        if req
            .get("url")
            .and_then(Value::as_str)
            .is_none_or(|u| u.trim().is_empty())
        {
            errors.push(format!("entry[{idx}].request.url must be non-empty"));
        }

        let Some(res) = entry.get("resource").and_then(Value::as_object) else {
            errors.push(format!("entry[{idx}] missing resource object"));
            continue;
        };
        let rtype = res
            .get("resourceType")
            .and_then(Value::as_str)
            .unwrap_or("");
        match rtype {
            "Observation" => validate_observation(idx, res, &mut errors),
            "RiskAssessment" => validate_risk_assessment(idx, res, &mut errors),
            "DetectedIssue" => validate_detected_issue(idx, res, &mut errors),
            "" => errors.push(format!("entry[{idx}].resource missing resourceType")),
            _ => {}
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

fn validate_observation(
    idx: usize,
    res: &serde_json::Map<String, Value>,
    errors: &mut Vec<String>,
) {
    let status = res.get("status").and_then(Value::as_str).unwrap_or("");
    if !matches!(
        status,
        "registered" | "preliminary" | "final" | "amended" | "corrected" | "cancelled"
    ) {
        errors.push(format!(
            "entry[{idx}] Observation.status invalid: '{status}'"
        ));
    }
    if res
        .get("code")
        .and_then(|c| c.get("coding"))
        .and_then(Value::as_array)
        .is_none_or(Vec::is_empty)
    {
        errors.push(format!("entry[{idx}] Observation.code.coding required"));
    }
    if res
        .get("subject")
        .and_then(|s| s.get("reference"))
        .and_then(Value::as_str)
        .is_none_or(|r| !r.starts_with("Patient/"))
    {
        errors.push(format!(
            "entry[{idx}] Observation.subject.reference must reference Patient/"
        ));
    }
}

fn validate_risk_assessment(
    idx: usize,
    res: &serde_json::Map<String, Value>,
    errors: &mut Vec<String>,
) {
    let status = res.get("status").and_then(Value::as_str).unwrap_or("");
    if !matches!(
        status,
        "registered" | "preliminary" | "final" | "amended" | "corrected" | "cancelled"
    ) {
        errors.push(format!(
            "entry[{idx}] RiskAssessment.status invalid: '{status}'"
        ));
    }
    if res
        .get("subject")
        .and_then(|s| s.get("reference"))
        .and_then(Value::as_str)
        .is_none_or(|r| !r.starts_with("Patient/"))
    {
        errors.push(format!(
            "entry[{idx}] RiskAssessment.subject.reference must reference Patient/"
        ));
    }
    if let Some(preds) = res.get("prediction").and_then(Value::as_array) {
        for (p_idx, pred) in preds.iter().enumerate() {
            if let Some(prob) = pred.get("probabilityDecimal").and_then(Value::as_f64)
                && !(0.0..=1.0).contains(&prob)
            {
                errors.push(format!(
                    "entry[{idx}].prediction[{p_idx}].probabilityDecimal out of [0,1]: {prob}"
                ));
            }
        }
    }
}

fn validate_detected_issue(
    idx: usize,
    res: &serde_json::Map<String, Value>,
    errors: &mut Vec<String>,
) {
    let status = res.get("status").and_then(Value::as_str).unwrap_or("");
    if !matches!(status, "registered" | "preliminary" | "final" | "amended") {
        errors.push(format!(
            "entry[{idx}] DetectedIssue.status invalid: '{status}'"
        ));
    }
    if res
        .get("patient")
        .and_then(|s| s.get("reference"))
        .and_then(Value::as_str)
        .is_none_or(|r| !r.starts_with("Patient/"))
    {
        errors.push(format!(
            "entry[{idx}] DetectedIssue.patient.reference must reference Patient/"
        ));
    }
}

/// Builds, NIRS-enriches, and structurally validates an HL7 FHIR R4 transaction bundle.
pub fn build_validated_perfusion_fhir_bundle(
    snap: &FhirAssessmentSnapshot,
) -> Result<Value, Vec<String>> {
    let mut bundle = build_perfusion_fhir_bundle(snap);
    enrich_nirs_flap_context(&mut bundle);
    validate_fhir_r4_bundle(&bundle)?;
    Ok(bundle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flapguard_core::ValidatedVitals;

    #[test]
    fn validated_bundle_enriches_nirs_method_and_bodysite_and_passes_r4_rules() {
        let bundle = build_validated_perfusion_fhir_bundle(&FhirAssessmentSnapshot {
            patient_id: "BED-FHIR-99".to_owned(),
            actor_id: "practitioner/dr-chen".to_owned(),
            assessment_id: "BED-FHIR-99-1".to_owned(),
            effective_epoch_ms: 1_800_000_000_000,
            validated_vitals: Some(ValidatedVitals {
                temp_delta_c: Some(2.4),
                tissue_spo2_pct: Some(76.0),
                doppler_flow_cms: Some(9.0),
                modality_count: 3,
            }),
            flap_temp_c: Some(34.1),
            control_temp_c: Some(36.5),
            artifact_code: None,
            conformal_set: vec!["VenousCompromise".to_owned()],
            ambiguous: false,
            abstained_ood: false,
            next_best_check: Some("capture_video_rppg".to_owned()),
            model_id: Some("ort-multimodal-fp32:test".to_owned()),
            audit_seq: 1,
        })
        .expect("valid FHIR R4 bundle");

        let entries = bundle["entry"].as_array().expect("entries");
        let spo2_obs = entries
            .iter()
            .find(|e| e["resource"]["code"]["coding"][0]["code"] == "59408-5")
            .expect("SpO2 observation");
        assert!(
            spo2_obs["resource"]["method"]["text"]
                .as_str()
                .expect("method text")
                .contains("NIRS")
        );
        assert!(
            spo2_obs["resource"]["bodySite"]["text"]
                .as_str()
                .expect("bodySite text")
                .contains("flap")
        );

        // Corrupting Bundle.type MUST fail strict R4 validation
        let mut bad = bundle;
        bad["type"] = json!("invalid-type");
        assert!(validate_fhir_r4_bundle(&bad).is_err());
    }
}
