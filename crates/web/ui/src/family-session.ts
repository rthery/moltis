// Vesta front door: what the chat shows when the sign-in ended or the instance is restarting,
// and the text being typed, kept on the device.
import { readDraft, writeDraft } from "./family-drafts";
import { familyMode, get } from "./gon";
import { t } from "./i18n";
import { draftFileCount, onFilesChanged, unparkAttachments } from "./media-drop";
import * as S from "./state";

const ID = "familySessionBanner";
/** A shorter cut says nothing. */
const QUIET_MS = 1_000;

export const SIGNED_OUT_EVENT = "vesta:signed-out";
export const CONNECTED_EVENT = "vesta:connected";

let signedOut = false;
let quiet: ReturnType<typeof setTimeout> | undefined;
let opening = false;

function saveDraft(): void {
	const input = S.chatInput as HTMLTextAreaElement | null;
	if (!input || opening) return;
	writeDraft(S.activeSessionKey, input.value, draftFileCount());
}

/** Shows the draft of the open chat. What is in the box stays unless it is another chat's. */
export function openDraft(otherChat = false): void {
	const input = S.chatInput as HTMLTextAreaElement | null;
	if (!input || (input.value && !otherChat)) return;
	const draft = readDraft(S.activeSessionKey);
	opening = true;
	input.value = draft?.text || "";
	unparkAttachments(S.activeSessionKey, draft?.files || 0);
	input.dispatchEvent(new Event("input", { bubbles: true }));
	opening = false;
}

if (familyMode()) {
	document.addEventListener("input", (e) => {
		if (e.target === S.chatInput) saveDraft();
	});
	onFilesChanged(saveDraft);
	// Another tab on this chat may have written over it.
	window.addEventListener("pagehide", saveDraft);
}

function signIn(): void {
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
	clearTimeout(quiet);
	const node = banner("signed-out", t("chat:family.session.signedOut"));
	const button = document.createElement("button");
	button.type = "button";
	button.className = "family-session-signin";
	button.textContent = t("chat:family.session.signIn");
	button.addEventListener("click", signIn);
	node.appendChild(button);
	window.dispatchEvent(new CustomEvent(SIGNED_OUT_EVENT));
}

export function showReconnecting(): void {
	if (signedOut || quiet !== undefined || document.getElementById(ID)) return;
	quiet = setTimeout(() => banner("restarting", t("chat:family.session.reconnecting")), QUIET_MS);
}

export function showRestarting(): void {
	if (signedOut) return;
	clearTimeout(quiet);
	banner("restarting", t("chat:family.session.restarting", { name: get("identity")?.name || "Vesta" }));
}

/** On each connection. */
export function sessionResumed(): void {
	clearTimeout(quiet);
	quiet = undefined;
	if (!signedOut) document.getElementById(ID)?.remove();
	window.dispatchEvent(new CustomEvent(CONNECTED_EVENT));
}
