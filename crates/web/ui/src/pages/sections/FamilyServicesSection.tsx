// ── Family mode connected services section ────────────────────

import type { VNode } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import * as gon from "../../gon";
import { t } from "../../i18n";
import { showToast } from "../../ui";
import { listServices, runServiceAction, type ServiceAction, type VestaService } from "../../vesta-services";

interface Busy {
	name: string;
	action: ServiceAction;
}

function glyphName(glyph: string | null): string {
	return glyph && /^[a-z0-9-]+$/.test(glyph) && document.getElementById(`fg-${glyph}`) ? glyph : "plug";
}

function caption(svc: VestaService, botName: string): string {
	if (svc.state === "off") return t("settings:familyServices.offCaption", { name: botName, label: svc.label });
	if (svc.state === "reconnect") return t("settings:familyServices.reconnectCaption", { name: botName });
	return svc.description || t("settings:familyServices.onCaption");
}

const ACTION_OF: Readonly<Record<VestaService["state"], ServiceAction>> = {
	on: "off",
	off: "on",
	reconnect: "reconnect",
};

const BUTTON_KEY: Readonly<Record<ServiceAction, string>> = {
	off: "settings:familyServices.turnOff",
	on: "settings:familyServices.turnOn",
	reconnect: "settings:familyServices.reconnect",
};

const BUSY_KEY: Readonly<Record<ServiceAction, string>> = {
	off: "settings:familyServices.turningOff",
	on: "settings:familyServices.turningOn",
	reconnect: "settings:familyServices.reconnecting",
};

export function FamilyServicesSection(): VNode {
	const [services, setServices] = useState<VestaService[] | null>(null);
	const [failed, setFailed] = useState(false);
	const [busy, setBusy] = useState<Busy | null>(null);
	const botName = gon.get("identity")?.name || "Vesta";
	const mounted = useRef(true);

	function load(): void {
		listServices()
			.then((list) => {
				if (!mounted.current) return;
				setFailed(false);
				setServices(list);
			})
			.catch(() => {
				if (!mounted.current) return;
				setFailed(true);
				setServices([]);
			});
	}

	useEffect(() => {
		mounted.current = true;
		load();
		return () => {
			mounted.current = false;
		};
	}, []);

	function act(svc: VestaService): void {
		const action = ACTION_OF[svc.state];
		setBusy({ name: svc.name, action });
		runServiceAction(svc.name, action)
			.then((result) => {
				if (!mounted.current || result.kind === "redirect") return;
				setBusy(null);
				if (result.kind === "settled") {
					setServices(result.services);
					gon.refresh().catch(() => undefined);
					return;
				}
				showToast(t("settings:familyServices.slow", { label: svc.label }), "info");
				load();
			})
			.catch(() => {
				if (!mounted.current) return;
				setBusy(null);
				showToast(t("settings:familyServices.failed", { label: svc.label }), "error");
				load();
			});
	}

	return (
		<div className="family-settings family-services-page flex-1 flex flex-col min-w-0 p-4 gap-4 overflow-y-auto">
			<h2 className="family-settings-title">{t("settings:familyServices.title")}</h2>
			<p className="family-settings-intro">{t("settings:familyServices.intro", { name: botName })}</p>
			{services === null ? (
				<div className="family-settings-intro">{t("settings:familyServices.loading")}</div>
			) : (
				<div className="family-settings-card">
					{services.map((svc) => {
						const action = ACTION_OF[svc.state];
						const mine = busy?.name === svc.name;
						return (
							<div key={svc.name} className="family-settings-row" data-service={svc.name} data-state={svc.state}>
								<svg className="family-service-glyph" aria-hidden="true">
									<use href={`#fg-${glyphName(svc.glyph)}`} />
								</svg>
								<div className="family-settings-text">
									<div className="family-settings-label">{svc.label}</div>
									<div className="family-settings-caption">{caption(svc, botName)}</div>
								</div>
								<button
									type="button"
									className={action === "off" ? "family-settings-btn is-ghost" : "family-settings-btn is-primary"}
									disabled={busy !== null}
									aria-busy={mine}
									onClick={() => act(svc)}
								>
									{t(mine ? BUSY_KEY[action] : BUTTON_KEY[action])}
								</button>
							</div>
						);
					})}
					{services.length === 0 ? (
						<div className="family-settings-row family-services-empty">
							{failed ? t("settings:familyServices.loadFailed") : t("settings:familyServices.empty")}
						</div>
					) : null}
				</div>
			)}
			<p className="family-settings-caption">{t("settings:familyServices.footer")}</p>
		</div>
	);
}
