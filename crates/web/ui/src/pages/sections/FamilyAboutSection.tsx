// ── Family mode about section ─────────────────────────────────

import type { VNode } from "preact";
import { useEffect, useState } from "preact/hooks";
import * as gon from "../../gon";
import { sendRpc } from "../../helpers";
import { t } from "../../i18n";
import * as S from "../../state";

type HelperState = "awake" | "asleep" | "unknown";

function capitalize(text: string): string {
	return text.charAt(0).toUpperCase() + text.slice(1);
}

/** Asked once per visit; retries only while the socket is still connecting. */
function useHelperState(wanted: boolean): HelperState | "checking" {
	const [state, setState] = useState<HelperState | "checking">("checking");
	useEffect(() => {
		if (!wanted) return;
		let mounted = true;
		function load(): void {
			sendRpc<{ state: HelperState }>("family.helper.status", {}).then((res) => {
				if (!mounted) return;
				if (res?.ok) setState(res.payload?.state ?? "unknown");
				else if (S.connected) setState("unknown");
				else setTimeout(load, 500);
			});
		}
		load();
		return () => {
			mounted = false;
		};
	}, [wanted]);
	return state;
}

function helperStateText(state: HelperState | "checking"): string {
	switch (state) {
		case "awake":
			return t("settings:familyAbout.awake");
		case "asleep":
			return t("settings:familyAbout.asleep");
		case "checking":
			return t("settings:familyAbout.checking");
		default:
			return t("settings:familyAbout.configured");
	}
}

export function FamilyAboutSection(): VNode {
	const botName = gon.get("identity")?.name || "Vesta";
	const family = gon.get("family");
	const providers = family?.providers || [];
	const primary = providers[0];
	const helper = providers[1];
	const helperState = useHelperState(Boolean(helper));
	const model = primary?.model || family?.default_model || "";
	const modelText =
		primary && model
			? t("settings:familyAbout.modelOn", { model, label: primary.label })
			: primary?.label || model || t("settings:familyAbout.unknown");
	const moltisVersion = gon.get("version");
	const vestaVersion = family?.vesta_version;

	return (
		<div className="family-settings flex-1 flex flex-col min-w-0 p-4 gap-4 overflow-y-auto">
			<h2 className="family-settings-title">{t("settings:familyAbout.heading", { name: botName })}</h2>
			<p className="family-settings-intro">{t("settings:familyAbout.intro", { name: botName })}</p>
			<div className="family-settings-card">
				<div className="family-settings-row" data-about="model">
					<div className="family-settings-label family-settings-text">{t("settings:familyAbout.model")}</div>
					<span className="family-settings-value">{modelText}</span>
				</div>
				{helper ? (
					<div className="family-settings-row" data-about="helper">
						<div className="family-settings-text">
							<div className="family-settings-label">{capitalize(helper.label)}</div>
							<div className="family-settings-caption">{t("settings:familyAbout.helperHint")}</div>
						</div>
						<span
							className={`family-settings-value ${helperState === "awake" ? "" : "is-muted"}`}
							data-state={helperState}
							aria-live="polite"
						>
							{helperStateText(helperState)}
						</span>
					</div>
				) : null}
				<div className="family-settings-row" data-about="version">
					<div className="family-settings-label family-settings-text">{t("settings:familyAbout.version")}</div>
					<span className="family-settings-value is-muted">
						{vestaVersion ? `Vesta ${vestaVersion} · Moltis ${moltisVersion}` : `Moltis ${moltisVersion}`}
					</span>
				</div>
				<div className="family-settings-row" data-about="credits">
					<div className="family-settings-text">
						<div className="family-settings-label">{t("settings:familyAbout.credits")}</div>
						<div className="family-settings-caption">
							{t("settings:familyAbout.weatherCredit")}{" "}
							<a href="https://open-meteo.com/" target="_blank" rel="noopener noreferrer">
								Open-Meteo.com
							</a>{" "}
							(CC BY 4.0)
						</div>
						<div className="family-settings-caption">
							{t("settings:familyAbout.townsCredit")}{" "}
							<a href="https://www.geonames.org/" target="_blank" rel="noopener noreferrer">
								GeoNames
							</a>{" "}
							(CC BY 4.0)
						</div>
					</div>
				</div>
			</div>
		</div>
	);
}
