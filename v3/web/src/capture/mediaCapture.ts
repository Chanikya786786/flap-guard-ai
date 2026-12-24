export interface DualRoiRgbaSample {
  flapPatches: [number, number, number][];
  refPatches: [number, number, number][];
}

export const WEB_RPPG_GRID_SIDE = 4;
export const WEB_RPPG_PATCH_COUNT = WEB_RPPG_GRID_SIDE * WEB_RPPG_GRID_SIDE;

/**
 * Extracts a 4x4 central flap ROI and 4x4 peripheral reference skin ROI from an RGBA canvas frame.
 * Directly unit-testable without hardware cameras.
 */
export function extractDualRoiFromRgba(
  rgba: Uint8ClampedArray,
  width: number,
  height: number,
): DualRoiRgbaSample {
  const sampleRegion = (x0: number, y0: number, x1: number, y1: number): [number, number, number][] => {
    const patches: [number, number, number][] = [];
    const regionW = Math.max(WEB_RPPG_GRID_SIDE, x1 - x0);
    const regionH = Math.max(WEB_RPPG_GRID_SIDE, y1 - y0);
    const cellW = Math.max(1, Math.floor(regionW / WEB_RPPG_GRID_SIDE));
    const cellH = Math.max(1, Math.floor(regionH / WEB_RPPG_GRID_SIDE));

    for (let gy = 0; gy < WEB_RPPG_GRID_SIDE; gy += 1) {
      for (let gx = 0; gx < WEB_RPPG_GRID_SIDE; gx += 1) {
        let rSum = 0;
        let gSum = 0;
        let bSum = 0;
        let count = 0;
        const sx0 = Math.min(width - 1, Math.max(0, x0 + gx * cellW));
        const sy0 = Math.min(height - 1, Math.max(0, y0 + gy * cellH));
        const sx1 = Math.min(width, sx0 + cellW);
        const sy1 = Math.min(height, sy0 + cellH);

        for (let py = sy0; py < sy1; py += 1) {
          for (let px = sx0; px < sx1; px += 1) {
            const idx = (py * width + px) * 4;
            rSum += rgba[idx] ?? 0;
            gSum += rgba[idx + 1] ?? 0;
            bSum += rgba[idx + 2] ?? 0;
            count += 1;
          }
        }
        const inv = count > 0 ? 1 / count : 1;
        patches.push([rSum * inv, gSum * inv, bSum * inv]);
      }
    }
    return patches;
  };

  return {
    flapPatches: sampleRegion(
      Math.floor(width * 0.3),
      Math.floor(height * 0.3),
      Math.floor(width * 0.7),
      Math.floor(height * 0.7),
    ),
    refPatches: sampleRegion(
      Math.floor(width * 0.05),
      Math.floor(height * 0.05),
      Math.floor(width * 0.25),
      Math.floor(height * 0.25),
    ),
  };
}

/** Reorganizes frame-major samples into patch-major `[patch][frame][rgb]` tensors for Rust WASM AETHER rPPG. */
export function packSamplesForWasmRppg(samples: DualRoiRgbaSample[]): {
  flapPatchesRgb: number[][][];
  refPatchesRgb: number[][][];
} {
  const flapPatchesRgb: number[][][] = Array.from({ length: WEB_RPPG_PATCH_COUNT }, () => []);
  const refPatchesRgb: number[][][] = Array.from({ length: WEB_RPPG_PATCH_COUNT }, () => []);
  for (const frame of samples) {
    for (let p = 0; p < WEB_RPPG_PATCH_COUNT; p += 1) {
      flapPatchesRgb[p]?.push(frame.flapPatches[p] ?? [0, 0, 0]);
      refPatchesRgb[p]?.push(frame.refPatches[p] ?? [0, 0, 0]);
    }
  }
  return { flapPatchesRgb, refPatchesRgb };
}

/** Linear-interpolation downsampler converting browser AudioContext PCM (e.g. 48 kHz) to 16 kHz. */
export function resampleTo16kHz(samples: Float32Array, sourceSampleRate: number): number[] {
  const targetRate = 16000;
  if (samples.length === 0 || sourceSampleRate <= 0) return [];
  if (sourceSampleRate === targetRate) {
    return Array.from(samples);
  }
  const ratio = sourceSampleRate / targetRate;
  const outLen = Math.max(1, Math.floor(samples.length / ratio));
  const out: number[] = new Array(outLen);
  for (let i = 0; i < outLen; i += 1) {
    const srcPos = i * ratio;
    const i0 = Math.floor(srcPos);
    const i1 = Math.min(samples.length - 1, i0 + 1);
    const frac = srcPos - i0;
    const v0 = samples[i0] ?? 0;
    const v1 = samples[i1] ?? 0;
    out[i] = v0 + (v1 - v0) * frac;
  }
  return out;
}

/** Captures 90 frames (~3s at 30fps) from a live browser webcam + a Base64 JPEG snapshot. */
export async function captureLiveWebcamRppgAndPhoto(
  frameCount = 90,
  fps = 30,
): Promise<{
  flapPatchesRgb: number[][][];
  refPatchesRgb: number[][][];
  fps: number;
  photoJpegB64: string | null;
}> {
  if (typeof navigator === "undefined" || !navigator.mediaDevices?.getUserMedia) {
    throw new Error("Browser webcam MediaDevices API is unavailable in this environment");
  }
  const stream = await navigator.mediaDevices.getUserMedia({
    video: { width: { ideal: 320 }, height: { ideal: 240 }, frameRate: { ideal: fps } },
    audio: false,
  });

  const video = document.createElement("video");
  video.srcObject = stream;
  video.muted = true;
  video.playsInline = true;
  await video.play();

  const canvas = document.createElement("canvas");
  canvas.width = 160;
  canvas.height = 120;
  const ctx = canvas.getContext("2d", { willReadFrequently: true });
  if (!ctx) {
    stream.getTracks().forEach((t) => t.stop());
    throw new Error("2D canvas context unavailable");
  }

  const samples: DualRoiRgbaSample[] = [];
  let photoJpegB64: string | null = null;
  const intervalMs = Math.max(16, Math.round(1000 / fps));

  try {
    for (let i = 0; i < frameCount; i += 1) {
      ctx.drawImage(video, 0, 0, canvas.width, canvas.height);
      if (i === Math.floor(frameCount / 2)) {
        const dataUrl = canvas.toDataURL("image/jpeg", 0.85);
        photoJpegB64 = dataUrl.includes(",") ? (dataUrl.split(",")[1] ?? null) : null;
      }
      const imgData = ctx.getImageData(0, 0, canvas.width, canvas.height);
      samples.push(extractDualRoiFromRgba(imgData.data, canvas.width, canvas.height));
      await new Promise((r) => setTimeout(r, intervalMs));
    }
  } finally {
    stream.getTracks().forEach((t) => t.stop());
  }

  const packed = packSamplesForWasmRppg(samples);
  return { ...packed, fps, photoJpegB64 };
}

/** Captures 2 seconds of unprocessed live microphone audio and resamples to 16 kHz PCM for Rust WASM Doppler FFT. */
export async function captureLiveMicrophoneDoppler(durationMs = 2000): Promise<{
  sampleRateHz: number;
  pcm: number[];
}> {
  if (typeof navigator === "undefined" || !navigator.mediaDevices?.getUserMedia) {
    throw new Error("Browser microphone MediaDevices API is unavailable in this environment");
  }
  const stream = await navigator.mediaDevices.getUserMedia({
    audio: { echoCancellation: false, noiseSuppression: false, autoGainControl: false },
    video: false,
  });

  const audioCtx = new AudioContext();
  const source = audioCtx.createMediaStreamSource(stream);
  const chunks: Float32Array[] = [];
  const processor = audioCtx.createScriptProcessor(4096, 1, 1);
  processor.onaudioprocess = (ev) => {
    chunks.push(new Float32Array(ev.inputBuffer.getChannelData(0)));
  };
  source.connect(processor);
  processor.connect(audioCtx.destination);

  try {
    await new Promise((r) => setTimeout(r, durationMs));
  } finally {
    processor.disconnect();
    source.disconnect();
    stream.getTracks().forEach((t) => t.stop());
    await audioCtx.close();
  }

  const totalLen = chunks.reduce((acc, c) => acc + c.length, 0);
  const merged = new Float32Array(totalLen);
  let off = 0;
  for (const c of chunks) {
    merged.set(c, off);
    off += c.length;
  }
  return {
    sampleRateHz: 16000,
    pcm: resampleTo16kHz(merged, audioCtx.sampleRate),
  };
}
