// ── Vesta: each message reaches the server once, cuts and restarts included (PEN-732) ──
//
// A message has an id, and stays on the device until the server confirms it. After a cut it is
// sent again with the same id, which the server runs once (crates/chat, message_id.rs).

import { chatAddMsg } from "./chat-ui";
import { addUnsent, dropUnsent, isOrdinary, listUnsent, readDraft, type Unsent, writeDraft } from "./family-drafts";
import { fitsRequest, requestBytes } from "./family-photos-fit";
import { renderMarkdown, sendRpc } from "./helpers";
import { t } from "./i18n";
import { noteLostFiles, type PendingAttachment, returnAttachments } from "./media-drop";
import { clearSessionHistoryCache } from "./sessions/session-history";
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
const SEND_MS = 5_000;
/** A slow connection: 20 KB a second. */
const UPLOAD_BYTES_PER_MS = 20;
/** How long the page waits for unsent messages before it shows the chat. */
const SHOW_CHAT_MS = 5_000;

interface OnPage {
	/** Shows the message, files included, in the open chat. */
	draw: () => HTMLElement | null;
	files: readonly PendingAttachment[];
	/** Set once the files are on the server. */
	params?: OutgoingParams;
}

/** What was sent, files included: gone with the page. */
const onPage = new Map<string, OnPage>();
/** Messages that may not or could not be written to the device. */
const inMemory = new Map<string, Unsent>();
/** Those of chats that are private, or could be. */
const held = new Set<string>();
/** Sent by this page, which has them in its history. */
const sentHere = new Set<string>();
const underWay = new Set<string>();
const queued = new Set<string>();
/** Messages this tab answers for, and how to let go of them: the other tabs leave those alone. */
const letGo = new Map<string, () => void>();
/** Those of another tab, dealt with here if it closes. */
const watched = new Set<string>();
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

export function bubble(id: string): HTMLElement | null {
	return document.querySelector(`[data-unsent="${id}"]`);
}

const lockName = (id: string): string => `vesta-unsent:${id}`;

function claim(id: string): void {
	// Only on HTTPS and localhost.
	void navigator.locks?.request(lockName(id), () => new Promise<void>((done) => letGo.set(id, done)));
}

/** Runs `deal` now, or once the tab that sent the message is closed. */
async function unlessOtherTab(id: string, deal: () => Promise<void>): Promise<void> {
	if (letGo.has(id) || !navigator.locks) return deal();
	const free = await navigator.locks.request(lockName(id), { ifAvailable: true }, async (lock) => {
		if (lock) await deal();
		return lock !== null;
	});
	if (free || watched.has(id)) return;
	watched.add(id);
	void navigator.locks.request(lockName(id), deal).finally(() => watched.delete(id));
}

function markWaiting(el: HTMLElement): void {
	if (el.querySelector(".family-waiting-note")) return;
	const note = document.createElement("div");
	note.className = "family-waiting-note";
	note.textContent = t("chat:family.session.waiting");
	el.appendChild(note);
}

function settle(id: string): void {
	dropUnsent(id);
	inMemory.delete(id);
	held.delete(id);
	onPage.delete(id);
	queued.delete(id);
	letGo.get(id)?.();
	letGo.delete(id);
	const el = bubble(id);
	el?.querySelector(".family-waiting-note")?.remove();
	delete el?.dataset.unsent;
}

/** Null when the connection was cut before an answer. */
async function attempt(id: string, message: OutgoingParams): Promise<RpcResponse<SentPayload> | null> {
	if (!fitsRequest(message)) {
		return { ok: false, error: { code: "PAYLOAD_TOO_LARGE", message: t("chat:family.session.tooLong") } };
	}
	const timeoutMs = SEND_MS + requestBytes(message) / UPLOAD_BYTES_PER_MS;
	underWay.add(id);
	try {
		for (let left = ATTEMPTS; ; left--) {
			if (!S.connected) return null;
			const res = await sendRpc<SentPayload>("chat.send", message, timeoutMs);
			if (res.error?.code === "DISCONNECTED") return null;
			if (res.error?.code === "TIMEOUT") {
				// Behind what has not left yet, the same again would only wait longer.
				if (left > 1 && !S.ws?.bufferedAmount) continue;
				// Perhaps received: only the same id, on a connection that answers, can tell.
				dropConnection();
				return null;
			}
			if (res.ok && res.payload?.queued) queued.add(id);
			else if (res.ok) settle(id);
			return res;
		}
	} finally {
		underWay.delete(id);
	}
}

/** Puts a message back in the box of its chat, before what is typed there. */
export function giveBack(message: Unsent): void {
	const { id, key, files } = message;
	const attached = onPage.get(id)?.files || [];
	bubble(id)?.remove();
	settle(id);
	underWay.delete(id);
	clearSessionHistoryCache(key);
	const input = key === S.activeSessionKey ? (S.chatInput as HTMLTextAreaElement | null) : null;
	const typed = input ? input.value : readDraft(key)?.text;
	const text = [message.text, typed].filter(Boolean).join("\n");
	const inChat = returnAttachments(key, attached, input !== null);
	if (input) {
		if (files > attached.length) noteLostFiles(files - attached.length);
		input.value = text;
		input.dispatchEvent(new Event("input", { bubbles: true }));
	} else writeDraft(key, text, Math.max(files, inChat));
}

/** Keeps a message from the moment it leaves the box, and shows it. `sendOnce` or `giveBack` comes next. */
export function hold(message: Omit<Unsent, "at">, draw: OnPage["draw"], files: OnPage["files"] = []): Unsent {
	const entry: Unsent = { ...message, at: Date.now() };
	const { id, key } = entry;
	if (!isOrdinary(key)) held.add(id);
	claim(id);
	if (!addUnsent(entry)) inMemory.set(id, entry);
	underWay.add(id);
	sentHere.add(id);
	const drawMarked = (): HTMLElement | null => {
		const el = draw();
		if (el) el.dataset.unsent = id;
		return el;
	};
	onPage.set(id, { draw: drawMarked, files });
	if (key === S.activeSessionKey) drawMarked();
	return entry;
}

/** Shows a message again in place, its files being on the server. */
export function redraw(id: string): void {
	const before = bubble(id);
	const after = before && onPage.get(id)?.draw();
	if (before && after) before.replaceWith(after);
}

/** Null when the message waits for the connection. A refused one goes back to the box. */
export async function sendOnce(entry: Unsent, message: OutgoingParams): Promise<RpcResponse<SentPayload> | null> {
	const { id } = entry;
	const shown = onPage.get(id);
	if (shown) shown.params = message;
	const res = await attempt(id, message);
	const el = bubble(id);
	if (!res) {
		if (el) markWaiting(el);
	} else if (!res.ok) giveBack(entry);
	return res;
}

/** The server may have it, in its history or behind an answer. Without a reply, asked at the next connection. */
async function giveBackUnlessReceived(message: Unsent): Promise<void> {
	const { id, key } = message;
	underWay.add(id);
	try {
		const { ok, payload } = await sendRpc<{ message: "kept" | "waiting" | null }>("chat.peek", {
			sessionKey: key,
			messageId: id,
		});
		if (!ok) return;
		if (payload?.message === "waiting") queued.add(id);
		else if (payload?.message === "kept") settle(id);
		else giveBack(message);
	} finally {
		underWay.delete(id);
	}
}

async function sendAgain(message: Unsent, failed: (chat: string, error: string) => void): Promise<void> {
	const { id, key, text } = message;
	const known = onPage.get(id)?.params;
	// A private chat ends with a restart: its text must not start an ordinary one.
	const late = Date.now() - message.at > (isCommand(text) ? RESEND_COMMAND_MS : RESEND_MS);
	if (held.has(id) || (message.files && !known) || late) return giveBackUnlessReceived(message);
	const res = await attempt(id, known || { text, _session_key: key, _message_id: id });
	if (!res || res.ok) return;
	giveBack(message);
	failed(key, res.error?.message || "Request failed");
}

/** On each connection, before the chat is shown. */
export function resendUnsent(failed: (chat: string, error: string) => void): Promise<void> {
	const all = async (): Promise<void> => {
		for (const message of unsent()) {
			await unlessOtherTab(message.id, async () => {
				// Another connection, or tab, may have dealt with it in the meantime.
				const left = !underWay.has(message.id) && unsent().some(({ id }) => id === message.id);
				if (left) await sendAgain(message, failed);
			});
		}
	};
	return Promise.race([all(), new Promise<void>((done) => setTimeout(done, SHOW_CHAT_MS))]);
}

/** The server started on a message: is it in this page's history, or only on screen? */
export function confirmSent(runId: string | null | undefined): "known" | "shown" | null {
	if (!runId) return null;
	const shown = bubble(runId) !== null;
	settle(runId);
	if (sentHere.has(runId)) return "known";
	return shown ? "shown" : null;
}

export function dropQueued(chat: string): void {
	for (const { id, key } of unsent()) if (key === chat && queued.has(id)) settle(id);
}

/** Adds the messages of this chat that its history does not hold yet. */
export function showUnsent(chat: string, history: readonly HistoryMessage[]): void {
	for (const { id, key, text } of unsent()) {
		if (key !== chat || history.some((message) => message.run_id === id)) continue;
		const shown = onPage.get(id);
		const el = shown ? shown.draw() : chatAddMsg("user", renderMarkdown(text), true);
		if (!el) return;
		el.dataset.unsent = id;
		if (queued.has(id)) toTray?.(el, chat);
		// Without its parameters, its files are still on their way.
		else if (!(shown && !shown.params)) markWaiting(el);
	}
}
