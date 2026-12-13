import { useEffect, useRef, useState } from "react";
import type { AgentStep, AgentTaskEnd, ChatAttachment, ChatTurnFailure, ChatTurnRequest, CloudUsageReceipt, DoorRoute, NearSignature, NearTraceTurnInput, PhalaProof, PhalaReceipt, RagCitationDto, SentRequest, SurplusTurnReceipt, TokenCounts, VenicePays } from "../types/cloak";
import { formatTime } from "./format";
import { useTauriEvent } from "./hooks";
import { cloakIpc } from "./ipc";

export type ChatResend = Pick<ChatTurnRequest, "route" | "model" | "prompt" | "wording" | "allowScrubAndSend" | "allowDegradedNeural" | "attachments" | "pays">;
export interface ChatFailure { kind: ChatTurnFailure; stopped: boolean; question: ChatMessage; resend: ChatResend; localServer?: string | null; }
export interface ChatMessage {
  id: string; role: "user" | "assistant"; text: string; reworded?: string; route: DoorRoute; model: string; pays?: VenicePays;
  blocked?: boolean; neuralPiiBlocked?: boolean; degradedPrivacyReason?: string | null; secretKinds?: string[]; entitiesMasked?: number;
  costMicroUsd?: number; nearSignature?: NearSignature; sentRequest?: SentRequest; attestationSummary?: string | null;
  citations?: RagCitationDto[]; guarantees?: string[]; attachments?: Array<{ id: string; name: string; truncated: boolean; kind?: ChatAttachment["kind"]; detail?: string | null }>;
  tokens?: TokenCounts; surplusReceipt?: SurplusTurnReceipt | null; usageReceipt?: CloudUsageReceipt | null; restoredCount?: number;
  phalaReceipt?: PhalaReceipt | null; phalaProof?: PhalaProof | null;
  source?: "taskmarket"; photoServer?: string | null; failure?: ChatFailure; agent?: true; steps?: AgentStep[]; end?: Exclude<AgentTaskEnd, { kind: "answered" }>;
}
export interface ChatLink { id: string; title: string; }
export interface SavedChats { saving: boolean; chats: Array<{ id: string; created: number; messages: ChatMessage[]; continuedFrom: ChatLink | null; unreadable: boolean }>; }
export interface UnsentTurn { question: ChatMessage; resend: ChatResend; reworded: string; }
export interface RewordStop { title: string; detail: string; back: { text: string; files: ChatAttachment[] } | null; again: boolean; }
export interface PendingTurn { turnId: string; route: DoorRoute; model: string; started: number; sentRequest?: SentRequest; text: string; steps?: AgentStep[]; reworded?: string; }
export interface ChatDraft { route?: DoorRoute; text: string; files: ChatAttachment[]; notice: string | null; }
export const EMPTY_DRAFT: ChatDraft = { text: "", files: [], notice: null };
export const hasDraftContent = (d: ChatDraft) => d.text.trim().length > 0 || d.files.length > 0 || d.notice !== null;

function createStreamMap() {
  let texts: Readonly<Record<string, string>> = {};
  const listeners = new Set<() => void>();
  const emit = () => listeners.forEach((fn) => fn());
  return {
    get: (turnId: string | undefined) => (turnId ? texts[turnId] ?? "" : ""),
    subscribe: (fn: () => void) => { listeners.add(fn); return () => { listeners.delete(fn); }; },
    append(turnId: string, piece: string) {
      if (!piece) return;
      texts = { ...texts, [turnId]: (texts[turnId] ?? "") + piece };
      emit();
    },
    clear(turnId: string) {
      if (!(turnId in texts)) return;
      const copy = { ...texts };
      delete copy[turnId];
      texts = copy;
      emit();
    },
  };
}

function createDraftMap() {
  let drafts: Readonly<Record<string, ChatDraft>> = {};
  const listeners = new Set<() => void>();
  const emit = () => listeners.forEach((fn) => fn());
  return {
    read: () => drafts,
    get: (id: string) => drafts[id] ?? EMPTY_DRAFT,
    subscribe: (fn: () => void) => { listeners.add(fn); return () => { listeners.delete(fn); }; },
    update(id: string, change: (d: ChatDraft) => ChatDraft) {
      const prev = drafts[id] ?? EMPTY_DRAFT, next = change(prev);
      const keep = hasDraftContent(next) || next.route !== undefined;
      if (!keep && !(id in drafts)) return;
      if (keep && prev === next) return;
      const copy = { ...drafts };
      if (keep) copy[id] = next; else delete copy[id];
      drafts = copy;
      emit();
    },
    clear(id: string) {
      if (!(id in drafts)) return;
      const copy = { ...drafts };
      delete copy[id];
      drafts = copy;
      emit();
    },
  };
}
export interface Chat { source?: "taskmarket"; draftNumber?: number; id: string; created: number; messages: ChatMessage[]; continuedFrom: ChatLink | null; unreadable: boolean; stored: boolean; memoryOnly: boolean; pending: PendingTurn | null; rewording: { id: string; route: DoorRoute; original: string; started: number; again: boolean } | null; unsent: UnsentTurn | null; stop: RewordStop | null; }
interface Chats { list: Chat[]; nextDraft: number; openId: string; saving: boolean; busy: boolean; }

const MAX_HELD_ATTACHMENTS = 24;
const attachmentTexts = new Map<string, ChatAttachment>();
export function holdAttachment(file: ChatAttachment) {
  const id = crypto.randomUUID();
  attachmentTexts.set(id, file);
  while (attachmentTexts.size > MAX_HELD_ATTACHMENTS) attachmentTexts.delete(attachmentTexts.keys().next().value!);
  return { id, name: file.name, truncated: file.truncated, kind: file.kind, detail: file.detail ?? null };
}
export const heldAttachment = (id: string) => attachmentTexts.get(id);
const forgetAttachments = (chats: Chat[]) => chats.forEach((c) => c.messages.forEach((m) => m.attachments?.forEach((f) => attachmentTexts.delete(f.id))));

export const chatTitle = (chat: Chat, draft: ChatDraft = EMPTY_DRAFT): string => {
  const first = chat.messages[0]?.text ?? chat.unsent?.question.text ?? chat.rewording?.original;
  const joined = first ? first.split(/\s+/).filter(Boolean).slice(0, 16).join(" ") : "";
  if (joined) return joined;
  if (!hasDraftContent(draft)) return "New chat";
  const prefix = chat.source === "taskmarket" ? "Taskmarket draft" : "Draft";
  const num = chat.draftNumber != null ? ` ${chat.draftNumber}` : "";
  return `${prefix}${num} · ${formatTime(chat.created)}`;
};
export const isEmptyChat = (c: Chat, draft: ChatDraft = EMPTY_DRAFT) => !c.unreadable && c.messages.length === 0 && c.continuedFrom === null && c.rewording === null && c.unsent === null && !hasDraftContent(draft);
export function extractNearTraceTurns(chat: Chat): NearTraceTurnInput[] {
  if (!chat.stored) return [];
  const turns: NearTraceTurnInput[] = [];
  for (let i = 0; i < chat.messages.length; i++) {
    const msg = chat.messages[i], reply = chat.messages[i + 1], sent = reply?.sentRequest?.message ?? "";
    if (msg.role === "user" && reply?.role === "assistant" && !reply.blocked && !reply.failure && sent.trim() && reply.text.trim()) turns.push({ sent, answer: reply.text });
  }
  return turns;
}
const liveChat = (base: SavedChats["chats"][number], stored: boolean): Chat => ({ ...base, source: base.messages[0]?.source, stored, memoryOnly: false, pending: null, rewording: null, unsent: null, stop: null });
const blankChat = (continuedFrom: ChatLink | null): Chat => liveChat({ id: crypto.randomUUID(), created: Date.now(), messages: [], continuedFrom, unreadable: false }, false);
const openDraft = (chats: Chats, draftOf: (id: string) => ChatDraft, source?: Chat["source"], from: ChatLink | null = null): Chats => {
  const empty = !from && chats.list.find((c) => c.draftNumber !== undefined && c.source === source && isEmptyChat(c, draftOf(c.id)));
  if (empty) return { ...chats, openId: empty.id };
  const chat = { ...blankChat(from), source, draftNumber: chats.nextDraft };
  return { ...chats, list: [chat, ...chats.list], openId: chat.id, nextDraft: chats.nextDraft + 1 };
};
const keepOnly = (chats: Chats, draftOf: (id: string) => ChatDraft, stay: (c: Chat) => boolean): Chats => { const list = chats.list.filter(stay); return list.some((c) => c.id === chats.openId) ? { ...chats, list } : openDraft({ ...chats, list }, draftOf); };
function without(chats: Chats, draftOf: (id: string) => ChatDraft, id: string): Chats {
  if (chats.openId !== id) return keepOnly(chats, draftOf, (c) => c.id !== id);
  const listed = chats.list.filter((c) => !isEmptyChat(c, draftOf(c.id))), at = listed.findIndex((c) => c.id === id), next = listed[at + 1] ?? listed[at - 1], list = chats.list.filter((c) => c.id !== id);
  return next ? { ...chats, list, openId: next.id } : openDraft({ ...chats, list }, draftOf);
}
const receiptTurnIds = (c: Chat): string[] => [...c.messages.flatMap((m) => (m.sentRequest?.turnId ? [m.sentRequest.turnId] : [])), ...(c.pending?.turnId ? [c.pending.turnId] : [])];

export function useChatHistory() {
  const draftsRef = useRef<ReturnType<typeof createDraftMap> | null>(null);
  const drafts = (draftsRef.current ??= createDraftMap());
  const streamsRef = useRef<ReturnType<typeof createStreamMap> | null>(null);
  const streams = (streamsRef.current ??= createStreamMap());
  const [chats, setChats] = useState(() => openDraft({ list: [], nextDraft: 1, openId: "", saving: false, busy: true }, drafts.get));
  const [error, setError] = useState(""), [agentOn, setAgentOn] = useState(false), [includeNotes, setIncludeNotes] = useState(true);
  const latest = useRef(chats), writes = useRef<Promise<unknown>>(Promise.resolve());
  const commit = (change: (c: Chats) => Chats) => { latest.current = change(latest.current); setChats(latest.current); };
  const updateChat = (id: string, change: (c: Chat) => Chat) => commit((s) => ({ ...s, list: s.list.map((c) => (c.id === id ? change(c) : c)) }));
  const find = (id: string) => latest.current.list.find((c) => c.id === id);
  const write = <T,>(run: () => Promise<T>): Promise<T> => { const next = writes.current.then(run); writes.current = next.catch(() => undefined); return next; };

  useEffect(() => {
    let alive = true;
    cloakIpc.readChats().then((saved) => { if (alive) commit((s) => ({ ...s, saving: saved.saving, list: [...s.list, ...saved.chats.map((c) => liveChat(c, true))] })); })
      .catch(() => { if (alive) setError("Cloak couldn’t open saved chat history. New messages will stay in memory."); })
      .finally(() => { if (alive) commit((s) => ({ ...s, busy: false })); });
    return () => { alive = false; };
  }, []);

  useTauriEvent(cloakIpc.onChatOutgoing, (sent) => {
    const w = latest.current.list.find((c) => c.pending?.turnId === sent.turnId);
    if (w) updateChat(w.id, (c) => (c.pending ? { ...c, pending: { ...c.pending, sentRequest: sent } } : c));
  });

  async function keep(chatId: string): Promise<boolean> {
    const chat = find(chatId);
    if (!chat || chat.memoryOnly || !latest.current.saving) return false;
    if (chat.stored) return true;
    const kept = await write(() => cloakIpc.createChat(chat.id, chat.created, chat.continuedFrom));
    if (kept) updateChat(chatId, (c) => ({ ...c, stored: true }));
    return kept;
  }

  function beginTurn(chatId: string, turnId: string, route: DoorRoute, model: string, task = false) {
    const { saving } = latest.current, source = find(chatId)?.source;
    updateChat(chatId, (c) => ({ ...c, pending: { turnId, route, model, started: Date.now(), text: "", ...(task ? { steps: [] } : {}) }, memoryOnly: c.memoryOnly || !saving }));
    const patch = (fn: (p: PendingTurn) => PendingTurn) => updateChat(chatId, (c) => (c.pending?.turnId === turnId ? { ...c, pending: fn(c.pending) } : c));
    return {
      show: (m: ChatMessage) => updateChat(chatId, (c) => ({ ...c, messages: [...c.messages, m] })),
      write: (piece: string) => streams.append(turnId, piece),
      step: (step: AgentStep) => patch((p) => (p.steps ? { ...p, steps: [...p.steps, step] } : p)),
      reworded: (text: string) => patch((p) => ({ ...p, reworded: text })),
      answer: (m: ChatMessage) => {
        streams.clear(turnId);
        updateChat(chatId, (c) => ({ ...c, messages: [...c.messages, m], pending: c.pending?.turnId === turnId ? { ...c.pending, text: "" } : c.pending }));
      },
      async save(m: ChatMessage) {
        if (!saving) return;
        const { photoServer: _, ...persisted } = m;
        try { if (await keep(chatId)) await write(() => cloakIpc.saveChatMessage(chatId, source ? { ...persisted, source } : persisted)); }
        catch { if (find(chatId)) setError("Cloak couldn’t save this message. It will stay in memory."); }
      },
      end: () => {
        streams.clear(turnId);
        updateChat(chatId, (c) => (c.pending?.turnId === turnId ? { ...c, pending: null } : c));
      },
    };
  }

  async function remove(id: string): Promise<boolean> {
    const chat = find(id);
    if (!chat || latest.current.busy) return false;
    if (chat.pending) void cloakIpc.stopChatTurn(chat.pending.turnId).catch(() => {});
    if (chat.pending?.steps) void cloakIpc.stopAgentTask(chat.id).catch(() => {});
    if (chat.rewording) void cloakIpc.cancelReword(chat.rewording.id).catch(() => {});
    const prevOpenId = latest.current.openId, turnIds = receiptTurnIds(chat);
    commit((s) => without(s, drafts.get, id));
    try { await write(() => cloakIpc.deleteChat(id, turnIds)); forgetAttachments([chat]); drafts.clear(id); return true; }
    catch {
      commit((s) => {
        const list = s.list.some((c) => c.id === id) ? s.list : [...s.list, { ...chat, pending: null, rewording: null }].sort((a, b) => b.created - a.created);
        return { ...s, list, openId: prevOpenId === id ? id : s.openId };
      });
      setError("Cloak couldn’t delete this chat. Try again.");
      return false;
    }
  }

  async function change(saving: boolean): Promise<boolean> {
    commit((s) => ({ ...s, busy: true }));
    const stored = saving ? [] : latest.current.list.filter((c) => c.stored), turnIds = stored.flatMap(receiptTurnIds);
    stored.forEach((c) => {
      if (c.pending) void cloakIpc.stopChatTurn(c.pending.turnId).catch(() => {});
      if (c.pending?.steps) void cloakIpc.stopAgentTask(c.id).catch(() => {});
      if (c.rewording) void cloakIpc.cancelReword(c.rewording.id).catch(() => {});
    });
    try {
      await write(() => cloakIpc.setChatSaving(saving, turnIds));
      if (!saving) { forgetAttachments(stored); stored.forEach((c) => drafts.clear(c.id)); }
      commit((s) => (saving ? { ...s, saving } : keepOnly({ ...s, saving }, drafts.get, (c) => !c.stored)));
      setError(""); return true;
    } catch { setError("Cloak couldn’t change chat history. Try again."); return false; }
    finally { commit((s) => ({ ...s, busy: false })); }
  }

  return {
    chats: chats.list, openChat: chats.list.find((c) => c.id === chats.openId) as Chat,
    saving: chats.saving, busy: chats.busy, error, agentOn, setAgentOn, includeNotes, setIncludeNotes, beginTurn, current: find, remove, change,
    subscribeDrafts: drafts.subscribe, readDrafts: drafts.read, readDraft: drafts.get, updateDraft: drafts.update,
    subscribeStreams: streams.subscribe, readStream: streams.get,
    newChat: (source?: Chat["source"], from?: ChatLink): string | null => (latest.current.busy ? null : (commit((s) => openDraft(s, drafts.get, source, from)), latest.current.openId)),
    select: (id: string) => commit((s) => ({ ...s, openId: id })),
    dismiss: (chatId: string, msgId: string) => updateChat(chatId, (c) => ({ ...c, messages: c.messages.filter((m) => m.id !== msgId) })),
    reword: (chatId: string, patch: Partial<Pick<Chat, "rewording" | "unsent" | "stop">>) => updateChat(chatId, (c) => ({ ...c, ...patch })),
  };
}
export type ChatHistory = ReturnType<typeof useChatHistory>;
