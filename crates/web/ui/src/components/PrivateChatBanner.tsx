import type { VNode } from "preact";
import { get } from "../gon";
import { t } from "../i18n";
import { sessionStore } from "../stores/session-store";

/** Says that the open chat is kept in memory only. */
export function PrivateChatBanner(): VNode | null {
	const session = sessionStore.activeSession.value;
	// Plain fields change with dataVersion.
	void session?.dataVersion.value;
	if (!session?.private) return null;
	return (
		<div
			role="status"
			data-testid="private-chat-banner"
			className="flex items-start gap-2 px-4 py-2 text-xs leading-relaxed border-b border-[var(--border)] bg-[var(--surface)] text-[var(--text)]"
		>
			<span className="icon icon-sm icon-lock shrink-0 mt-0.5 text-[var(--muted)]" aria-hidden="true" />
			<span>{t("chat:privateChat.banner", { name: get("identity")?.name || "Vesta" })}</span>
		</div>
	);
}
