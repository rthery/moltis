// ── Vesta: the model reads the prompt while the user gets ready to ask (PEN-290) ──

import { effect } from "@preact/signals";
import { sendRpc } from "./helpers";
import { connected } from "./signals";
import { modelStore } from "./stores/model-store";
import { sessionStore } from "./stores/session-store";

const INTERVAL_MS = 60_000;

let last = { model: "", at: 0 };

/** Asks at most once a minute for a given model. */
export function warmPrompt(sessionKey: string): void {
	const model = modelStore.effectiveModelId.value;
	if (!(sessionKey && model)) return;
	const now = Date.now();
	if (last.model === model && now - last.at < INTERVAL_MS) return;
	last = { model, at: now };
	sendRpc("chat.warm", { sessionKey, model });
}

/** Warms on page open, on another chat and on reconnect. Returns how to stop. */
export function warmOnOpen(): () => void {
	return effect(() => {
		const sessionKey = sessionStore.activeSessionKey.value;
		if (connected.value && modelStore.selectedModel.value) warmPrompt(sessionKey);
	});
}
