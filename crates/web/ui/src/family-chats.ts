// ── Vesta family chat list chrome: sidebar, phone drawer, phone header ──

import { familyMode, get } from "./gon";
import { sendRpc } from "./helpers";
import { t } from "./i18n";
import { navigate } from "./router";
import { routes } from "./routes";
import { fetchSessions, startNewSession } from "./sessions";
import { type Session, sessionStore } from "./stores/session-store";
import { showToast } from "./ui";

const SVG_NS = "http://www.w3.org/2000/svg";
const PHONE_QUERY = "(max-width: 849.98px)";

/** Lucide paths, stroked at 1.75. */
export const FAMILY_ICONS = {
	menu: "M4 6h16 M4 12h16 M4 18h16",
	x: "M18 6 6 18 M6 6l12 12",
	squarePen:
		"M12 3H5a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7 M18.375 2.625a1 1 0 0 1 3 3l-9.013 9.014a2 2 0 0 1-.853.505l-2.873.84a.5.5 0 0 1-.62-.62l.84-2.873a2 2 0 0 1 .506-.852z",
	more: "M12 5v.01 M12 12v.01 M12 19v.01",
	pencil:
		"M21.174 6.812a1 1 0 0 0-3.986-3.987L3.842 16.174a2 2 0 0 0-.5.83l-1.321 4.352a.5.5 0 0 0 .623.622l4.353-1.32a2 2 0 0 0 .83-.497z M15 5l4 4",
	archive:
		"M3 3h18a1 1 0 0 1 1 1v3a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z M4 8v11a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8 M10 12h4",
	archiveRestore:
		"M3 3h18a1 1 0 0 1 1 1v3a1 1 0 0 1-1 1H3a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z M4 8v11a2 2 0 0 0 2 2h2 M20 8v11a2 2 0 0 1-2 2h-2 M9 15l3-3 3 3 M12 12v9",
	chevronDown: "m6 9 6 6 6-6",
	trash: "M3 6h18 M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6 M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2",
	search: "M19 11a8 8 0 1 1-16 0 8 8 0 0 1 16 0z M21 21l-4.3-4.3",
	settings:
		"M9.671 4.136a2.34 2.34 0 0 1 4.659 0 2.34 2.34 0 0 0 3.319 1.915 2.34 2.34 0 0 1 2.33 4.033 2.34 2.34 0 0 0 0 3.831 2.34 2.34 0 0 1-2.33 4.033 2.34 2.34 0 0 0-3.319 1.915 2.34 2.34 0 0 1-4.659 0 2.34 2.34 0 0 0-3.32-1.915 2.34 2.34 0 0 1-2.33-4.033 2.34 2.34 0 0 0 0-3.831A2.34 2.34 0 0 1 6.35 6.051a2.34 2.34 0 0 0 3.319-1.915 M15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0z",
	layoutGrid:
		"M4 3h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z M15 3h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1h-5a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1z M15 14h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1h-5a1 1 0 0 1-1-1v-5a1 1 0 0 1 1-1z M4 14h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1v-5a1 1 0 0 1 1-1z",
	user: "M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2 M16 7a4 4 0 1 1-8 0 4 4 0 0 1 8 0z",
	house:
		"M15 21v-8a1 1 0 0 0-1-1h-4a1 1 0 0 0-1 1v8 M3 10a2 2 0 0 1 .709-1.528l7-6a2 2 0 0 1 2.582 0l7 6A2 2 0 0 1 21 10v9a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z",
	laptop:
		"M18 5a2 2 0 0 1 2 2v8.526a2 2 0 0 0 .212.897l1.068 2.127a1 1 0 0 1-.9 1.45H3.62a1 1 0 0 1-.9-1.45l1.068-2.127A2 2 0 0 0 4 15.526V7a2 2 0 0 1 2-2z M20.054 15.987H3.946",
	mic: "M12 19v3 M19 10v2a7 7 0 0 1-14 0v-2 M12 2a3 3 0 0 0-3 3v7a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3z",
	pointer:
		"M22 14a8 8 0 0 1-8 8 M18 11v-1a2 2 0 0 0-2-2 2 2 0 0 0-2 2 M14 10V9a2 2 0 0 0-2-2 2 2 0 0 0-2 2v1 M10 9.5V4a2 2 0 0 0-2-2 2 2 0 0 0-2 2v10 M18 11a2 2 0 1 1 4 0v3a8 8 0 0 1-8 8h-2c-2.8 0-4.5-.86-5.99-2.34l-3.6-3.6a2 2 0 0 1 2.83-2.82L7 15",
	micOff:
		"M12 19v3 M15 9.34V5a3 3 0 0 0-5.68-1.33 M16.95 16.95A7 7 0 0 1 5 12v-2 M18.89 13.23A7 7 0 0 0 19 12v-2 M2 2l20 20 M9 9v3a3 3 0 0 0 5.12 2.12",
	stop: "M8 6h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2z",
	audioLines: "M2 10v3 M6 6v11 M10 3v18 M14 8v7 M18 5v13 M22 10v3",
	logOut: "m16 17 5-5-5-5 M21 12H9 M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4",
	vesta:
		"M12 3c3 2.8 4.5 5 4.5 7.2 0 1.2-.5 2.3-1.3 3H8.8c-.8-.7-1.3-1.8-1.3-3 0-1.4.7-2.6 1.7-3.7.3 1.1.9 1.7 1.8 1.7 0-1.8 0-3.5 1-5.2z M5 13h14 M5 13c0 3.3 3 5.5 7 5.5s7-2.2 7-5.5 M12 18.5V21 M8 21h8",
} as const;

export type FamilyIconName = keyof typeof FAMILY_ICONS;

const RAW_KEY = /^(main|session:\S+|cron:\S*|[a-z]+:-?\d+(:\S*)?)$/;

/** Chat title for family mode: the session label, or "New chat", never a raw key. */
export function familyChatTitle(session: { key: string; label?: string | null } | null | undefined): string {
	const label = (session?.label || "").trim();
	if (label && label !== session?.key && !RAW_KEY.test(label)) return label;
	return t("chat:familyChats.newChat");
}

export function unarchiveFamilyChat(session: Session): void {
	sendRpc("sessions.patch", { key: session.key, archived: false }).then((res) => {
		if (!res?.ok) {
			showToast(t("settings:familyProfile.unarchiveFailed"), "error");
			return;
		}
		session.archived = false;
		session.dataVersion.value++;
		sessionStore.notify();
		fetchSessions();
	});
}

/** Display name, then the front-door user name. */
export function familyUserName(): string {
	return get("identity")?.user_name?.trim() || get("family")?.user?.trim() || "";
}

/** Up to two initials, the Penates avatar text. */
export function familyInitials(name: string): string {
	const words = name.trim().split(/\s+/).filter(Boolean);
	if (words.length === 0) return "?";
	const first = Array.from(words[0])[0] || "";
	const last = words.length > 1 ? Array.from(words[words.length - 1])[0] || "" : "";
	return (first + last).toUpperCase();
}

export function familyIconEl(name: FamilyIconName, className = "family-icon"): SVGSVGElement {
	const svg = document.createElementNS(SVG_NS, "svg");
	svg.setAttribute("viewBox", "0 0 24 24");
	svg.setAttribute("class", className);
	svg.setAttribute("aria-hidden", "true");
	const path = document.createElementNS(SVG_NS, "path");
	path.setAttribute("d", FAMILY_ICONS[name]);
	svg.appendChild(path);
	return svg;
}

function iconButton(id: string, className: string, icon: FamilyIconName, label: string): HTMLButtonElement {
	const btn = document.createElement("button");
	btn.type = "button";
	if (id) btn.id = id;
	btn.className = className;
	btn.setAttribute("aria-label", label);
	btn.title = label;
	btn.appendChild(familyIconEl(icon));
	return btn;
}

// ── Drawer ───────────────────────────────────────────────────

let panel: HTMLElement | null = null;
let scrim: HTMLElement | null = null;
let phone: MediaQueryList | null = null;
let opener: HTMLElement | null = null;

export function isFamilyDrawerOpen(): boolean {
	return !!panel?.classList.contains("family-open");
}

function setExpanded(open: boolean): void {
	document.getElementById("familyDrawerBtn")?.setAttribute("aria-expanded", String(open));
}

export function openFamilyDrawer(): void {
	if (!(panel && scrim && phone?.matches) || isFamilyDrawerOpen()) return;
	opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
	panel.classList.add("family-open");
	panel.setAttribute("role", "dialog");
	panel.setAttribute("aria-modal", "true");
	panel.setAttribute("aria-label", t("chat:familyChats.chats"));
	scrim.classList.add("family-visible");
	const content = document.getElementById("pageContent");
	if (content) content.inert = true;
	setExpanded(true);
	panel.querySelector<HTMLElement>(".family-drawer-close")?.focus();
}

export function closeFamilyDrawer(restoreFocus = true): void {
	if (!(panel && scrim && isFamilyDrawerOpen())) return;
	panel.classList.remove("family-open");
	panel.removeAttribute("role");
	panel.removeAttribute("aria-modal");
	panel.removeAttribute("aria-label");
	scrim.classList.remove("family-visible");
	const content = document.getElementById("pageContent");
	if (content) content.inert = false;
	setExpanded(false);
	const back = opener?.isConnected ? opener : document.getElementById("familyDrawerBtn");
	opener = null;
	if (restoreFocus) back?.focus();
}

function onDrawerKeydown(e: KeyboardEvent): void {
	if (e.key !== "Escape" || e.defaultPrevented || !isFamilyDrawerOpen()) return;
	const active = document.activeElement;
	if (active && active !== document.body && !panel?.contains(active)) return;
	e.preventDefault();
	closeFamilyDrawer();
}

function buildDrawerHead(): HTMLElement {
	const head = document.createElement("div");
	head.className = "family-drawer-head";
	const brand = document.createElement("div");
	brand.className = "family-drawer-brand";
	brand.appendChild(familyIconEl("vesta", "family-icon family-brand-glyph"));
	const name = document.createElement("span");
	name.textContent = document.getElementById("titleName")?.textContent || "Vesta";
	brand.appendChild(name);
	head.appendChild(brand);
	const close = iconButton("", "family-icon-btn family-drawer-close", "x", t("chat:familyChats.closeChats"));
	close.addEventListener("click", () => closeFamilyDrawer());
	head.appendChild(close);
	return head;
}

function buildSidebarFoot(): HTMLElement {
	const foot = document.createElement("div");
	foot.className = "family-sidebar-foot";
	const settings = document.createElement("button");
	settings.type = "button";
	settings.className = "family-nav";
	settings.appendChild(familyIconEl("settings", "family-icon family-icon-sm"));
	const label = document.createElement("span");
	label.textContent = t("chat:familyChats.settings");
	settings.appendChild(label);
	settings.addEventListener("click", () => {
		closeFamilyDrawer(false);
		navigate(routes.settings as string);
	});
	foot.appendChild(settings);
	const name = familyUserName();
	if (name) {
		const account = document.createElement("button");
		account.type = "button";
		account.className = "family-nav family-drawer-account";
		const avatar = document.createElement("span");
		avatar.className = "family-avatar family-avatar-sm";
		avatar.setAttribute("aria-hidden", "true");
		avatar.textContent = familyInitials(name);
		account.appendChild(avatar);
		const who = document.createElement("span");
		who.textContent = name;
		account.appendChild(who);
		account.addEventListener("click", () => {
			closeFamilyDrawer(false);
			navigate(routes.profile as string);
		});
		foot.appendChild(account);
	}
	return foot;
}

function decorateSidebar(sidebar: HTMLElement): void {
	const search = document.getElementById("sessionSearch") as HTMLInputElement | null;
	if (search) {
		search.placeholder = t("chat:familyChats.search");
		search.setAttribute("aria-label", t("chat:familyChats.search"));
		search.setAttribute("enterkeyhint", "search");
		search.parentElement?.classList.add("family-sidebar-actions");
		search.parentElement?.parentElement?.classList.add("family-sidebar-top");
		search.insertAdjacentElement(
			"beforebegin",
			familyIconEl("search", "family-icon family-icon-sm family-search-icon"),
		);
	}
	sidebar.insertBefore(buildDrawerHead(), sidebar.firstChild);
	sidebar.appendChild(buildSidebarFoot());
	sidebar.addEventListener("click", (e) => {
		if ((e.target as HTMLElement).closest("a.session-item")) closeFamilyDrawer(false);
	});
}

/** Sets up the family sidebar and its phone drawer. No-op outside family mode. */
export function initFamilySidebar(): void {
	if (!familyMode() || panel) return;
	panel = document.getElementById("sessionsPanel");
	scrim = document.getElementById("sessionsOverlay");
	if (!(panel && scrim)) return;
	panel.classList.add("family-sidebar");
	decorateSidebar(panel);
	scrim.addEventListener("click", () => closeFamilyDrawer());
	document.addEventListener("keydown", onDrawerKeydown);
	phone = window.matchMedia(PHONE_QUERY);
	phone.addEventListener("change", (e) => {
		if (!e.matches) closeFamilyDrawer(false);
	});
}

/** Adds the phone header controls (chats button, new chat) to the chat toolbar. */
export function mountFamilyChatHeader(toolbar: HTMLElement): void {
	if (!familyMode()) return;
	toolbar.classList.add("family-chat-header");
	const menu = iconButton("familyDrawerBtn", "family-icon-btn", "menu", t("chat:familyChats.openChats"));
	menu.setAttribute("aria-controls", "sessionsPanel");
	menu.setAttribute("aria-expanded", "false");
	menu.addEventListener("click", () => openFamilyDrawer());
	toolbar.insertBefore(menu, toolbar.firstChild);
	const add = iconButton("", "family-icon-btn family-header-new", "squarePen", t("chat:familyChats.newChat"));
	add.addEventListener("click", () => startNewSession());
	toolbar.appendChild(add);
}
