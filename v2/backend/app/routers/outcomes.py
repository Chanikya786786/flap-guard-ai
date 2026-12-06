from fastapi import APIRouter, Depends, HTTPException, status
from sqlalchemy import func, select
from sqlalchemy.ext.asyncio import AsyncSession

from app.audit import append_audit_event
from app.deps import AuthContext, get_current_context, get_session, require_roles
from app.ml_conformal import get_conformal_engine
from app.models import ClinicalOutcome, FlapAssessment, Patient
from app.schemas import CreateOutcomeRequest, ModelStatusResponse, OutcomeResponse

router = APIRouter(prefix="/api/v2", tags=["Verified Outcomes & Model Calibration"])


@router.post("/patients/{patient_id}/outcomes", response_model=OutcomeResponse, status_code=status.HTTP_201_CREATED)
async def record_verified_outcome(
    patient_id: str,
    body: CreateOutcomeRequest,
    ctx: AuthContext = Depends(require_roles("Admin", "Surgeon")),
    session: AsyncSession = Depends(get_session),
) -> OutcomeResponse:
    p_res = await session.execute(
        select(Patient).where(Patient.id == patient_id, Patient.ward_id == ctx.ward.id)
    )
    patient = p_res.scalar_one_or_none()
    if patient is None:
        raise HTTPException(status_code=status.HTTP_404_NOT_FOUND, detail="Patient not found in your ward.")

    if body.assessment_id is not None:
        a_res = await session.execute(
            select(FlapAssessment).where(
                FlapAssessment.id == body.assessment_id,
                FlapAssessment.patient_id == patient.id,
                FlapAssessment.ward_id == ctx.ward.id,
            )
        )
        if a_res.scalar_one_or_none() is None:
            raise HTTPException(status_code=status.HTTP_404_NOT_FOUND, detail="Linked assessment not found.")

    outcome = ClinicalOutcome(
        ward_id=ctx.ward.id,
        patient_id=patient.id,
        assessment_id=body.assessment_id,
        confirmed_diagnosis=body.confirmed_diagnosis,
        verification_method=body.verification_method,
        notes=body.notes.strip(),
        recorded_by_id=ctx.user.id,
    )
    session.add(outcome)
    await session.flush()
    await append_audit_event(
        session,
        ward_id=ctx.ward.id,
        actor_user_id=ctx.user.id,
        action="CLINICAL_OUTCOME_VERIFIED",
        resource_type="clinical_outcome",
        resource_id=outcome.id,
        detail=f"patient={patient.mrn}, diagnosis={body.confirmed_diagnosis}, method={body.verification_method}",
    )
    await session.commit()
    return OutcomeResponse.model_validate(outcome)


@router.get("/patients/{patient_id}/outcomes", response_model=list[OutcomeResponse])
async def list_patient_outcomes(
    patient_id: str,
    ctx: AuthContext = Depends(get_current_context),
    session: AsyncSession = Depends(get_session),
) -> list[OutcomeResponse]:
    p_res = await session.execute(
        select(Patient).where(Patient.id == patient_id, Patient.ward_id == ctx.ward.id)
    )
    if p_res.scalar_one_or_none() is None:
        raise HTTPException(status_code=status.HTTP_404_NOT_FOUND, detail="Patient not found in your ward.")
    res = await session.execute(
        select(ClinicalOutcome)
        .where(ClinicalOutcome.patient_id == patient_id, ClinicalOutcome.ward_id == ctx.ward.id)
        .order_by(ClinicalOutcome.recorded_at.desc())
    )
    return [OutcomeResponse.model_validate(o) for o in res.scalars().all()]


@router.get("/model/status", response_model=ModelStatusResponse)
async def get_model_status(
    ctx: AuthContext = Depends(get_current_context),
    session: AsyncSession = Depends(get_session),
) -> ModelStatusResponse:
    cnt_res = await session.execute(
        select(func.count(ClinicalOutcome.id)).where(ClinicalOutcome.ward_id == ctx.ward.id)
    )
    verified_count = int(cnt_res.scalar_one() or 0)
    st = get_conformal_engine().stats
    return ModelStatusResponse(
        model_version=st.model_version,
        dataset_basis=st.dataset_basis,
        calibration_n=st.calibration_n,
        test_n=st.test_n,
        nominal_coverage=st.nominal_coverage,
        empirical_coverage_90=st.empirical_coverage_90,
        mean_conformal_set_size=st.mean_conformal_set_size,
        test_accuracy=st.test_accuracy,
        test_brier_compromise=st.test_brier_compromise,
        verified_clinical_outcomes_count=verified_count,
        regulatory_notice=st.regulatory_notice,
    )
