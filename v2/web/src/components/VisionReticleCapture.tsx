import React, { useEffect, useRef, useState } from "react";
import { AlertTriangle, Camera, CheckCircle2, Upload, X } from "lucide-react";
import { api } from "../api/client";
import type { VisionAnalyzeResponse } from "../api/types";

interface Props {
  onVisionPassed: (res: VisionAnalyzeResponse | null) => void;
}

const DEFAULT_ROI = { x: 0.325, y: 0.325, w: 0.35, h: 0.35 };

function readFileAsDataUrl(file: File): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result || ""));
    reader.onerror = () => reject(new Error("Could not read image file."));
    reader.readAsDataURL(file);
  });
}

export const VisionReticleCapture: React.FC<Props> = ({ onVisionPassed }) => {
  const [flapDataUrl, setFlapDataUrl] = useState<string | null>(null);
  const [controlDataUrl, setControlDataUrl] = useState<string | null>(null);
  const [cameraActive, setCameraActive] = useState(false);
  const [videoReady, setVideoReady] = useState(false);
  const [analyzing, setAnalyzing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<VisionAnalyzeResponse | null>(null);

  const videoRef = useRef<HTMLVideoElement | null>(null);
  const streamRef = useRef<MediaStream | null>(null);

  const stopCamera = () => {
    streamRef.current?.getTracks().forEach((t) => t.stop());
    streamRef.current = null;
    setVideoReady(false);
    setCameraActive(false);
  };

  useEffect(() => {
    return () => {
      streamRef.current?.getTracks().forEach((t) => t.stop());
      streamRef.current = null;
    };
  }, []);

  useEffect(() => {
    if (!cameraActive || !streamRef.current || !videoRef.current) return;
    const videoEl = videoRef.current;
    videoEl.srcObject = streamRef.current;
    const onReady = () => {
      if (videoEl.videoWidth > 0 && videoEl.videoHeight > 0) {
        setVideoReady(true);
      }
    };
    videoEl.addEventListener("loadedmetadata", onReady);
    videoEl.addEventListener("canplay", onReady);
    void videoEl.play().catch(() => {
      setError("Browser blocked video preview autoplay. Use Upload Flap Photo instead.");
    });
    const timer = window.setTimeout(() => {
      if (videoEl.videoWidth === 0) {
        setError("Camera opened but no live video frames arrived (check camera shutter or switch to Upload Flap Photo).");
      }
    }, 3500);
    return () => {
      window.clearTimeout(timer);
      videoEl.removeEventListener("loadedmetadata", onReady);
      videoEl.removeEventListener("canplay", onReady);
    };
  }, [cameraActive]);

  const startCamera = async () => {
    setError(null);
    setVideoReady(false);
    if (!navigator.mediaDevices?.getUserMedia) {
      setError("Camera stream unavailable in this browser; upload a flap photograph instead.");
      return;
    }
    try {
      let stream: MediaStream;
      try {
        stream = await navigator.mediaDevices.getUserMedia({
          video: { facingMode: { ideal: "environment" }, width: { ideal: 1280 }, height: { ideal: 960 } },
        });
      } catch {
        stream = await navigator.mediaDevices.getUserMedia({ video: true });
      }
      streamRef.current = stream;
      setCameraActive(true);
    } catch {
      setError("No webcam detected or camera permission denied. Use Upload Flap Photo below.");
    }
  };

  const captureReticleFrame = () => {
    const v = videoRef.current;
    if (!v || v.videoWidth === 0) {
      setError("Camera frame is not ready yet. Check your webcam or upload a photo instead.");
      return;
    }
    const canvas = document.createElement("canvas");
    canvas.width = v.videoWidth;
    canvas.height = v.videoHeight;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    ctx.drawImage(v, 0, 0);
    const url = canvas.toDataURL("image/jpeg", 0.92);
    setFlapDataUrl(url);
    setResult(null);
    onVisionPassed(null);
    stopCamera();
  };

  const runQualityGate = async (flapUrl: string, controlUrl: string | null) => {
    setAnalyzing(true);
    setError(null);
    try {
      const res = await api.analyzeVision({
        flap_image_b64: flapUrl,
        flap_roi: DEFAULT_ROI,
        control_image_b64: controlUrl,
        control_roi: DEFAULT_ROI,
      });
      setResult(res);
      onVisionPassed(res.quality_passed ? res : null);
    } catch (err) {
      setError(err instanceof Error ? err.message : "Vision analysis failed.");
      setResult(null);
      onVisionPassed(null);
    } finally {
      setAnalyzing(false);
    }
  };

  const handleFile = async (e: React.ChangeEvent<HTMLInputElement>, target: "flap" | "control") => {
    const file = e.target.files?.[0];
    if (!file) return;
    try {
      const url = await readFileAsDataUrl(file);
      if (target === "flap") {
        setFlapDataUrl(url);
        setResult(null);
        setError(null);
        onVisionPassed(null);
      } else {
        setControlDataUrl(url);
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : "Failed to load image.");
    }
  };

  return (
    <div className="vision-box">
      <div className="panel-head-row">
        <div>
          <strong className="field-section-label">Guided Flap Color Check (Optional)</strong>
          <p className="muted-sm">
            Center flap tissue inside the 35% reticle. Pre-inference gate blocks blur, glare, and underexposure.
          </p>
        </div>
        {flapDataUrl && (
          <button
            type="button"
            className="btn-ghost-sm"
            onClick={() => {
              setFlapDataUrl(null);
              setControlDataUrl(null);
              setResult(null);
              setError(null);
              onVisionPassed(null);
            }}
          >
            <X size={14} /> Clear
          </button>
        )}
      </div>

      {cameraActive && (
        <div className="reticle-stage centered-stage">
          <video ref={videoRef} playsInline muted autoPlay className="reticle-media" />
          <div className="reticle-frame" aria-hidden="true">
            <span className="reticle-tag">
              {videoReady ? "Center Flap ROI (35%)" : "Connecting camera..."}
            </span>
          </div>
          <div className="reticle-controls">
            <button
              type="button"
              className="btn-primary"
              disabled={!videoReady}
              onClick={captureReticleFrame}
            >
              Capture Frame
            </button>
            <button type="button" className="btn-secondary" onClick={stopCamera}>
              Cancel
            </button>
          </div>
        </div>
      )}

      {!cameraActive && !flapDataUrl && (
        <div className="row-actions">
          <button type="button" className="btn-secondary" onClick={startCamera}>
            <Camera size={15} /> Open Guided Camera
          </button>
          <label className="btn-secondary file-btn">
            <Upload size={15} /> Upload Flap Photo
            <input type="file" accept="image/*" hidden onChange={(e) => handleFile(e, "flap")} />
          </label>
        </div>
      )}

      {flapDataUrl && !cameraActive && (
        <div className="vision-preview-grid">
          <div className="reticle-stage compact">
            <img src={flapDataUrl} alt="Captured flap tissue preview" className="reticle-media" />
            <div className="reticle-frame" aria-hidden="true">
              <span className="reticle-tag">ROI</span>
            </div>
          </div>

          <div className="vision-actions-col">
            <label className="btn-secondary file-btn">
              <Upload size={14} /> {controlDataUrl ? "Replace Control Skin" : "Add Adjacent Control Skin"}
              <input type="file" accept="image/*" hidden onChange={(e) => handleFile(e, "control")} />
            </label>
            <button
              type="button"
              className="btn-primary"
              disabled={analyzing}
              onClick={() => void runQualityGate(flapDataUrl, controlDataUrl)}
            >
              {analyzing ? "Running Quality Gate..." : "Run CIE-LAB Quality Gate"}
            </button>
          </div>
        </div>
      )}

      {error && <div className="banner banner-danger">{error}</div>}

      {result && (
        <div className={`banner ${result.quality_passed ? "banner-success" : "banner-warn"}`}>
          <div className="banner-title-row">
            {result.quality_passed ? <CheckCircle2 size={16} /> : <AlertTriangle size={16} />}
            <strong>
              {result.quality_passed
                ? "Image Quality Gate Passed (Linked to Assessment)"
                : "Image Quality Gate Rejected \u2014 Retake Required"}
            </strong>
          </div>
          {!result.quality_passed ? (
            <ul className="compact-list">
              {result.quality_issues.map((iss, idx) => (
                <li key={idx}>{iss}</li>
              ))}
            </ul>
          ) : (
            <div className="vision-metrics tabular">
              <span>Sharpness {result.blur_score.toFixed(0)}</span>
              <span>Glare {result.glare_pct.toFixed(1)}%</span>
              <span>Congestion {result.congestion_index?.toFixed(0) ?? "-"} / 100</span>
              <span>Pallor {result.pallor_index?.toFixed(0) ?? "-"} / 100</span>
              <span>
                CIE-LAB &Delta;a {result.delta_a?.toFixed(1)} &middot; &Delta;L {result.delta_l?.toFixed(1)}
              </span>
            </div>
          )}
          <p className="muted-sm">{result.advisory}</p>
        </div>
      )}
    </div>
  );
};
