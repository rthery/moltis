// ── Vesta: each message reaches the server once, cuts and restarts included (PEN-732) ──
//
// A message has an id, and stays on the device until the server confirms it. After a cut it is
// sent again with the same id, which the server runs once (crates/chat, message_id.rs).

import { chatAddMsg } from "./chat-ui";
import { addUnsent, dropUnsent, isOrdinary, listUnsent, readDraft, type Unsent, writeDraft } from "./family-drafts";
import { renderMarkdown, sendRpc } from "./helpers";
import { t } from "./i18n";
import { noteLostFiles } from "./media-drop";
import { clearSessionHistoryCache, fetchSessionHistoryViaHttp } from "./sessions/session-history";
import * as S from "./state";
import type { HistoryMessage } from "./types";
import type { RpcResponse } from "./types/rpc";
import { dropConnection } from "./ws-connect";

export interface OutgoingParams {
	_message_id?: string;
	_session_key?: string;
	text?: string;
}

interface SentPayload {
	runId?: string;
	queued?: boolean;
}

/** Older than this, a message goes back to its chat's box: a late send would surprise. */
const RESEND_MS = 60 * 60_000;
/** A command runs now or not at all. */
const RESEND_COMMAND_MS = 60_000;
const ATTEMPTS = 3;
/** How long the page waits for unsent messages before it shows the chat. */
const SHOW_CHAT_MS = 5_000;

/** What was sent, files included: gone with the page. */
const params = new Map<string, OutgoingParams>();
/** Messages that may not or could not be written to the device. */
const inMemory = new Map<string, Unsent>();
/** Those of chats that are private, or could be. */
const held = new Set<string>();
const sentHere = new Set<string>();
const underWay = new Set<string>();
const queued = new Set<string>();
let toTray: ((el: HTMLElement, chat: string) => void) | null = null;

export function setQueuedRenderer(render: (el: HTMLElement, chat: string) => void): void {
	toTray = render;
}

function unsent(): Unsent[] {
	return [...listUnsent(), ...inMemory.values()];
}

export function isCommand(text: string): boolean {
	return /^\/sh(\s|$)/i.test(text);
}

function bubble(id: string): HTMLElement | null {
	return document.querySelector(`[data-unsent="${id}"]`);
}

function markWaiting(el: HTMLElement, id: string): void {
	if (el.dataset.unsent) return;
	el.dataset.unsent = id;
	const note = document.createElement("div");
	note.className = "family-waiting-note";
	note.textContent = t("chat:family.session.waiting");
	el.appendChild(note);
}

function settle(id: string): void {
	dropUnsent(id);
	inMemory.delete(id);
	held.delete(id);
	params.delete(id);
	queued.delete(id);
	const el = bubble(id);
	el?.querySelector(".family-waiting-note")?.remove();
	delete el?.dataset.unsent;
}

/** Null when the connection was cut before an answer. */
async function attempt(id: string, message: OutgoingParams): Promise<RpcResponse<SentPayload> | null> {
	underWay.add(id);
	sentHere.add(id);
	try {
		for (let left = ATTEMPTS; ; left--) {
			if (!S.connected) return null;
			const res = await sendRpc<SentPayload>("chat.send", message);
			if (res.error?.code === "DISCONNECTED") return null;
			if (res.error?.code === "TIMEOUT") {
				if (left > 1) continue;
				// Perhaps received: only the same id, on a connection that answers, can tell.
				dropConnection();
				return null;
			}
			if (res.ok && res.payload?.queued) queued.add(id);
			else settle(id);
			return res;
		}
	} finally {
		underWay.delete(id);
	}
}

/** Puts a message back in the box of its chat, before what is typed there. */
function giveBack(message: Unsent): void {
	settle(message.id);
	const { key, files } = message;
	clearSessionHistoryCache(key);
	const input = key === S.activeSessionKey ? (S.chatInput as HTMLTextAreaElement | null) : null;
	const typed = input ? input.value : readDraft(key)?.text;
	const text = [message.text, typed].filter(Boolean).join("\n");
	if (input) {
		if (files) noteLostFiles(files);
		input.value = text;
		input.dispatchEvent(new Event("input", { bubbles: true }));
	} else writeDraft(key, text, files);
}

/** Null when the message waits for the connection. A refused one goes back to the box. */
export async function sendOnce(
	message: OutgoingParams,
	text: string,
	files: number,
	el: HTMLElement | null,
): Promise<RpcResponse<SentPayload> | null> {
	const id = message._message_id as string;
	const key = message._session_key as string;
	const entry: Unsent = { id, key, text, files, at: Date.now() };
	if (!isOrdinary(key)) held.add(id);
	if (!addUnsent(entry)) inMemory.set(id, entry);
	params.set(id, message);
	const res = await attempt(id, message);
	if (!res) {
		if (el?.isConnected) markWaiting(el, id);
	} else if (!res.ok) {
		el?.remove();
		giveBack(entry);
	}
	return res;
}

async function giveBackUnlessKept(message: Unsent): Promise<void> {
	underWay.add(message.id);
	try {
		const { history } = await fetchSessionHistoryViaHttp(message.key, { limit: 120 });
		if (history?.some((kept) => kept.run_id === message.id)) settle(message.id);
		else giveBack(message);
	} catch {
		// Asked again at the next connection.
	} finally {
		underWay.delete(message.id);
	}
}

async function sendAgain(message: Unsent, failed: (chat: string, error: string) => void): Promise<void> {
	const { id, key, text } = message;
	const known = params.get(id);
	// A private chat ends with a restart: its text must not start an ordinary one.
	const late = Date.now() - message.at > (isCommand(text) ? RESEND_COMMAND_MS : RESEND_MS);
	if (held.has(id) || (message.files && !known) || late) return giveBackUnlessKept(message);
	const res = await attempt(id, known || { text, _session_key: key, _message_id: id });
	if (!res || res.ok) return;
	giveBack(message);
	failed(key, res.error?.message || "Request failed");
}

/** On each connection, before the chat is shown. */
export function resendUnsent(failed: (chat: string, error: string) => void): Promise<void> {
	const all = async (): Promise<void> => {
		for (const message of unsent()) {
			// Another connection may have dealt with it in the meantime.
			const left = !underWay.has(message.id) && unsent().some(({ id }) => id === message.id);
			if (left) await sendAgain(message, failed);
		}
	};
	return Promise.race([all(), new Promise<void>((done) => setTimeout(done, SHOW_CHAT_MS))]);
}

/** The server started on a message. True when this page shows it already. */
export function confirmSent(runId: string | null | undefined): boolean {
	if (!runId) return false;
	settle(runId);
	return sentHere.has(runId);
}

export function dropQueued(chat: string): void {
	for (const { id, key } of unsent()) if (key === chat && queued.has(id)) settle(id);
}

/** Adds the messages of this chat that its history does not hold yet. */
export function showUnsent(chat: string, history: readonly HistoryMessage[]): void {
	for (const { id, key, text } of unsent()) {
		if (key !== chat || history.some((message) => message.run_id === id)) continue;
		const el = chatAddMsg("user", renderMarkdown(text), true);
		if (!el) return;
		if (queued.has(id)) toTray?.(el, chat);
		else markWaiting(el, id);
	}
}
