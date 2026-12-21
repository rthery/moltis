// ── Family mode about section ─────────────────────────────────

import type { VNode } from "preact";
import * as gon from "../../gon";
import { t } from "../../i18n";

function capitalize(text: string): string {
	return text.charAt(0).toUpperCase() + text.slice(1);
}

export function FamilyAboutSection(): VNode {
	const botName = gon.get("identity")?.name || "Vesta";
	const family = gon.get("family");
	const providers = family?.providers || [];
	const primary = providers[0];
	const helper = providers[1];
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
						<span className="family-settings-value">{t("settings:familyAbout.configured")}</span>
					</div>
				) : null}
				<div className="family-settings-row" data-about="version">
					<div className="family-settings-label family-settings-text">{t("settings:familyAbout.version")}</div>
					<span className="family-settings-value is-muted">
						{vestaVersion ? `Vesta ${vestaVersion} · Moltis ${moltisVersion}` : `Moltis ${moltisVersion}`}
					</span>
				</div>
			</div>
		</div>
	);
}
