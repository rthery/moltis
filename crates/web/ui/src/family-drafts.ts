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
const ordinary = new Set<string>();
/** The drafts this tab wrote or showed, as stored: another tab's is not deleted. */
const seen = new Map<string, string>();
/** Private chats, chats nobody described yet, and what the storage refused. */
const inMemory = new Map<string, Draft>();
let closed = false;

/** Whose page this is, whoever signs in later from another tab. */
export const PAGE_USER = get("family")?.user;
const OWNER = encodeURIComponent(PAGE_USER?.trim() || "");

function draftKey(chat: string): string {
	return `${DRAFT}${OWNER}:${chat}`;
}

/** False when the storage is full or off. */
function store(key: string, value: string): boolean {
	if (closed) return true;
	try {
		localStorage.setItem(key, value);
		return true;
	} catch {
		return false;
	}
}

/** Known not to be private: only then may its words stay on the device. */
export function isOrdinary(chat: string): boolean {
	return !privateHere.has(chat) && (ordinary.has(chat) || localStorage.getItem(NEW_CHAT + OWNER) === chat);
}

/** The server lists the chat as an ordinary one. */
export function markOrdinary(chat: string): void {
	if (ordinary.has(chat) || privateHere.has(chat)) return;
	ordinary.add(chat);
	const draft = inMemory.get(chat);
	if (draft) keepDraft(chat, draft);
}

function keepDraft(chat: string, draft: Draft): void {
	const raw = JSON.stringify(draft);
	if (isOrdinary(chat) && store(draftKey(chat), raw)) {
		inMemory.delete(chat);
		seen.set(chat, raw);
	} else inMemory.set(chat, draft);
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
	const raw = localStorage.getItem(draftKey(chat));
	if (raw) seen.set(chat, raw);
	const draft = inMemory.get(chat) || parse<Draft>(raw);
	return isKept(draft) ? draft : null;
}

export function writeDraft(chat: string, text: string, files: number): void {
	if (!(text || files)) {
		dropDraft(chat);
		return;
	}
	const before = readDraft(chat);
	if (before?.text === text && before.files === files) return;
	keepDraft(chat, { text, files, at: Date.now() });
}

export function dropDraft(chat: string): void {
	inMemory.delete(chat);
	if (localStorage.getItem(draftKey(chat)) === seen.get(chat)) localStorage.removeItem(draftKey(chat));
}

export function listUnsent(): readonly Unsent[] {
	const list = parse<Unsent[]>(localStorage.getItem(UNSENT + OWNER));
	return Array.isArray(list) ? list.filter(isKept) : [];
}

function writeUnsent(list: readonly Unsent[]): boolean {
	if (list.length) return store(UNSENT + OWNER, JSON.stringify(list));
	localStorage.removeItem(UNSENT + OWNER);
	return true;
}

/** False when it may not or cannot stay on the device: the caller keeps it. */
export function addUnsent(message: Unsent): boolean {
	if (!isOrdinary(message.key)) return false;
	ordinary.add(message.key);
	notNewAnymore(message.key);
	return writeUnsent([...listUnsent(), message]);
}

function notNewAnymore(chat: string): void {
	if (localStorage.getItem(NEW_CHAT + OWNER) === chat) localStorage.removeItem(NEW_CHAT + OWNER);
}

export function dropUnsent(id: string): void {
	const list = listUnsent();
	const left = list.filter((message) => message.id !== id);
	if (left.length < list.length) writeUnsent(left);
}

export function rememberNewChat(chat: string): void {
	ordinary.add(chat);
	store(NEW_CHAT + OWNER, chat);
}

/** The new chat that still holds a draft: it is in no list yet. */
export function unsentNewChat(): string | null {
	const chat = localStorage.getItem(NEW_CHAT + OWNER);
	return chat && readDraft(chat) ? chat : null;
}

/** The chat turned private. */
export function keepInMemory(chat: string): void {
	const draft = readDraft(chat);
	forgetChat(chat);
	notNewAnymore(chat);
	privateHere.add(chat);
	if (draft) inMemory.set(chat, draft);
}

/** The chat is deleted. */
export function forgetChat(chat: string): void {
	inMemory.delete(chat);
	localStorage.removeItem(draftKey(chat));
	const list = listUnsent();
	const left = list.filter((message) => message.key !== chat);
	if (left.length < list.length) writeUnsent(left);
}

/** At sign-out. Nothing is written after it. */
export function forgetMember(): void {
	closed = true;
	inMemory.clear();
	const drafts = `${DRAFT}${OWNER}:`;
	for (const key of Object.keys(localStorage)) if (key.startsWith(drafts)) localStorage.removeItem(key);
	localStorage.removeItem(UNSENT + OWNER);
	localStorage.removeItem(NEW_CHAT + OWNER);
	for (const key of UNNAMED) localStorage.removeItem(key);
}

/** At start: drops what is too old, and all that another member left on a shared device. */
export function claimDevice(): void {
	const mine = [`${DRAFT}${OWNER}:`, UNSENT + OWNER, NEW_CHAT + OWNER];
	const isMine = (key: string): boolean => key.startsWith(mine[0]) || key === mine[1] || key === mine[2];
	for (const key of Object.keys(localStorage)) {
		if ([DRAFT, UNSENT, NEW_CHAT].some((prefix) => key.startsWith(prefix)) && !isMine(key)) {
			localStorage.removeItem(key);
		} else if (key.startsWith(DRAFT)) {
			if (!isKept(parse<Draft>(localStorage.getItem(key)))) localStorage.removeItem(key);
		} else if (key.startsWith(UNSENT)) {
			const list = parse<Unsent[]>(localStorage.getItem(key));
			if (!(Array.isArray(list) && list.some(isKept))) localStorage.removeItem(key);
		}
	}
	if (localStorage.getItem(MEMBER) === OWNER) return;
	for (const key of UNNAMED) localStorage.removeItem(key);
	store(MEMBER, OWNER);
}
