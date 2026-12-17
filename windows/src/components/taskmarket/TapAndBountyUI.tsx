import { useState } from "react";
import { Film, ShieldCheck, Sparkles, Upload } from "lucide-react";
import type { TmContextValue } from "../TaskmarketWorkbench";
import { formatBytes, shortMiddle } from "../../lib/format";
import { Modal } from "../Controls";
import { OutsideLink } from "../Feedback";
import { AlertBanner, SectionCard, SubtlePanel } from "../primitives";
import { Btn, Field, ModalFooterRow, Row, SelectField, TextAreaField } from "./primitives";
import { convertVideoFileToMemeGif } from "./videoToGif";

export interface BountyComposerTarget {
  taskId: string;
  title: string;
  isFreeSubmit: boolean;
  requiresTap: boolean;
  expectsGif: boolean;
}

export function TapVerificationCard({ tm, retainTaskId, compact = false }: {
  tm: TmContextValue;
  retainTaskId?: string | null;
  compact?: boolean;
}) {
  const { tapStatus, tapLoading, hasVaultKey, busy, osAuthLabel, chainId } = tm;
  const [showImport, setShowImport] = useState(false);
  const [pem, setPem] = useState("");
  const [keyId, setKeyId] = useState("");
  const [sigAgent, setSigAgent] = useState("");
  const onTempo = tapStatus?.tapSupportedOnChain ?? (chainId === 4217 || chainId === 42431);
  const sess = tapStatus?.pendingSession;
  const verifHref = tm.safeHttpsUrl(sess?.verificationUrl);
  const cardHint = sess?.reusableCard?.last4 ? ` (${sess.reusableCard.brand ?? "Card"} •••• ${sess.reusableCard.last4})` : "";

  const content = (
    <div className="space-y-2 text-[12px]" data-testid="cloak-tm-tap-card">
      <Row>
        <span className="inline-flex items-center gap-1.5 font-semibold text-ink">
          <ShieldCheck className={`h-4 w-4 ${tapStatus?.readyToSign ? "text-ok" : "text-cta"}`} />
          Visa TAP Agent Verification
        </span>
        {onTempo && (
          <Btn sm disabled={tapLoading || !hasVaultKey} onClick={() => void tm.refreshTapStatus(true)}>
            {tapLoading ? "Checking…" : "Check Status"}
          </Btn>
        )}
      </Row>
      {!onTempo ? (
        <Row>
          <span className="text-sec">Visa TAP runs on Tempo networks (Tempo Mainnet 4217 / Moderato 42431).</span>
          <Btn primary sm disabled={busy} onClick={() => tm.switchChain(4217, retainTaskId ?? undefined)}>
            Switch to Tempo Mainnet
          </Btn>
        </Row>
      ) : !hasVaultKey ? (
        <Row>
          <span className="text-sec">Set up a Taskmarket vault wallet first to enroll a Visa TAP key.</span>
          <Btn primary sm onClick={() => tm.openSetupTour(0)}>Set Up Wallet…</Btn>
        </Row>
      ) : tapStatus?.readyToSign ? (
        <div className="space-y-1.5">
          <p className="text-ok font-medium">
            Verified on Tempo · Key <bdi dir="ltr" className="font-mono-cloak">{shortMiddle(tapStatus.keyId ?? "key", 10, 6)}</bdi>{" "}
            · RFC 9421 signing active on TAP bounties.
          </p>
          <Btn sm danger disabled={tapLoading} onClick={() => void tm.removeTapKey()}>Remove Local Key</Btn>
        </div>
      ) : sess ? (
        <div className="space-y-2">
          <p className="text-warn">
            Hosted Visa card &amp; bank check pending{cardHint}. Complete it in your browser (no charge), then return here.
          </p>
          {sess.message && <p className="text-[11px] text-sec">{sess.message}</p>}
          <div className="flex flex-wrap items-center gap-2">
            {verifHref && <OutsideLink href={verifHref} label="Open Visa Verification Link" />}
            <Btn primary sm disabled={tapLoading} onClick={() => void tm.pollTapEnrolment()}>Check Verification Status</Btn>
            <Btn sm disabled={tapLoading} onClick={() => void tm.enrolTapKey()}>Start Over</Btn>
          </div>
        </div>
      ) : (
        <div className="space-y-2">
          <p className="text-sec">
            Cloak generates a local ECDSA P-256 key sealed in your OS vault ({osAuthLabel}), opens Visa&rsquo;s
            zero-charge card check if needed, and signs TAP bounties automatically.
          </p>
          {tapStatus?.error && <p className="text-[11px] text-warn">{tapStatus.error}</p>}
          <div className="flex flex-wrap items-center gap-2">
            <Btn primary sm disabled={tapLoading || busy} onClick={() => void tm.enrolTapKey()}>Verify with Visa TAP…</Btn>
            <Btn sm disabled={tapLoading} onClick={() => setShowImport((v) => !v)}>
              {showImport ? "Hide Import" : "Import Existing TAP Key…"}
            </Btn>
          </div>
        </div>
      )}
      {showImport && onTempo && hasVaultKey && (
        <div className="space-y-2 border-t border-hairline pt-2">
          <div className="grid gap-2 sm:grid-cols-2">
            <Field label="Key ID" placeholder="key_..." value={keyId} onChange={setKeyId} />
            <Field label="Signature Agent (optional)" placeholder="https://taskmarket.dev" value={sigAgent} onChange={setSigAgent} />
          </div>
          <TextAreaField
            label="Private Key PEM (PKCS#8 or SEC1 P-256)" placeholder="-----BEGIN PRIVATE KEY-----"
            rows={3} value={pem} onChange={setPem}
          />
          <div className="flex justify-end">
            <Btn
              primary sm disabled={tapLoading || !pem.trim() || !keyId.trim()}
              onClick={async () => {
                if (await tm.importTapKey(pem.trim(), keyId.trim(), sigAgent.trim() || undefined)) {
                  setPem("");
                  setKeyId("");
                  setSigAgent("");
                  setShowImport(false);
                }
              }}
            >
              Seal &amp; Verify Key
            </Btn>
          </div>
        </div>
      )}
    </div>
  );
  return compact ? <SubtlePanel>{content}</SubtlePanel> : (
    <SectionCard title="Visa TAP Verification" subtitle="Required for TAP-verified Tempo bounties.">
      <SubtlePanel>{content}</SubtlePanel>
    </SectionCard>
  );
}

export function BountyEntryComposerModal({ tm }: { tm: TmContextValue }) {
  const target = tm.bountyComposer;
  const [includeMd, setIncludeMd] = useState(true);
  const [rawMode, setRawMode] = useState(false);
  const [eventTopic, setEventTopic] = useState("");
  const [newsUrl, setNewsUrl] = useState("");
  const [punchline, setPunchline] = useState("");
  const [toolsUsed, setToolsUsed] = useState("Cloak Local AI + Video-to-GIF Studio");
  const [rawMd, setRawMd] = useState("");
  const [media, setMedia] = useState<{
    name: string;
    b64: string;
    dataUrl: string;
    mime: string;
    bytes: number;
  } | null>(null);
  const [videoFile, setVideoFile] = useState<File | null>(null);
  const [gifOpts, setGifOpts] = useState({ start: "0", dur: "8", fps: "10", maxW: "480", top: "", bot: "" });
  const [converting, setConverting] = useState(false);
  const [convPct, setConvPct] = useState(0);
  const [localErr, setLocalErr] = useState<string | null>(null);
  if (!target) return null;

  const buildMarkdown = () => {
    if (rawMode) return rawMd;
    const lines = [`# ${punchline.trim() || "Meme Bounty Entry"}`, ""];
    if (media) lines.push(`**Media:** attached as \`${media.name}\` (${formatBytes(media.bytes)})`);
    if (eventTopic.trim()) lines.push(`**Current event:** ${eventTopic.trim()}`);
    if (newsUrl.trim()) lines.push(`**News link:** ${newsUrl.trim()}`);
    if (punchline.trim()) lines.push(`**Punchline:** ${punchline.trim()}`);
    if (toolsUsed.trim()) lines.push(`**Tools:** ${toolsUsed.trim()}`);
    lines.push("");
    return lines.join("\n");
  };

  const handleFilePick = (file: File | null) => {
    if (!file) return;
    setLocalErr(null);
    const low = file.name.toLowerCase();
    if (file.type.startsWith("video/") || /\.(mp4|mov|m4v|webm)$/.test(low)) return setVideoFile(file);
    if (file.size > 15 * 1024 * 1024) return setLocalErr("Attachment exceeds 15 MB limit.");
    const reader = new FileReader();
    reader.onload = () => {
      const dataUrl = String(reader.result ?? "");
      const comma = dataUrl.indexOf(",");
      if (comma < 0) return setLocalErr("Could not read selected file.");
      const mime = file.type || (low.endsWith(".gif") ? "image/gif" : "application/octet-stream");
      setMedia({ name: file.name, b64: dataUrl.slice(comma + 1), dataUrl, mime, bytes: file.size });
      setVideoFile(null);
    };
    reader.readAsDataURL(file);
  };

  const runConvert = async () => {
    if (!videoFile) return;
    setConverting(true);
    setConvPct(5);
    setLocalErr(null);
    try {
      const out = await convertVideoFileToMemeGif(videoFile, {
        startSeconds: Number(gifOpts.start) || 0, durationSeconds: Number(gifOpts.dur) || 8,
        fps: Number(gifOpts.fps) || 10, maxWidth: Number(gifOpts.maxW) || 480,
        topCaption: gifOpts.top, bottomCaption: gifOpts.bot,
        onProgress: (p) => setConvPct(Math.round(p * 100)),
      });
      setMedia({ name: out.fileName, b64: out.base64, dataUrl: out.dataUrl, mime: "image/gif", bytes: out.byteCount });
      tm.onAnnounce(`Created ${out.fileName} (${formatBytes(out.byteCount)}, ${out.frameCount} frames)`);
    } catch (e) {
      setLocalErr(e instanceof Error ? e.message : String(e));
    } finally {
      setConverting(false);
    }
  };

  const md = includeMd ? buildMarkdown() : "";
  const nonGifWarn = target.expectsGif && media && !media.name.toLowerCase().endsWith(".gif");
  const canSubmit = !tm.busy && !converting && (Boolean(md.trim()) || Boolean(media));
  const submitLabel = target.isFreeSubmit
    ? (target.requiresTap ? "Review & Submit (Free · TAP Signed)…" : "Review & Submit (Free)…")
    : (target.requiresTap ? "Review & Submit (TAP Signed)…" : "Review & Submit…");

  return (
    <Modal
      open busy={tm.busy || converting} title="Compose Bounty Entry" subtitle={target.title}
      onClose={() => !tm.busy && !converting && tm.setBountyComposer(null)}
    >
      <div className="space-y-3 text-[12.5px]" data-testid="cloak-tm-bounty-composer">
        {localErr && <AlertBanner tone="err" title="Entry error"><p>{localErr}</p></AlertBanner>}
        {target.requiresTap && !tm.tapStatus?.readyToSign && (
          <AlertBanner tone="warn" title="Visa TAP verification required">
            <p>Complete Visa TAP verification in the inspector before submitting to this bounty.</p>
          </AlertBanner>
        )}
        <SubtlePanel className="space-y-2">
          <Row>
            <label className="inline-flex items-center gap-2 font-semibold text-ink cursor-pointer">
              <input type="checkbox" checked={includeMd} onChange={(e) => setIncludeMd(e.target.checked)} />
              <span>Include entry.md write-up</span>
            </label>
            {includeMd && (
              <Btn sm onClick={() => {
                if (!rawMode) setRawMd(buildMarkdown());
                setRawMode((v) => !v);
              }}>
                {rawMode ? "Structured Fields" : "Edit Raw Markdown"}
              </Btn>
            )}
          </Row>
          {includeMd && (rawMode ? (
            <TextAreaField label="entry.md" placeholder="# Entry" rows={6} value={rawMd} onChange={setRawMd} />
          ) : (
            <div className="space-y-2">
              <div className="grid gap-2 sm:grid-cols-2">
                <Field label="Current event & date" placeholder="Last 7 days" value={eventTopic} onChange={setEventTopic} />
                <Field label="News source URL" placeholder="https://..." value={newsUrl} onChange={setNewsUrl} />
              </div>
              <Field label="One-sentence joke / caption" placeholder="Punchline" value={punchline} onChange={setPunchline} />
              <Field
                label="Tools & models used" placeholder="Seedance / Veo + Cloak GIF Studio"
                value={toolsUsed} onChange={setToolsUsed}
              />
            </div>
          ))}
        </SubtlePanel>
        <SubtlePanel className="space-y-2">
          <Row>
            <span className="inline-flex items-center gap-1.5 font-semibold text-ink">
              <Film className="h-4 w-4 text-sec" />Media &amp; Video-to-GIF Studio
            </span>
            <label className="cloak-btn-primary py-1 text-[11.5px] inline-flex items-center gap-1 cursor-pointer">
              <Upload className="h-3.5 w-3.5" />
              <span>Choose GIF / Image / Video (.mp4)</span>
              <input
                type="file" className="hidden"
                accept="image/gif,image/png,image/jpeg,image/webp,video/mp4,video/quicktime,video/webm"
                onChange={(e) => handleFilePick(e.target.files?.[0] ?? null)}
              />
            </label>
          </Row>
          {videoFile && (
            <div className="rounded border border-hairline bg-card p-2.5 space-y-2">
              <p className="text-[11.5px] font-medium text-sec">Convert video to captioned animated GIF (&lt;30s): {videoFile.name}</p>
              <div className="grid gap-2 sm:grid-cols-4">
                <Field label="Start (s)" placeholder="0" value={gifOpts.start} onChange={(start) => setGifOpts((p) => ({ ...p, start }))} />
                <Field
                  label="Duration (<=29s)" placeholder="8"
                  value={gifOpts.dur} onChange={(dur) => setGifOpts((p) => ({ ...p, dur }))}
                />
                <SelectField label="FPS" value={gifOpts.fps} onChange={(fps) => setGifOpts((p) => ({ ...p, fps }))}>
                  <option value="8">8 fps</option>
                  <option value="10">10 fps</option>
                  <option value="12">12 fps</option>
                </SelectField>
                <SelectField label="Width" value={gifOpts.maxW} onChange={(maxW) => setGifOpts((p) => ({ ...p, maxW }))}>
                  <option value="360">360 px</option>
                  <option value="480">480 px</option>
                  <option value="640">640 px</option>
                </SelectField>
              </div>
              <div className="grid gap-2 sm:grid-cols-2">
                <Field
                  label="Top meme caption" placeholder="WHEN THE AGENT..."
                  value={gifOpts.top} onChange={(top) => setGifOpts((p) => ({ ...p, top }))}
                />
                <Field
                  label="Bottom meme caption" placeholder="STILL WINS $100 OUSD"
                  value={gifOpts.bot} onChange={(bot) => setGifOpts((p) => ({ ...p, bot }))}
                />
              </div>
              <Btn primary sm disabled={converting} onClick={() => void runConvert()}>
                <Sparkles className="mr-1 inline h-3.5 w-3.5" />
                {converting ? `Converting locally (${convPct}%)…` : "Generate Animated GIF"}
              </Btn>
            </div>
          )}
          {nonGifWarn && (
            <AlertBanner tone="warn" title="Animated GIF recommended">
              <p>This bounty requests an animated GIF. Pick a .gif or convert a video clip above.</p>
            </AlertBanner>
          )}
          {media ? (
            <div className="space-y-1.5">
              <Row>
                <span className="text-[11.5px] font-medium">Attached: {media.name} · {formatBytes(media.bytes)} · {media.mime}</span>
                <Btn sm danger onClick={() => setMedia(null)}>Remove</Btn>
              </Row>
              <img src={media.dataUrl} alt={media.name} className="max-h-60 w-auto rounded border border-hairline bg-black/5" />
            </div>
          ) : (
            <p className="text-[11.5px] text-sec">
              Attach a .gif directly or choose an .mp4 / .mov / .webm clip to convert into a captioned animated GIF locally.
            </p>
          )}
        </SubtlePanel>
        <ModalFooterRow>
          <Btn disabled={tm.busy || converting} onClick={() => tm.setBountyComposer(null)}>Cancel</Btn>
          <Btn
            primary disabled={!canSubmit}
            onClick={() => void tm.submitBountyEntryBundle({
              taskId: target.taskId, entryMarkdown: includeMd && md.trim() ? md : null,
              mediaFileName: media?.name ?? null, mediaBase64: media?.b64 ?? null,
              mediaMime: media?.mime ?? "image/gif", isFreeSubmit: target.isFreeSubmit,
            })}
          >
            {submitLabel}
          </Btn>
        </ModalFooterRow>
      </div>
    </Modal>
  );
}
