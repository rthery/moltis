// ── Session history cache (in-memory) ─────────────────────────
//
// Stores per-session chat history so re-selecting a session can render
// immediately. Histories are patched incrementally from websocket events and
// refreshed authoritatively from sessions.switch responses.

import { activeSessionKey } from "../state";
import type { HistoryMessage } from "../types";

const historyByKey = new Map<string, HistoryMessage[]>();
const revisionByKey = new Map<string, number>();
const bytesByKey = new Map<string, number>();
const lastAccessByKey = new Map<string, number>();
const evicted = new Set<string>();
let totalBytes = 0;
const encoder: TextEncoder | null = typeof TextEncoder === "function" ? new TextEncoder() : null;

const MAX_TOTAL_HISTORY_BYTES = 12 * 1024 * 1024;

function deepClone<T>(value: T): T {
	if (value === undefined) return undefined as T;
	if (typeof structuredClone === "function") {
		try {
			return structuredClone(value);
		} catch (_e) {
			// Fall through to JSON clone.
		}
	}
	return JSON.parse(JSON.stringify(value));
}

function toValidIndex(value: unknown): number | null {
	if (value === null || value === undefined) return null;
	const parsed = Number(value);
	if (!Number.isInteger(parsed) || parsed < 0) return null;
	return parsed;
}

function messageHistoryIndex(msg: HistoryMessage | null | undefined): number | null {
	if (!(msg && typeof msg === "object")) return null;
	const direct = toValidIndex(msg.historyIndex);
	if (direct !== null) return direct;
	return toValidIndex(msg.messageIndex);
}

function bumpRevision(key: string): void {
	revisionByKey.set(key, (revisionByKey.get(key) || 0) + 1);
}

function touchHistoryKey(key: string): void {
	lastAccessByKey.set(key, Date.now());
}

function estimateHistoryBytes(history: HistoryMessage[]): number {
	try {
		const serialized = JSON.stringify(history || []);
		if (!serialized) return 0;
		if (encoder) return encoder.encode(serialized).length;
		return serialized.length;
	} catch (_e) {
		return 0;
	}
}

function updateHistorySize(key: string, nextBytes: number): void {
	const prev = bytesByKey.get(key) || 0;
	bytesByKey.set(key, nextBytes);
	totalBytes += nextBytes - prev;
	if (totalBytes < 0) totalBytes = 0;
}

function dropHistoryKey(key: string): void {
	const prev = bytesByKey.get(key) || 0;
	historyByKey.delete(key);
	revisionByKey.delete(key);
	bytesByKey.delete(key);
	lastAccessByKey.delete(key);
	totalBytes -= prev;
	if (totalBytes < 0) totalBytes = 0;
}

/** Drops whole chats, never part of one: the page shows what is kept here. */
function evictGlobalHistoryBudget(changed: string): void {
	const others = [...lastAccessByKey].filter(([key]) => key !== changed && key !== activeSessionKey);
	others.sort((a, b) => a[1] - b[1]);
	for (const [key] of others) {
		if (totalBytes <= MAX_TOTAL_HISTORY_BYTES) return;
		dropHistoryKey(key);
		evicted.add(key);
	}
}

function enforceHistoryBudgets(key: string): void {
	const list = historyByKey.get(key);
	if (!list) return;
	updateHistorySize(key, estimateHistoryBytes(list));
	touchHistoryKey(key);
	evictGlobalHistoryBudget(key);
}

function normalizeMessage(message: unknown, fallbackIndex?: number | null): HistoryMessage {
	let next: HistoryMessage = (deepClone(message) as HistoryMessage) || {};
	if (!(next && typeof next === "object")) {
		next = { role: "notice", content: String(message || "") };
	}
	const idx = toValidIndex(fallbackIndex);
	const msgIdx = idx === null ? messageHistoryIndex(next) : idx;
	if (msgIdx !== null) next.historyIndex = msgIdx;
	return next;
}

function upsertWithoutIndex(list: HistoryMessage[], next: HistoryMessage): void {
	if (next.role === "tool_result" && next.tool_call_id) {
		const existingToolIdx = list.findIndex(
			(msg) => msg?.role === "tool_result" && msg?.tool_call_id && msg.tool_call_id === next.tool_call_id,
		);
		if (existingToolIdx >= 0) {
			list[existingToolIdx] = next;
			return;
		}
	}
	if (next.role === "assistant" && next.run_id) {
		const existingRunIdx = list.findIndex(
			(msg) => msg?.role === "assistant" && msg?.run_id && msg.run_id === next.run_id,
		);
		if (existingRunIdx >= 0) {
			list[existingRunIdx] = next;
			return;
		}
	}
	list.push(next);
}

function upsertByIndex(list: HistoryMessage[], next: HistoryMessage, historyIndex: number): void {
	const existingIdx = list.findIndex((msg) => messageHistoryIndex(msg) === historyIndex);
	if (existingIdx >= 0) {
		list[existingIdx] = next;
		return;
	}
	const insertAt = list.findIndex((msg) => {
		const other = messageHistoryIndex(msg);
		if (other === null) return true;
		return other > historyIndex;
	});
	if (insertAt === -1) {
		list.push(next);
		return;
	}
	list.splice(insertAt, 0, next);
}

export function getHistoryRevision(key: string): number {
	return revisionByKey.get(key) || 0;
}

export function hasSessionHistory(key: string): boolean {
	return historyByKey.has(key);
}

export function getSessionHistory(key: string): HistoryMessage[] | null {
	const history = historyByKey.get(key) || null;
	if (history) touchHistoryKey(key);
	return history;
}

/** The photos sent from this page stay as they are here: the server gives addresses to load them from. */
function withOwnPhotos(message: HistoryMessage, before: HistoryMessage[]): HistoryMessage {
	const { content, role, run_id } = message;
	if (role !== "user" || !run_id || !Array.isArray(content)) return message;
	const own = before.find((msg) => msg.role === "user" && msg.run_id === run_id)?.content;
	return Array.isArray(own) && own.length === content.length ? { ...message, content: own } : message;
}

export function replaceSessionHistory(key: string, history: unknown[]): HistoryMessage[] {
	const before = historyByKey.get(key) || [];
	const next = Array.isArray(history) ? history.map((msg) => withOwnPhotos(normalizeMessage(msg), before)) : [];
	historyByKey.set(key, next);
	evicted.delete(key);
	bumpRevision(key);
	enforceHistoryBudgets(key);
	return next;
}

export function upsertSessionHistoryMessage(
	key: string,
	message: unknown,
	historyIndex?: number | null,
): HistoryMessage {
	const next = normalizeMessage(message, historyIndex);
	let list = historyByKey.get(key);
	if (!list) {
		// What arrives after it was dropped would pass for the whole chat when it opens.
		if (evicted.has(key) && key !== activeSessionKey) return next;
		list = [];
		historyByKey.set(key, list);
	}
	const idx = messageHistoryIndex(next);
	if (idx === null) {
		upsertWithoutIndex(list, next);
	} else {
		upsertByIndex(list, next, idx);
	}
	bumpRevision(key);
	enforceHistoryBudgets(key);
	return next;
}

export function clearSessionHistory(key?: string): void {
	if (key === undefined) {
		historyByKey.clear();
		revisionByKey.clear();
		bytesByKey.clear();
		lastAccessByKey.clear();
		totalBytes = 0;
		return;
	}
	dropHistoryKey(key);
}
