import { useCallback, useEffect, useState } from "react";
import { ArrowUpRight, Download, Globe, Laptop, QrCode, RefreshCw, ShieldCheck, Smartphone, Unlink } from "lucide-react";
import { StatusPill } from "./Controls";
import { CopyableField, ItemRow, PaginatedList, QrPairingModal, RefreshButton, SectionCard, StatusNote, SubtlePanel, useQuoteCountdown } from "./primitives";
import { errText, shortMiddle } from "../lib/format";
import { useKeyedAsync, usePolling, useSeqGuard } from "../lib/hooks";
import { cloakIpc } from "../lib/ipc";
import { isRegentsAccountAllowed } from "../lib/regentsGuard";
import type { PendingDeviceLinkDto, RegentsAccountStatusDto, RegentsTechtreeDownloadResultDto, RegentsTechtreeOrderDto, SecurityProfile } from "../types/cloak";

const RAIL_LABELS: Record<string, string> = {
  base_x402: "Base x402",
  tempo_mpp: "Tempo MPP",
  arc_x402: "Arc x402",
  arc_mpp: "Arc MPP",
  stripe_mpp: "Stripe MPP",
  stripe_checkout: "Stripe",
};

const POLL_FAIL: Record<string, string> = {
  denied: "The link request was declined. Generate a new code to try again.",
  expired: "This QR code expired. Generate a new code to continue.",
  consumed: "This QR code was already used. Generate a new code to retry.",
};
const isAuthSessionError = (msg: string) => /revoked|expired|unauthori[sz]ed|no regents account/i.test(msg);

const DeviceIcon = ({ platform }: { platform: string }) => {
  const l = platform.toLowerCase(), Icon = l.includes("ios") || l.includes("android") || l.includes("phone") ? Smartphone : l.includes("web") ? Globe : Laptop;
  return <Icon aria-hidden="true" className="h-3.5 w-3.5 shrink-0" />;
};

export function RegentsAccountCard({ securityProfile, offlineSessionEnforced = false, onOpenConnections, onAnnounce }: { securityProfile: SecurityProfile; offlineSessionEnforced?: boolean; onOpenConnections?: () => void; onAnnounce: (msg: string) => void }) {
  const [status, setStatus] = useState<RegentsAccountStatusDto | null>(null), [sheetOpen, setSheetOpen] = useState(false);
  const [pending, setPending] = useState<PendingDeviceLinkDto | null>(null), [sheetError, setSheetError] = useState<string | null>(null);
  const [techtreeOrders, setTechtreeOrders] = useState<RegentsTechtreeOrderDto[]>([]);
  const [downloadedByOrder, setDownloadedByOrder] = useState<Record<string, RegentsTechtreeDownloadResultDto>>({});
  const act = useKeyedAsync(), linkSeq = useSeqGuard(), ordersSeq = useSeqGuard();
  const { setError: setActError, clearError: clearActError } = act;

  const loadStatus = useCallback(async () => { try { setStatus(await cloakIpc.getRegentsAccountState()); } catch { /* keep last */ } }, []);
  const loadTechtreeOrders = useCallback(async () => {
    const seq = ordersSeq.next();
    try {
      const orders = await cloakIpc.listRegentsTechtreeOrders();
      if (!ordersSeq.isCurrent(seq)) return;
      setTechtreeOrders(orders);
      clearActError();
    } catch (err) {
      if (!ordersSeq.isCurrent(seq)) return;
      const msg = errText(err);
      setActError(msg);
      if (isAuthSessionError(msg)) {
        setTechtreeOrders([]);
        setDownloadedByOrder({});
        void loadStatus();
      }
    }
  }, [ordersSeq, setActError, clearActError, loadStatus]);
  useEffect(() => {
    void loadStatus();
    if (securityProfile !== "privateCloud" || offlineSessionEnforced) {
      linkSeq.invalidate();
      ordersSeq.invalidate();
      setSheetOpen(false);
      setPending(null);
      setSheetError(null);
      setTechtreeOrders([]);
      setDownloadedByOrder({});
      clearActError();
    }
  }, [securityProfile, offlineSessionEnforced, loadStatus, linkSeq, ordersSeq, clearActError]);

  const allowed = isRegentsAccountAllowed(securityProfile, status?.allowedInCurrentProfile, offlineSessionEnforced);
  useEffect(() => { if (allowed && status?.connected) void loadTechtreeOrders(); }, [allowed, status?.connected, loadTechtreeOrders]);
  const { expired: isExpired } = useQuoteCountdown(sheetOpen ? pending?.expiresAtUnix : null);
  usePolling(Boolean(allowed && sheetOpen && pending && !isExpired), pending ? Math.max(2000, Math.min(5000, pending.pollIntervalSeconds * 1000)) : 2000, async () => {
    const seq = linkSeq.next();
    try {
      const res = await cloakIpc.pollRegentsDeviceLink();
      if (!linkSeq.isCurrent(seq)) return;
      setStatus(res.status);
      if (res.poll.state === "approved") { linkSeq.invalidate(); setPending(null); setSheetOpen(false); setSheetError(null); onAnnounce("Regents Account connected."); }
      else if (POLL_FAIL[res.poll.state]) { setPending(null); setSheetError(POLL_FAIL[res.poll.state]); }
    } catch (err) {
      if (!linkSeq.isCurrent(seq)) return;
      const msg = errText(err); if (msg.toLowerCase().includes("expired")) { setPending(null); setSheetError(msg); }
    }
  });

  const startLink = () => {
    const seq = linkSeq.next();
    void act.run("start", async () => {
      setSheetError(null);
      try {
        const next = await cloakIpc.startRegentsDeviceLink();
        if (!linkSeq.isCurrent(seq)) { void cloakIpc.cancelRegentsDeviceLink().catch(() => {}); return; }
        setPending(next);
      } catch (err) { if (linkSeq.isCurrent(seq)) { setPending(null); setSheetError(errText(err)); } }
    });
  };
  const closeSheet = () => { linkSeq.invalidate(); setSheetOpen(false); setPending(null); setSheetError(null); void cloakIpc.cancelRegentsDeviceLink().catch(() => {}); };
  const runCard = (kind: "refresh" | "disconnect", fn: () => Promise<RegentsAccountStatusDto>, msg: string) => void act.run(kind, async () => {
    const next = await fn();
    setStatus(next);
    if (kind === "refresh" && next.connected) await loadTechtreeOrders();
    if (kind === "disconnect") { setTechtreeOrders([]); setDownloadedByOrder({}); }
    onAnnounce(msg);
  });
  const downloadOrderPackage = (order: RegentsTechtreeOrderDto) => void act.run(`dl:${order.id}`, async () => {
    try {
      const saved = await cloakIpc.downloadRegentsTechtreePackage(order.id, order.packageSha256 ?? null, order.packageFilename ?? null);
      setDownloadedByOrder((prev) => ({ ...prev, [order.id]: saved }));
      onAnnounce(`Verified and saved ${saved.filename} (${saved.sha256.slice(0, 12)}…) to ${saved.savedPath}.`);
    } catch (err) {
      if (isAuthSessionError(errText(err))) {
        setTechtreeOrders([]);
        setDownloadedByOrder({});
        void loadStatus();
      }
      throw err;
    }
  });
  const account = status?.connected ? status.account : null;

  return (
    <>
      <SectionCard headingId="regents-account-heading" title="Regents Account" className="p-5 space-y-3.5"
        subtitle="Link your Regents Account across web and Regents Mobile to discover paired devices and view linked wallet addresses. Local AI, Library, Anonymous Cloud, and local wallets never require an account."
        actions={status?.connected ? <StatusPill tone={allowed ? "green" : "amber"} icon={<ShieldCheck aria-hidden="true" className="h-3 w-3" />}>{allowed ? "Connected" : "Paused in this mode"}</StatusPill> : <span className="text-[12px] text-muted">Not connected</span>}>
        {!allowed && (
          <ItemRow
            primary={<span className="text-[12px] font-normal text-sec">{status?.profileNotice ?? "Switch Allowed connections to Cloud allowed to link a Regents Account. Zero background requests occur in this mode."}</span>}
            actions={onOpenConnections && <button type="button" className="cloak-btn-secondary shrink-0 text-[11.5px]" onClick={onOpenConnections}>Open Connections</button>}
          />
        )}
        {account ? (
          <div className="space-y-3 pt-1">
            <ItemRow
              className="cloak-subtle px-3.5 py-2.5"
              primary={<span className="text-[13.5px] font-semibold">{account.handle ? `@${account.handle}` : (account.displayName ?? "Regents Account")}</span>}
              secondary={<span title={`Account ID: ${account.privyUserId}`}>Linked Regents Account</span>}
              actions={<>
                <RefreshButton busy={act.isBusy("refresh")} disabled={!allowed || act.isBusy("disconnect")} onClick={() => runCard("refresh", () => cloakIpc.refreshRegentsAccount(), "Refreshed Regents Account summary.")} />
                <button type="button" className="cloak-btn-secondary inline-flex items-center gap-1.5" disabled={act.isBusy("disconnect")} onClick={() => runCard("disconnect", () => cloakIpc.disconnectRegentsAccount(), "Regents Account disconnected and local token removed.")}><Unlink aria-hidden="true" className="h-3.5 w-3.5" />{act.isBusy("disconnect") ? "Disconnecting…" : "Disconnect"}</button>
              </>}
            />
            {account.linkedDevices.length > 0 && (
              <div className="space-y-1.5">
                <p className="text-[12px] font-medium text-sec">Paired devices</p>
                <PaginatedList items={account.linkedDevices} className="space-y-1" renderItem={(d) => (
                  <li key={d.deviceId}><ItemRow className="cloak-subtle px-3 py-1.5" primary={<span className="inline-flex items-center gap-2"><DeviceIcon platform={d.platform} />{d.label}</span>} actions={<span className="text-[11.5px] capitalize text-muted">{d.platform}</span>} /></li>
                )} />
              </div>
            )}
            {account.linkedWallets.length > 0 && (
              <div className="space-y-1.5">
                <p className="text-[12px] font-medium text-sec">Linked wallets (read-only)</p>
                <PaginatedList items={account.linkedWallets} as="div" className="space-y-1" renderItem={(w) => <CopyableField key={`${w.chainType}-${w.address}`} label={`${w.chainType} · Read-only`} value={w.address} display={shortMiddle(w.address, 10, 8)} onAnnounce={onAnnounce} />} />
              </div>
            )}
            <div className="space-y-1.5">
              <div className="flex items-center justify-between">
                <p className="text-[12px] font-medium text-sec">Techtree Skill &amp; Environment Uplift deliveries</p>
                <button type="button" className="cloak-btn-secondary text-[11px] px-2 py-0.5" disabled={!allowed || act.isBusy("orders")} onClick={() => void act.run("orders", loadTechtreeOrders)}>
                  {act.isBusy("orders") ? "Checking…" : "Check deliveries"}
                </button>
              </div>
              {techtreeOrders.length === 0 ? (
                <p className="text-[11.5px] text-muted">Paid Base x402 and Tempo MPP Skill uplift deliverables for this Privy account appear here ready to download.</p>
              ) : (
                <PaginatedList items={techtreeOrders} className="space-y-1.5" renderItem={(order) => {
                  const saved = downloadedByOrder[order.id];
                  const railLabel = order.paymentRail ? (RAIL_LABELS[order.paymentRail] ?? order.paymentRail) : order.lane;
                  return (
                    <li key={order.id}>
                      <ItemRow
                        className="cloak-subtle px-3 py-2"
                        primary={<span className="text-[12.5px] font-medium">{order.title}</span>}
                        secondary={
                          <span className="text-[11.5px] text-muted">
                            {railLabel} · {order.verdict ?? order.state}
                            {saved ? ` · Saved to ${saved.savedPath}` : ""}
                          </span>
                        }
                        actions={
                          order.packageReady ? (
                            <button
                              type="button"
                              className="cloak-btn-primary inline-flex items-center gap-1.5 text-[11.5px]"
                              disabled={!allowed || act.isBusy(`dl:${order.id}`)}
                              onClick={() => downloadOrderPackage(order)}
                            >
                              <Download aria-hidden="true" className="h-3.5 w-3.5" />
                              {act.isBusy(`dl:${order.id}`) ? "Verifying…" : (saved ? "Download again" : "Download .tar.gz")}
                            </button>
                          ) : (
                            <StatusPill tone="amber">{order.stage ?? order.state}</StatusPill>
                          )
                        }
                      />
                    </li>
                  );
                }} />
              )}
            </div>
            <p className="text-[11.5px] text-muted">Your Regents Account stays strictly separate from Cloak Private Funds, Anonymous Cloud, and Local Library keys.</p>
          </div>
        ) : (
          <ItemRow className="p-0 pt-1" primary={<span className="font-normal text-[12px] text-muted">Scan with Regents Mobile or approve in your browser.</span>}
            actions={<button type="button" className="cloak-btn-secondary inline-flex shrink-0 items-center gap-1.5" disabled={!allowed} onClick={() => { setSheetOpen(true); startLink(); }}><QrCode aria-hidden="true" className="h-3.5 w-3.5" />Link Regents Account…</button>} />
        )}
        <StatusNote error={act.error} />
      </SectionCard>

      <QrPairingModal open={sheetOpen} title="Link Regents Account" subtitle="Scan this QR code in Regents Mobile, or open the link in your browser to sign in. Each code is single-use and bound to this device."
        qrValue={act.isBusy("start") || !pending ? "" : pending.qrUrl} qrAriaLabel="QR code to link your Regents Account" expiresAtUnix={sheetOpen && pending ? pending.expiresAtUnix : null}
        copyValue={pending && !isExpired ? pending.shortCode : undefined} copyLabel="Copy code" onRegenerate={startLink} regenerating={act.isBusy("start")} onClose={closeSheet} onAnnounce={onAnnounce}>
        {act.isBusy("start") ? (
          <SubtlePanel className="flex h-[180px] flex-col items-center justify-center gap-2 rounded-[10px]"><RefreshCw aria-hidden="true" className="h-5 w-5 animate-spin" /><span className="text-[12.5px] text-sec">Creating pairing code…</span></SubtlePanel>
        ) : pending && !isExpired ? (
          <div className="space-y-2">
            <div className="font-mono-cloak break-all inline-block rounded-[6px] bg-subtle border border-strong px-3 py-1 text-[16px] font-semibold tracking-[0.12em]">{pending.shortCode}</div>
            <div><button type="button" className="cloak-btn-primary inline-flex items-center gap-1.5" onClick={() => void cloakIpc.openRegentsDeviceLinkBrowser().catch((err) => setSheetError(errText(err)))}>Open in Browser<ArrowUpRight aria-hidden="true" className="h-3.5 w-3.5" /></button></div>
          </div>
        ) : !pending && (
          <SubtlePanel className="p-4 space-y-2.5">
            <p className="text-[12.5px] text-sec">{sheetError ?? "This pairing code expired."}</p>
            <button type="button" className="cloak-btn-primary inline-flex items-center gap-1.5" onClick={startLink}><RefreshCw aria-hidden="true" className="h-3.5 w-3.5" />Generate New Code</button>
          </SubtlePanel>
        )}
        <StatusNote error={pending && !isExpired ? sheetError : null} />
        <p className="text-[11.5px] leading-relaxed text-muted">Includes your Regents identity, paired devices, and read-only wallet addresses. Cloak never shares Private Funds, Anonymous Cloud, or Library keys.</p>
      </QrPairingModal>
    </>
  );
}
