// ── Vesta: the first screen, with what the day holds (PEN-221, PEN-681) ──

import { effect } from "@preact/signals";
import { onEvent } from "../events";
import { periodOf, suggestionsFor } from "../family-suggestions";
import * as gon from "../gon";
import { sendRpc } from "../helpers";
import { t } from "../i18n";
import { connected } from "../signals";
import * as S from "../state";
import { sessionStore } from "../stores/session-store";
import type { FamilyService } from "../types/gon";

type Day = "today" | "tomorrow";

interface NextEvent {
	day: Day;
	when: { kind: "now" | "allDay" } | { kind: "at"; time: string };
	/** Other people's words, like `place`: only ever set as text. */
	title: string;
	place?: string;
}

interface Sky {
	day: Day;
	sky: string;
	town?: string;
	range?: [number, number];
	wet: string[];
}

interface FamilyToday {
	events?: NextEvent[];
	more: number;
	weather: Sky[];
	unread?: number;
	unread_capped: boolean;
}

/** The weather service's words: text key and glyph. */
const SKIES: Record<string, [string, string]> = {
	clear: ["clear", "sun"],
	"partly cloudy": ["partlyCloudy", "cloud-sun"],
	overcast: ["overcast", "cloud"],
	fog: ["fog", "cloud-fog"],
	drizzle: ["drizzle", "cloud-rain"],
	rain: ["rain", "cloud-rain"],
	snow: ["snow", "cloud-snow"],
	"rain showers": ["rainShowers", "cloud-rain"],
	"snow showers": ["snowShowers", "cloud-snow"],
	thunderstorm: ["thunderstorm", "cloud-lightning"],
};

/** Coming back to the page sooner keeps what it shows. */
const STALE_MS = 60_000;
const SVG_NS = "http://www.w3.org/2000/svg";

let shownAt = 0;

function glyph(name: string | null, className: string): SVGSVGElement {
	const safe = name && /^[a-z0-9-]+$/.test(name) && document.getElementById(`fg-${name}`) ? name : "plug";
	const svg = document.createElementNS(SVG_NS, "svg");
	svg.setAttribute("class", className);
	svg.setAttribute("aria-hidden", "true");
	const use = document.createElementNS(SVG_NS, "use");
	use.setAttribute("href", `#fg-${safe}`);
	svg.appendChild(use);
	return svg;
}

function el(tag: string, className: string, text = ""): HTMLElement {
	const node = document.createElement(tag);
	node.className = className;
	node.textContent = text;
	return node;
}

function row(icon: string | null, label: string, desc: string | null): HTMLElement {
	const node = el("div", "family-service");
	const text = el("div", "family-service-text");
	text.appendChild(el("div", "family-service-label", label));
	if (desc) text.appendChild(el("div", "family-service-desc", desc));
	// Text direction marks in a title stay inside it.
	for (const line of text.children) line.setAttribute("dir", "auto");
	node.append(glyph(icon, "family-glyph"), text);
	return node;
}

function greeting(): string {
	const userName = gon.get("identity")?.user_name?.trim() || "";
	const name = userName.split(/\s+/)[0] || "";
	const key = { morning: "greetingMorning", afternoon: "greetingAfternoon", evening: "greetingEvening" }[
		periodOf(new Date().getHours())
	];
	return t(`chat:family.${key}`, { name }).trim();
}

function serviceRow(svc: FamilyService): HTMLElement {
	// Configs written before Odeum answered still say "Coming soon".
	const music = svc.mcp === "odeum" && svc.available;
	const node = row(svc.glyph, svc.label, music ? t("chat:family.music") : svc.description);
	node.classList.toggle("is-off", !svc.available);
	if (svc.connected) {
		const badge = el("span", "family-service-badge");
		badge.append(glyph("check", "family-glyph-xs"), t("chat:family.connected"));
		node.appendChild(badge);
	}
	return node;
}

function joined(parts: (string | undefined | false)[]): string {
	return parts.filter(Boolean).join(" \u00b7 ");
}

function eventRow(event: NextEvent): HTMLElement {
	const { when, day } = event;
	const time = when.kind === "at" ? when.time : "";
	const key = when.kind === "now" ? "now" : `${day}.${when.kind}`;
	return row("calendar", event.title, joined([t(`chat:family.when.${key}`, { time }), event.place]));
}

function weatherRow(sky: Sky): HTMLElement {
	const [name, icon] = SKIES[sky.sky] || [null, "cloud"];
	const [low, high] = sky.range || [];
	const range = sky.range && t("chat:family.degrees", { low, high });
	const words = name && t(`chat:family.sky.${name}`);
	const day = t(`chat:family.${sky.day}`);
	const falls = sky.sky.startsWith("snow") ? "snowAround" : "rainAround";
	const wet = sky.wet.length > 0 && t(`chat:family.${falls}`, { hours: sky.wet.join(", ") });
	return row(icon, [words, range].filter(Boolean).join(", ") || day, joined([day, sky.town, wet]));
}

function mailRow(today: FamilyToday): HTMLElement | null {
	const count = today.unread || 0;
	if (count === 0) return null;
	const key = count === 1 ? "unreadOne" : today.unread_capped ? "unreadMany" : "unread";
	return row("mail", t(`chat:family.${key}`, { count }), null);
}

/** Null when no service had anything to say. */
function todayList(today: FamilyToday): HTMLElement | null {
	const rows: (HTMLElement | null)[] = (today.events || []).map(eventRow);
	if (today.events?.length === 0) rows.push(row("calendar", t("chat:family.nothing"), null));
	if (today.more > 0) {
		const key = today.more === 1 ? "moreOne" : "more";
		rows.push(row("calendar-days", t(`chat:family.${key}`, { count: today.more }), null));
	}
	rows.push(...today.weather.map(weatherRow), mailRow(today));
	const shown = rows.filter((r) => r !== null);
	if (shown.length === 0) return null;
	const list = el("section", "family-services family-today");
	list.setAttribute("aria-label", t("chat:family.day"));
	list.append(...shown);
	return list;
}

function fillComposer(text: string): void {
	const input = S.chatInput as HTMLTextAreaElement | null;
	if (!input) return;
	input.value = text;
	input.dispatchEvent(new Event("input", { bubbles: true }));
	input.focus();
}

function fillSuggestions(chips: HTMLElement, unread: number): void {
	const servers = gon.get("family")?.servers || [];
	const texts = suggestionsFor(periodOf(new Date().getHours()), servers, unread).map((s) => t(`chat:family.ask.${s}`));
	const shown = Array.from(chips.children, (chip) => chip.textContent);
	if (texts.join("\n") === shown.join("\n")) return;
	chips.replaceChildren(
		...texts.map((text) => {
			const chip = el("button", "family-chip", text) as HTMLButtonElement;
			chip.type = "button";
			chip.addEventListener("click", () => fillComposer(text));
			return chip;
		}),
	);
}

function build(): HTMLElement {
	const welcome = gon.get("family");
	const card = el("div", "family-welcome");
	card.id = "welcomeCard";
	const name = gon.get("identity")?.name || "Vesta";
	card.append(
		glyph("vesta", "family-welcome-glyph"),
		el("h2", "family-welcome-title", greeting()),
		el("p", "family-welcome-intro", welcome?.intro || t("chat:family.intro", { name })),
	);

	const services = welcome?.services || [];
	if (services.length > 0) {
		const list = el("div", "family-services family-abilities");
		list.append(...services.map(serviceRow));
		card.appendChild(list);
	}

	const chips = el("div", "family-suggestions");
	chips.setAttribute("role", "group");
	chips.setAttribute("aria-label", t("chat:family.suggestions"));
	fillSuggestions(chips, 0);
	card.appendChild(chips);
	return card;
}

/** Without an answer the card stays as it is. */
async function askToday(card: HTMLElement): Promise<void> {
	const res = await sendRpc<FamilyToday>("family.today", { sessionKey: sessionStore.activeSessionKey.value });
	const chips = card.querySelector<HTMLElement>(".family-suggestions");
	if (!(card.isConnected && chips)) return;
	const today = res?.ok ? res.payload : null;
	const list = today ? todayList(today) : null;
	// What an earlier answer said may be over.
	card.querySelector(".family-today")?.remove();
	if (!(today && list)) return;
	chips.before(list);
	const abilities = card.querySelector(".family-abilities");
	if (abilities) chips.after(abilities);
	fillSuggestions(chips, today.unread || 0);
}

function shownCard(): HTMLElement | null {
	return document.querySelector<HTMLElement>("#welcomeCard.family-welcome");
}

export function showFamilyWelcome(box: HTMLElement): void {
	const card = build();
	box.appendChild(card);
	shownAt = Date.now();
	void askToday(card);
}

// A page left open in the morning shows the evening when it comes back.
document.addEventListener("visibilitychange", () => {
	const old = shownCard();
	if (document.visibilityState !== "visible" || !old || Date.now() - shownAt < STALE_MS) return;
	shownAt = Date.now();
	old.querySelector(".family-welcome-title")?.replaceChildren(greeting());
	const chips = old.querySelector<HTMLElement>(".family-suggestions");
	if (chips) fillSuggestions(chips, 0);
	if (connected.value) void askToday(old);
});

function askAgain(): void {
	const card = shownCard();
	if (card) void askToday(card);
}

effect(() => {
	if (connected.value) askAgain();
});

// Services may sign in after the page opened.
onEvent("mcp.status", askAgain);
