// ── Chat send logic ──────────────────────────────────────────

import { chatAddMsg, chatAddMsgWithAttachments, type DocumentAttachment, setComposerStopButton } from "../../chat-ui";
import { highlightCodeBlocks } from "../../code-highlight";
import { dropDraft, type Unsent } from "../../family-drafts";
import { refreshLocation } from "../../family-location";
import { bubble, giveBack, hold, isCommand, redraw, sendOnce, setQueuedRenderer } from "../../family-outbox";
import { fitPhotos } from "../../family-photos-fit";
import { familyMode } from "../../gon";
import { newId, renderMarkdown, sendRpc, warmAudioPlayback } from "../../helpers";
import { t } from "../../i18n";
import {
	getPendingAttachments,
	hasPendingAttachments,
	type PendingAttachment,
	removePendingAttachments,
	type UploadedDocumentFile,
	uploadDocumentAttachment,
} from "../../media-drop";
import { setSessionModel } from "../../models";
import {
	addSessionSendError,
	bumpSessionCount,
	cacheOutgoingUserMessage,
	channelBindingLabel,
	clearSessionSendErrors,
	isActiveChannelBoundSession,
	parseChannelBinding,
	seedSessionPreviewFromUserText,
	setSessionActiveRunId,
	setSessionReplying,
} from "../../sessions";
import * as S from "../../state";
import { modelStore } from "../../stores/model-store";
import { sessionStore } from "../../stores/session-store";
import type { RpcResponse } from "../../types/rpc";
import type { SessionMeta } from "../../types/session";
import { requestConfirm, showToast } from "../../ui";
import { handleSlashCommand, parseSlashCommand, shouldHandleSlashLocally, slashHideMenu } from "./slash-commands";

// ── Types ────────────────────────────────────────────────────

export interface ChatSendParams {
	text?: string;
	content?: ChatContentPart[];
	_document_files?: UploadedDocumentFile[];
	_session_key?: string;
	_input_medium?: "conversation";
	_spoken_language?: string;
	_seq: number;
	_message_id?: string;
	model?: string;
}

export type ChatContentPart = { type: "text"; text: string } | { type: "image_url"; image_url: { url: string } };

interface PendingImageAttachment extends PendingAttachment {
	dataUrl: string;
}

export interface ChatSendPayload {
	runId?: string;
	queued?: boolean;
}

function forActiveSession<T>(sessionKey: string, action: () => T): T | undefined {
	if (S.activeSessionKey === sessionKey) return action();
}

function handleChatSendFailure(sessionKey: string, message: string): void {
	setSessionReplying(sessionKey, false);
	addSessionSendError(sessionKey, message);
	forActiveSession(sessionKey, () => {
		setComposerStopButton(false, sessionKey);
		const error = chatAddMsg("error", message);
		error?.setAttribute("data-chat-send-error", "true");
	});
}

// ── Auto-resize ─────────────────────────────────────────────

function chatAutoResize(): void {
	if (!S.chatInput) return;
	S.chatInput.style.height = "auto";
	S.chatInput.style.height = `${Math.min(S.chatInput.scrollHeight, 120)}px`;
}

// ── Slash command integration ───────────────────────────────

export function tryHandleLocalSlashCommand(text: string, hasAttachments: boolean): boolean {
	if (text.charAt(0) !== "/" || hasAttachments) return false;
	const slash = parseSlashCommand(text);
	if (!(slash && shouldHandleSlashLocally(slash.name, slash.args))) return false;
	(S.chatInput as HTMLTextAreaElement).value = "";
	dropDraft(S.activeSessionKey);
	chatAutoResize();
	slashHideMenu();
	handleSlashCommand(slash.name, slash.args);
	return true;
}

// ── History navigation ──────────────────────────────────────

export function handleHistoryUp(): void {
	if (S.chatHistory.length === 0) return;
	if (S.chatHistoryIdx === -1) {
		S.setChatHistoryDraft((S.chatInput as HTMLTextAreaElement).value);
		S.setChatHistoryIdx(S.chatHistory.length - 1);
	} else if (S.chatHistoryIdx > 0) S.setChatHistoryIdx(S.chatHistoryIdx - 1);
	(S.chatInput as HTMLTextAreaElement).value = S.chatHistory[S.chatHistoryIdx];
	chatAutoResize();
}

export function handleHistoryDown(): void {
	if (S.chatHistoryIdx === -1) return;
	if (S.chatHistoryIdx < S.chatHistory.length - 1) {
		S.setChatHistoryIdx(S.chatHistoryIdx + 1);
		(S.chatInput as HTMLTextAreaElement).value = S.chatHistory[S.chatHistoryIdx];
	} else {
		S.setChatHistoryIdx(-1);
		(S.chatInput as HTMLTextAreaElement).value = S.chatHistoryDraft;
	}
	chatAutoResize();
}

// ── Send helpers ────────────────────────────────────────────

export function rememberChatHistory(text: string): void {
	if (!text || sessionStore.activeSession.value?.private) return;
	S.chatHistory.push(text);
	if (S.chatHistory.length > 200) S.setChatHistory(S.chatHistory.slice(-200));
	try {
		localStorage.setItem("moltis-chat-history", JSON.stringify(S.chatHistory));
	} catch {
		// Full: the arrow keys find it until the page is left.
	}
}

export function resetComposerAfterSend(): void {
	dropDraft(S.activeSessionKey);
	S.setChatHistoryIdx(-1);
	S.setChatHistoryDraft("");
	(S.chatInput as HTMLTextAreaElement).value = "";
	chatAutoResize();
	if (window.innerWidth < 768) S.chatInput?.blur();
}

export function normalizeOutgoingText(text: string, hasAttachments: boolean): string {
	if (!(S.commandModeEnabled && text && !hasAttachments)) return text;
	const parsed = parseSlashCommand(text);
	if (parsed && parsed.name === "sh") return text;
	return `/sh ${text}`;
}

export function applySelectedModelToChatParams(
	chatParams: ChatSendParams,
	sessionKey: string,
	effectiveId: string | null = modelStore.effectiveModelId.value,
): void {
	if (!effectiveId) return;
	chatParams.model = effectiveId;
	setSessionModel(sessionKey, effectiveId);
}

export function handleChatSendRpcResponse(
	res: RpcResponse<ChatSendPayload>,
	userEl: HTMLElement | null,
	sessionKey: string,
): void {
	if (res.ok && res.payload?.runId) setSessionActiveRunId(sessionKey, res.payload.runId);
	if (res.ok) {
		clearSessionSendErrors(sessionKey);
		forActiveSession(sessionKey, () => {
			S.chatMsgBox?.querySelectorAll("[data-chat-send-error='true']").forEach((error) => {
				error.remove();
			});
		});
	}
	if (res.payload?.queued) {
		forActiveSession(sessionKey, () => markMessageQueued(userEl, sessionKey));
		return;
	}
	if (!res.ok && res.error) {
		const refused = res.error.code === "FORBIDDEN" && sessionStore.getByKey(sessionKey)?.private;
		handleChatSendFailure(sessionKey, refused ? t("chat:privateChat.refused") : res.error.message || "Request failed");
	}
}

function paramsWithFiles(
	text: string,
	seq: number,
	images: readonly PendingImageAttachment[],
	documents: UploadedDocumentFile[],
): ChatSendParams {
	const content: ChatContentPart[] = [];
	if (text) content.push({ type: "text", text });
	for (const img of images) content.push({ type: "image_url", image_url: { url: img.dataUrl } });
	const params: ChatSendParams = content.length > 0 ? { content, _seq: seq } : { text, _seq: seq };
	if (documents.length > 0) params._document_files = documents;
	return params;
}

export async function buildChatMessage(
	text: string,
	seq: number,
	displayText?: string,
	sessionKey: string = S.activeSessionKey,
): Promise<{ params: ChatSendParams; el: HTMLElement | null }> {
	const userText = displayText === undefined ? text : displayText;
	const attachments = hasPendingAttachments() ? [...getPendingAttachments()] : [];
	const images = attachments.filter((attachment): attachment is PendingImageAttachment => Boolean(attachment.dataUrl));
	const documents = attachments.filter((attachment) => !attachment.dataUrl);
	if (attachments.length > 0) {
		const uploadedDocuments = await Promise.all(
			documents.map((attachment) => uploadDocumentAttachment(attachment, sessionKey)),
		);
		const params = paramsWithFiles(text, seq, images, uploadedDocuments);
		const el =
			forActiveSession(sessionKey, () =>
				chatAddMsgWithAttachments("user", userText ? renderMarkdown(userText) : "", images, uploadedDocuments),
			) ?? null;
		removePendingAttachments(attachments);
		return { params, el };
	}
	return { params: { text, _seq: seq }, el: chatAddMsg("user", renderMarkdown(userText), true) };
}

function markMessageQueued(el: HTMLElement | null, sessionKey: string): void {
	if (!el) return;
	const tray = document.getElementById("queuedMessages");
	if (!tray) return;
	console.debug("[queued] marking user message as queued, moving to tray", { sessionKey });
	el.classList.add("queued");
	const badge = document.createElement("div");
	badge.className = "queued-badge";
	const label = document.createElement("span");
	label.className = "queued-label";
	label.textContent = "Queued";
	const btn = document.createElement("button");
	btn.className = "queued-cancel";
	btn.title = "Cancel all queued";
	btn.textContent = "\u2715";
	btn.addEventListener("click", (e: MouseEvent) => {
		e.stopPropagation();
		sendRpc("chat.cancel_queued", { sessionKey });
	});
	badge.appendChild(label);
	badge.appendChild(btn);
	el.appendChild(badge);
	tray.appendChild(el);
	tray.classList.remove("hidden");
}

setQueuedRenderer(markMessageQueued);

/** During a cut, a plain message is sent at the next connection. Anything else stays in the box. */
function waitsForConnection(text: string, hasAttachments: boolean): boolean {
	if (!familyMode()) return false;
	if (hasAttachments) {
		showToast(t("chat:family.session.filesWait"));
		return false;
	}
	if (isCommand(normalizeOutgoingText(text, false))) {
		showToast(t("chat:family.session.commandsWait"));
		return false;
	}
	const slash = parseSlashCommand(text);
	return !(slash && shouldHandleSlashLocally(slash.name, slash.args));
}

function stopWaitingForReply(sessionKey: string): void {
	setSessionReplying(sessionKey, false);
	forActiveSession(sessionKey, () => setComposerStopButton(false, sessionKey));
}

// ── Main sendChat function ──────────────────────────────────
// Exposed so ChatPage and slash-commands can call it.

let maybeRefreshFullContextFn: (() => void) | null = null;

/** Called by ChatPage to register the refresh callback. */
export function setMaybeRefreshFullContextFn(fn: () => void): void {
	maybeRefreshFullContextFn = fn;
}

/** A message out of the box, on its way to its chat whatever the page shows since. */
interface Outgoing {
	entry: Unsent;
	text: string;
	seq: number;
	model: string | null;
	images: PendingImageAttachment[];
	documents: PendingAttachment[];
	/** What its bubble links to. */
	links: DocumentAttachment[];
}

/** The last message of each chat still being sent: the next one goes after it. */
const lastSends = new Map<string, Promise<void>>();

function takeFromBox(sessionKey: string, typed: string, text: string): Outgoing {
	const files = [...getPendingAttachments()];
	const outgoing = {
		text,
		seq: S.chatSeq,
		model: modelStore.effectiveModelId.value,
		images: files.filter((file): file is PendingImageAttachment => Boolean(file.dataUrl)),
		documents: files.filter((file) => !file.dataUrl),
		links: [] as DocumentAttachment[],
	};
	outgoing.links = outgoing.documents.map((file) => ({
		display_name: file.name,
		stored_filename: "",
		mime_type: file.mimeType,
		size_bytes: file.sizeBytes,
	}));
	const draw = (): HTMLElement | null => {
		const html = typed ? renderMarkdown(typed) : "";
		const el = files.length
			? chatAddMsgWithAttachments("user", html, outgoing.images, outgoing.links)
			: chatAddMsg("user", html, true);
		if (el) highlightCodeBlocks(el);
		return el;
	};
	const kept = isCommand(text) ? text : typed;
	const entry = hold({ id: newId(), key: sessionKey, text: kept, files: files.length }, draw, files);
	rememberChatHistory(typed);
	resetComposerAfterSend();
	if (files.length) removePendingAttachments(files);
	return Object.assign(outgoing, { entry });
}

async function finishSend(outgoing: Outgoing): Promise<void> {
	const { entry, text, seq, model } = outgoing;
	const { id, key } = entry;
	let params: ChatSendParams = { text, _seq: seq };
	if (entry.files) {
		try {
			const { fitted, asFiles } = await fitPhotos(outgoing.images, text);
			const documents = [...outgoing.documents, ...asFiles];
			const uploaded = await Promise.all(documents.map((file) => uploadDocumentAttachment(file, key)));
			params = paramsWithFiles(text, seq, fitted, uploaded);
			outgoing.images = fitted;
			outgoing.links = uploaded;
			if (uploaded.length) redraw(id);
		} catch {
			giveBack(entry);
			handleChatSendFailure(key, "File upload failed");
			return;
		}
	}
	params._session_key = key;
	params._message_id = id;
	applySelectedModelToChatParams(params, key, model);
	bumpSessionCount(key, 1);
	cacheOutgoingUserMessage(key, params);
	seedSessionPreviewFromUserText(key, entry.text || text);
	setSessionReplying(key, true);
	forActiveSession(key, () => setComposerStopButton(true, key));
	try {
		const res = await sendOnce(entry, params);
		if (res) handleChatSendRpcResponse(res, bubble(id), key);
		else stopWaitingForReply(key);
	} catch {
		handleChatSendFailure(key, "Request failed");
	}
	forActiveSession(key, () => maybeRefreshFullContextFn?.());
}

function sendInOrder(outgoing: Outgoing): void {
	const { key } = outgoing.entry;
	const before = lastSends.get(key);
	const send = before ? before.then(() => finishSend(outgoing)) : finishSend(outgoing);
	lastSends.set(key, send);
	void send.finally(() => {
		if (lastSends.get(key) === send) lastSends.delete(key);
	});
}

let sendInProgress = false;

/** Takes a typed message of this chat into the voice conversation. False when it is sent as usual. */
let toVoice: ((text: string, sessionKey: string, hasFiles: boolean) => boolean) | null = null;

export function setVoiceForTyped(take: typeof toVoice): void {
	toVoice = take;
}

const confirmedChannelSendTargets = new Set<string>();

export function sendChat(): void {
	void refreshLocation();
	void sendChatAsync();
}

function channelSendConfirmationKey(sessionKey: string, meta: SessionMeta): string {
	const binding = parseChannelBinding(meta);
	return [
		sessionKey,
		binding?.channel_type || "",
		binding?.account_id || "",
		binding?.chat_id || "",
		binding?.thread_id || "",
	].join("\0");
}

function slashCommandRequiresChannelConfirmation(text: string, hasAttachments: boolean): boolean {
	if (text.charAt(0) !== "/" || hasAttachments) return false;
	const slash = parseSlashCommand(text);
	// `/btw` runs with `_ephemeral: true` and is kept strictly local server-side;
	// `/fast` still invokes non-ephemeral `chat.send_sync` on the active session.
	return Boolean(slash && shouldHandleSlashLocally(slash.name, slash.args) && slash.name === "fast");
}

async function confirmActiveChannelSend(sessionKey: string): Promise<boolean> {
	const session = sessionStore.getByKey(sessionKey);
	if (!session) return true;
	const meta = session.toMeta();
	if (!isActiveChannelBoundSession(meta)) return true;
	const confirmationKey = channelSendConfirmationKey(sessionKey, meta);
	if (confirmedChannelSendTargets.has(confirmationKey)) {
		return true;
	}
	const label = channelBindingLabel(meta);
	const targetDescription = label ? `${label}` : "a channel chat";
	const confirmed = await requestConfirm(
		`This session is bound to ${targetDescription}. The assistant's reply will be delivered to that chat (if permitted by the channel account's access policy), and this turn runs without tools or private context. Send anyway?`,
		{ confirmLabel: "Send to channel", danger: false },
	);
	if (confirmed) confirmedChannelSendTargets.add(confirmationKey);
	return confirmed;
}

async function sendChatAsync(): Promise<void> {
	if (sendInProgress) return;
	const text = (S.chatInput as HTMLTextAreaElement).value.trim();
	const hasAttachments = hasPendingAttachments();
	if (!(text || hasAttachments)) return;
	if (!(S.connected || waitsForConnection(text, hasAttachments))) return;
	const sessionKey = S.activeSessionKey;
	sendInProgress = true;
	warmAudioPlayback();
	try {
		if (
			slashCommandRequiresChannelConfirmation(text, hasAttachments) &&
			!(await confirmActiveChannelSend(sessionKey))
		) {
			return;
		}
		if (tryHandleLocalSlashCommand(text, hasAttachments)) return;
		if (!(await confirmActiveChannelSend(sessionKey))) return;
		const outgoingText = normalizeOutgoingText(text, hasAttachments);
		if (toVoice?.(outgoingText, sessionKey, hasAttachments)) {
			rememberChatHistory(text);
			resetComposerAfterSend();
			return;
		}
		S.setChatSeq(S.chatSeq + 1);
		if (familyMode()) {
			sendInOrder(takeFromBox(sessionKey, text, outgoingText));
			return;
		}
		const msg = await buildChatMessage(outgoingText, S.chatSeq, text, sessionKey);
		rememberChatHistory(text);
		forActiveSession(sessionKey, resetComposerAfterSend);
		const chatParams = msg.params;
		chatParams._session_key = sessionKey;
		const userEl = msg.el;
		if (userEl) highlightCodeBlocks(userEl);
		applySelectedModelToChatParams(chatParams, sessionKey);
		bumpSessionCount(sessionKey, 1);
		cacheOutgoingUserMessage(sessionKey, chatParams);
		seedSessionPreviewFromUserText(sessionKey, text || outgoingText);
		setSessionReplying(sessionKey, true);
		forActiveSession(sessionKey, () => setComposerStopButton(true, sessionKey));
		try {
			const res = await sendRpc<ChatSendPayload>("chat.send", chatParams);
			handleChatSendRpcResponse(res, userEl, sessionKey);
		} catch {
			handleChatSendFailure(sessionKey, "Request failed");
		}
		forActiveSession(sessionKey, () => maybeRefreshFullContextFn?.());
	} catch (err) {
		forActiveSession(sessionKey, () => {
			chatAddMsg("error", err instanceof Error ? err.message : "File upload failed");
		});
	} finally {
		sendInProgress = false;
	}
}

/** Sends one turn of a voice conversation as a normal message. Resolves to its run id. */
export async function sendSpokenTurn(
	text: string,
	language: string | null,
	sessionKey: string,
): Promise<string | undefined> {
	void refreshLocation();
	S.setChatSeq(S.chatSeq + 1);
	const id = newId();
	const entry = hold({ id, key: sessionKey, text, files: 0 }, () => chatAddMsg("user", renderMarkdown(text), true));
	const params: ChatSendParams = {
		text,
		_seq: S.chatSeq,
		_session_key: sessionKey,
		_input_medium: "conversation",
		_message_id: id,
		...(language && { _spoken_language: language }),
	};
	applySelectedModelToChatParams(params, sessionKey);
	bumpSessionCount(sessionKey, 1);
	cacheOutgoingUserMessage(sessionKey, params);
	seedSessionPreviewFromUserText(sessionKey, text);
	setSessionReplying(sessionKey, true);
	forActiveSession(sessionKey, () => setComposerStopButton(true, sessionKey));
	const res = await sendOnce(entry, params);
	if (!res) {
		stopWaitingForReply(sessionKey);
		// It leaves at the next connection, and runs under this id.
		return id;
	}
	handleChatSendRpcResponse(res, bubble(id), sessionKey);
	if (!res.ok) throw new Error(res.error?.message || "chat.send failed");
	return res.payload?.runId;
}

export { chatAutoResize };
