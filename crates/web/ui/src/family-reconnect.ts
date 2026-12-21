// ── Vesta family UI: Reconnect card for a service that lost its access ──

import { get } from "./gon";
import { t } from "./i18n";
import { runServiceAction } from "./vesta-services";

const SVG_NS = "http://www.w3.org/2000/svg";

function el<K extends keyof HTMLElementTagNameMap>(tag: K, className: string, text?: string): HTMLElementTagNameMap[K] {
	const node = document.createElement(tag);
	node.className = className;
	if (text !== undefined) node.textContent = text;
	return node;
}

function plugIcon(): SVGSVGElement {
	const svg = document.createElementNS(SVG_NS, "svg");
	svg.setAttribute("class", "family-reconnect-icon");
	svg.setAttribute("aria-hidden", "true");
	const use = document.createElementNS(SVG_NS, "use");
	use.setAttribute("href", "#fg-plug");
	svg.appendChild(use);
	return svg;
}

/** Card asking to reconnect `server`; `onReconnected` runs once it is back. */
export function renderFamilyReconnectCard(server: string, label: string, onReconnected: () => void): HTMLElement {
	const botName = get("identity")?.name || "Vesta";
	const card = el("div", "family-reconnect");
	card.dataset.service = server;
	card.setAttribute("role", "group");
	const head = el("div", "family-reconnect-head");
	head.appendChild(plugIcon());
	const title = el("h4", "family-reconnect-title", t("chat:family.reconnect.title", { label }));
	title.id = `family-reconnect-${server}-${Date.now()}`;
	card.setAttribute("aria-labelledby", title.id);
	head.appendChild(title);
	card.appendChild(head);
	const body = el("p", "family-reconnect-body", t("chat:family.reconnect.body", { name: botName, label }));
	card.appendChild(body);
	const button = el("button", "family-reconnect-btn", t("chat:family.reconnect.button", { label }));
	button.type = "button";
	button.onclick = () => {
		button.disabled = true;
		button.textContent = t("chat:family.reconnect.busy");
		card.dataset.state = "busy";
		runServiceAction(server, "reconnect")
			.then((result) => {
				if (result.kind === "redirect") return;
				if (result.kind === "timeout") throw new Error("reconnect timed out");
				card.dataset.state = "done";
				body.textContent = t("chat:family.reconnect.done", { label });
				button.remove();
				onReconnected();
			})
			.catch(() => {
				card.dataset.state = "failed";
				body.textContent = t("chat:family.reconnect.failed", { label });
				button.disabled = false;
				button.textContent = t("chat:family.reconnect.button", { label });
			});
	};
	card.appendChild(button);
	return card;
}
