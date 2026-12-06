from fastapi import APIRouter, Depends, HTTPException, status

from app.deps import AuthContext, get_current_context
from app.schemas import VisionAnalyzeRequest, VisionAnalyzeResponse
from app.vision_gate import analyze_flap_image

router = APIRouter(prefix="/api/v2/vision", tags=["Guided Camera ROI Quality Gate"])


@router.post("/analyze", response_model=VisionAnalyzeResponse)
async def analyze_flap_photo(
    body: VisionAnalyzeRequest,
    _ctx: AuthContext = Depends(get_current_context),
) -> VisionAnalyzeResponse:
    try:
        res = analyze_flap_image(
            flap_image_b64=body.flap_image_b64,
            flap_roi=(body.flap_roi.x, body.flap_roi.y, body.flap_roi.w, body.flap_roi.h),
            control_image_b64=body.control_image_b64,
            control_roi=(body.control_roi.x, body.control_roi.y, body.control_roi.w, body.control_roi.h),
        )
    except ValueError as exc:
        raise HTTPException(status_code=status.HTTP_400_BAD_REQUEST, detail=str(exc)) from exc

    return VisionAnalyzeResponse(
        quality_passed=res.quality_passed,
        quality_issues=res.quality_issues,
        width=res.width,
        height=res.height,
        blur_score=res.blur_score,
        glare_pct=res.glare_pct,
        underexposed_pct=res.underexposed_pct,
        control_skin_used=res.control_skin_used,
        flap_lab=res.flap_lab,
        control_lab=res.control_lab,
        delta_l=res.delta_l,
        delta_a=res.delta_a,
        delta_b=res.delta_b,
        delta_e_76=res.delta_e_76,
        congestion_index=res.congestion_index,
        pallor_index=res.pallor_index,
        advisory=res.advisory,
    )
