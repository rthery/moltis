// ── Vesta: which machine answers this chat (PEN-588) ──

import { effect } from "@preact/signals";
import { type FamilyIconName, familyIconEl } from "./family-chats";
import { familyMode, get } from "./gon";
import { sendRpc } from "./helpers";
import { t } from "./i18n";
import { setSessionModel } from "./models";
import { connected } from "./signals";
import * as S from "./state";
import { modelStore } from "./stores/model-store";
import { sessionStore } from "./stores/session-store";
import type { ModelInfo } from "./types";
import type { FamilyProvider } from "./types/gon";

type HelperState = "awake" | "asleep" | "unknown";

let unmount: (() => void) | null = null;

function modelOf(provider: FamilyProvider): ModelInfo | undefined {
	return modelStore.models.value.find((m) => m.provider === provider.name);
}

function title(provider: FamilyProvider): string {
	return provider.label.charAt(0).toUpperCase() + provider.label.slice(1);
}

function iconOf(index: number): FamilyIconName {
	return index === 0 ? "house" : "laptop";
}

/** A model that can think does so until told not to. */
function choose(model: ModelInfo): void {
	const sessionKey = sessionStore.activeSessionKey.value;
	if (!sessionKey || modelStore.selectedModelId.value === model.id) return;
	modelStore.select(model.id);
	S.setSelectedModelId(model.id);
	setThinking(model.supportsReasoning);
}

function setThinking(on: boolean): void {
	modelStore.setReasoningEffort(on ? "high" : "");
	setSessionModel(sessionStore.activeSessionKey.value, modelStore.effectiveModelId.value);
}

/** Adds the picker to the composer when a second machine is configured. No-op outside family mode. */
export function mountFamilyProvider(): void {
	unmountFamilyProvider();
	const actions = document.querySelector<HTMLElement>("#chatComposer .chat-composer-actions");
	const providers = (get("family")?.providers || []).slice(0, 2);
	if (!(familyMode() && actions && providers.length === 2)) return;

	const root = document.createElement("div");
	root.id = "familyProvider";
	root.className = "family-provider";
	const button = document.createElement("button");
	button.type = "button";
	button.className = "family-provider-btn";
	button.setAttribute("aria-haspopup", "menu");
	button.setAttribute("aria-expanded", "false");
	const menu = document.createElement("div");
	menu.className = "family-popover family-menu family-provider-menu";
	menu.setAttribute("role", "menu");
	menu.setAttribute("aria-label", t("chat:familyProvider.menu"));
	menu.hidden = true;
	root.append(button, menu);
	actions.prepend(root);

	let helper: HelperState | "checking" = "checking";
	let mounted = true;

	const items = providers.map((provider, index) => {
		const item = document.createElement("button");
		item.type = "button";
		item.setAttribute("role", "menuitemradio");
		item.dataset.provider = provider.name;
		const text = document.createElement("span");
		text.className = "family-provider-text";
		const name = document.createElement("span");
		name.textContent = title(provider);
		const detail = document.createElement("span");
		detail.className = "family-menu-detail";
		text.append(name, detail);
		item.append(familyIconEl(iconOf(index), "family-icon family-icon-sm"), text);
		item.addEventListener("click", () => {
			const model = modelOf(provider);
			if (!model || item.getAttribute("aria-disabled") === "true") return;
			choose(model);
			close(true);
		});
		menu.appendChild(item);
		return { provider, item, detail };
	});

	const think = document.createElement("button");
	think.type = "button";
	think.setAttribute("role", "menuitemcheckbox");
	think.className = "family-provider-think";
	const thinkText = document.createElement("span");
	thinkText.className = "family-provider-text";
	const thinkName = document.createElement("span");
	thinkName.textContent = t("chat:familyProvider.think");
	const thinkDetail = document.createElement("span");
	thinkDetail.className = "family-menu-detail";
	thinkDetail.textContent = t("chat:familyProvider.thinkHint");
	thinkText.append(thinkName, thinkDetail);
	const knob = document.createElement("span");
	knob.className = "family-provider-switch";
	think.append(thinkText, knob);
	think.addEventListener("click", () => setThinking(!modelStore.reasoningEffort.value));
	menu.appendChild(think);

	function current(): number {
		const name = modelStore.selectedModel.value?.provider;
		return Math.max(
			0,
			providers.findIndex((p) => p.name === name),
		);
	}

	function detailText(index: number): string {
		if (index === 0) return t("chat:familyProvider.home");
		if (helper === "checking") return t("settings:familyAbout.checking");
		if (helper === "asleep") return t("chat:familyProvider.asleep");
		return t("chat:familyProvider.helper");
	}

	function render(): void {
		const index = current();
		const asleep = index === 1 && helper === "asleep";
		const name = title(providers[index]);
		const label = document.createElement("span");
		label.className = "family-provider-label";
		label.textContent = asleep ? `${name} · ${t("chat:familyProvider.asleep")}` : name;
		button.replaceChildren(
			familyIconEl(iconOf(index), "family-icon family-icon-sm"),
			label,
			familyIconEl("chevronDown", "family-icon family-icon-sm family-provider-chevron"),
		);
		button.classList.toggle("is-asleep", asleep);
		const spoken = t(asleep ? "chat:familyProvider.currentAsleep" : "chat:familyProvider.current", { name });
		button.title = spoken;
		button.setAttribute("aria-label", spoken);
		think.hidden = !modelStore.supportsReasoning.value;
		think.setAttribute("aria-checked", String(Boolean(modelStore.reasoningEffort.value)));
		items.forEach(({ provider, item, detail }, i) => {
			const off = !modelOf(provider) || (i === 1 && helper === "asleep");
			item.setAttribute("aria-checked", String(i === index));
			item.setAttribute("aria-disabled", String(off));
			detail.textContent = detailText(i);
		});
	}

	function check(): void {
		sendRpc<{ state: HelperState }>("family.helper.status", {}).then((res) => {
			if (!mounted) return;
			helper = res?.ok ? (res.payload?.state ?? "unknown") : "unknown";
			render();
		});
	}

	function close(focus: boolean): void {
		if (menu.hidden) return;
		menu.hidden = true;
		button.setAttribute("aria-expanded", "false");
		if (focus) button.focus();
	}

	function onDocumentClick(e: MouseEvent): void {
		if (!root.contains(e.target as Node)) close(false);
	}

	button.addEventListener("click", () => {
		if (!menu.hidden) return close(true);
		menu.hidden = false;
		button.setAttribute("aria-expanded", "true");
		items[current()].item.focus();
		check();
	});
	root.addEventListener("keydown", (e) => {
		if (menu.hidden) return;
		if (e.key === "Escape") {
			e.preventDefault();
			e.stopPropagation();
			close(true);
		} else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
			e.preventDefault();
			const all = [...items.map(({ item }) => item), ...(think.hidden ? [] : [think])];
			const step = e.key === "ArrowDown" ? 1 : all.length - 1;
			all[(all.indexOf(document.activeElement as HTMLButtonElement) + step) % all.length].focus();
		}
	});
	document.addEventListener("click", onDocumentClick);

	// Asked when a chat on the second machine opens, and each time the menu opens.
	let asked = "";
	const stop = effect(() => {
		const sessionKey = sessionStore.activeSessionKey.value;
		render();
		if (current() === 0 || !connected.value || asked === sessionKey) return;
		asked = sessionKey;
		check();
	});

	unmount = () => {
		mounted = false;
		stop();
		document.removeEventListener("click", onDocumentClick);
		root.remove();
	};
}

export function unmountFamilyProvider(): void {
	unmount?.();
	unmount = null;
}
