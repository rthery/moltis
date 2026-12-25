// ── Vesta top bar: New chat, launcher and account menu, like the Penates shell ──

import { serviceGlyph } from "./family";
import { closeFamilyDrawer, type FamilyIconName, familyIconEl, familyInitials, familyUserName } from "./family-chats";
import { forgetMember } from "./family-drafts";
import { SIGNED_OUT_EVENT } from "./family-session";
import { familyMode, get } from "./gon";
import { t } from "./i18n";
import { navigate } from "./router";
import { routes } from "./routes";
import { startNewSession } from "./sessions";
import type { FamilyApp } from "./types/gon";

const SVG_NS = "http://www.w3.org/2000/svg";

interface Popover {
	button: HTMLButtonElement;
	panel: HTMLElement;
}

const popovers: Popover[] = [];

// Links between installed apps, as in the Penates shell (PEN-DOC-15).
const INSTALL_HASH = "#install";
const INSTALL_OFFER = "penates-install";
const installed = window.matchMedia("(display-mode: standalone)");

type InstallEvent = Event & { prompt(): Promise<unknown> };
let installEvent: InstallEvent | null = null;

// Listened for at load: the browser may fire it before the app has started.
window.addEventListener("beforeinstallprompt", (event) => {
	installEvent = event as InstallEvent;
	offerInstall();
});

function botName(): string {
	return get("identity")?.name?.trim() || "Vesta";
}

function topbarButton(id: string, icon: FamilyIconName, label: string): HTMLButtonElement {
	const btn = document.createElement("button");
	btn.type = "button";
	btn.id = id;
	btn.className = "family-topbar-btn";
	btn.setAttribute("aria-label", label);
	btn.title = label;
	btn.appendChild(familyIconEl(icon));
	return btn;
}

function closeAll(except?: Popover): void {
	for (const p of popovers) {
		if (p === except || p.panel.hidden) continue;
		p.panel.hidden = true;
		p.button.setAttribute("aria-expanded", "false");
	}
}

function bindPopover(button: HTMLButtonElement, panel: HTMLElement): void {
	const pop = { button, panel };
	popovers.push(pop);
	panel.hidden = true;
	button.setAttribute("aria-expanded", "false");
	button.setAttribute("aria-controls", panel.id);
	button.addEventListener("click", (e) => {
		e.stopPropagation();
		const open = panel.hidden;
		closeAll(pop);
		panel.hidden = !open;
		button.setAttribute("aria-expanded", String(open));
		if (open) panel.querySelector<HTMLElement>("a, button")?.focus();
	});
}

function onDocumentClick(e: MouseEvent): void {
	const target = e.target as Node;
	if (popovers.some((p) => p.panel.contains(target) || p.button.contains(target))) return;
	closeAll();
}

function onKeydown(e: KeyboardEvent): void {
	if (e.key !== "Escape") return;
	const open = popovers.find((p) => !p.panel.hidden);
	if (!open) return;
	e.preventDefault();
	closeAll();
	open.button.focus();
}

function appGlyph(app: FamilyApp): Element {
	const box = document.createElement("span");
	box.className = "family-launcher-glyph";
	box.setAttribute("aria-hidden", "true");
	const glyph = serviceGlyph(app.id);
	if (glyph) {
		const svg = document.createElementNS(SVG_NS, "svg");
		const use = document.createElementNS(SVG_NS, "use");
		use.setAttribute("href", `#fg-${glyph}`);
		svg.appendChild(use);
		box.appendChild(svg);
	} else {
		box.textContent = Array.from(app.name)[0]?.toUpperCase() || "?";
	}
	return box;
}

function isCurrent(url: string): boolean {
	return URL.canParse(url) && new URL(url).origin === window.location.origin;
}

/** A new browsing context is what lets the browser hand the link to the other installed app. */
function openAsApp(link: HTMLAnchorElement): void {
	if (!installed.matches) return;
	link.target = "_blank";
	link.rel = "noopener";
	link.hash = INSTALL_HASH;
}

/** Shows the install offer once, to someone another installed app sent here. */
function offerInstall(): void {
	const event = installEvent;
	if (!(event && familyMode()) || localStorage.getItem(INSTALL_OFFER) !== "wanted") return;
	event.preventDefault();
	localStorage.setItem(INSTALL_OFFER, "done");
	const offer = document.createElement("div");
	offer.id = "familyInstallOffer";
	offer.className = "family-install-offer";
	offer.setAttribute("role", "status");
	const text = document.createElement("span");
	text.textContent = t("chat:familyChats.installAsk", { name: botName() });
	const install = document.createElement("button");
	install.type = "button";
	install.className = "provider-btn";
	install.textContent = t("chat:familyChats.install");
	install.addEventListener("click", () => {
		offer.remove();
		void event.prompt();
	});
	const dismiss = document.createElement("button");
	dismiss.type = "button";
	dismiss.className = "provider-btn provider-btn-secondary";
	dismiss.textContent = t("chat:familyChats.installDismiss");
	dismiss.addEventListener("click", () => offer.remove());
	offer.append(text, install, dismiss);
	document.body.appendChild(offer);
}

function initInstallOffer(): void {
	if (window.location.hash === INSTALL_HASH) {
		history.replaceState(history.state, "", window.location.pathname + window.location.search);
		if (!(installed.matches || localStorage.getItem(INSTALL_OFFER))) {
			localStorage.setItem(INSTALL_OFFER, "wanted");
		}
	}
	offerInstall();
}

function buildLauncher(apps: FamilyApp[]): HTMLElement[] {
	const button = topbarButton("familyLauncherBtn", "layoutGrid", t("chat:familyChats.services"));
	const panel = document.createElement("nav");
	panel.id = "familyLauncher";
	panel.className = "family-popover family-launcher";
	panel.setAttribute("aria-label", t("chat:familyChats.services"));
	const list = document.createElement("ul");
	for (const app of apps) {
		const item = document.createElement("li");
		const link = document.createElement("a");
		link.href = app.url;
		link.appendChild(appGlyph(app));
		const names = document.createElement("span");
		names.className = "family-launcher-names";
		names.append(app.name);
		if (app.also) {
			const also = document.createElement("small");
			also.textContent = app.also;
			names.append(also);
		}
		link.appendChild(names);
		if (isCurrent(app.url)) link.setAttribute("aria-current", "page");
		else link.addEventListener("click", () => openAsApp(link));
		item.appendChild(link);
		list.appendChild(item);
	}
	panel.appendChild(list);
	bindPopover(button, panel);
	return [button, panel];
}

function menuItem(icon: FamilyIconName, label: string, href?: string): HTMLElement {
	const item = document.createElement(href ? "a" : "button");
	item.setAttribute("role", "menuitem");
	if (item instanceof HTMLAnchorElement && href) item.href = href;
	if (item instanceof HTMLButtonElement) item.type = "button";
	item.appendChild(familyIconEl(icon, "family-icon family-icon-sm"));
	item.append(label);
	return item;
}

/** Ends the front-door session, then Atrium's, which the form-action CSP keeps off a form post. */
function signOut(atrium: string): void {
	// Closes the microphone, however long the rest takes.
	window.dispatchEvent(new CustomEvent(SIGNED_OUT_EVENT));
	forgetMember();
	fetch("/auth/logout", { method: "POST", redirect: "manual", credentials: "same-origin" })
		.catch(() => undefined)
		.finally(() => window.location.assign(`${atrium}/signout`));
}

function buildAccount(): HTMLElement[] {
	const name = familyUserName();
	const user = get("family")?.user?.trim() || "";
	const atrium = get("family")?.atrium_url || "";
	const button = document.createElement("button");
	button.type = "button";
	button.id = "familyAccountBtn";
	button.className = "family-topbar-btn";
	button.setAttribute("aria-label", t("chat:familyChats.account"));
	button.title = t("chat:familyChats.account");
	button.setAttribute("aria-haspopup", "menu");
	const avatar = document.createElement("span");
	avatar.className = "family-avatar";
	avatar.setAttribute("aria-hidden", "true");
	avatar.textContent = familyInitials(name || user);
	button.appendChild(avatar);

	const panel = document.createElement("div");
	panel.id = "familyAccountMenu";
	panel.className = "family-popover family-menu";
	panel.setAttribute("role", "menu");
	panel.setAttribute("aria-label", t("chat:familyChats.account"));
	const who = document.createElement("div");
	who.className = "family-menu-who";
	const nameEl = document.createElement("div");
	nameEl.className = "family-menu-name";
	nameEl.textContent = name || user;
	who.appendChild(nameEl);
	if (user && user !== name) {
		const detail = document.createElement("div");
		detail.className = "family-menu-detail";
		detail.textContent = user;
		who.appendChild(detail);
	}
	panel.appendChild(who);
	const settings = menuItem("settings", t("chat:familyChats.vestaSettings", { name: botName() }));
	settings.addEventListener("click", () => {
		closeAll();
		closeFamilyDrawer(false);
		navigate(routes.profile as string);
	});
	panel.appendChild(settings);
	if (atrium) {
		panel.appendChild(menuItem("user", t("chat:familyChats.penatesAccount"), `${atrium}/account`));
		const out = menuItem("logOut", t("chat:familyChats.signOut"));
		out.addEventListener("click", () => signOut(atrium));
		panel.appendChild(out);
	}
	bindPopover(button, panel);
	return [button, panel];
}

/** Fills the family top bar. No-op outside family mode. */
export function initFamilyShell(): void {
	const actions = document.getElementById("familyTopbarActions");
	if (!(familyMode() && actions) || actions.childElementCount > 0) return;
	const add = topbarButton("familyNewChatBtn", "squarePen", t("chat:familyChats.newChat"));
	add.addEventListener("click", () => {
		closeAll();
		startNewSession();
	});
	actions.appendChild(add);
	const apps = get("family")?.apps || [];
	if (apps.length > 0) actions.append(...buildLauncher(apps));
	const also = apps.find((app) => isCurrent(app.url))?.also;
	if (also) {
		const small = document.createElement("small");
		small.textContent = also;
		document.getElementById("titleName")?.after(small);
	}
	actions.append(...buildAccount());
	document.addEventListener("click", onDocumentClick);
	document.addEventListener("keydown", onKeydown);
	initInstallOffer();
}

/** The line under the composer. No-op outside family mode. */
export function mountFamilyComposerHint(): void {
	const composer = document.getElementById("chatComposer");
	if (!(familyMode() && composer) || composer.nextElementSibling?.classList.contains("family-composer-hint")) return;
	const hint = document.createElement("p");
	hint.className = "family-composer-hint";
	hint.textContent = t("chat:familyChats.hint", { name: botName() });
	composer.insertAdjacentElement("afterend", hint);
}
