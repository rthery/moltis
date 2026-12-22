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
	app: string;
}

interface PhotoSet {
	items: Photo[];
	total: number;
	search: { url: string; app: string } | null;
}

const photoSets = new WeakMap<Element, PhotoSet>();
/** Tiles whose thumbnail failed, and what they show. */
const missing = new WeakMap<Element, Photo>();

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
	return { thumbnail: thumbnail.url, url: web.url, alt, app: web.app.name };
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

function photoImage(item: Photo): HTMLImageElement {
	const img = document.createElement("img");
	img.alt = item.alt || t("chat:family.photos.photo");
	return img;
}

/** When every thumbnail failed, a line and a button replace the blank tiles. */
function showSignedOut(wrap: Element | null): void {
	const tiles = [...(wrap?.querySelectorAll(".family-photo") || [])];
	const signedOut = tiles.length > 0 && tiles.every((a) => missing.has(a));
	for (const part of wrap?.children || []) {
		(part as HTMLElement).hidden = part.classList.contains("family-photo-signed-out") !== signedOut;
	}
}

/** Tries the failed thumbnails again; a blank tile stays until its image has loaded. */
function retryMissing(): void {
	if (document.visibilityState !== "visible") return;
	for (const a of document.querySelectorAll(".family-photo")) {
		const item = missing.get(a);
		if (!item) continue;
		const img = photoImage(item);
		img.onload = () => {
			if (!missing.delete(a)) return;
			a.appendChild(img);
			showSignedOut(a.closest(".family-photos"));
		};
		img.src = item.thumbnail;
	}
}

document.addEventListener("visibilitychange", retryMissing);

function tile(item: Photo): HTMLAnchorElement {
	const a = link("family-photo", item.url);
	const img = photoImage(item);
	a.setAttribute("aria-label", img.alt);
	a.title = img.alt;
	img.loading = "lazy";
	// Often signed out of the service: keep a plain tile that still opens the photo.
	img.onerror = () => {
		img.remove();
		missing.set(a, item);
		showSignedOut(a.closest(".family-photos"));
	};
	img.src = item.thumbnail;
	a.appendChild(img);
	return a;
}

function signedOutNotice(set: PhotoSet): HTMLElement {
	const target = set.search || set.items[0];
	const notice = document.createElement("div");
	notice.className = "family-photo-signed-out";
	notice.hidden = true;
	const line = document.createElement("p");
	line.textContent = t("chat:family.photos.signedOut", { app: target.app });
	const open = link("family-photo-all", target.url);
	open.textContent = t("chat:family.photos.open", { app: target.app });
	notice.append(line, open);
	return notice;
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
	wrap.appendChild(signedOutNotice(set));
	answer.appendChild(wrap);
}
