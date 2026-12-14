import { useEffect, useRef, useState } from "react";
import { ArrowUpRight, Copy, Download, Film, Image as ImageIcon, ShieldCheck } from "lucide-react";
import {
  buildXIntentUrl,
  renderShareCardToCanvas,
  sanitizeShareText,
  type CloakShareArtifact,
} from "../lib/cloakShare";
import { ExternalBrowserConfirmModal, Modal, SegmentedControl } from "./Controls";
import { CloudProviderLogo } from "./ProviderLogos";

type ShareFormat = "card" | "film";

function pickSupportedVideoMime(): string | null {
  if (typeof MediaRecorder === "undefined" || typeof HTMLCanvasElement === "undefined" || typeof HTMLCanvasElement.prototype.captureStream !== "function") {
    return null;
  }
  const candidates = ["video/webm;codecs=vp9", "video/webm;codecs=vp8", "video/webm", "video/mp4"];
  if (typeof MediaRecorder.isTypeSupported !== "function") return null;
  return candidates.find((m) => MediaRecorder.isTypeSupported(m)) ?? null;
}

function supportsVideoExport(): boolean {
  return pickSupportedVideoMime() !== null;
}

function triggerDownload(blob: Blob, filename: string) {
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = filename;
  document.body.appendChild(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1500);
}

export function CloakShareModal({
  artifact,
  onClose,
  onAnnounce,
}: {
  artifact: CloakShareArtifact | null;
  onClose: () => void;
  onAnnounce: (msg: string) => void;
}) {
  const reducedMotion = typeof window !== "undefined" && window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
  const [format, setFormat] = useState<ShareFormat>(reducedMotion ? "card" : "film");
  const [postText, setPostText] = useState("");
  const [busy, setBusy] = useState(false);
  const [statusNote, setStatusNote] = useState<string | null>(null);
  const [pendingXUrl, setPendingXUrl] = useState<string | null>(null);
  const [logoImg, setLogoImg] = useState<HTMLImageElement | null>(null);
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const svgHostRef = useRef<HTMLSpanElement | null>(null);
  const unmountedRef = useRef(false);
  const exportRafRef = useRef(0);
  const activeRecorderRef = useRef<MediaRecorder | null>(null);

  useEffect(() => {
    unmountedRef.current = false;
    return () => {
      unmountedRef.current = true;
      if (exportRafRef.current) cancelAnimationFrame(exportRafRef.current);
      try { if (activeRecorderRef.current?.state === "recording") activeRecorderRef.current.stop(); } catch { /* ignore */ }
    };
  }, []);

  useEffect(() => {
    if (!artifact) return;
    setPostText(artifact.defaultPostText);
    setStatusNote(null);
    setFormat(reducedMotion ? "card" : "film");
  }, [artifact, reducedMotion]);

  // Offline-serialize the exact provider SVG logo into a local data-URL Image for canvas rendering.
  useEffect(() => {
    setLogoImg(null);
    if (!artifact?.providerId) return;
    const svg = svgHostRef.current?.querySelector("svg");
    if (!svg) return;
    const clone = svg.cloneNode(true) as SVGSVGElement;
    clone.setAttribute("xmlns", "http://www.w3.org/2000/svg");
    clone.setAttribute("width", "128");
    clone.setAttribute("height", "128");
    const serialized = new XMLSerializer().serializeToString(clone).replaceAll("currentColor", "#F5F5F2");
    const img = new Image();
    img.onload = () => setLogoImg(img);
    img.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(serialized)}`;
  }, [artifact?.providerId]);

  useEffect(() => {
    if (!artifact || !canvasRef.current) return;
    const canvas = canvasRef.current;
    const ctx = canvas.getContext("2d");
    if (!ctx) return;
    const w = format === "film" ? 540 : 960;
    const h = format === "film" ? 675 : 504;
    canvas.width = w;
    canvas.height = h;
    if (format === "card" || reducedMotion) {
      renderShareCardToCanvas(ctx, w, h, artifact, 1, logoImg);
      return;
    }
    let raf = 0;
    const started = performance.now();
    const tick = (now: number) => {
      const cycle = ((now - started) % 4500) / 4500;
      const progress = Math.min(1, cycle / 0.62);
      renderShareCardToCanvas(ctx, w, h, artifact, progress, logoImg);
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [artifact, format, logoImg, reducedMotion]);

  const renderPngBlob = async (): Promise<Blob | null> => {
    if (!artifact) return null;
    const off = document.createElement("canvas");
    off.width = 1200;
    off.height = 630;
    const ctx = off.getContext("2d");
    if (!ctx) return null;
    renderShareCardToCanvas(ctx, 1200, 630, artifact, 1, logoImg);
    return new Promise((resolve) => off.toBlob((b) => resolve(b), "image/png"));
  };

  const handleSavePng = async () => {
    if (!artifact) return;
    setBusy(true);
    try {
      const blob = await renderPngBlob();
      if (!blob) throw new Error("Couldn't render PNG.");
      triggerDownload(blob, `${artifact.fileStem}.png`);
      setStatusNote(`Saved ${artifact.fileStem}.png (1200×630).`);
      onAnnounce(`Saved ${artifact.fileStem}.png`);
    } catch (err) {
      setStatusNote(err instanceof Error ? err.message : String(err));
    } finally {
      setBusy(false);
    }
  };

  const handleSaveVideo = async () => {
    const mime = pickSupportedVideoMime();
    if (!artifact || !mime) return;
    setBusy(true);
    setStatusNote("Rendering 1080×1350 film locally…");
    let stream: MediaStream | null = null;
    try {
      const off = document.createElement("canvas");
      off.width = 1080;
      off.height = 1350;
      const ctx = off.getContext("2d");
      if (!ctx) throw new Error("Canvas unavailable.");
      stream = off.captureStream(30);
      const rec = new MediaRecorder(stream, { mimeType: mime, videoBitsPerSecond: 4_500_000 });
      activeRecorderRef.current = rec;
      const chunks: BlobPart[] = [];
      rec.ondataavailable = (e) => { if (e.data.size > 0) chunks.push(e.data); };
      const done = new Promise<Blob>((resolve, reject) => {
        rec.onstop = () => resolve(new Blob(chunks, { type: mime }));
        rec.onerror = () => reject(new Error("Video encoding failed in this WebView. Use Save PNG instead."));
      });
      rec.start();
      const totalMs = 3600;
      const started = performance.now();
      await new Promise<void>((resolve) => {
        const step = (now: number) => {
          if (unmountedRef.current) { resolve(); return; }
          const elapsed = now - started;
          renderShareCardToCanvas(ctx, 1080, 1350, artifact, Math.min(1, elapsed / 2400), logoImg);
          if (elapsed < totalMs) exportRafRef.current = requestAnimationFrame(step);
          else resolve();
        };
        exportRafRef.current = requestAnimationFrame(step);
      });
      if (rec.state === "recording") rec.stop();
      const blob = await done;
      if (unmountedRef.current) return;
      const ext = mime.includes("mp4") ? "mp4" : "webm";
      triggerDownload(blob, `${artifact.fileStem}.${ext}`);
      setStatusNote(`Saved ${artifact.fileStem}.${ext} locally.`);
      onAnnounce(`Saved ${artifact.fileStem}.${ext}`);
    } catch (err) {
      if (!unmountedRef.current) setStatusNote(err instanceof Error ? err.message : String(err));
    } finally {
      activeRecorderRef.current = null;
      stream?.getTracks().forEach((t) => t.stop());
      if (!unmountedRef.current) setBusy(false);
    }
  };

  const handleCopyAndOpenX = async () => {
    if (!artifact) return;
    setBusy(true);
    try {
      const blob = await renderPngBlob();
      if (blob && typeof ClipboardItem !== "undefined" && navigator.clipboard?.write) {
        await navigator.clipboard.write([new ClipboardItem({ "image/png": blob })]);
        setStatusNote("Card copied to clipboard — paste into your X post.");
        onAnnounce("Share card copied to clipboard.");
      } else {
        await navigator.clipboard?.writeText(sanitizeShareText(postText));
        setStatusNote("Post text copied to clipboard.");
      }
      setPendingXUrl(buildXIntentUrl(postText, artifact.shareUrl));
    } catch {
      setPendingXUrl(buildXIntentUrl(postText, artifact.shareUrl));
    } finally {
      setBusy(false);
    }
  };

  const videoSupported = supportsVideoExport();
  const cleanCount = sanitizeShareText(postText).length;

  return (
    <>
      <Modal open={artifact !== null} title={artifact ? `Share ${artifact.title}` : "Share"} subtitle="Rendered locally on this device. Nothing leaves Cloak unless you choose to post." onClose={onClose} maxWidth="max-w-xl">
        {artifact && (
          <div className="space-y-4">
            {artifact.providerId && (
              <span ref={svgHostRef} className="sr-only" aria-hidden="true">
                <CloudProviderLogo id={artifact.providerId} className="h-16 w-16" />
              </span>
            )}
            <div className="flex flex-wrap items-center justify-between gap-2">
              <div className="w-[240px] max-w-full">
                <SegmentedControl<ShareFormat>
                  ariaLabel="Share preview format"
                  value={format}
                  onChange={setFormat}
                  options={[
                    { value: "film", label: "Film (4:5)" },
                    { value: "card", label: "Card (PNG)" },
                  ]}
                />
              </div>
              <span className="inline-flex items-center gap-1.5 text-[11.5px] text-ok" title={artifact.privacyNote}>
                <ShieldCheck aria-hidden="true" className="h-3.5 w-3.5 shrink-0" />
                Local only · zero prompts
              </span>
            </div>

            <div className="flex justify-center rounded-[10px] border border-hairline bg-[#0B0B0A] p-3">
              <canvas
                ref={canvasRef}
                aria-label={`${artifact.title} share preview`}
                className={format === "film" ? "max-h-[340px] w-auto rounded-[8px]" : "max-h-[270px] w-full max-w-[514px] rounded-[8px]"}
              />
            </div>

            <p className="text-[11.5px] text-sec">{artifact.privacyNote}</p>

            <div className="space-y-1.5">
              <div className="flex items-center justify-between text-[11.5px] text-sec">
                <label htmlFor="cloak-share-post" className="font-medium text-ink">Post text (editable)</label>
                <span className={cleanCount > 280 ? "text-warn tabular-nums" : "text-muted tabular-nums"}>{cleanCount}/280</span>
              </div>
              <textarea
                id="cloak-share-post"
                rows={3}
                value={postText}
                onChange={(e) => setPostText(e.target.value)}
                className="cloak-input w-full resize-none text-[12.5px] leading-relaxed"
              />
            </div>

            {statusNote && <p role="status" className="text-[12px] text-sec">{statusNote}</p>}

            <div className="flex flex-wrap items-center justify-between gap-2 border-t border-hairline pt-3">
              <div className="flex flex-wrap items-center gap-2">
                <button type="button" disabled={busy} onClick={() => void handleSavePng()} className="cloak-btn-secondary inline-flex items-center gap-1.5">
                  <ImageIcon aria-hidden="true" className="h-3.5 w-3.5" />Save PNG…
                </button>
                <button
                  type="button"
                  disabled={busy || !videoSupported}
                  title={videoSupported ? "Render a local 1080×1350 animated film." : "Video export is unavailable in this WebView; use Save PNG."}
                  onClick={() => void handleSaveVideo()}
                  className="cloak-btn-secondary inline-flex items-center gap-1.5"
                >
                  <Film aria-hidden="true" className="h-3.5 w-3.5" />Save Video…
                </button>
                <button
                  type="button"
                  disabled={busy}
                  onClick={() => void navigator.clipboard?.writeText(artifact.shareUrl).then(() => { setStatusNote("Copied regents.sh/cloak link."); onAnnounce("Copied share link."); })}
                  className="cloak-btn-secondary inline-flex items-center gap-1.5"
                >
                  <Copy aria-hidden="true" className="h-3.5 w-3.5" />Copy Link
                </button>
              </div>
              <button type="button" disabled={busy} onClick={() => void handleCopyAndOpenX()} className="cloak-btn-primary inline-flex items-center gap-1.5">
                <Download aria-hidden="true" className="h-3.5 w-3.5" />Copy Image &amp; Open X
                <ArrowUpRight aria-hidden="true" className="h-3.5 w-3.5" />
              </button>
            </div>
          </div>
        )}
      </Modal>
      <ExternalBrowserConfirmModal url={pendingXUrl} onClose={() => setPendingXUrl(null)} />
    </>
  );
}
