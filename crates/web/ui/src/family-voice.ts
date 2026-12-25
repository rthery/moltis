// ── Vesta voice conversation: composer button and panel (PEN-136) ──

import { scrollChatToBottom, setComposerStopButton, showStatusInComposer } from "./chat-ui";
import { onEvent } from "./events";
import { type FamilyIconName, familyIconEl } from "./family-chats";
import { CONNECTED_EVENT, SIGNED_OUT_EVENT, showSignedOut } from "./family-session";
import { warmPrompt } from "./family-warm";
import { familyMode, get } from "./gon";
import { sendRpc } from "./helpers";
import { locale, t } from "./i18n";
import { sendSpokenTurn, setVoiceForTyped } from "./pages/chat/chat-send";
import { isAndroid } from "./pwa";
import * as S from "./state";
import { sessionStore } from "./stores/session-store";
import type { ApprovalPayload, ChatPayload } from "./types/ws-events";
import { Capture } from "./voice/capture";
import {
	Conversation,
	type RunEvent,
	type Transcript,
	type VoiceFailure,
	type VoiceSnapshot,
} from "./voice/conversation";
import { Player } from "./voice/player";
import { openSpeech, SpeechRefused, type SpeechStream } from "./voice/speech-stream";
import { Unsaid } from "./voice/unsaid";
import { encodeWav, SPEECH_RATE } from "./voice/wav";
import { base64ToArrayBuffer } from "./webauthn-helpers";

/** Long enough for the speech server to load its models after an idle spell. */
const SPEECH_TIMEOUT_MS = 45_000;
const SHORT_ANSWER_WORDS = 3;
const OFFLINE_LIMIT_MS = 5_000;
const BARS = 5;
const DOTS = 3;

/** Spoken in the language of the conversation, which can differ from the page's. */
const APPROVAL_NOTICE = {
	en: "I need your OK for this. Please tap the choice on the screen.",
	fr: "J'ai besoin de ton accord. Touche ton choix sur l'écran.",
} as const;

interface TranscribeResponse {
	ok?: boolean;
	transcription?: { text?: string; language?: string | null };
	transcriptionError?: string;
	error?: string;
}

/** Only one tab talks at a time. */
const tabs = typeof BroadcastChannel === "undefined" ? null : new BroadcastChannel("vesta_voice");

let session: VoiceSession | null = null;
let button: HTMLButtonElement | null = null;

function spokenLanguage(language: string | null): keyof typeof APPROVAL_NOTICE {
	return (language || locale.value).toLowerCase().startsWith("fr") ? "fr" : "en";
}

function sessionUrl(sessionKey: string, action: string): string {
	return `/api/sessions/${encodeURIComponent(sessionKey)}/${action}`;
}

async function transcribe(sessionKey: string, wav: ArrayBuffer): Promise<Transcript> {
	const res = await fetch(sessionUrl(sessionKey, "upload?discard=true"), {
		method: "POST",
		headers: { "Content-Type": "audio/wav" },
		body: wav,
		signal: AbortSignal.timeout(SPEECH_TIMEOUT_MS),
	});
	if (res.status === 401 && familyMode()) showSignedOut();
	const body = (await res.json()) as TranscribeResponse;
	if (!(res.ok && body.ok && body.transcription)) {
		throw new Error(body.transcriptionError || body.error || `HTTP ${res.status}`);
	}
	return { text: body.transcription.text || "", language: body.transcription.language };
}

/** The speech server hears the language in the words; a short answer such as "366." needs to be told. */
function speechRequest(text: string, language: string | null): { text: string; voiceId?: string } {
	const short = text.split(/\s+/).length <= SHORT_ANSWER_WORDS;
	return { text, ...(short && { voiceId: spokenLanguage(language) }) };
}

async function isRunning(sessionKey: string): Promise<boolean> {
	const res = await sendRpc<{ active?: boolean }>("chat.peek", { sessionKey });
	return !(res.ok && res.payload?.active === false);
}

async function wholeClip(sessionKey: string, text: string, language: string | null): Promise<ArrayBuffer> {
	const params = { _session_key: sessionKey, format: "wav", ...speechRequest(text, language) };
	const res = await sendRpc<{ audio?: string }>("tts.convert", params, SPEECH_TIMEOUT_MS);
	if (!(res.ok && res.payload?.audio)) throw new Error(res.error?.message || "tts.convert failed");
	return base64ToArrayBuffer(res.payload.audio);
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, className: string): HTMLElementTagNameMap[K] {
	const node = document.createElement(tag);
	node.className = className;
	return node;
}

function strokes(className: string, count: number): HTMLSpanElement {
	const group = el("span", className);
	for (let i = 0; i < count; i++) group.appendChild(document.createElement("i"));
	return group;
}

/** Android plays at call volume while the microphone is open (PEN-462): said in one conversation only. */
const VOLUME_HINT_SEEN = "vesta_voice_volume_hint";

type PanelState = VoiceSnapshot["state"] | "starting" | "muted";

interface PanelActions {
	stop(): void;
	mute(): void;
	end(): void;
}

function iconButton(className: string, icon: FamilyIconName, label: string, onClick: () => void): HTMLButtonElement {
	const node = el("button", `family-voice-control ${className}`);
	node.type = "button";
	node.appendChild(familyIconEl(icon));
	setLabel(node, label);
	node.addEventListener("click", onClick);
	return node;
}

function setLabel(node: HTMLButtonElement, label: string): void {
	node.title = label;
	node.setAttribute("aria-label", label);
}

/** The conversation inside the message box, which keeps its place, its height and its text field. */
class VoicePanel {
	private readonly root = el("section", "family-voice");
	/** One drawing per state, picked in CSS: a state never differs by its shade alone. */
	private readonly sign = el("span", "family-voice-sign");
	private readonly announcer = el("span", "sr-only");
	private readonly hint = el("p", "family-voice-hint");
	private readonly stop: HTMLButtonElement;
	private readonly mute: HTMLButtonElement;
	private readonly end: HTMLButtonElement;
	/** Shown in the chat while the user talks, until their words are written. */
	private readonly heard = el("div", "family-voice-heard");
	private readonly volumeHint = isAndroid() && !localStorage.getItem(VOLUME_HINT_SEEN);
	private composer: HTMLElement | null = null;

	private snapshot: VoiceSnapshot | null = null;
	private noSound = false;
	/** Stays under the states until the next message. */
	private note = "";
	private ready = false;

	constructor(actions: PanelActions) {
		this.root.id = "familyVoice";
		this.root.setAttribute("aria-label", t("chat:familyVoice.title"));
		this.sign.setAttribute("aria-hidden", "true");
		this.sign.append(
			el("span", "family-voice-ring"),
			strokes("family-voice-dots", DOTS),
			strokes("family-voice-bars", BARS),
			familyIconEl("vesta", "family-voice-vesta"),
			familyIconEl("pointer", "family-voice-pointer"),
		);
		this.announcer.setAttribute("role", "status");
		this.hint.setAttribute("role", "status");
		this.heard.setAttribute("aria-hidden", "true");
		this.heard.textContent = "\u2026";
		this.stop = iconButton("family-voice-stop", "stop", t("chat:familyVoice.stop"), actions.stop);
		this.mute = iconButton("family-voice-mute", "mic", t("chat:familyVoice.mute"), actions.mute);
		this.end = iconButton("family-voice-end", "x", t("chat:familyVoice.end"), actions.end);
		this.root.append(this.sign, this.stop, this.mute, this.end, this.announcer);
	}

	/** Also after the page drew the message box again. */
	attach(): void {
		const composer = document.getElementById("chatComposer");
		if (!composer) return;
		this.composer = composer;
		composer.prepend(this.root);
		composer.insertAdjacentElement("beforebegin", this.hint);
		if (this.snapshot) this.update(this.snapshot);
		else this.show("starting");
		setComposerStopButton(false);
		(S.chatInput as HTMLElement | null)?.blur();
		this.end.focus();
	}

	/** True when the focus was on one of its buttons. */
	remove(): boolean {
		const focused = this.root.contains(document.activeElement);
		this.root.remove();
		this.hint.remove();
		this.heard.remove();
		delete this.composer?.dataset.voice;
		showStatusInComposer(null);
		setComposerStopButton(sessionStore.activeSession.value?.replying.value === true);
		return focused;
	}

	/** The microphone is open. */
	opened(): void {
		this.ready = true;
	}

	update(snapshot: VoiceSnapshot): void {
		this.snapshot = snapshot;
		const { state, muted } = snapshot;
		let hint = "";
		if (state === "speaking" && this.volumeHint) {
			localStorage.setItem(VOLUME_HINT_SEEN, "1");
			hint = t("chat:familyVoice.volumeHint");
		}
		const stoppable = snapshot.canInterrupt && (state === "thinking" || state === "speaking");
		if (!stoppable && this.stop === document.activeElement) this.mute.focus();
		this.stop.hidden = !stoppable;
		if (this.mute.getAttribute("aria-pressed") !== String(muted)) {
			this.mute.setAttribute("aria-pressed", String(muted));
			this.mute.replaceChildren(familyIconEl(muted ? "micOff" : "mic"));
		}
		this.root.toggleAttribute("data-hearing", snapshot.hearing);
		this.showHeard(snapshot.hearing || state === "transcribing");
		if (state !== "listening") this.show(state, hint);
		else if (this.ready) this.show(muted ? "muted" : state, hint);
		else this.show("starting", hint);
	}

	say(note: string): void {
		this.note = note;
		if (this.snapshot) this.update(this.snapshot);
	}

	level(rms: number): void {
		this.root.style.setProperty("--voice-level", Math.min(1, rms * 8).toFixed(2));
	}

	/** The microphone gives nothing at all. The state stays: the app reads it. */
	silent(silent: boolean): void {
		this.noSound = silent;
		if (this.snapshot) this.update(this.snapshot);
	}

	/** Not on the first screen, which has no messages to follow. */
	private showHeard(on: boolean): void {
		if (on === this.heard.isConnected) return;
		if (!on) this.heard.remove();
		else if (S.chatMsgBox && !S.chatMsgBox.querySelector("#welcomeCard, .family-welcome")) {
			S.chatMsgBox.appendChild(this.heard);
			scrollChatToBottom(true);
		}
	}

	private show(state: PanelState, hint = ""): void {
		const noSound = this.noSound && state === "listening";
		this.root.dataset.state = state;
		if (this.composer) this.composer.dataset.voice = state;
		this.root.toggleAttribute("data-no-sound", noSound);
		const status = t(`chat:familyVoice.${noSound ? "noSound" : state}`);
		if (this.announcer.textContent !== status) this.announcer.textContent = status;
		showStatusInComposer(status);
		this.hint.textContent = noSound ? t("chat:familyVoice.noSoundHint") : hint || this.note;
	}
}

class VoiceSession {
	private readonly sessionKey = S.activeSessionKey;
	private readonly panel = new VoicePanel({
		stop: () => this.conversation.tap(),
		mute: () => this.mute(),
		end: () => this.end(),
	});
	private readonly unsaid = new Unsaid(() => S.chatMsgBox);
	private readonly capture: Capture;
	private readonly player: Player;
	private readonly conversation: Conversation;
	private readonly cleanups: (() => void)[] = [];
	private offline = 0;
	/** Off once the configured voice turned out to give whole clips only. */
	private streams = true;
	private over = false;
	private muted = false;
	private state: VoiceSnapshot["state"] = "listening";

	constructor() {
		this.player = new Player(() => this.conversation.silent());
		this.capture = new Capture({
			speech: (event, wav) => this.conversation.speech(event, wav),
			level: (rms, loud, ms) => this.onLevel(rms, loud, ms),
			silent: (silent) => this.panel.silent(silent),
			lost: () => this.fail("microphone", new Error("microphone track ended")),
		});
		this.conversation = new Conversation({
			transcribe: (wav) => transcribe(this.sessionKey, wav),
			send: (text, language) => {
				this.unsaid.reset();
				this.panel.say("");
				return sendSpokenTurn(text, language, this.sessionKey);
			},
			abort: (runId) => sendRpc("chat.abort", { runId, sessionKey: this.sessionKey }),
			synthesize: (text, language, signal) => this.synthesize(text, language, signal),
			wholeClip: (text, language) => wholeClip(this.sessionKey, text, language),
			approvalNotice: (language) => APPROVAL_NOTICE[spokenLanguage(language)],
			speaker: this.player,
			setDeaf: (deaf) => this.capture.setDeaf(deaf),
			setGuarded: (guarded) => {
				this.capture.endpointer.guarded = guarded;
			},
			changed: (snapshot) => this.changed(snapshot),
			left: (text) => void sendSpokenTurn(text, null, this.sessionKey).catch(() => undefined),
			saying: (text) => this.unsaid.add(text, this.player.beganAt),
			failed: (reason, error) => this.fail(reason, error),
			firstSound: (ms) => console.debug(`[voice] first sound ${Math.round(ms)} ms after the end of the turn`),
		});
	}

	async start(): Promise<void> {
		this.mount();
		this.listen();
		tabs?.postMessage("start");
		this.warm();
		try {
			await this.capture.open();
		} catch (error) {
			this.fail("microphone", error);
			return;
		}
		if (this.over) return;
		this.panel.opened();
		this.conversation.start();
	}

	end(): void {
		if (this.over) return;
		this.over = true;
		session = null;
		this.conversation.close();
		this.capture.close();
		this.player.close();
		for (const cleanup of this.cleanups) cleanup();
		this.unsaid.reset();
		setVoiceForTyped(null);
		// Someone typing keeps their place.
		if (this.panel.remove()) button?.focus();
	}

	private mount(): void {
		clearNotice();
		this.attach();
		setVoiceForTyped((text, sessionKey, hasFiles) => {
			if (sessionKey !== this.sessionKey) return false;
			if (hasFiles) {
				this.panel.say(t("chat:familyVoice.filesInWriting"));
				return false;
			}
			this.conversation.typed(text);
			return true;
		});
	}

	/** Also after the page drew the chat again. */
	attach(): void {
		this.panel.attach();
	}

	private mute(): void {
		this.muted = !this.muted;
		this.capture.setMuted(this.muted);
		this.conversation.mute(this.muted);
	}

	private changed(snapshot: VoiceSnapshot): void {
		this.state = snapshot.state;
		if (!snapshot.canInterrupt && snapshot.state !== "approval") this.unsaid.reset();
		this.panel.update(snapshot);
	}

	private listen(): void {
		this.cleanups.push(
			onEvent("chat", (payload) => {
				const event = payload as ChatPayload;
				if (event.sessionKey !== this.sessionKey) return;
				this.conversation.run(event as RunEvent);
				if (this.state === "thinking" || this.state === "speaking") this.unsaid.changed();
			}),
			onEvent("exec.approval.requested", (payload) => {
				const approval = payload as unknown as ApprovalPayload;
				if (approval.sessionKey !== this.sessionKey) return;
				this.conversation.approvalRequested(approval.requestId);
				setTimeout(() => this.watchCard(approval.requestId));
			}),
			sessionStore.activeSessionKey.subscribe((key) => {
				if (key !== this.sessionKey) this.end();
			}),
		);
		const listenTo = (target: EventTarget, type: string, handler: (e: Event) => void): void => {
			target.addEventListener(type, handler);
			this.cleanups.push(() => target.removeEventListener(type, handler));
		};
		listenTo(document, "visibilitychange", () => {
			if (document.hidden) this.end();
		});
		listenTo(window, "pagehide", () => this.end());
		listenTo(window, CONNECTED_EVENT, () => void this.conversation.resumed(() => isRunning(this.sessionKey)));
		listenTo(document, "keydown", (e) => {
			if ((e as KeyboardEvent).key === "Escape" && !e.defaultPrevented) this.end();
		});
		if (tabs) listenTo(tabs, "message", () => this.end());
	}

	/** The card marks itself answered or expired; the gateway sends no event for that. */
	private watchCard(requestId: string): void {
		const card = document.getElementById(`approval-${requestId}`);
		if (!card || this.over) return;
		const observer = new MutationObserver(() => {
			if (!/\b(?:is-resolved|is-expired|approval-resolved|approval-expired)\b/.test(card.className)) return;
			observer.disconnect();
			this.conversation.approvalResolved(requestId);
		});
		observer.observe(card, { attributes: true, attributeFilter: ["class"] });
		this.cleanups.push(() => observer.disconnect());
	}

	/** Loads the models while the user starts talking; a dead server shows up right away, a sleeping one may miss the first try. */
	private warm(): void {
		const silence = encodeWav(new Float32Array(SPEECH_RATE / 2), SPEECH_RATE);
		const load = () =>
			Promise.all([
				transcribe(this.sessionKey, silence),
				wholeClip(this.sessionKey, "OK.", "fr"),
				wholeClip(this.sessionKey, "OK.", "en"),
			]);
		warmPrompt(this.sessionKey);
		load()
			.catch(load)
			.catch((error) => this.fail("speech", error));
	}

	/** As a stream, or whole where that fails: the gateway can then try its other voices. */
	private async synthesize(
		text: string,
		language: string | null,
		signal: AbortSignal,
	): Promise<ArrayBuffer | SpeechStream> {
		if (!this.streams) return wholeClip(this.sessionKey, text, language);
		try {
			const url = sessionUrl(this.sessionKey, "speech");
			return await openSpeech(url, speechRequest(text, language), signal, SPEECH_TIMEOUT_MS);
		} catch (error) {
			if (signal.aborted) throw error;
			if (error instanceof SpeechRefused) this.refused(error.status);
			return wholeClip(this.sessionKey, text, language);
		}
	}

	private refused(status: number): void {
		if (status === 401 && familyMode()) showSignedOut();
		if (status === 501) this.streams = false;
	}

	private onLevel(rms: number, loud: boolean, ms: number): void {
		this.panel.level(this.state === "speaking" ? this.player.level : rms);
		this.unsaid.tick(this.player.now);
		this.conversation.level(loud, ms);
		this.offline = S.connected ? 0 : this.offline + ms;
		if (this.offline > OFFLINE_LIMIT_MS) this.fail("connection", new Error("gateway disconnected"));
	}

	private fail(reason: VoiceFailure, error: unknown): void {
		if (this.over) return;
		console.warn("[voice] conversation ended:", reason, error);
		this.end();
		showNotice(failureText(reason, error));
	}
}

function failureText(reason: VoiceFailure, error: unknown): string {
	const name = error instanceof DOMException ? error.name : "";
	if (reason === "connection") return t("chat:familyVoice.errorConnection");
	if (reason === "speech") return t("chat:familyVoice.errorSpeech");
	return t(name === "NotAllowedError" ? "chat:familyVoice.errorDenied" : "chat:familyVoice.errorMicrophone");
}

function clearNotice(): void {
	document.getElementById("familyVoiceNotice")?.remove();
}

function showNotice(text: string): void {
	clearNotice();
	const notice = el("p", "family-voice-notice");
	notice.id = "familyVoiceNotice";
	const words = el("span", "");
	words.setAttribute("role", "alert");
	words.textContent = text;
	const retry = el("button", "family-voice-retry");
	retry.type = "button";
	retry.textContent = t("chat:familyVoice.retry");
	retry.disabled = !S.connected;
	retry.addEventListener("click", startVoice);
	window.addEventListener(
		CONNECTED_EVENT,
		() => {
			retry.disabled = false;
		},
		{ once: true },
	);
	notice.append(words, retry);
	document.getElementById("chatComposer")?.insertAdjacentElement("beforebegin", notice);
	document.getElementById("chatInput")?.addEventListener("input", clearNotice, { once: true });
}

/** Browsers only offer the microphone on HTTPS or localhost. */
function supported(): boolean {
	return Boolean(navigator.mediaDevices?.getUserMedia) && typeof AudioWorkletNode !== "undefined";
}

function startVoice(): void {
	if (session || !S.connected) return;
	session = new VoiceSession();
	void session.start();
}

/** Adds the voice button to the composer when `[voice]` is configured. No-op outside family mode. */
export function mountFamilyVoice(): void {
	const send = document.getElementById("sendBtn");
	if (!(familyMode() && get("family")?.voice && send && supported()) || document.getElementById("familyVoiceBtn"))
		return;
	button = el("button", "chat-composer-icon-btn family-voice-btn");
	button.type = "button";
	button.id = "familyVoiceBtn";
	button.title = t("chat:familyVoice.start");
	button.setAttribute("aria-label", t("chat:familyVoice.start"));
	button.appendChild(familyIconEl("audioLines"));
	button.addEventListener("click", startVoice);
	send.insertAdjacentElement("beforebegin", button);
	session?.attach();
}

window.addEventListener(SIGNED_OUT_EVENT, () => session?.end());

export function unmountFamilyVoice(): void {
	session?.end();
	button = null;
}
