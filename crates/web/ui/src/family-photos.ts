// ── Vesta family photo strip (PEN-225) ──────────────────────
// Tool results are untrusted: only HTTPS URLs on a `[[family.apps]]` origin are used.

import { get } from "./gon";
import { t } from "./i18n";
import type { FamilyApp } from "./types/gon";

const TILES_MAX = 6;
const ALT_MAX = 300;

interface Photo {
	thumbnail: string;
	url: string;
	alt: string;
}

interface PhotoSet {
	items: Photo[];
	total: number;
	search: { url: string; app: string } | null;
}

const photoSets = new WeakMap<Element, PhotoSet>();

function record(value: unknown): Record<string, unknown> | null {
	return value && typeof value === "object" && !Array.isArray(value) ? (value as Record<string, unknown>) : null;
}

function originOf(url: string): string | null {
	try {
		const parsed = new URL(url);
		return parsed.protocol === "https:" && !parsed.username && !parsed.password ? parsed.origin : null;
	} catch {
		return null;
	}
}

function listedApp(url: unknown): { url: string; app: FamilyApp } | null {
	if (typeof url !== "string") return null;
	const origin = originOf(url);
	if (!origin) return null;
	const app = (get("family")?.apps || []).find((a) => originOf(a.url) === origin);
	return app ? { url: new URL(url).href, app } : null;
}

function photo(value: unknown): Photo | null {
	const item = record(value);
	if (!item) return null;
	const thumbnail = listedApp(item.thumbnail);
	const web = listedApp(item.url);
	if (!(thumbnail && web)) return null;
	const alt = typeof item.alt === "string" ? item.alt.slice(0, ALT_MAX) : "";
	return { thumbnail: thumbnail.url, url: web.url, alt };
}

function photoSet(result: unknown): PhotoSet | null {
	const outer = record(result);
	if (!outer) return null;
	const data = record(outer.structuredContent) || outer;
	const list = Array.isArray(data.items) ? data.items : [data];
	const items = list.map(photo).filter((p): p is Photo => p !== null);
	if (items.length === 0) return null;
	const search = listedApp(data.search_url);
	const total = typeof data.total === "number" && Number.isSafeInteger(data.total) ? data.total : list.length;
	return { items, total, search: search ? { url: search.url, app: search.app.name } : null };
}

/** Keeps the media of a finished tool call with its status line. */
export function rememberFamilyPhotos(line: Element, result: unknown): void {
	const set = photoSet(result);
	if (set) photoSets.set(line, set);
}

/** The last search of the turn, else every photo its calls returned. */
function turnPhotos(answer: Element): PhotoSet | null {
	const sets: PhotoSet[] = [];
	for (let node = answer.previousElementSibling; node; node = node.previousElementSibling) {
		if (node.classList.contains("user") || node.querySelector(":scope > .family-photos")) break;
		const set = photoSets.get(node);
		if (set) sets.unshift(set);
	}
	const search = sets.filter((s) => s.search).pop();
	if (search) return search;
	if (sets.length <= 1) return sets[0] || null;
	const items = [...new Map(sets.flatMap((s) => s.items).map((p) => [p.url, p])).values()];
	return { items, total: items.length, search: null };
}

function link(className: string, url: string): HTMLAnchorElement {
	const a = document.createElement("a");
	a.className = className;
	a.href = url;
	a.target = "_blank";
	a.rel = "noopener noreferrer";
	return a;
}

function tile(item: Photo): HTMLAnchorElement {
	const a = link("family-photo", item.url);
	const label = item.alt || t("chat:family.photos.photo");
	a.setAttribute("aria-label", label);
	a.title = label;
	const img = document.createElement("img");
	img.src = item.thumbnail;
	img.alt = label;
	img.loading = "lazy";
	// Signed out of the service: keep a plain tile that still opens the photo.
	img.onerror = () => img.remove();
	a.appendChild(img);
	return a;
}

/** Adds the thumbnail strip under an answer whose tool calls returned media. */
export function appendFamilyPhotoStrip(answer: HTMLElement): void {
	if (answer.querySelector(":scope > .family-photos")) return;
	const set = turnPhotos(answer);
	if (!set) return;
	const wrap = document.createElement("div");
	wrap.className = "family-photos";
	const strip = document.createElement("div");
	strip.className = "family-photo-strip";
	// The "+N" tile takes one of the six places.
	const all = Math.max(set.total, set.items.length);
	const shown = set.items.slice(0, all > TILES_MAX ? TILES_MAX - 1 : TILES_MAX);
	strip.append(...shown.map(tile));
	const rest = all - shown.length;
	if (rest > 0) {
		const more = set.search ? link("family-photo-more", set.search.url) : document.createElement("span");
		more.className = "family-photo-more";
		more.textContent = `+${rest}`;
		strip.appendChild(more);
	}
	wrap.appendChild(strip);
	if (set.search) {
		const seeAll = link("family-photo-all", set.search.url);
		seeAll.textContent = t("chat:family.photos.seeAll", { app: set.search.app });
		wrap.appendChild(seeAll);
	}
	answer.appendChild(wrap);
}
