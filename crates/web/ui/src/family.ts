// ── Vesta family UI helpers ─────────────────────────────────

import { rememberFamilyPhotos } from "./family-photos";
import { renderFamilyReconnectCard } from "./family-reconnect";
import { familyMode, get } from "./gon";
import { sendRpc } from "./helpers";
import { t } from "./i18n";
import * as S from "./state";
import { showToast } from "./ui";

/** Status line for a reply that did not come from the default provider. */
export function familyProviderNote(provider: string | null | undefined): HTMLElement | null {
	if (!(provider && familyMode())) return null;
	const providers = get("family")?.providers || [];
	if (providers.length === 0 || providers[0].name === provider) return null;
	const label = providers.find((p) => p.name === provider)?.label;
	if (!label) return null;
	const note = document.createElement("div");
	note.className = "msg-provider-note";
	note.textContent = t("chat:family.usingProvider", { name: label });
	return note;
}

/** Puts the provider note first in a reply, once. */
export function prependFamilyProviderNote(msgEl: HTMLElement, provider: string | null | undefined): void {
	if (msgEl.querySelector(":scope > .msg-provider-note")) return;
	const note = familyProviderNote(provider);
	if (note) msgEl.insertBefore(note, msgEl.firstChild);
}

/** Plain words when the second machine could not be reached, null for any other error. */
export function familyAsleepError(
	error: { provider?: string | null; detail?: string | null } | null | undefined,
): { title: string; detail: string } | null {
	const [first, helper] = get("family")?.providers || [];
	if (!(familyMode() && helper && error?.provider === helper.name)) return null;
	if (!error.detail?.startsWith("provider transport error")) return null;
	const name = helper.label.charAt(0).toUpperCase() + helper.label.slice(1);
	return {
		title: t("chat:familyProvider.unreachable", { name }),
		detail: t("chat:familyProvider.unreachableHint", { name: first.label }),
	};
}

const SVG_NS = "http://www.w3.org/2000/svg";
const ARG_MAX = 200;
const RESULT_MAX = 400;

export interface FamilyMcpTool {
	server: string;
	tool: string;
	/** The server's display title, when the event carries one. */
	title?: string | null;
}

/** Splits `mcp__<server>__<tool>` in family mode, null otherwise. */
export function familyMcpTool(toolName: string | null | undefined, title?: string | null): FamilyMcpTool | null {
	if (!(toolName?.startsWith("mcp__") && familyMode())) return null;
	const rest = toolName.slice(5);
	const sep = rest.indexOf("__");
	if (sep <= 0 || sep + 2 >= rest.length) return null;
	return { server: rest.slice(0, sep), tool: rest.slice(sep + 2), title };
}

function capitalize(text: string): string {
	return text ? text[0].toUpperCase() + text.slice(1) : text;
}

function toolTitle(call: FamilyMcpTool): string {
	if (call.title) return call.title;
	return capitalize(call.tool.replace(/[_-]+/g, " ").trim()) || call.tool;
}

/** Id of the drawn glyph for a service: its app's `icon`, else its own; null when neither is drawn. */
export function serviceGlyph(id: string | null): string | null {
	const icon = get("family")?.apps?.find((app) => app.id === id)?.icon;
	const drawn = (glyph?: string | null) =>
		!!glyph && /^[a-z0-9-]+$/.test(glyph) && document.getElementById(`fg-${glyph}`) !== null;
	return [icon, id].find(drawn) ?? null;
}

function serviceLabel(server: string): string {
	const services = get("family")?.services || [];
	return services.find((s) => s.mcp === server)?.label || capitalize(server.replace(/[_-]+/g, " "));
}

function asText(value: unknown): string {
	if (typeof value === "string") return value;
	if (value === undefined || value === null) return "";
	return JSON.stringify(value) ?? "";
}

function truncate(text: string, max: number): string {
	return text.length > max ? `${text.slice(0, max - 1)}\u2026` : text;
}

function resultCount(result: unknown, depth = 0): number | null {
	if (Array.isArray(result)) return result.length;
	if (!(result && typeof result === "object") || depth > 1) return null;
	const obj = result as Record<string, unknown>;
	const { total, count } = obj;
	// A search lists only its first items.
	if (typeof total === "number" && Number.isFinite(total)) return total;
	for (const key of ["items", "results"]) {
		const list = obj[key];
		if (Array.isArray(list)) return list.length;
	}
	if (typeof count === "number" && Number.isFinite(count)) return count;
	return "structuredContent" in obj ? resultCount(obj.structuredContent, depth + 1) : null;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, className: string, text?: string): HTMLElementTagNameMap[K] {
	const node = document.createElement(tag);
	node.className = className;
	if (text !== undefined) node.textContent = text;
	return node;
}

/** How the approval ended when the call did not run. */
type Unapproved = "denied" | "expired";

/** Matches the whole error of `McpApprovalGate`, so a server's own error text cannot pass for it. */
function unapproved(toolName: string, error: string | null | undefined): Unapproved | null {
	if (error === `the user refused this call to ${toolName}; it did not run`) return "denied";
	if (error === `nobody answered the approval request for ${toolName}; it did not run`) return "expired";
	return null;
}

const ICON_USE = { ok: "fg-check", denied: "fg-ban", expired: "fg-clock" } as const;

function setIcon(line: HTMLElement, state: "running" | "ok" | "err" | Unapproved): void {
	line.querySelector(".family-tool-icon")?.remove();
	let icon: Element;
	const symbol = state === "running" || state === "err" ? null : ICON_USE[state];
	if (symbol && document.getElementById(symbol)) {
		const svg = document.createElementNS(SVG_NS, "svg");
		const use = document.createElementNS(SVG_NS, "use");
		use.setAttribute("href", `#${symbol}`);
		svg.appendChild(use);
		icon = svg;
	} else {
		icon = el("span", "", state === "err" ? "!" : undefined);
	}
	icon.setAttribute("class", `family-tool-icon family-tool-icon-${state}`);
	icon.setAttribute("aria-hidden", "true");
	line.insertBefore(icon, line.firstChild);
}

function detailRow(list: HTMLElement, key: string, value: string): void {
	const row = el("div", "family-tool-row");
	row.appendChild(el("dt", "", key));
	row.appendChild(el("dd", "", value));
	list.appendChild(row);
}

/** One muted disclosure line standing in for the tool card. */
export function renderFamilyToolLine(id: string, call: FamilyMcpTool, args: unknown): HTMLElement {
	const wrap = el("div", "msg family-tool");
	wrap.id = id;
	wrap.dataset.state = "running";
	wrap.dataset.title = toolTitle(call);
	const line = el("button", "family-tool-line");
	line.type = "button";
	line.setAttribute("aria-expanded", "false");
	line.setAttribute("aria-controls", `${id}-details`);
	line.appendChild(el("span", "family-tool-label", t("chat:family.tool.running", { title: toolTitle(call) })));
	setIcon(line, "running");
	const details = el("dl", "family-tool-details");
	details.id = `${id}-details`;
	details.hidden = true;
	if (args && typeof args === "object" && !Array.isArray(args)) {
		for (const [key, value] of Object.entries(args as Record<string, unknown>)) {
			detailRow(details, key, truncate(asText(value), ARG_MAX));
		}
	}
	line.onclick = () => {
		const open = details.hidden;
		details.hidden = !open;
		line.setAttribute("aria-expanded", String(open));
	};
	wrap.appendChild(line);
	wrap.appendChild(details);
	return wrap;
}

function lastUserText(from: HTMLElement): string {
	for (let node = from.previousElementSibling; node; node = node.previousElementSibling) {
		if (node.classList.contains("user")) {
			const clone = node.cloneNode(true) as HTMLElement;
			for (const extra of clone.querySelectorAll(".msg-action-bar, .msg-model-footer, .msg-footer-time")) {
				extra.remove();
			}
			return (clone.textContent || "").trim();
		}
	}
	return "";
}

function refillComposer(from: HTMLElement): void {
	const input = S.chatInput as HTMLTextAreaElement | null;
	if (!input) return;
	input.value = lastUserText(from);
	input.dispatchEvent(new Event("input", { bubbles: true }));
	input.focus();
}

function showResult(wrap: HTMLElement, label: HTMLElement, details: HTMLElement, title: string, result: unknown): void {
	rememberFamilyPhotos(wrap, result);
	const count = resultCount(result);
	if (count === null) label.textContent = t("chat:family.tool.done", { title });
	else if (count === 1) label.textContent = t("chat:family.tool.resultsOne", { title });
	else label.textContent = t("chat:family.tool.results", { title, count });
	const summary = truncate(asText(result), RESULT_MAX);
	if (summary) detailRow(details, t("chat:family.tool.result"), summary);
}

/** Turns a running line into its done or failed state. */
export function completeFamilyToolLine(
	wrap: HTMLElement,
	call: FamilyMcpTool,
	success: boolean,
	result: unknown,
	error: string | null | undefined,
	authLost = false,
): void {
	const line = wrap.querySelector<HTMLElement>(".family-tool-line");
	const label = wrap.querySelector<HTMLElement>(".family-tool-label");
	const details = wrap.querySelector<HTMLElement>(".family-tool-details");
	if (!(line && label && details)) return;
	const title = wrap.dataset.title || toolTitle(call);
	const refusal = success ? null : unapproved(`mcp__${call.server}__${call.tool}`, error);
	if (refusal) {
		wrap.dataset.state = refusal;
		setIcon(line, refusal);
		label.textContent = t(`chat:family.tool.${refusal}`, { title });
		return;
	}
	wrap.dataset.state = success ? "ok" : "err";
	setIcon(line, success ? "ok" : "err");
	if (success) {
		showResult(wrap, label, details, title, result);
		return;
	}
	label.textContent = t("chat:family.tool.failed", { service: serviceLabel(call.server) });
	if (error) detailRow(details, t("chat:family.tool.error"), truncate(error, RESULT_MAX));
	const retry = el("button", "family-tool-retry", t("chat:family.tool.retry"));
	retry.type = "button";
	retry.onclick = () => refillComposer(wrap);
	if (!authLost) {
		wrap.appendChild(retry);
		return;
	}
	wrap.appendChild(renderFamilyReconnectCard(call.server, serviceLabel(call.server), () => wrap.appendChild(retry)));
}

/** Marks running lines done when the run ended without their end event. */
export function settleFamilyToolLines(box: HTMLElement): void {
	for (const wrap of box.querySelectorAll<HTMLElement>('.msg.family-tool[data-state="running"]')) {
		if (wrap.classList.contains("family-memory")) {
			completeFamilyMemoryLine(wrap, true, false);
			continue;
		}
		const line = wrap.querySelector<HTMLElement>(".family-tool-line");
		const label = wrap.querySelector<HTMLElement>(".family-tool-label");
		if (!(line && label)) continue;
		wrap.dataset.state = "ok";
		setIcon(line, "ok");
		label.textContent = t("chat:family.tool.done", { title: wrap.dataset.title || "" });
	}
}

/** True for the built-in `memory_save` tool in family mode. */
export function isFamilyMemorySave(toolName: string | null | undefined): boolean {
	return toolName === "memory_save" && familyMode();
}

/** Status line for `memory_save`, standing in for the tool card. */
export function renderFamilyMemoryLine(id: string, args: unknown): HTMLElement {
	const wrap = el("div", "msg family-tool family-memory");
	wrap.id = id;
	wrap.dataset.state = "running";
	const content = args && typeof args === "object" ? (args as Record<string, unknown>).content : null;
	if (typeof content === "string") wrap.dataset.content = content;
	const line = el("div", "family-tool-line");
	line.appendChild(el("span", "family-tool-label", t("chat:familyMemory.saving")));
	setIcon(line, "running");
	wrap.appendChild(line);
	return wrap;
}

interface ListedMemory {
	id: string;
	text: string;
}

async function undoMemorySave(wrap: HTMLElement): Promise<void> {
	const blocks = (wrap.dataset.content || "")
		.split(/\n\s*\n/)
		.map((block) => block.trim())
		.filter(Boolean);
	const listed = await sendRpc<{ entries: ListedMemory[] }>("memory.list", {});
	const entries = listed?.ok ? listed.payload?.entries || [] : [];
	let removed = 0;
	for (const block of blocks) {
		const match = entries.filter((entry) => entry.text.trim() === block).pop();
		if (!match) continue;
		const res = await sendRpc("memory.delete", { id: match.id });
		if (res?.ok) removed++;
	}
	if (blocks.length === 0 || removed === 0) {
		showToast(t("chat:familyMemory.undoFailed"), "error");
		return;
	}
	wrap.dataset.state = "undone";
	const label = wrap.querySelector<HTMLElement>(".family-tool-label");
	if (label) label.textContent = t("chat:familyMemory.undone");
}

/** Shows the saved or failed state; `announce` adds the Undo toast for live runs. */
export function completeFamilyMemoryLine(wrap: HTMLElement, success: boolean, announce: boolean): void {
	const line = wrap.querySelector<HTMLElement>(".family-tool-line");
	const label = wrap.querySelector<HTMLElement>(".family-tool-label");
	if (!(line && label)) return;
	wrap.dataset.state = success ? "ok" : "err";
	setIcon(line, success ? "ok" : "err");
	label.textContent = t(success ? "chat:familyMemory.saved" : "chat:familyMemory.failed");
	if (success && announce) {
		showToast(t("chat:familyMemory.saved"), "info", {
			label: t("chat:familyMemory.undo"),
			run: () => {
				void undoMemorySave(wrap);
			},
		});
	}
}
