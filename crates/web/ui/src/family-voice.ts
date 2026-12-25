// ── Vesta voice conversation: composer button and panel (PEN-136) ──

import { onEvent } from "./events";
import { familyIconEl } from "./family-chats";
import { SIGNED_OUT_EVENT, showSignedOut } from "./family-session";
import { warmPrompt } from "./family-warm";
import { familyMode, get } from "./gon";
import { sendRpc } from "./helpers";
import { locale, t } from "./i18n";
import { sendSpokenTurn } from "./pages/chat/chat-send";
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

/** The panel that takes the composer's place, so the chat and its cards stay in view. */
class VoicePanel {
	readonly root = el("section", "family-voice");
	private readonly main = el("button", "family-voice-main");
	/** One drawing per state, picked in CSS: a state never differs by its shade alone. */
	private readonly sign = el("span", "family-voice-sign");
	private readonly status = el("span", "family-voice-status");
	/** A live region inside a button is not announced. */
	private readonly announcer = el("span", "sr-only");
	private readonly hint = el("span", "family-voice-hint");
	private readonly end = el("button", "family-voice-end");
	private readonly volumeHint = isAndroid() && !localStorage.getItem(VOLUME_HINT_SEEN);

	private snapshot: VoiceSnapshot | null = null;
	private noSound = false;

	constructor(onTap: () => void, onEnd: () => void) {
		this.root.id = "familyVoice";
		this.root.setAttribute("aria-label", t("chat:familyVoice.title"));
		this.main.type = "button";
		this.main.addEventListener("click", onTap);
		this.sign.setAttribute("aria-hidden", "true");
		this.sign.append(
			familyIconEl("mic", "family-voice-mic"),
			strokes("family-voice-dots", DOTS),
			strokes("family-voice-bars", BARS),
			familyIconEl("pointer", "family-voice-pointer"),
		);
		const words = el("span", "family-voice-words");
		this.announcer.setAttribute("role", "status");
		words.append(this.status, this.hint);
		this.main.append(this.sign, words);
		this.end.type = "button";
		this.end.appendChild(familyIconEl("x"));
		this.end.append(t("chat:familyVoice.end"));
		this.end.addEventListener("click", onEnd);
		this.root.append(this.main, this.end, this.announcer);
		this.show("starting", "", false);
	}

	update(snapshot: VoiceSnapshot): void {
		this.snapshot = snapshot;
		const { state, tapOnly, canInterrupt } = snapshot;
		const talk = state === "speaking" && !tapOnly;
		const interrupt = t(talk ? "chat:familyVoice.interruptTalk" : "chat:familyVoice.interruptTap");
		const hints: Partial<Record<VoiceSnapshot["state"], string>> = {
			listening: t("chat:familyVoice.listeningHint"),
			approval: t("chat:familyVoice.approvalHint"),
		};
		let hint = hints[state] ?? (canInterrupt ? interrupt : "");
		if (state === "speaking" && this.volumeHint) {
			localStorage.setItem(VOLUME_HINT_SEEN, "1");
			hint = `${t("chat:familyVoice.volumeHint")} ${hint}`;
		}
		this.root.toggleAttribute("data-hearing", snapshot.hearing);
		this.show(state, hint, canInterrupt);
	}

	level(rms: number): void {
		this.root.style.setProperty("--voice-level", Math.min(1, rms * 8).toFixed(2));
	}

	focus(): void {
		this.end.focus();
	}

	/** The microphone gives nothing at all. The state stays: the app reads it. */
	silent(silent: boolean): void {
		this.noSound = silent;
		if (this.snapshot) this.update(this.snapshot);
	}

	private show(state: VoiceSnapshot["state"] | "starting", hint: string, canInterrupt: boolean): void {
		const noSound = this.noSound && state === "listening";
		this.root.dataset.state = state;
		this.root.toggleAttribute("data-no-sound", noSound);
		const status = t(`chat:familyVoice.${noSound ? "noSound" : state}`);
		if (this.status.textContent !== status) {
			this.status.textContent = status;
			this.announcer.textContent = status;
		}
		this.hint.textContent = noSound ? t("chat:familyVoice.noSoundHint") : hint;
		this.main.disabled = !canInterrupt;
	}
}

class VoiceSession {
	private readonly sessionKey = S.activeSessionKey;
	private readonly panel = new VoicePanel(
		() => this.conversation.tap(),
		() => this.end(),
	);
	private readonly capture: Capture;
	private readonly player: Player;
	private readonly conversation: Conversation;
	private readonly cleanups: (() => void)[] = [];
	private offline = 0;
	/** Off once the configured voice turned out to give whole clips only. */
	private streams = true;
	private over = false;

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
			send: (text, language) => sendSpokenTurn(text, language, this.sessionKey),
			abort: (runId) => sendRpc("chat.abort", { runId, sessionKey: this.sessionKey }),
			synthesize: (text, language, signal) => this.synthesize(text, language, signal),
			wholeClip: (text, language) => wholeClip(this.sessionKey, text, language),
			approvalNotice: (language) => APPROVAL_NOTICE[spokenLanguage(language)],
			speaker: this.player,
			setDeaf: (deaf) => this.capture.setDeaf(deaf),
			setGuarded: (guarded) => {
				this.capture.endpointer.guarded = guarded;
			},
			changed: (snapshot) => this.panel.update(snapshot),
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
		if (!this.over) this.conversation.start();
	}

	end(): void {
		if (this.over) return;
		this.over = true;
		session = null;
		this.conversation.close();
		this.capture.close();
		this.player.close();
		for (const cleanup of this.cleanups) cleanup();
		this.panel.root.remove();
		document.getElementById("chatComposer")?.removeAttribute("hidden");
		button?.focus();
	}

	private mount(): void {
		clearNotice();
		this.attach();
	}

	/** Also after the page draws the chat again, which it does on every connect. */
	attach(): void {
		const composer = document.getElementById("chatComposer");
		composer?.setAttribute("hidden", "");
		composer?.insertAdjacentElement("beforebegin", this.panel.root);
		this.panel.focus();
	}

	private listen(): void {
		this.cleanups.push(
			onEvent("chat", (payload) => {
				const event = payload as ChatPayload;
				if (event.sessionKey === this.sessionKey) this.conversation.run(event as RunEvent);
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
		this.panel.level(rms);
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
	notice.setAttribute("role", "alert");
	notice.textContent = text;
	document.getElementById("chatComposer")?.insertAdjacentElement("beforebegin", notice);
	document.getElementById("chatInput")?.addEventListener("input", clearNotice, { once: true });
}

/** Browsers only offer the microphone on HTTPS or localhost. */
function supported(): boolean {
	return Boolean(navigator.mediaDevices?.getUserMedia) && typeof AudioWorkletNode !== "undefined";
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
	button.addEventListener("click", () => {
		if (session || !S.connected) return;
		session = new VoiceSession();
		void session.start();
	});
	send.insertAdjacentElement("beforebegin", button);
	session?.attach();
}

window.addEventListener(SIGNED_OUT_EVENT, () => session?.end());

export function unmountFamilyVoice(): void {
	session?.end();
	button = null;
}
