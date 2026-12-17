/**
 * Pure client-side Video -> Captioned Animated GIF89a converter for Windows/Linux WebView.
 * Uses HTML5 <video> + <canvas> + 6x6x6 palette + LZW encoder (zero external ffmpeg required).
 */

export interface VideoToGifOptions {
  startSeconds: number;
  durationSeconds: number;
  fps: number;
  maxWidth: number;
  topCaption?: string;
  bottomCaption?: string;
  onProgress?: (pct: number) => void;
}

export interface VideoToGifOutput {
  fileName: string;
  base64: string;
  dataUrl: string;
  byteCount: number;
  frameCount: number;
  width: number;
  height: number;
}

function buildPalette256(): Uint8Array {
  const pal = new Uint8Array(768);
  let idx = 0;
  for (let r = 0; r < 6; r += 1) {
    for (let g = 0; g < 6; g += 1) {
      for (let b = 0; b < 6; b += 1) {
        pal[idx++] = Math.round((r * 255) / 5);
        pal[idx++] = Math.round((g * 255) / 5);
        pal[idx++] = Math.round((b * 255) / 5);
      }
    }
  }
  for (let i = 0; i < 40; i += 1) {
    const v = Math.round((i * 255) / 39);
    pal[idx++] = v;
    pal[idx++] = v;
    pal[idx++] = v;
  }
  return pal;
}

function quantizeFrame(rgba: Uint8ClampedArray): Uint8Array {
  const out = new Uint8Array(rgba.length / 4);
  for (let i = 0; i < out.length; i += 1) {
    const o = i * 4;
    out[i] = Math.min(5, Math.round((rgba[o] * 5) / 255)) * 36
      + Math.min(5, Math.round((rgba[o + 1] * 5) / 255)) * 6
      + Math.min(5, Math.round((rgba[o + 2] * 5) / 255));
  }
  return out;
}

function lzwEncode(indices: Uint8Array, minCodeSize = 8): number[] {
  const clearCode = 1 << minCodeSize;
  const eoiCode = clearCode + 1;
  let codeSize = minCodeSize + 1;
  let nextCode = eoiCode + 1;
  const dict = new Map<number, number>();
  const bytes: number[] = [];
  let bitBuf = 0;
  let bitCount = 0;
  const emit = (code: number) => {
    bitBuf |= code << bitCount;
    bitCount += codeSize;
    while (bitCount >= 8) {
      bytes.push(bitBuf & 0xff);
      bitBuf >>= 8;
      bitCount -= 8;
    }
  };
  emit(clearCode);
  let prefix = indices[0] ?? 0;
  for (let i = 1; i < indices.length; i += 1) {
    const k = indices[i];
    const key = (prefix << 8) | k;
    const hit = dict.get(key);
    if (hit !== undefined) {
      prefix = hit;
    } else {
      emit(prefix);
      if (nextCode < 4096) {
        dict.set(key, nextCode++);
        if (nextCode > (1 << codeSize) && codeSize < 12) codeSize += 1;
      } else {
        emit(clearCode);
        dict.clear();
        codeSize = minCodeSize + 1;
        nextCode = eoiCode + 1;
      }
      prefix = k;
    }
  }
  emit(prefix);
  emit(eoiCode);
  if (bitCount > 0) bytes.push(bitBuf & 0xff);
  return bytes;
}

function encodeGif89a(w: number, h: number, frames: Uint8Array[], delayCs: number): Uint8Array {
  const out: number[] = [0x47, 0x49, 0x46, 0x38, 0x39, 0x61];
  const u16 = (v: number) => out.push(v & 0xff, (v >> 8) & 0xff);
  u16(w);
  u16(h);
  out.push(0xf7, 0x00, 0x00, ...buildPalette256());
  out.push(0x21, 0xff, 0x0b, 0x4e, 0x45, 0x54, 0x53, 0x43, 0x41, 0x50, 0x45, 0x32, 0x2e, 0x30, 0x03, 0x01, 0x00, 0x00, 0x00);
  const delay = Math.max(4, Math.min(100, Math.round(delayCs)));
  for (const frame of frames) {
    out.push(0x21, 0xf9, 0x04, 0x04);
    u16(delay);
    out.push(0x00, 0x00, 0x2c, 0, 0, 0, 0);
    u16(w);
    u16(h);
    out.push(0x00, 0x08);
    const lzw = lzwEncode(frame, 8);
    for (let i = 0; i < lzw.length; i += 255) {
      const len = Math.min(255, lzw.length - i);
      out.push(len, ...lzw.slice(i, i + len));
    }
    out.push(0x00);
  }
  out.push(0x3b);
  return new Uint8Array(out);
}

function drawCaption(ctx: CanvasRenderingContext2D, text: string, w: number, y: number, baseline: CanvasTextBaseline) {
  const clean = text.trim().toUpperCase();
  if (!clean) return;
  const fs = Math.max(15, Math.min(32, Math.round(w * 0.068)));
  ctx.font = `900 ${fs}px Impact, "Arial Black", sans-serif`;
  ctx.textAlign = "center";
  ctx.textBaseline = baseline;
  ctx.lineWidth = Math.max(3, Math.round(fs * 0.16));
  ctx.strokeStyle = "#000000";
  ctx.fillStyle = "#ffffff";
  ctx.strokeText(clean, w / 2, y, w * 0.92);
  ctx.fillText(clean, w / 2, y, w * 0.92);
}

function bytesToBase64(bytes: Uint8Array): string {
  let bin = "";
  for (let i = 0; i < bytes.length; i += 0x8000) bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(bin);
}

export async function convertVideoFileToMemeGif(file: File, opts: VideoToGifOptions): Promise<VideoToGifOutput> {
  const url = URL.createObjectURL(file);
  try {
    const video = Object.assign(document.createElement("video"), { muted: true, playsInline: true, preload: "auto", src: url });
    await new Promise<void>((res, rej) => {
      video.onloadedmetadata = () => res();
      video.onerror = () => rej(new Error("Could not decode video metadata in WebView."));
    });
    const total = Number.isFinite(video.duration) && video.duration > 0.1 ? video.duration : 1;
    const start = Math.max(0, Math.min(opts.startSeconds, Math.max(0, total - 0.5)));
    const dur = Math.max(0.5, Math.min(29, Math.min(opts.durationSeconds, total - start)));
    const fps = Math.max(4, Math.min(12, opts.fps));
    const maxDim = Math.max(240, Math.min(640, opts.maxWidth));
    const scale = Math.min(1, maxDim / Math.max(video.videoWidth || 480, video.videoHeight || 360));
    const w = Math.max(64, Math.round(((video.videoWidth || 480) * scale) / 2) * 2);
    const h = Math.max(64, Math.round(((video.videoHeight || 360) * scale) / 2) * 2);
    const canvas = Object.assign(document.createElement("canvas"), { width: w, height: h });
    const ctx = canvas.getContext("2d", { willReadFrequently: true });
    if (!ctx) throw new Error("Canvas 2D context unavailable.");
    const frameCount = Math.max(2, Math.min(180, Math.round(dur * fps)));
    const frames: Uint8Array[] = [];
    for (let i = 0; i < frameCount; i += 1) {
      const target = Math.max(0, Math.min(total - 0.02, start + i / fps));
      if (Math.abs(video.currentTime - target) >= 0.001 || video.readyState < 2) {
        const waitForDataOnly = Math.abs(video.currentTime - target) < 0.001 && video.readyState < 2;
        await new Promise<void>((res, rej) => {
          const cleanup = () => {
            window.clearTimeout(timer);
            video.removeEventListener("seeked", onDone);
            video.removeEventListener("loadeddata", onDone);
            video.removeEventListener("error", onErr);
          };
          const onDone = () => {
            cleanup();
            res();
          };
          const onErr = () => {
            cleanup();
            rej(new Error("Video seek failed while extracting GIF frame."));
          };
          const timer = window.setTimeout(() => {
            cleanup();
            rej(new Error("Timed out waiting for video frame seek."));
          }, 5000);
          video.addEventListener("seeked", onDone);
          if (waitForDataOnly) video.addEventListener("loadeddata", onDone);
          video.addEventListener("error", onErr);
          video.currentTime = target;
        });
      }
      ctx.drawImage(video, 0, 0, w, h);
      if (opts.topCaption) drawCaption(ctx, opts.topCaption, w, 10, "top");
      if (opts.bottomCaption) drawCaption(ctx, opts.bottomCaption, w, h - 10, "bottom");
      frames.push(quantizeFrame(ctx.getImageData(0, 0, w, h).data));
      opts.onProgress?.((i + 1) / frameCount);
    }
    const gifBytes = encodeGif89a(w, h, frames, 100 / fps);
    const base64 = bytesToBase64(gifBytes);
    const stem = file.name.replace(/\.[^.]+$/, "").replace(/\s+/g, "-").toLowerCase() || "meme";
    return {
      fileName: `${stem}-entry.gif`, base64, dataUrl: `data:image/gif;base64,${base64}`,
      byteCount: gifBytes.byteLength, frameCount: frames.length, width: w, height: h,
    };
  } finally {
    URL.revokeObjectURL(url);
  }
}
