// Vesta front door: what the chat shows when the sign-in ended or the instance is restarting.
import { get } from "./gon";
import { t } from "./i18n";
import * as S from "./state";
import { sessionStore } from "./stores/session-store";

const ID = "familySessionBanner";
const DRAFT = "vesta_draft:";

export const SIGNED_OUT_EVENT = "vesta:signed-out";

let signedOut = false;

function input(): HTMLTextAreaElement | null {
	return document.getElementById("chatInput") as HTMLTextAreaElement | null;
}

function saveDraft(): void {
	const text = input()?.value;
	if (text === undefined) return;
	const key = DRAFT + S.activeSessionKey;
	if (text && !sessionStore.activeSession.value?.private) localStorage.setItem(key, text);
	else localStorage.removeItem(key);
}

function signIn(): void {
	saveDraft();
	const next = window.location.pathname + window.location.search;
	window.location.assign(`/auth/login?next=${encodeURIComponent(next)}`);
}

function banner(state: "signed-out" | "restarting", text: string): HTMLElement {
	document.getElementById(ID)?.remove();
	const node = document.createElement("div");
	node.id = ID;
	node.className = "family-session-banner";
	node.dataset.state = state;
	node.setAttribute("role", state === "signed-out" ? "alert" : "status");
	const label = document.createElement("span");
	label.textContent = text;
	node.appendChild(label);
	document.body.appendChild(node);
	return node;
}

/** Keeps the page and what was typed, and offers to sign in again. */
export function showSignedOut(): void {
	if (signedOut) return;
	signedOut = true;
	saveDraft();
	document.addEventListener("input", saveDraft);
	const node = banner("signed-out", t("chat:family.session.signedOut"));
	const button = document.createElement("button");
	button.type = "button";
	button.className = "family-session-signin";
	button.textContent = t("chat:family.session.signIn");
	button.addEventListener("click", signIn);
	node.appendChild(button);
	window.dispatchEvent(new CustomEvent(SIGNED_OUT_EVENT));
}

export function showRestarting(): void {
	if (signedOut) return;
	banner("restarting", t("chat:family.session.restarting", { name: get("identity")?.name || "Vesta" }));
}

/** On each connection: drops the restarting notice and puts back a draft kept at sign-out. */
export function sessionResumed(): void {
	if (!signedOut) document.getElementById(ID)?.remove();
	const field = input();
	const key = DRAFT + S.activeSessionKey;
	const draft = localStorage.getItem(key);
	if (!(field && draft) || field.value) return;
	localStorage.removeItem(key);
	field.value = draft;
	field.dispatchEvent(new Event("input", { bubbles: true }));
}
