import { useCallback, useEffect, useState } from "react";
import { KeyRound, Plus, QrCode, Server, ShieldCheck, Smartphone, Trash2, Unlink, Wifi } from "lucide-react";
import { Disclosure, Modal, StatusPill } from "./Controls";
import { AlertBanner, ConfirmActionBar, CopyButton, FormRow, InlineConfirmButton, ItemRow, PaginatedList, QrPairingModal, RefreshButton, SectionCard, StatusNote, useQuoteCountdown } from "./primitives";
import { useAsyncAction, usePolling, useSeqGuard, useTauriEvent } from "../lib/hooks";
import { cloakIpc, plural } from "../lib/ipc";
import type { MeshPeerConfigDto, PhoneCompanionStatusDto, PhonePairingInviteDto } from "../types/cloak";
import { type CloakPlatform, deviceNoun } from "../lib/platform";

const EMPTY_MESH = { id: "", name: "", baseUrl: "", spkiSha256Pin: "", ed25519PubkeyHex: "", tailscaleHost: "" };
const MESH_FIELDS: [keyof typeof EMPTY_MESH, string, string, string, boolean, boolean][] = [
  ["id", "Peer ID", "mesh-peer-id", "home-gpu-4090", true, true], ["name", "Display name", "mesh-peer-name", "Home RTX 4090", false, false],
  ["baseUrl", "HTTPS Mesh URL", "mesh-peer-url", "https://gpu-rig.tailnet.ts.net:9443", true, false], ["spkiSha256Pin", "TLS SPKI SHA-256 Pin (64 hex)", "mesh-peer-spki", "64 lowercase hex characters", true, false],
  ["ed25519PubkeyHex", "Ed25519 Public Key (64 hex)", "mesh-peer-ed25519", "64 lowercase hex characters", true, false], ["tailscaleHost", "Optional Tailscale Hostname", "mesh-peer-ts", "gpu-rig.tailnet.ts.net", true, false],
];

export function PhoneCompanionCard({ platform, onAnnounce, openPairModalSeq = 0 }: { platform: CloakPlatform; onAnnounce: (msg: string) => void; openPairModalSeq?: number }) {
  const [status, setStatus] = useState<PhoneCompanionStatusDto | null>(null), [meshPeers, setMeshPeers] = useState<MeshPeerConfigDto[]>([]);
  const [modal, setModal] = useState<null | "pair" | "guardian" | "mesh">(null), [invite, setInvite] = useState<PhonePairingInviteDto | null>(null);
  const [tailscale, setTailscale] = useState(""), [guardian, setGuardian] = useState({ pass: "", confirm: "" }), [meshForm, setMeshForm] = useState(EMPTY_MESH), [showMesh, setShowMesh] = useState(false);
  const statusSeq = useSeqGuard(), inviteGen = useSeqGuard();

  const loadStatus = useCallback(async (sync = false) => {
    const seq = statusSeq.next(), invToken = inviteGen.next();
    try {
      const next = await cloakIpc.getPhoneCompanionStatus(sync);
      if (!statusSeq.isCurrent(seq)) return;
      setStatus(next); setTailscale((p) => p || (next.savedTailscaleOrigin ?? ""));
      if (!next.inviting && !next.pendingDeviceName && inviteGen.isCurrent(invToken)) setInvite(null);
    } catch { /* keep last */ }
  }, [statusSeq, inviteGen]);
  const loadPeers = useCallback(async () => { try { setMeshPeers(await cloakIpc.listMeshPeers()); } catch { /* keep last */ } }, []);
  useEffect(() => { void loadStatus(false); void loadPeers(); }, [loadStatus, loadPeers]);
  useEffect(() => { if (openPairModalSeq > 0) { cardAct.clearError(); setModal("pair"); } }, [openPairModalSeq]);
  useTauriEvent(cloakIpc.onPhoneCompanionUpdated, () => { void loadStatus(false); void loadPeers(); });

  const inviteExpiresUnix = invite ? Math.floor(Date.parse(invite.expiresAt) / 1000) || null : null;
  const { expired: inviteExpired } = useQuoteCountdown(inviteExpiresUnix);
  const pairedName = status?.pairedDeviceName ?? null, pendingName = status?.pendingDeviceName ?? null;
  usePolling(!pairedName && Boolean(pendingName || status?.inviting || (modal === "pair" && invite && !inviteExpired)), 2000, () => loadStatus(false));

  const cardAct = useAsyncAction(async (fn: () => Promise<void>) => fn()), meshAct = useAsyncAction(async (fn: () => Promise<void>) => fn());
  const guardianAct = useAsyncAction(async () => {
    if (guardian.pass.trim().length < 12) throw new Error("Use a recovery passphrase of at least 12 characters.");
    if (guardian.pass !== guardian.confirm) throw new Error("Passphrases do not match.");
    setStatus(await cloakIpc.stagePhoneGuardianVault(guardian.pass)); setGuardian({ pass: "", confirm: "" }); setModal(null); onAnnounce("Encrypted wallet backup staged for your paired phone.");
  });
  const runPhone = (fn: () => Promise<PhoneCompanionStatusDto>, msg: string, after?: () => void) =>
    void cardAct.run(async () => {
      const seq = statusSeq.next(), next = await fn();
      if (statusSeq.isCurrent(seq)) setStatus(next);
      after?.();
      onAnnounce(msg);
    });
  const createInvite = () =>
    void cardAct.run(async () => {
      const gen = inviteGen.next();
      statusSeq.invalidate();
      const created = await cloakIpc.createPhonePairingInvite(tailscale.trim() || null);
      if (!inviteGen.isCurrent(gen)) return;
      setInvite(created);
      await loadStatus(false);
    });
  const revoke = () => runPhone(() => cloakIpc.revokePhonePairing(), "Disconnected phone companion.", () => { inviteGen.invalidate(); setInvite(null); });
  const approve = () => runPhone(() => cloakIpc.approvePhonePairing(status!.requestId!), `Paired ${pendingName} as Phone Companion.`, () => { inviteGen.invalidate(); setInvite(null); setModal(null); });
  const closePairModal = () => { statusSeq.invalidate(); setModal(null); };
  const closeGuardian = () => { setModal(null); setGuardian({ pass: "", confirm: "" }); guardianAct.clearError(); };
  const noun = deviceNoun(platform), pendingApprovals = (status?.approvals ?? []).filter((a) => a.status === "pending");

  return (
    <>
      <SectionCard headingId="phone-companion-heading" title="Phone Companion" className="p-5 space-y-3.5"
        subtitle={`Pair Regents Mobile over local Wi-Fi or Tailscale for read-only wallet visibility, local-model Chat Continuity on this ${noun}, phone approvals, and encrypted backup.`}
        actions={pairedName ? <StatusPill tone="green" icon={<Smartphone aria-hidden="true" className="h-3 w-3" />}>Paired</StatusPill> : pendingName ? <StatusPill tone="amber" icon={<Smartphone aria-hidden="true" className="h-3 w-3" />}>Awaiting approval</StatusPill> : <span className="text-[12px] text-muted">Not paired</span>}>
        {status?.detectedLanOrigin && (
          <ItemRow
            primary={<span className="inline-flex items-center gap-1.5 text-[12px] font-normal text-sec"><Wifi aria-hidden="true" className="h-3.5 w-3.5 shrink-0" /><span>LAN ready · <code className="font-mono-cloak">{status.detectedLanOrigin}</code></span></span>}
            actions={<>{status.savedTailscaleOrigin && <span className="font-mono-cloak text-[11.5px] text-muted">Failover: {status.savedTailscaleOrigin}</span>}<CopyButton value={status.detectedLanOrigin} label="Copy" size="sm" ariaLabel="Copy local network address" onAnnounce={onAnnounce} announceMsg="Copied local network address" /></>}
          />
        )}
        {pendingName && status?.requestId && <AlertBanner tone="warn" actions={<><button type="button" className="cloak-btn-secondary" disabled={cardAct.busy} onClick={revoke}>Decline</button><button type="button" className="cloak-btn-primary" disabled={cardAct.busy} onClick={approve}>Allow Phone</button></>}><p className="text-[12.5px] font-medium">Allow <strong>{pendingName}</strong> to connect as your Phone Companion?</p></AlertBanner>}

        {pairedName ? (
          <div className="space-y-3 pt-1">
            <ItemRow className="cloak-subtle px-3.5 py-2.5" primary={<span className="text-[13.5px] font-semibold">{pairedName}</span>} secondary="Read-only wallet summary & local-model Chat Continuity active" actions={<><RefreshButton busy={cardAct.busy} onClick={() => runPhone(() => cloakIpc.getPhoneCompanionStatus(true), "Phone Companion refreshed")} /><InlineConfirmButton label={<span className="inline-flex items-center gap-1.5"><Unlink aria-hidden="true" className="h-3.5 w-3.5" />Disconnect</span>} confirmLabel="Confirm Disconnect" busy={cardAct.busy} onConfirm={revoke} /></>} />
            <ItemRow className="cloak-subtle px-3.5 py-2.5"
              primary={<span className="inline-flex items-center gap-2 font-normal"><ShieldCheck aria-hidden="true" className={`h-4 w-4 shrink-0 ${status?.hasGuardianBundle ? "text-ok" : "text-muted"}`} />{status?.hasGuardianBundle ? "Encrypted wallet backup synced to your phone" : "Phone wallet backup not set up yet"}</span>}
              actions={<>
                {status?.hasGuardianBundle && <button type="button" className="cloak-btn-secondary inline-flex items-center gap-1" disabled={cardAct.busy} onClick={() => runPhone(() => cloakIpc.clearPhoneGuardianVault(), "Cleared staged phone backup.")}><Trash2 aria-hidden="true" className="h-3.5 w-3.5" />Clear</button>}
                <button type="button" className="cloak-btn-secondary inline-flex items-center gap-1.5" disabled={cardAct.busy} onClick={() => { guardianAct.clearError(); setModal("guardian"); }}><KeyRound aria-hidden="true" className="h-3.5 w-3.5" />{status?.hasGuardianBundle ? "Update Backup…" : "Set Up Backup…"}</button>
              </>} />
            {pendingApprovals.length > 0 && <div className="space-y-1.5"><p className="text-[12px] font-medium text-sec">Waiting for phone approval</p><PaginatedList items={pendingApprovals} className="space-y-1.5" renderItem={(r) => <li key={r.id}><ItemRow primary={r.title} secondary={`${r.formattedAmount} · ${r.reason}`} actions={<button type="button" className="cloak-btn-secondary shrink-0" disabled={cardAct.busy} onClick={() => runPhone(() => cloakIpc.cancelPhoneApproval(r.id), "Cancelled phone approval request.")}>Cancel</button>} /></li>} /></div>}
            {(status?.inbox.length ?? 0) > 0 && <div className="space-y-1.5"><p className="text-[12px] font-medium text-sec">Received chats from phone</p><PaginatedList items={status!.inbox} className="space-y-1.5" renderItem={(i) => <li key={i.id}><ItemRow primary={`${i.title} (${plural(i.messageCount, "message", "messages")})`} secondary={i.preview || undefined} actions={<button type="button" className="cloak-btn-secondary shrink-0" disabled={cardAct.busy} onClick={() => runPhone(() => cloakIpc.ackPhoneTransfer(i.id), "Dismissed received phone chat.")}>Dismiss</button>} /></li>} /></div>}
          </div>
        ) : <ItemRow className="p-0 pt-1" primary={<span className="font-normal text-[12px] text-muted">Scan once with Regents Mobile on the same Wi-Fi. No account required.</span>} actions={<button type="button" className="cloak-btn-secondary inline-flex shrink-0 items-center gap-1.5" disabled={!(status?.available ?? true) || cardAct.busy} onClick={() => { cardAct.clearError(); setModal("pair"); }}><QrCode aria-hidden="true" className="h-3.5 w-3.5" />Pair Phone…</button>} />}

        <Disclosure title="Advanced: Remote GPU Rig" subtitle={meshPeers.length ? plural(meshPeers.length, "paired peer", "paired peers") : "Cloak Mesh"} open={showMesh} onToggle={() => setShowMesh((v) => !v)}>
          <div className="space-y-2.5">
            <ItemRow className="p-0" primary={<span className="font-normal text-[11.5px] text-sec">Pair a remote Cloak Desktop or GPU host over pinned TLS + Ed25519 Tailscale while keeping Privacy Shield local.</span>} actions={<button type="button" className="cloak-btn-secondary inline-flex shrink-0 items-center gap-1" disabled={meshAct.busy} onClick={() => { meshAct.clearError(); setModal("mesh"); }}><Plus aria-hidden="true" className="h-3.5 w-3.5" />Pair GPU Rig…</button>} />
            <PaginatedList items={meshPeers} className="space-y-1.5" empty={<p className="text-[12px] text-muted">No remote GPU rigs paired yet.</p>} renderItem={(peer) => (
              <li key={peer.id}><ItemRow
                primary={<span className="inline-flex items-center gap-1.5"><Server aria-hidden="true" className="h-3.5 w-3.5 shrink-0 text-sec" />{peer.name}</span>}
                badge={<StatusPill tone={peer.enabled ? "green" : "neutral"}>{peer.enabled ? "Connected" : "Disabled"}</StatusPill>}
                secondary={<span className="font-mono-cloak">{peer.baseUrl} · spki:{peer.spkiSha256Pin.slice(0, 12)}…</span>}
                actions={<button type="button" className="cloak-btn-secondary shrink-0 inline-flex items-center gap-1" disabled={meshAct.busy} onClick={() => void meshAct.run(async () => { await cloakIpc.unpairMeshPeer(peer.id); await loadPeers(); onAnnounce(`Unpaired remote rig ${peer.name}.`); })}><Unlink aria-hidden="true" className="h-3 w-3" />Unpair</button>}
              /></li>
            )} />
          </div>
        </Disclosure>
        <StatusNote error={cardAct.error ?? meshAct.error ?? status?.problem} />
      </SectionCard>

      <Modal open={modal === "mesh"} title="Pair Remote GPU Rig" onClose={() => setModal(null)} maxWidth="max-w-md">
        <div className="space-y-3">
          <p className="text-[12px] text-sec">Requires an <code className="font-mono-cloak">https://</code> address with a 64-character TLS SPKI pin and Ed25519 public key.</p>
          {MESH_FIELDS.map(([key, label, id, ph, mono, auto]) => <FormRow key={key} label={label} htmlFor={id}><input id={id} type={key === "baseUrl" ? "url" : "text"} maxLength={key === "spkiSha256Pin" || key === "ed25519PubkeyHex" ? 64 : undefined} value={meshForm[key]} onChange={(e) => setMeshForm((p) => ({ ...p, [key]: e.target.value }))} placeholder={ph} className={`cloak-input w-full${mono ? " font-mono-cloak" : ""}`} data-autofocus={auto || undefined} /></FormRow>)}
          <StatusNote error={meshAct.error} />
          <ConfirmActionBar confirmLabel="Pair Peer" busyLabel="Pairing…" busy={meshAct.busy} onCancel={() => setModal(null)} onConfirm={() => void meshAct.run(async () => {
            const peer = await cloakIpc.pairMeshPeer({ id: meshForm.id.trim(), name: meshForm.name.trim(), baseUrl: meshForm.baseUrl.trim(), spkiSha256Pin: meshForm.spkiSha256Pin.trim(), ed25519PubkeyHex: meshForm.ed25519PubkeyHex.trim(), tailscaleHost: meshForm.tailscaleHost.trim() || null, enabled: true });
            setModal(null); setMeshForm(EMPTY_MESH); await loadPeers(); onAnnounce(`Paired remote rig ${peer.name}.`);
          })} />
        </div>
      </Modal>

      <QrPairingModal open={modal === "pair"} title="Pair Phone" qrValue={invite ? invite.url : ""} qrAriaLabel="QR code to pair Regents Mobile with Cloak" expiresAtUnix={inviteExpiresUnix} copyValue={invite?.url} copyLabel="Copy pairing link" onRegenerate={createInvite} regenerating={cardAct.busy} onClose={closePairModal} onAnnounce={onAnnounce}>
        <div className="space-y-3 text-left">
          <ol className="list-decimal space-y-1 pl-4 text-[12.5px] leading-relaxed text-sec"><li>Open <strong>Regents Mobile</strong> on your phone on the same Wi-Fi (or add a Tailscale HTTPS address below for remote access).</li><li>Click <strong>Create five-minute pairing QR</strong> below.</li><li>Tap <strong>Scan QR</strong> in Regents Mobile, then click <strong>Allow Phone</strong> here.</li></ol>
          <FormRow label="Optional Tailscale HTTPS address" htmlFor="phone-tailscale-origin"><input id="phone-tailscale-origin" type="url" maxLength={512} value={tailscale} onChange={(e) => setTailscale(e.target.value)} placeholder="https://my-pc.tailnet.ts.net:8443" className="cloak-input font-mono-cloak w-full" /></FormRow>
          {(!invite || !inviteExpired) && (
            <div className="flex justify-center pt-1">
              <button type="button" className={`${invite ? "cloak-btn-secondary" : "cloak-btn-primary"} inline-flex items-center gap-1.5`} disabled={cardAct.busy} onClick={createInvite} data-autofocus={!invite || undefined}>
                <QrCode aria-hidden="true" className="h-3.5 w-3.5" />{cardAct.busy ? "Creating pairing QR…" : invite ? "Regenerate QR" : "Create five-minute pairing QR"}
              </button>
            </div>
          )}
          {pendingName && status?.requestId && <AlertBanner tone="warn" actions={<button type="button" className="cloak-btn-primary" disabled={cardAct.busy} onClick={approve}>Allow Phone</button>}><span className="text-[12.5px] font-medium">Approve {pendingName}?</span></AlertBanner>}
          <StatusNote error={cardAct.error} />
        </div>
      </QrPairingModal>

      <Modal open={modal === "guardian"} title="Encrypted Phone Backup" onClose={closeGuardian} maxWidth="max-w-md">
        <div className="space-y-3.5">
          <p className="text-[12.5px] leading-relaxed text-sec">Encrypts your local wallets with your recovery passphrase before staging the backup for your paired phone. Plaintext private keys never leave this {noun}.</p>
          {([["pass", "Recovery passphrase (12+ characters)", "guardian-passphrase", "At least 12 characters", true], ["confirm", "Confirm passphrase", "guardian-passphrase-confirm", "Re-enter passphrase", false]] as const).map(([k, label, id, ph, auto]) => <FormRow key={k} label={label} htmlFor={id}><input id={id} type="password" value={guardian[k]} onChange={(e) => setGuardian((p) => ({ ...p, [k]: e.target.value }))} placeholder={ph} className="cloak-input w-full" data-autofocus={auto || undefined} /></FormRow>)}
          <StatusNote error={guardianAct.error} />
          <ConfirmActionBar confirmLabel="Stage Backup" busyLabel="Encrypting…" busy={guardianAct.busy} onCancel={closeGuardian} onConfirm={() => void guardianAct.run()} />
        </div>
      </Modal>
    </>
  );
}
