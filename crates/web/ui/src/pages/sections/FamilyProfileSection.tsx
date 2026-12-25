// ── Family mode profile section ───────────────────────────────

import type { VNode } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import { familyChatTitle, unarchiveFamilyChat } from "../../family-chats";
import { locationOn, setLocation } from "../../family-location";
import * as gon from "../../gon";
import { sendRpc } from "../../helpers";
import { t } from "../../i18n";
import { fetchSessions, removeSessionFromClientState, switchSession } from "../../sessions";
import * as S from "../../state";
import { clearSessionHistory } from "../../stores/session-history-cache";
import { type Session, sessionStore } from "../../stores/session-store";
import { applyTheme, savedMode, saveMode } from "../../theme";
import { confirmDialog, showToast } from "../../ui";

type AnswerLanguage = "fr" | "en" | null;

const LANGUAGES: [AnswerLanguage, string][] = [
	[null, "answerSame"],
	["fr", "answerFr"],
	["en", "answerEn"],
];

type UiLanguage = "en" | "fr";

const UI_LANGUAGES: [UiLanguage, string][] = [
	["en", "langEn"],
	["fr", "langFr"],
];

const THEMES: [string, string][] = [
	["system", "themeAuto"],
	["light", "themeLight"],
	["dark", "themeDark"],
];

const LOCATION: [string, string][] = [
	["off", "locationOff"],
	["on", "locationOn"],
];

interface SegProps<V> {
	label: string;
	options: [V, string][];
	value: V | undefined;
	onPick: (value: V) => void;
}

function Seg<V extends string | null>({ label, options, value, onPick }: SegProps<V>): VNode {
	return (
		<fieldset className="family-seg" aria-label={label}>
			{options.map(([v, key]) => (
				<button key={key} type="button" aria-pressed={value === v} onClick={() => onPick(v)}>
					{t(`settings:familyProfile.${key}`)}
				</button>
			))}
		</fieldset>
	);
}

function isUserChat(s: Session): boolean {
	return !(s.key || "").startsWith("cron:");
}

export function FamilyProfileSection(): VNode {
	const botName = gon.get("identity")?.name || "Vesta";
	const userName = gon.get("identity")?.user_name?.trim() || gon.get("family")?.user || "";
	const [language, setLanguage] = useState<AnswerLanguage | undefined>(undefined);
	const [theme, setTheme] = useState(savedMode());
	const [location, setLocationShown] = useState(locationOn() ? "on" : "off");
	const [showArchived, setShowArchived] = useState(false);
	const uiLanguage = gon.get("lang");
	const mounted = useRef(true);

	const archived = sessionStore.sessions.value.filter((s) => s.archived && isUserChat(s));

	function loadLanguage(): void {
		sendRpc<{ answer_language: AnswerLanguage }>("user.preferences.get", {}).then((res) => {
			if (!mounted.current) return;
			if (res?.ok) setLanguage(res.payload?.answer_language ?? null);
			else if (!S.connected) setTimeout(loadLanguage, 500);
		});
	}

	useEffect(() => {
		mounted.current = true;
		loadLanguage();
		fetchSessions();
		return () => {
			mounted.current = false;
		};
	}, []);

	function pickLanguage(next: AnswerLanguage): void {
		const previous = language;
		setLanguage(next);
		sendRpc<{ answer_language: AnswerLanguage }>("user.preferences.update", { answer_language: next }).then((res) => {
			if (res?.ok) return;
			setLanguage(previous);
			showToast(t("settings:familyProfile.saveFailed"), "error");
		});
	}

	function pickUiLanguage(lang: UiLanguage, everywhere?: true): void {
		fetch("/auth/lang", {
			method: "POST",
			headers: { "Content-Type": "application/json" },
			body: JSON.stringify({ lang, everywhere }),
		})
			.then((res) => {
				if (res.status !== 204) throw new Error(`HTTP ${res.status}`);
				window.location.reload();
			})
			.catch(() => showToast(t("settings:familyProfile.uiLanguageFailed"), "error"));
	}

	function pickLocation(next: string): void {
		setLocationShown(next);
		setLocation(next === "on").then((done) => {
			if (done) return;
			if (mounted.current) setLocationShown("off");
			showToast(t("settings:familyProfile.locationRefused"), "error");
		});
	}

	function pickTheme(next: string): void {
		saveMode(next);
		applyTheme(next);
		setTheme(next);
	}

	function remove(session: Session): void {
		confirmDialog(t("chat:familyChats.deleteConfirm")).then((yes) => {
			if (!yes) return;
			sendRpc("sessions.delete", { key: session.key }).then((res) => {
				if (res?.ok) removeSessionFromClientState(session.key, { nextKey: "main" });
				else showToast(t("settings:familyProfile.deleteFailed"), "error");
				fetchSessions();
			});
		});
	}

	function deleteAll(): void {
		confirmDialog(t("settings:familyProfile.deleteAllConfirm")).then((yes) => {
			if (!yes) return;
			sendRpc("sessions.clear_all", {}).then((res) => {
				if (!res?.ok) {
					showToast(t("settings:familyProfile.deleteAllFailed"), "error");
					return;
				}
				clearSessionHistory();
				const active = sessionStore.activeSessionKey.value;
				if (active && active !== "main") switchSession("main");
				fetchSessions();
			});
		});
	}

	const archivedCaption =
		archived.length === 0
			? t("settings:familyProfile.noArchived")
			: archived.length === 1
				? t("settings:familyProfile.archivedOne")
				: t("settings:familyProfile.archivedCount", { count: archived.length });

	return (
		<div className="family-settings flex-1 flex flex-col min-w-0 p-4 gap-4 overflow-y-auto">
			<h2 className="family-settings-title">{t("settings:familyProfile.title")}</h2>
			<div className="family-settings-card">
				<div className="family-settings-row">
					<div className="family-settings-text">
						<div className="family-settings-label">{t("settings:familyProfile.name")}</div>
						<div className="family-settings-caption">{t("settings:familyProfile.nameHint", { name: botName })}</div>
					</div>
					<span className="family-settings-value" data-profile-name>
						{userName}
					</span>
				</div>
				{uiLanguage ? (
					<>
						<div className="family-settings-row family-settings-row-control" data-profile-ui-language>
							<div className="family-settings-text">
								<div className="family-settings-label">{t("settings:familyProfile.uiLanguage")}</div>
								<div className="family-settings-caption">{t("settings:familyProfile.uiLanguageHint")}</div>
							</div>
							<Seg
								label={t("settings:familyProfile.uiLanguage")}
								options={UI_LANGUAGES}
								value={uiLanguage}
								onPick={pickUiLanguage}
							/>
						</div>
						<div className="family-settings-row family-settings-row-control">
							<div className="family-settings-text">
								<div className="family-settings-caption">{t("settings:familyProfile.uiEverywhereHint")}</div>
							</div>
							<button type="button" className="family-settings-btn" onClick={() => pickUiLanguage(uiLanguage, true)}>
								{t("settings:familyProfile.uiEverywhere")}
							</button>
						</div>
					</>
				) : null}
				<div className="family-settings-row family-settings-row-control">
					<div className="family-settings-text">
						<div className="family-settings-label">{t("settings:familyProfile.answerIn")}</div>
						<div className="family-settings-caption">{t("settings:familyProfile.answerHint", { name: botName })}</div>
					</div>
					<Seg
						label={t("settings:familyProfile.answerIn")}
						options={LANGUAGES}
						value={language}
						onPick={pickLanguage}
					/>
				</div>
				<div className="family-settings-row family-settings-row-control">
					<div className="family-settings-text">
						<div className="family-settings-label">{t("settings:familyProfile.theme")}</div>
						<div className="family-settings-caption">{t("settings:familyProfile.themeHint")}</div>
					</div>
					<Seg label={t("settings:familyProfile.theme")} options={THEMES} value={theme} onPick={pickTheme} />
				</div>
				<div className="family-settings-row family-settings-row-control" data-profile-location>
					<div className="family-settings-text">
						<div className="family-settings-label">{t("settings:familyProfile.location")}</div>
						<div className="family-settings-caption">{t("settings:familyProfile.locationHint", { name: botName })}</div>
					</div>
					<Seg label={t("settings:familyProfile.location")} options={LOCATION} value={location} onPick={pickLocation} />
				</div>
			</div>

			<h3 className="family-settings-subtitle">{t("settings:familyProfile.chatsTitle")}</h3>
			<div className="family-settings-card">
				<div className="family-settings-row">
					<div className="family-settings-text">
						<div className="family-settings-label">{t("settings:familyProfile.archived")}</div>
						<div className="family-settings-caption">{archivedCaption}</div>
					</div>
					{archived.length > 0 ? (
						<button
							type="button"
							className="family-settings-btn"
							aria-expanded={showArchived}
							onClick={() => setShowArchived(!showArchived)}
						>
							{showArchived ? t("settings:familyProfile.hide") : t("settings:familyProfile.show")}
						</button>
					) : null}
				</div>
				{showArchived
					? archived.map((s) => (
							<div key={s.key} className="family-settings-row family-archived-row" data-session-key={s.key}>
								<div className="family-settings-text family-settings-chat">{familyChatTitle(s)}</div>
								<button type="button" className="family-settings-btn" onClick={() => unarchiveFamilyChat(s)}>
									{t("settings:familyProfile.unarchive")}
								</button>
								<button type="button" className="family-settings-btn is-ghost" onClick={() => remove(s)}>
									{t("settings:familyProfile.delete")}
								</button>
							</div>
						))
					: null}
				<div className="family-settings-row">
					<div className="family-settings-text">
						<div className="family-settings-label">{t("settings:familyProfile.deleteAll")}</div>
						<div className="family-settings-caption">{t("settings:familyProfile.deleteAllHint")}</div>
					</div>
					<button type="button" className="family-settings-btn is-ghost" onClick={deleteAll}>
						{t("settings:familyProfile.deleteAllButton")}
					</button>
				</div>
			</div>
		</div>
	);
}
