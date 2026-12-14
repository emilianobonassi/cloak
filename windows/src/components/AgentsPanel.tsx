import { useEffect, useRef, useState } from "react";
import { ArrowUpRight, UsersRound } from "lucide-react";
import { useAsyncAction } from "../lib/hooks";
import { cloakIpc } from "../lib/ipc";
import { evaluateRegentsAccess } from "../lib/regentsGuard";
import type { AppStateSnapshot, RegentsItem } from "../types/cloak";
import { Modal } from "./Controls";

export default function AgentsPanel({ state, torRunning, initialId, onClose, onOpenApps, onStartTor, onOpenConnections }: {
  state: AppStateSnapshot; torRunning: boolean; initialId?: string; onClose: () => void; onOpenApps: (tab: "apps" | "permissions") => void;
  onStartTor?: () => void; onOpenConnections?: () => void;
}) {
  const [agents, setAgents] = useState<RegentsItem[]>([]), [id, setId] = useState(""), [name, setName] = useState("");
  const [hasCode, setHasCode] = useState(false), code = useRef<HTMLInputElement>(null);
  const agent = agents.find((item) => item.input === id);
  const { online, canRunAgentOnlineOp } = evaluateRegentsAccess({
    securityProfile: state.securityProfile,
    offlineSessionEnforced: state.offlineSessionEnforced,
    tokenTor: state.firewallSnapshot.tokenTor,
    torRunning,
  });
  const torNeeded = online && !canRunAgentOnlineOp;
  function clearCode() {
    if (code.current) code.current.value = "";
    setHasCode(false);
  }
  const load = useAsyncAction(async () => {
    const { items } = await cloakIpc.regentsWork("identities");
    setAgents(items); setId((initialId ? items.find((item) => item.input === initialId) : items[0])?.input ?? "");
  });
  useEffect(() => { void load.run(); }, [load.run]);
  useEffect(clearCode, [online, id]);

  const action = useAsyncAction(async (op: "create" | "pair" | "status" | "open") => {
    if (op === "open") return cloakIpc.openRegentsUrl("https://regents.sh/account/agents");
    if ((op === "pair" || op === "status") && (!online || torNeeded)) return;
    const input = op === "create" ? name.trim() : id;
    const rawCode = (code.current?.value ?? "").trim();
    const request = op === "pair" ? { op, input, code: rawCode } as const : { op, input };
    clearCode();
    const { items: [updated] } = await cloakIpc.regentsAgent(request);
    if (!updated) throw new Error("Regents didn’t confirm the result. Check status before trying again.");
    setAgents((prev) => prev.some((a) => a.input === updated.input)
      ? prev.map((a) => a.input === updated.input ? updated : a) : [...prev, updated]);
    setId(updated.input); setName("");
  });
  const busy = action.busy;
  return <Modal open title="Agents" titleIcon={<UsersRound aria-hidden="true" size={18} />} busy={busy} onClose={onClose}
    subtitle="Pair an agent on this device with your Regents account." maxWidth="max-w-xl"
    footer={<button type="button" className="cloak-btn-secondary" disabled={busy} onClick={onClose}>Done</button>}>
    <div className="space-y-4 [overflow-wrap:anywhere]">
      {load.busy ? <p role="status">Checking local agents…</p> : load.error ?
        <p role="alert">{load.error} <button type="button" className="cloak-btn-secondary" onClick={() => load.run()}>Try again</button></p> : <>
        {agents.length > 0 && <label className="block font-medium">Local agent
          <select data-testid="cloak.agents.identity" value={id} className="cloak-input mt-1 w-full" disabled={busy}
            onChange={(event) => { action.clearError(); setId(event.target.value); }}>
            {agents.map((a) => <option key={a.input} value={a.input}>{a.title}</option>)}
            <option value="">New local agent…</option>
          </select>
        </label>}
        {!agent ? <>
          <label className="block font-medium">Agent name
            <input className="cloak-input block mt-1 w-full" data-testid="cloak.agents.name" maxLength={80} disabled={busy} value={name} onChange={(e) => setName(e.target.value)} />
          </label>
          <p className="text-sec">Create an identity on this device first. You can pair it later.</p>
          <button type="button" data-testid="cloak.agents.create" className="cloak-btn-primary" disabled={busy || !name.trim()} onClick={() => action.run("create")}>Create local agent</button>
        </> : <>
          <div className="rounded-lg border border-hairline bg-subtle p-4 space-y-1">
            <p className="font-semibold" role="status">{agent.kind}</p>
            <p className="whitespace-pre-wrap text-sec select-text" dir="auto">{agent.detail}</p>
          </div>
          {agent.op && <>
            <div className="flex flex-wrap gap-2">
              <button type="button" data-testid="cloak.agents.getCode" disabled={busy || !online} className="cloak-btn-secondary inline-flex items-center gap-1" onClick={() => action.run("open")}>
                {agent.op === "pair" ? "Get pairing code" : "Manage on Regents Web"}<ArrowUpRight aria-hidden="true" size={14} />
              </button>
              <button type="button" data-testid="cloak.agents.status" className="cloak-btn-secondary" disabled={busy || !online || torNeeded} onClick={() => action.run("status")}>Check status</button>
            </div>
            {agent.op === "pair" && <>
              <label className="block font-medium">Pairing code
                <input data-testid="cloak.agents.code" ref={code} type="password" autoComplete="one-time-code" maxLength={128} className="cloak-input mt-1 w-full" disabled={busy || !online}
                  onChange={(e) => setHasCode(!!e.target.value.trim())} />
              </label>
              <p className="text-sec">On Regents Web, choose Pair New Agent. Pairing sends your code and {agent.title}’s identity to Regents.</p>
              <button type="button" data-testid="cloak.agents.pair" disabled={busy || !online || torNeeded || !hasCode} className="cloak-btn-primary" onClick={() => action.run("pair")}>Pair agent</button>
            </>}
          </>}
        </>}
        {!online && (
          <div className="flex flex-wrap items-center justify-between gap-2 text-sec">
            <span>Pairing and status checks need Cloud allowed and an online session.</span>
            {onOpenConnections && <button type="button" className="cloak-btn-secondary shrink-0 text-[12px]" onClick={() => { onClose(); onOpenConnections(); }}>Open Connections</button>}
          </div>
        )}
        {torNeeded && (
          <div className="flex flex-wrap items-center justify-between gap-2 text-sec">
            <span>Tor routing is on, but Tor isn’t running. Start Tor before pairing or checking status on Regents.</span>
            {onStartTor && <button type="button" className="cloak-btn-secondary shrink-0 text-[12px]" onClick={onStartTor}>Start Tor</button>}
          </div>
        )}
        {busy && <p role="status">Working…</p>}
        {action.error && <p role="alert" className="text-err">{action.error}</p>}
      </>}
      <div className="space-y-2 border-t border-hairline pt-4">
        <h3 className="font-semibold">Cloak Incognito</h3>
        <p className="text-sec">Choose which apps can connect and what they can access. Pairing leaves those permissions unchanged.</p>
        <div className="flex flex-wrap gap-2">
          <button type="button" className="cloak-btn-secondary" data-testid="cloak.agents.incognito" disabled={busy} onClick={() => onOpenApps("apps")}>Open Cloak Incognito</button>
          <button type="button" className="cloak-btn-secondary" disabled={busy} onClick={() => onOpenApps("permissions")}>Review app permissions</button>
        </div>
      </div>
    </div>
  </Modal>;
}
