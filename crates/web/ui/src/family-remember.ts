// ── Vesta: the offer to remember a fact ──────────────────────

import { completeFamilyMemoryLine, renderFamilyMemoryLine } from "./family";
import { familyMode } from "./gon";
import { sendRpc } from "./helpers";
import { t } from "./i18n";
import { showToast } from "./ui";

/** Button under a reply. The server saves the fact it kept, and only when it is tapped. */
export function familyRememberOffer(fact: string | undefined, sessionKey: string, runId?: string): HTMLElement | null {
	if (!(fact && runId && familyMode())) return null;
	const wrap = document.createElement("div");
	wrap.className = "family-offer";
	const button = document.createElement("button");
	button.type = "button";
	button.className = "family-chip";
	button.setAttribute("dir", "auto");
	button.textContent = t("chat:familyMemory.offer", { fact });
	button.addEventListener("click", async () => {
		button.disabled = true;
		const res = await sendRpc<{ content?: string; alreadySaved?: boolean }>("family.remember", { sessionKey, runId });
		if (!(res?.ok && res.payload)) {
			button.disabled = false;
			showToast(t("chat:familyMemory.failed"), "error");
			return;
		}
		const line = renderFamilyMemoryLine(`remember-${runId}`, { content: res.payload.content ?? fact });
		completeFamilyMemoryLine(line, true, true);
		wrap.replaceWith(line);
	});
	wrap.appendChild(button);
	return wrap;
}
