// ── Vesta family UI helpers ─────────────────────────────────

import { familyMode, get } from "./gon";
import { t } from "./i18n";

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
