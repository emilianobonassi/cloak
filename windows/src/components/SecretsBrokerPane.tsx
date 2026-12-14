// Cloak Secrets & SSH Broker UI (Windows & Linux), built on nearai/op-broker (MIT): https://github.com/nearai/op-broker.
import { useCallback, useEffect, useRef, useState } from "react";
import { KeyRound, Signature, Trash2, X } from "lucide-react";
import { normalizeHostLabelCommit, secretsBrokerRemoteAccess, type AppStateSnapshot, type SecretsBrokerPolicyDto, type SecretsBrokerSnapshotDto } from "../types/cloak";
import { errText } from "../lib/format";
import { useCopyText, usePolling, useSeqGuard } from "../lib/hooks";
import { cloakIpc } from "../lib/ipc";
import { deviceNoun } from "../lib/platform";
import { humanizeSlug } from "../lib/uiHelpers";
import { CopySnippet, StatusPill } from "./Controls";
import { OutsideLink } from "./Feedback";
import { AlertBanner, CopyButton, InlineSaveField, ItemRow, PaginatedList, RefreshButton, SectionCard, StatusNote, TechDetailsDisclosure } from "./primitives";

const OP_BROKER_URL = "https://github.com/nearai/op-broker";
const OP_CLI_URL = "https://developer.1password.com/docs/cli/get-started/";
const EMPTY_HOST = { alias: "", address: "", port: "", replace: false };
const TUNNEL_META: Record<string, { label: string; tone: "green" | "amber" | "red" | "neutral"; active: boolean }> = {
  running: { label: "SSH running", tone: "neutral", active: true }, connecting: { label: "Connecting…", tone: "amber", active: true },
  retrying: { label: "Reconnecting…", tone: "amber", active: true }, error: { label: "Error", tone: "red", active: false },
};
const POLICY_LIMITS = [
  ["ssh_approval_max_minutes", "Max timed SSH (min, 0=off)", 0, 120, 5, 0],
  ["approval_cache_seconds", "Approval cache (sec)", 0, 3600, 60, 0],
  ["approval_timeout_seconds", "Prompt timeout (sec)", 5, 600, 10, 60],
] as const;
const auditTone = (d: string): "green" | "amber" | "red" | "neutral" => d === "approved" ? "green" : d === "ended" ? "neutral" : d.startsWith("blocked") ? "red" : "amber";
const auditLabel = (d: string): string => d.toLowerCase().startsWith("blocked") ? "Blocked" : humanizeSlug(d, { approved: "Approved", ended: "Ended", denied: "Blocked" });
const Prereq = ({ label, ok, note }: { label: string; ok: boolean; note: string }) => <span title={note} className="inline-flex items-center gap-1.5 text-[11.5px] font-medium"><span aria-hidden="true" className={`h-1.5 w-1.5 rounded-full ${ok ? "bg-ok" : "bg-muted/60"}`} /><span className={ok ? "text-ink" : "text-sec"}>{label}</span></span>;

export function SecretsBrokerPane({ state, onAnnounce }: { state: AppStateSnapshot; onAnnounce: (msg: string) => void }) {
  const [snap, setSnap] = useState<SecretsBrokerSnapshotDto | null>(null), [busy, setBusy] = useState<string | null>(null);
  const [statusMsg, setStatusMsg] = useState<string | null>(null), [errMsg, setErrMsg] = useState<string | null>(null);
  const [hostDraft, setHostDraft] = useState(""), [newVault, setNewVault] = useState(""), [newKey, setNewKey] = useState("");
  const [newHost, setNewHost] = useState(EMPTY_HOST), [manualCopy, setManualCopy] = useState(false);
  const { copiedKey, copy } = useCopyText(onAnnounce);
  const [draft, setDraft] = useState<SecretsBrokerPolicyDto | null>(null), [failedSave, setFailedSave] = useState<SecretsBrokerPolicyDto | null>(null);
  const writes = useRef(Promise.resolve()), pending = useRef(0), rev = useSeqGuard(), announce = useRef(onAnnounce);
  announce.current = onAnnounce;
  const { allowed: remoteAllowed, blockedReason: remoteBlockedReason } = secretsBrokerRemoteAccess(state), dev = deviceNoun(state.platform);
  const run = useCallback(async (action: string, params: Record<string, unknown> = {}, busyLabel?: string, background = false, clearDraft = false) => {
    pending.current++;
    if (!background) { setErrMsg(null); setStatusMsg(null); }
    if (busyLabel) setBusy(busyLabel);
    try {
      if (action === "status") await writes.current;
      const id = rev.next();
      const next = await cloakIpc.secretsBrokerAction(action, params);
      if (rev.isCurrent(id)) {
        setSnap(next);
        if (clearDraft) { setDraft(null); setFailedSave(null); }
        if (action === "status" && !background) setHostDraft((cur) => cur || next.remoteHost);
        if (next.statusMessage) { setStatusMsg(next.statusMessage); announce.current(next.statusMessage); }
      }
      return next;
    } catch (e) {
      if (!background) setErrMsg(errText(e));
    } finally {
      pending.current--;
      if (busyLabel) setBusy(null);
    }
  }, [rev]);
  useEffect(() => { void run("status"); }, [run]);
  usePolling(true, 10_000, () => { if (!pending.current) void run("status", {}, undefined, true); });

  const policy = draft ?? snap?.policy;
  const savePolicy = (next: SecretsBrokerPolicyDto) => {
    // Each write replaces the entire policy. Edit the latest draft while prior writes finish.
    setDraft(next);
    setFailedSave(null);
    writes.current = writes.current.then(async () => {
      const saved = await run("save_policy", { policy: next });
      if (saved) {
        setSnap((cur) => cur && { ...cur, policy: saved.policy });
        setDraft((cur) => cur === next ? null : cur);
      } else setFailedSave(next);
    });
  };
  const tm = TUNNEL_META[snap?.tunnelState.state ?? ""] ?? { label: "Stopped", tone: "neutral" as const, active: false };
  const authLabel = snap?.biometricsLabel ?? (state.platform === "windows" ? "Windows Hello" : "Linux Polkit");
  const missing1Password = Boolean(snap && !snap.opCliPath && !snap.onePasswordAgentAvailable);
  const opInstallCmd = state.platform === "windows" ? "winget install AgileBits.1Password.CLI" : "sudo apt install 1password-cli";
  const trimmedHost = hostDraft.trim();
  const hostInvalid = trimmedHost.length > 0 && (trimmedHost.startsWith("-") || /\s/.test(trimmedHost));

  return (
    <div className="space-y-4">
      <SectionCard headingId="secrets-broker-overview" title="Secrets & SSH Broker" className="p-5 space-y-3.5"
        badge={<div className="flex items-center gap-1.5"><StatusPill tone={snap?.isRunning ? "green" : "neutral"}>{snap?.isRunning ? "Running" : "Stopped"}</StatusPill>{policy?.error && <StatusPill tone="amber">Policy error</StatusPill>}</div>}
        subtitle={`${authLabel} approval on this ${dev} for 1Password secrets, SSH keys, and Git signing — zero plaintext credentials stored on agents or remote VMs.`}
        actions={<>
          {snap?.isRunning ? <><button type="button" disabled={busy !== null} onClick={() => void run("stop_broker", {}, "Stopping…")} className="cloak-btn-secondary">Stop</button><button type="button" disabled={!snap.activeApprovals.length} onClick={() => void run("revoke_all_approvals")} className="cloak-btn-secondary">Revoke Approvals</button></>
            : <button type="button" disabled={busy !== null} onClick={() => void run("start_broker", {}, "Starting…")} className="cloak-btn-primary">Start Broker</button>}
          <RefreshButton busy={busy !== null} onClick={() => void run("status")} />
        </>}>
        <div className="flex flex-wrap items-center gap-x-4 gap-y-1.5 text-[11.5px]">
          {([
            ["1Password CLI", Boolean(snap?.opCliPath), snap?.opCliPath ?? "Install 1Password CLI (`op`) and enable 1Password Desktop CLI integration."],
            ["1Password SSH Agent", Boolean(snap?.onePasswordAgentAvailable), snap?.onePasswordAgentAvailable ? (snap.upstreamAgentPath ?? "") : "Enable Settings → Developer → Use the SSH agent in 1Password Desktop."],
            [authLabel, authLabel !== "Unavailable" && authLabel !== "Polkit policy missing", authLabel === "Polkit policy missing" ? "Install the .deb/.rpm package or copy sh.regents.cloak.policy into /usr/share/polkit-1/actions/." : "Used for per-request owner approval."],
            ["Local CLI", Boolean(snap?.localCliInstalled), "~/.local/bin/op-remote & git-ssh-sign"],
          ] as const).map(([label, ok, note]) => <Prereq key={label} label={label} ok={ok} note={note} />)}
        </div>
        {missing1Password && (
          <AlertBanner tone="warn" title="1Password CLI and SSH Agent not detected" actions={<><OutsideLink href={OP_CLI_URL} label="Get 1Password CLI" /><CopyButton value={opInstallCmd} label="Copy Install Command" onAnnounce={onAnnounce} announceMsg="Copied 1Password CLI install command" /></>}>
            <p className="text-sec">Install the 1Password CLI or turn on the 1Password SSH Agent in 1Password Desktop before starting the broker or tunnel.</p>
          </AlertBanner>
        )}
        {policy?.error && <AlertBanner tone="warn" title={`Broker paused until policy is fixed: ${policy.error}`} />}
        {busy && <p className="text-[12px] text-sec">{busy}</p>}
        <StatusNote notice={statusMsg} error={errMsg} />
        {snap && (
          <TechDetailsDisclosure title="Local Socket Paths & Directory">
            <div className="space-y-2">{([["Secrets socket", snap.secretsSocketPath], ["SSH agent socket", snap.agentSocketPath], ["Broker dir", snap.baseDir]] as const).map(([label, val]) => <CopySnippet key={label} label={label} value={val} onCopied={onAnnounce} />)}</div>
          </TechDetailsDisclosure>
        )}
        <div className="flex flex-wrap items-center gap-2 text-[11.5px] text-muted"><span>Built on the design of</span><OutsideLink href={OP_BROKER_URL} label="nearai/op-broker" /><span>(MIT License).</span></div>
      </SectionCard>

      <SectionCard headingId="secrets-broker-targets" title="Local & Cloud Targets" className="p-5 space-y-4">
        <ItemRow
          className="p-0" primary={`Local Apps on This ${dev}`}
          secondary="Installs local helper tools so apps can request approved secrets and Git signing without replacing 1Password CLI. Works offline in Local-only mode."
          actions={<>
            <button type="button" onClick={() => void run("install_local_cli")} className="cloak-btn-secondary">{snap?.localCliInstalled ? "Reinstall Local CLI" : "Install Local CLI"}</button>
            {snap?.agentInstructionsSnippet
              ? <button type="button" onClick={async () => setManualCopy(!(await copy(snap.agentInstructionsSnippet, "agent prompt")))} className="cloak-btn-secondary">{copiedKey && !manualCopy ? "Copied" : "Copy Agent Prompt"}</button>
              : <><span className="text-[12px] text-sec">Agent prompt unavailable.</span><button type="button" onClick={() => void run("status")} className="cloak-btn-secondary">Refresh</button></>}
          </>}
        />
        {manualCopy && snap?.agentInstructionsSnippet && <div>
          <p role="alert" className="text-[12px] text-warn">Couldn’t copy automatically. Select and copy the prompt below.</p>
          <pre className="select-all whitespace-pre-wrap [overflow-wrap:anywhere] text-[12px]">{snap.agentInstructionsSnippet}</pre>
        </div>}
        <div className="space-y-2 border-t border-hairline pt-3">
          <div className="flex flex-wrap items-center gap-2"><p className="text-[13px] font-medium">Remote Linux / Cloud VM (Reverse SSH Tunnel)</p><StatusPill tone={tm.tone}>{tm.label}</StatusPill></div>
          <div className="flex flex-wrap items-center gap-2">
            <input value={hostDraft} onChange={(e) => setHostDraft(e.target.value)} onBlur={() => { if (!hostInvalid) void run("set_remote_host", { host: hostDraft }); }} placeholder="SSH host alias (e.g. devbox)" aria-label="Remote SSH host alias" className="cloak-input min-w-[180px] flex-1" />
            {tm.active ? <button type="button" onClick={() => void run("stop_tunnel")} className="cloak-btn-secondary">Stop Tunnel</button>
              : <button type="button" disabled={!remoteAllowed || !trimmedHost || hostInvalid || missing1Password} title={remoteBlockedReason ?? (hostInvalid ? "Host alias cannot start with '-' or contain whitespace." : missing1Password ? "Install 1Password CLI or enable 1Password SSH Agent first." : undefined)} onClick={() => void run("start_tunnel", { host: trimmedHost })} className="cloak-btn-primary">Start Tunnel</button>}
            <button type="button" disabled={!remoteAllowed || busy !== null || !trimmedHost || hostInvalid} title={remoteBlockedReason ?? (hostInvalid ? "Host alias cannot start with '-' or contain whitespace." : undefined)} onClick={() => void run("install_remote_cli", { host: trimmedHost }, `Installing op-remote on ${trimmedHost}…`)} className="cloak-btn-secondary">Install Remote CLI…</button>
          </div>
          {hostInvalid && <p role="alert" className="text-[11.5px] text-warn">SSH host alias cannot start with &quot;-&quot; or contain spaces.</p>}
          {snap?.tunnelState.state === "running" && <p className="text-[11.5px] text-sec">SSH started for {snap.tunnelState.host}. Cloak hasn’t verified the connection.</p>}
          {(snap?.tunnelState.state === "retrying" || snap?.tunnelState.state === "error") && <p className="text-[11.5px] text-warn">{snap.tunnelState.host ? `${snap.tunnelState.host}: ` : ""}{snap.tunnelState.detail}</p>}
          {remoteBlockedReason && snap?.tunnelState.state === "stopped" && <p className="text-[11.5px] text-sec">{remoteBlockedReason} Local apps on this {dev} remain available.</p>}
        </div>
      </SectionCard>

      {policy && (
        <SectionCard headingId="secrets-broker-policy" title="Allowed Vaults & Keys" subtitle="Checked on every request. The broker stays paused if this policy file has an error." className="p-5 space-y-3.5"
          actions={<><button type="button" onClick={() => void run("open_policy")} className="cloak-btn-secondary">Open Policy File</button><button type="button" onClick={() => void run("status", {}, undefined, false, true)} className="cloak-btn-secondary">Reload</button></>}>
          {draft && (failedSave === draft
            ? <div role="alert" className="flex flex-wrap items-center gap-2 text-[12px] text-warn">Policy changes weren’t saved.
                <button type="button" className="cloak-btn-secondary" onClick={() => savePolicy(draft)}>Retry Save</button>
              </div>
            : <p role="status" className="text-[12px] text-sec">Saving policy…</p>)}
          <div className="flex flex-wrap items-center justify-between gap-2">
            <label htmlFor="sb-host-label" className="text-[12.5px] font-medium">Host label in prompts</label>
            <input id="sb-host-label" key={policy.host_label} defaultValue={policy.host_label} className="cloak-input w-[180px]"
              onBlur={(e) => { const { next, resetValue } = normalizeHostLabelCommit(e.currentTarget.value, policy.host_label); e.currentTarget.value = resetValue; if (next) savePolicy({ ...policy, host_label: next }); }}
              onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); e.currentTarget.blur(); } }} />
          </div>
          <div className="space-y-1.5 border-t border-hairline pt-3">
            <p className="text-[12.5px] font-medium">Allowed 1Password vaults</p>
            {!policy.allowed_vaults.length ? <p className="text-[11.5px] text-sec">None yet. Add a vault name such as Agents.</p>
              : <div className="flex flex-wrap gap-1.5">{policy.allowed_vaults.map((v) => <span key={v} className="inline-flex items-center gap-1 rounded-full border border-hairline bg-subtle px-2.5 py-0.5 font-mono-cloak text-[11.5px]">{v}<button type="button" aria-label={`Remove vault ${v}`} onClick={() => savePolicy({ ...policy, allowed_vaults: policy.allowed_vaults.filter((x) => x !== v) })} className="text-muted hover:text-ink cursor-pointer"><X aria-hidden="true" className="h-3 w-3" /></button></span>)}</div>}
            <InlineSaveField buttonLabel="Add Vault" disabled={!newVault.trim()} onSubmit={() => { const v = newVault.trim(); if (v && !policy.allowed_vaults.includes(v)) savePolicy({ ...policy, allowed_vaults: [...policy.allowed_vaults, v] }); setNewVault(""); }}>
              <input value={newVault} onChange={(e) => setNewVault(e.target.value)} placeholder="Vault name (e.g. Agents)" className="cloak-input min-w-0 flex-1" />
            </InlineSaveField>
          </div>
          <div className="space-y-1.5 border-t border-hairline pt-3">
            <p className="text-[12.5px] font-medium">Allowed 1Password SSH keys</p>
            <PaginatedList items={policy.ssh_keys} as="div" className="space-y-1.5" empty={<p className="text-[11.5px] text-sec">None configured. Add exact 1Password SSH Key item titles below.</p>} renderItem={(k) => {
              const ks = policy.key_settings[k] ?? { git_signing_only: false };
              return <ItemRow key={k} mono className="cloak-subtle px-2.5 py-1.5" primary={<span className="inline-flex items-center gap-1.5">{ks.git_signing_only ? <Signature aria-hidden="true" className="h-3.5 w-3.5 text-sec" /> : <KeyRound aria-hidden="true" className="h-3.5 w-3.5 text-sec" />}{k}</span>} actions={<><label className="inline-flex items-center gap-1.5 text-[11.5px] text-sec cursor-pointer"><input type="checkbox" checked={ks.git_signing_only} onChange={(e) => { const on = e.target.checked; savePolicy({ ...policy, key_settings: { ...policy.key_settings, [k]: { git_signing_only: on, cache_seconds: on && ks.cache_seconds == null ? 900 : ks.cache_seconds } } }); }} />Git signing only</label><button type="button" aria-label={`Remove SSH key ${k}`} onClick={() => { const nextKs = { ...policy.key_settings }; delete nextKs[k]; savePolicy({ ...policy, ssh_keys: policy.ssh_keys.filter((x) => x !== k), key_settings: nextKs }); }} className="text-muted hover:text-err cursor-pointer"><Trash2 aria-hidden="true" className="h-3.5 w-3.5" /></button></>} />;
            }} />
            <InlineSaveField buttonLabel="Add Key" disabled={!newKey.trim()} onSubmit={() => { const k = newKey.trim(); if (k && !policy.ssh_keys.includes(k)) savePolicy({ ...policy, ssh_keys: [...policy.ssh_keys, k] }); setNewKey(""); }}>
              <input value={newKey} onChange={(e) => setNewKey(e.target.value)} placeholder="1Password SSH key title (e.g. devbox-ssh)" className="cloak-input min-w-0 flex-1" />
            </InlineSaveField>
          </div>
          <div className="grid gap-2.5 sm:grid-cols-3 border-t border-hairline pt-3 text-[12px]">
            {POLICY_LIMITS.map(([key, label, min, max, step, fallback]) => (
              <label key={key} className="space-y-1"><span className="text-sec block">{label}</span><input type="number" min={min} max={max} step={step} value={Math.round(policy[key])} onChange={(e) => savePolicy({ ...policy, [key]: Math.max(min, Math.min(max, Number(e.target.value) || fallback)) })} className="cloak-input w-full tabular-nums" /></label>
            ))}
          </div>
        </SectionCard>
      )}

      <SectionCard headingId="secrets-broker-hosts" title="Trusted SSH Servers" subtitle="Timed SSH approvals only work for servers pinned here." className="p-5 space-y-3">
        <PaginatedList items={snap?.knownHosts ?? []} as="div" className="space-y-1.5" empty={<p className="text-[12px] text-sec">No trusted SSH servers yet. Add a server below to allow timed SSH approvals.</p>} renderItem={(h) => <ItemRow key={h.id} primary={h.alias} secondary={<span className="font-mono-cloak">{h.keyType} · {h.fingerprint}</span>} actions={<button type="button" aria-label={`Remove trusted server ${h.alias}`} onClick={() => void run("remove_known_host", { alias: h.alias })} className="text-muted hover:text-err cursor-pointer"><Trash2 aria-hidden="true" className="h-3.5 w-3.5" /></button>} />} />
        <InlineSaveField buttonLabel="Scan & Pin" disabled={!newHost.alias.trim() || !newHost.address.trim() || busy !== null} onSubmit={() => void run("add_known_host", newHost, `Scanning SSH host key for ${newHost.alias}…`).then((saved) => { if (saved) setNewHost((cur) => cur === newHost ? EMPTY_HOST : cur); })}>
          <input aria-label="Host alias" value={newHost.alias} onChange={(e) => setNewHost({ ...newHost, alias: e.target.value })} placeholder="Alias (e.g. web01)" className="cloak-input w-[135px]" />
          <input aria-label="Host or IP" value={newHost.address} onChange={(e) => setNewHost({ ...newHost, address: e.target.value })} placeholder="Host or IP" className="cloak-input min-w-[140px] flex-1" />
          <input aria-label="Port" value={newHost.port} onChange={(e) => setNewHost({ ...newHost, port: e.target.value })} placeholder="22" className="cloak-input w-[64px] tabular-nums" />
          <label className="inline-flex items-center gap-1 text-[11.5px] text-sec cursor-pointer"><input type="checkbox" checked={newHost.replace} onChange={(e) => setNewHost({ ...newHost, replace: e.target.checked })} />Replace</label>
        </InlineSaveField>
      </SectionCard>

      <SectionCard headingId="secrets-broker-approvals" title="Active Timed SSH Approvals" className="p-5 space-y-2.5">
        <PaginatedList items={snap?.activeApprovals ?? []} as="div" className="space-y-1.5" empty={<p className="text-[12px] text-sec">No active timed SSH approvals. Approvals stay in memory and clear immediately when the broker stops.</p>} renderItem={(a) => <ItemRow key={a.id} primary={a.hosts.join(", ")} badge={<StatusPill tone="green">{Math.ceil(a.secondsLeft / 60)} min left</StatusPill>} secondary={`ID ${a.id} · Keys: ${a.keys.join(", ")} · ${a.why}`} actions={<button type="button" onClick={() => void run("revoke_approval", { id: a.id })} className="cloak-btn-secondary text-err">Revoke</button>} />} />
      </SectionCard>

      <SectionCard headingId="secrets-broker-audit" title="Audit Trail" className="p-5 space-y-2.5" actions={<button type="button" onClick={() => void run("open_audit")} className="cloak-btn-secondary">Open Log File</button>}>
        <PaginatedList items={snap?.recentAudit ?? []} step={10} as="div" className="space-y-1.5" empty={<p className="text-[12px] text-sec">No secret or SSH requests logged yet.</p>} renderItem={(e) => <div key={e.id} className="flex items-center gap-2.5 text-[12px]"><StatusPill tone={auditTone(e.decision)}>{auditLabel(e.decision)}</StatusPill><div className="min-w-0 flex-1"><p className="font-mono-cloak truncate text-[11.5px]">{e.summary}</p><p className="text-[10.5px] tabular-nums text-muted">{e.kind} · {e.host} · {e.ts}</p></div></div>} />
        <p className="text-[11px] text-muted">Private local log · never stores secret values</p>
      </SectionCard>
    </div>
  );
}
