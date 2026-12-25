// ── Vesta: what this member typed and has not sent, on this device only (PEN-732) ──

import { get } from "./gon";

const DRAFT = "vesta_draft:";
const UNSENT = "vesta_unsent:";
const NEW_CHAT = "vesta_new_chat:";
const MEMBER = "vesta_member";
/** Kept by the chat page without a member's name on them. */
const UNNAMED = ["moltis-chat-history", "moltis-session"] as const;
const KEEP_MS = 30 * 24 * 60 * 60_000;

export interface Draft {
	text: string;
	/** How many files were attached: they are not kept themselves. */
	files: number;
	at: number;
}

/** A message the server has not confirmed. */
export interface Unsent extends Draft {
	id: string;
	key: string;
}

/** Private chats leave nothing on the device, even once a restart made them ordinary. */
const privateHere = new Set<string>();
const inMemory = new Map<string, Draft>();
let closed = false;

function member(): string {
	return encodeURIComponent(get("family")?.user?.trim() || "");
}

function draftKey(chat: string): string {
	return `${DRAFT}${member()}:${chat}`;
}

function store(key: string, value: string): void {
	if (closed) return;
	try {
		localStorage.setItem(key, value);
	} catch {
		// Storage is full or off: the text stays in the page.
	}
}

function parse<T>(raw: string | null): T | null {
	try {
		return raw ? (JSON.parse(raw) as T) : null;
	} catch {
		return null;
	}
}

function isKept(draft: Draft | null): draft is Draft {
	return (
		typeof draft === "object" && draft !== null && typeof draft.text === "string" && draft.at > Date.now() - KEEP_MS
	);
}

export function readDraft(chat: string): Draft | null {
	const draft = inMemory.get(chat) || parse<Draft>(localStorage.getItem(draftKey(chat)));
	return isKept(draft) ? draft : null;
}

export function writeDraft(chat: string, text: string, files: number): void {
	if (!(text || files)) {
		dropDraft(chat);
		return;
	}
	const before = readDraft(chat);
	if (before?.text === text && before.files === files) return;
	const draft: Draft = { text, files, at: Date.now() };
	if (privateHere.has(chat)) inMemory.set(chat, draft);
	else store(draftKey(chat), JSON.stringify(draft));
}

export function dropDraft(chat: string): void {
	inMemory.delete(chat);
	localStorage.removeItem(draftKey(chat));
}

export function listUnsent(): readonly Unsent[] {
	const list = parse<Unsent[]>(localStorage.getItem(UNSENT + member()));
	return Array.isArray(list) ? list.filter(isKept) : [];
}

function writeUnsent(list: readonly Unsent[]): void {
	if (list.length) store(UNSENT + member(), JSON.stringify(list));
	else localStorage.removeItem(UNSENT + member());
}

export function addUnsent(message: Unsent): void {
	writeUnsent([...listUnsent(), message]);
	if (localStorage.getItem(NEW_CHAT + member()) === message.key) localStorage.removeItem(NEW_CHAT + member());
}

export function dropUnsent(id: string): void {
	const list = listUnsent();
	const left = list.filter((message) => message.id !== id);
	if (left.length < list.length) writeUnsent(left);
}

export function rememberNewChat(chat: string): void {
	store(NEW_CHAT + member(), chat);
}

/** The new chat that still holds a draft: it is in no list yet. */
export function unsentNewChat(): string | null {
	const chat = localStorage.getItem(NEW_CHAT + member());
	return chat && readDraft(chat) ? chat : null;
}

/** The chat turned private. */
export function keepInMemory(chat: string): void {
	const draft = readDraft(chat);
	forgetChat(chat);
	privateHere.add(chat);
	if (draft) inMemory.set(chat, draft);
}

/** The chat is deleted. */
export function forgetChat(chat: string): void {
	dropDraft(chat);
	const list = listUnsent();
	const left = list.filter((message) => message.key !== chat);
	if (left.length < list.length) writeUnsent(left);
}

/** At sign-out. Nothing is written after it. */
export function forgetMember(): void {
	closed = true;
	inMemory.clear();
	const drafts = `${DRAFT}${member()}:`;
	for (const key of Object.keys(localStorage)) if (key.startsWith(drafts)) localStorage.removeItem(key);
	localStorage.removeItem(UNSENT + member());
	localStorage.removeItem(NEW_CHAT + member());
	for (const key of UNNAMED) localStorage.removeItem(key);
}

/** At start: drops what is too old, and what the page kept for another member of a shared device. */
export function claimDevice(): void {
	for (const key of Object.keys(localStorage)) {
		if (key.startsWith(DRAFT)) {
			if (!isKept(parse<Draft>(localStorage.getItem(key)))) localStorage.removeItem(key);
		} else if (key.startsWith(UNSENT)) {
			const list = parse<Unsent[]>(localStorage.getItem(key));
			if (!(Array.isArray(list) && list.some(isKept))) localStorage.removeItem(key);
		}
	}
	if (localStorage.getItem(MEMBER) === member()) return;
	for (const key of UNNAMED) localStorage.removeItem(key);
	store(MEMBER, member());
}
