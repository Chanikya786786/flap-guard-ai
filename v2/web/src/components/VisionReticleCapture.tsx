import React, { useCallback, useEffect, useRef, useState } from "react";
import { AlertTriangle, Camera, CheckCircle2, RefreshCw, Upload, X } from "lucide-react";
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
  const [streamVersion, setStreamVersion] = useState(0);
  const [cameras, setCameras] = useState<MediaDeviceInfo[]>([]);
  const [selectedCameraId, setSelectedCameraId] = useState<string>("");
  const [activeCameraLabel, setActiveCameraLabel] = useState<string>("");
  const [analyzing, setAnalyzing] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [result, setResult] = useState<VisionAnalyzeResponse | null>(null);

  const videoRef = useRef<HTMLVideoElement | null>(null);
  const streamRef = useRef<MediaStream | null>(null);

  const loadCameras = useCallback(async () => {
    if (!navigator.mediaDevices?.enumerateDevices) return;
    try {
      const devices = await navigator.mediaDevices.enumerateDevices();
      const videoInputs = devices.filter((d) => d.kind === "videoinput");
      setCameras(videoInputs);
    } catch {
      // Ignore enumeration errors before permission is granted
    }
  }, []);

  const stopCamera = useCallback(() => {
    streamRef.current?.getTracks().forEach((t) => t.stop());
    streamRef.current = null;
    setVideoReady(false);
    setCameraActive(false);
  }, []);

  useEffect(() => {
    void loadCameras();
    const md = navigator.mediaDevices;
    const onDeviceChange = () => void loadCameras();
    if (md?.addEventListener) {
      md.addEventListener("devicechange", onDeviceChange);
    }
    return () => {
      if (md?.removeEventListener) {
        md.removeEventListener("devicechange", onDeviceChange);
      }
      streamRef.current?.getTracks().forEach((t) => t.stop());
      streamRef.current = null;
    };
  }, [loadCameras]);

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
      setError("Browser blocked live preview. Use Upload Photo instead.");
    });
    const timer = window.setTimeout(() => {
      if (videoEl.videoWidth === 0) {
        setError("Camera connected but no video frames arrived. Check lens cover/cable or switch camera source.");
      }
    }, 3500);
    return () => {
      window.clearTimeout(timer);
      videoEl.removeEventListener("loadedmetadata", onReady);
      videoEl.removeEventListener("canplay", onReady);
    };
  }, [cameraActive, streamVersion]);

  const startCamera = async (deviceIdOverride?: string) => {
    setError(null);
    setVideoReady(false);
    if (!navigator.mediaDevices?.getUserMedia) {
      setError("Live camera is not available in this browser. Use Upload Photo instead.");
      return;
    }

    streamRef.current?.getTracks().forEach((t) => t.stop());
    streamRef.current = null;

    const targetId = deviceIdOverride !== undefined ? deviceIdOverride : selectedCameraId;

    try {
      let stream: MediaStream;
      if (targetId) {
        try {
          stream = await navigator.mediaDevices.getUserMedia({
            video: { deviceId: { exact: targetId }, width: { ideal: 1920 }, height: { ideal: 1080 } },
          });
        } catch {
          stream = await navigator.mediaDevices.getUserMedia({
            video: { deviceId: { exact: targetId } },
          });
        }
      } else {
        try {
          stream = await navigator.mediaDevices.getUserMedia({
            video: { facingMode: { ideal: "environment" }, width: { ideal: 1920 }, height: { ideal: 1080 } },
          });
        } catch {
          stream = await navigator.mediaDevices.getUserMedia({ video: true });
        }
      }

      streamRef.current = stream;
      const track = stream.getVideoTracks()[0];
      const activeId = track?.getSettings?.().deviceId ?? targetId;
      if (activeId) setSelectedCameraId(activeId);
      setActiveCameraLabel(track?.label || "Connected Camera");
      setCameraActive(true);
      setStreamVersion((v) => v + 1);
      await loadCameras();
    } catch {
      setError("No camera detected or permission denied. Plug in a USB camera or use Upload Photo below.");
    }
  };

  const handleCameraSelect = (nextId: string) => {
    setSelectedCameraId(nextId);
    if (cameraActive) {
      void startCamera(nextId);
    }
  };

  const captureReticleFrame = () => {
    const v = videoRef.current;
    if (!v || v.videoWidth === 0) {
      setError("Camera frame is not ready yet. Wait a moment or upload a photo instead.");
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
      setError(err instanceof Error ? err.message : "Photo color check failed.");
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
          <strong className="field-section-label">Flap Color Photo Check (Optional)</strong>
          <p className="muted-sm">
            Works with your laptop camera, any plug-and-play USB clinical/intraoral HD camera, or a photo upload. Center the flap inside the box.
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

      {/* Camera Source Picker (Built-in Webcam + External USB Clinical / HDMI-UVC HD Cameras) */}
      <div className="row-actions" style={{ alignItems: "center", flexWrap: "wrap" }}>
        <select
          className="inline-select"
          aria-label="Camera Source"
          value={selectedCameraId}
          onChange={(e) => handleCameraSelect(e.target.value)}
        >
          <option value="">Auto Camera (Default / USB HD)</option>
          {cameras.map((cam, idx) => (
            <option key={cam.deviceId || idx} value={cam.deviceId}>
              {cam.label || `Camera ${idx + 1} (Allow camera to view name)`}
            </option>
          ))}
        </select>
        <button
          type="button"
          className="btn-ghost-sm"
          title="Rescan plugged-in USB clinical cameras"
          onClick={() => void loadCameras()}
        >
          <RefreshCw size={13} /> Detect USB Cameras
        </button>
        {cameraActive && activeCameraLabel && (
          <span className="muted-xs">Active: {activeCameraLabel}</span>
        )}
      </div>

      {cameraActive && (
        <div className="reticle-stage centered-stage">
          <video ref={videoRef} playsInline muted autoPlay className="reticle-media" />
          <div className="reticle-frame" aria-hidden="true">
            <span className="reticle-tag">
              {videoReady ? "Center Flap Here" : "Connecting camera..."}
            </span>
          </div>
          <div className="reticle-controls">
            <button
              type="button"
              className="btn-primary"
              disabled={!videoReady}
              onClick={captureReticleFrame}
            >
              Capture Photo
            </button>
            <button type="button" className="btn-secondary" onClick={stopCamera}>
              Cancel
            </button>
          </div>
        </div>
      )}

      {!cameraActive && !flapDataUrl && (
        <div className="row-actions">
          <button type="button" className="btn-secondary" onClick={() => void startCamera()}>
            <Camera size={15} /> Open Camera
          </button>
          <label className="btn-secondary file-btn">
            <Upload size={15} /> Upload Photo
            <input type="file" accept="image/*" hidden onChange={(e) => handleFile(e, "flap")} />
          </label>
        </div>
      )}

      {flapDataUrl && !cameraActive && (
        <div className="vision-preview-grid">
          <div className="reticle-stage compact">
            <img src={flapDataUrl} alt="Captured flap tissue preview" className="reticle-media" />
            <div className="reticle-frame" aria-hidden="true">
              <span className="reticle-tag">Flap Area</span>
            </div>
          </div>

          <div className="vision-actions-col">
            <label className="btn-secondary file-btn">
              <Upload size={14} /> {controlDataUrl ? "Replace Normal Skin Photo" : "Add Normal Skin Photo (Optional)"}
              <input type="file" accept="image/*" hidden onChange={(e) => handleFile(e, "control")} />
            </label>
            <button
              type="button"
              className="btn-primary"
              disabled={analyzing}
              onClick={() => void runQualityGate(flapDataUrl, controlDataUrl)}
            >
              {analyzing ? "Checking Photo..." : "Check Photo Quality & Color"}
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
                ? "Photo Quality Passed (Attached to Check)"
                : "Photo Rejected \u2014 Please Retake"}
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
              <span>Darkness/Congestion {result.congestion_index?.toFixed(0) ?? "-"} / 100</span>
              <span>Paleness {result.pallor_index?.toFixed(0) ?? "-"} / 100</span>
              <span>
                Color Shift (LAB) &Delta;a {result.delta_a?.toFixed(1)} &middot; &Delta;L {result.delta_l?.toFixed(1)}
              </span>
            </div>
          )}
          <p className="muted-sm">{result.advisory}</p>
        </div>
      )}
    </div>
  );
};
