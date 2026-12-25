// ── Voice conversation state machine ─────────────────────────
// Listen, transcribe, send, speak the streamed answer, listen again. No DOM and no
// network here: `Ports` carries every side effect, so tests can drive it.

import type { SpeechEvent } from "./endpointer";
import type { SpeechStream } from "./speech-stream";
import { isEcho, SentenceStream } from "./speech-text";

export type VoiceState = "listening" | "transcribing" | "thinking" | "speaking" | "approval";
export type VoiceFailure = "speech" | "microphone" | "connection";

export interface Transcript {
	text: string;
	language?: string | null;
}

export interface VoiceSnapshot {
	state: VoiceState;
	/** The user is talking right now. */
	hearing: boolean;
	/** Vesta heard itself: only a tap interrupts from here on. */
	tapOnly: boolean;
	canInterrupt: boolean;
	/** The user turned the microphone off. */
	muted: boolean;
}

export interface RunEvent {
	state?: string;
	runId?: string;
	text?: string;
}

export interface Speaker {
	readonly playing: boolean;
	/** Resolves once all of it is queued; `began` runs as its first sound is. */
	play(audio: ArrayBuffer | SpeechStream, began: () => void): Promise<void>;
	pause(): void;
	resume(): void;
	stop(): void;
}

export interface Ports {
	transcribe(wav: ArrayBuffer): Promise<Transcript>;
	/** Sends the turn as a chat message; resolves to its run id. */
	send(text: string, language: string | null): Promise<string | undefined>;
	abort(runId: string): Promise<unknown>;
	synthesize(text: string, language: string | null, signal: AbortSignal): Promise<ArrayBuffer | SpeechStream>;
	/** The same as one clip, for a stream that broke before it was heard. */
	wholeClip(text: string, language: string | null): Promise<ArrayBuffer>;
	/** What to say when a tool waits for a tap. */
	approvalNotice(language: string | null): string;
	speaker: Speaker;
	setDeaf(deaf: boolean): void;
	setGuarded(guarded: boolean): void;
	changed(snapshot: VoiceSnapshot): void;
	failed(reason: VoiceFailure, error: unknown): void;
	/** A typed message was accepted, and the conversation ended before its turn. */
	left?(text: string): void;
	/** A sentence is queued, right after the ones before it. */
	saying?(text: string): void;
	/** Milliseconds from the end of a turn being detected to the first sound. */
	firstSound?(ms: number): void;
}

/** A turn's answer: text still to say, and what was said. */
interface Turn {
	runId?: string;
	readonly stream: SentenceStream;
	readonly queue: string[];
	readonly endedAt: number;
	/** Stops the speech still being made for it. */
	readonly speech: AbortController;
	spoken: string;
	received: boolean;
	pumping: boolean;
	sounded: boolean;
	done: boolean;
}

/** Playback paused because someone may be talking over it. */
interface Hold {
	/** It started over Vesta's voice, so it may be her echo. */
	overSound: boolean;
	elapsed: number;
	loud: number;
}

/** Sound this long after the pause can still be the room's echo. */
const ECHO_TAIL_MS = 200;
const CONTINUED_MS = 120;
/** Wordless interruptions before giving up on interrupting by voice. */
const MAX_FALSE_ALARMS = 2;

export class Conversation {
	private closed = false;
	private turn: Turn | null = null;
	private readonly dead = new Set<string>();
	private readonly approvals = new Set<string>();
	private hold: Hold | null = null;
	private ahead: Promise<Transcript> | null = null;
	private work: Promise<void> = Promise.resolve();
	private transcribing = 0;
	private falseAlarms = 0;
	private hearing = false;
	private tapOnly = false;
	private tail = false;
	private muted = false;
	private readonly typedTexts: string[] = [];
	/** The sound under way began before a typed message, which replaces it. */
	private skipping = false;
	private language: string | null = null;

	constructor(private readonly ports: Ports) {}

	start(): void {
		this.refresh();
	}

	close(): void {
		if (this.closed) return;
		this.closed = true;
		this.turn?.speech.abort();
		this.turn = null;
		this.ports.speaker.stop();
		for (const text of this.typedTexts.splice(0)) this.ports.left?.(text);
	}

	/** After a cut: a turn whose run is over gets nothing more. */
	async resumed(isRunning: () => Promise<boolean>): Promise<void> {
		const turn = this.turn;
		if (!turn?.runId || turn.done || (await isRunning()) || this.closed || turn !== this.turn) return;
		this.approvals.clear();
		turn.done = true;
		this.settle();
	}

	/** Stops the sound and the answer. */
	tap(): void {
		if (this.closed || !this.canInterrupt()) return;
		this.hold = null;
		void this.dropTurn();
		this.refresh();
	}

	/** Vesta goes on speaking; only the microphone stops counting. */
	mute(muted: boolean): void {
		this.muted = muted;
		this.refresh();
	}

	/** A message written during the conversation: it takes the place of what was going on, and is answered aloud. */
	typed(text: string): void {
		if (this.closed) return;
		this.typedTexts.push(text);
		this.skipping = this.hearing;
		this.hearing = false;
		this.ahead = null;
		this.work = this.work.then(async () => {
			this.hold = null;
			await this.dropTurn();
			if (!this.closed) await this.ask(this.typedTexts.shift() ?? text, performance.now(), null);
		});
		this.refresh();
	}

	speech(event: SpeechEvent, wav: ArrayBuffer | null): void {
		if (this.closed) return;
		if (this.skipping && event !== "start") {
			if (event === "cancel" || event === "end") this.skipping = false;
			return;
		}
		switch (event) {
			case "start":
				this.skipping = false;
				this.hearing = true;
				this.ahead = null;
				if (this.ports.speaker.playing) {
					this.hold = { overSound: true, elapsed: 0, loud: 0 };
					this.ports.speaker.pause();
				}
				break;
			case "pause":
				if (wav) this.ahead = this.transcribe(wav);
				return;
			case "resume":
				this.ahead = null;
				return;
			case "cancel":
				this.hearing = false;
				if (this.hold) this.falseAlarm();
				break;
			case "end": {
				this.hearing = false;
				const transcript = this.ahead ?? (wav ? this.transcribe(wav) : null);
				this.ahead = null;
				if (!transcript) break;
				const endedAt = performance.now();
				// Kept with the sound: the hold may be gone once its words are known.
				const over = this.hold?.overSound && this.turn ? { hold: this.hold, spoken: this.turn.spoken } : null;
				this.transcribing++;
				this.work = this.work.then(() => this.heard(transcript, endedAt, over));
				break;
			}
		}
		this.refresh();
	}

	level(loud: boolean, ms: number): void {
		if (!this.hold) return;
		this.hold.elapsed += ms;
		if (loud && this.hold.elapsed > ECHO_TAIL_MS) this.hold.loud += ms;
	}

	run(event: RunEvent): void {
		const turn = this.turn;
		if (this.closed || !turn || (event.runId && !this.ownsRun(turn, event.runId))) return;
		switch (event.state) {
			case "delta":
				this.approvals.clear();
				if (event.text) {
					turn.received = true;
					this.say(turn, turn.stream.push(event.text));
				}
				break;
			case "tool_call_start":
				this.say(turn, turn.stream.flush());
				break;
			case "tool_call_end":
				this.approvals.clear();
				break;
			case "final":
				this.approvals.clear();
				if (!turn.received && event.text) this.say(turn, turn.stream.push(event.text));
				this.say(turn, turn.stream.flush());
				turn.done = true;
				break;
			case "error":
				this.approvals.clear();
				turn.done = true;
				break;
			case "aborted":
				turn.done = true;
				this.approvals.clear();
				void this.dropTurn();
				break;
			default:
				return;
		}
		this.settle();
	}

	approvalRequested(id: string): void {
		if (this.closed || !this.turn || this.approvals.has(id)) return;
		this.approvals.add(id);
		this.say(this.turn, [...this.turn.stream.flush(), this.ports.approvalNotice(this.language)]);
		this.refresh();
	}

	approvalResolved(id: string): void {
		if (this.approvals.delete(id)) this.refresh();
	}

	/** The last queued clip finished. */
	silent(): void {
		if (this.closed) return;
		if (this.tapOnly) {
			this.tail = true;
			setTimeout(() => {
				this.tail = false;
				this.refresh();
			}, ECHO_TAIL_MS);
		}
		this.settle();
	}

	private transcribe(wav: ArrayBuffer): Promise<Transcript> {
		const result = this.ports.transcribe(wav);
		// Handled where it is awaited; a transcript made ahead may be dropped instead.
		result.catch(() => undefined);
		return result;
	}

	private async heard(
		pending: Promise<Transcript>,
		endedAt: number,
		over: { hold: Hold; spoken: string } | null,
	): Promise<void> {
		try {
			const transcript = await pending;
			this.transcribing--;
			if (this.closed) return;
			const text = transcript.text.trim();
			if (!text && this.hold && this.turn) return this.falseAlarm();
			if (text && over && isEcho(text, over.spoken, over.hold.loud >= CONTINUED_MS)) {
				this.tapOnly = true;
				return this.release();
			}
			this.hold = null;
			if (!text) return this.refresh();
			this.language = transcript.language || this.language;
			await this.dropTurn();
			if (!this.closed) await this.ask(text, endedAt, this.language);
		} catch (error) {
			this.fail("speech", error);
		}
	}

	private async ask(text: string, endedAt: number, language: string | null): Promise<void> {
		const turn: Turn = {
			stream: new SentenceStream(),
			queue: [],
			endedAt,
			speech: new AbortController(),
			spoken: "",
			received: false,
			pumping: false,
			sounded: false,
			done: false,
		};
		this.turn = turn;
		this.refresh();
		try {
			const runId = await this.ports.send(text, language);
			turn.runId = runId;
			if (this.turn !== turn && runId && !turn.done) {
				this.dead.add(runId);
				if (!this.closed) await this.ports.abort(runId);
			}
		} catch {
			// The chat shows why the message was not sent.
			if (this.turn === turn) this.turn = null;
			this.refresh();
		}
	}

	private async dropTurn(): Promise<void> {
		const turn = this.turn;
		this.turn = null;
		turn?.speech.abort();
		this.approvals.clear();
		this.ports.speaker.stop();
		if (!turn || turn.done) return;
		if (!turn.runId) return;
		this.dead.add(turn.runId);
		await this.ports.abort(turn.runId).catch(() => undefined);
	}

	private ownsRun(turn: Turn, runId: string): boolean {
		return !this.dead.has(runId) && (!turn.runId || turn.runId === runId);
	}

	private say(turn: Turn, sentences: readonly string[]): void {
		turn.queue.push(...sentences);
		void this.pump(turn);
	}

	/** One sentence at a time, ahead of playback, which keeps order and hides gaps. */
	private async pump(turn: Turn): Promise<void> {
		if (turn.pumping) return;
		turn.pumping = true;
		try {
			for (let text = turn.queue.shift(); text; text = turn.queue.shift()) {
				await this.speak(turn, text);
				if (this.closed || turn !== this.turn) return;
			}
		} catch (error) {
			if (turn === this.turn) this.fail("speech", error);
			return;
		} finally {
			turn.pumping = false;
		}
		this.settle();
	}

	private async speak(turn: Turn, text: string): Promise<void> {
		let heard = false;
		const began = (): void => {
			heard = true;
			this.began(turn, text);
		};
		const language = this.language;
		const audio = await this.ports.synthesize(text, language, turn.speech.signal);
		if (this.closed || turn !== this.turn) return;
		try {
			await this.ports.speaker.play(audio, began);
		} catch (error) {
			if (audio instanceof ArrayBuffer) throw error;
			// What was heard is not said twice: the answer goes on with its next sentence.
			if (heard || this.closed || turn !== this.turn) return;
			const clip = await this.ports.wholeClip(text, language);
			if (this.closed || turn !== this.turn) return;
			await this.ports.speaker.play(clip, began);
		}
	}

	private began(turn: Turn, text: string): void {
		if (this.closed || turn !== this.turn) return;
		turn.spoken += ` ${text}`;
		this.ports.saying?.(text);
		this.holdForUser();
		if (!turn.sounded) {
			turn.sounded = true;
			this.ports.firstSound?.(performance.now() - turn.endedAt);
		}
		this.refresh();
	}

	private settle(): void {
		const turn = this.turn;
		if (turn?.done && !turn.pumping && turn.queue.length === 0 && !this.ports.speaker.playing) this.turn = null;
		this.refresh();
	}

	/** The answer is ready while the user still talks: keep it silent until that is settled. */
	private holdForUser(): void {
		if (this.hold || !(this.hearing || this.transcribing > 0)) return;
		this.hold = { overSound: false, elapsed: 0, loud: 0 };
		this.ports.speaker.pause();
	}

	private falseAlarm(): void {
		if (this.hold?.overSound && ++this.falseAlarms >= MAX_FALSE_ALARMS) this.tapOnly = true;
		this.release();
	}

	/** Not an interruption after all: go on speaking. */
	private release(): void {
		this.hold = null;
		this.ports.speaker.resume();
		this.refresh();
	}

	private fail(reason: VoiceFailure, error: unknown): void {
		if (this.closed) return;
		this.close();
		this.ports.failed(reason, error);
	}

	private canInterrupt(): boolean {
		return this.approvals.size === 0 && this.turn !== null;
	}

	private state(): VoiceState {
		if (this.approvals.size > 0) return "approval";
		if (this.hearing) return "listening";
		if (this.transcribing > 0) return "transcribing";
		if (this.ports.speaker.playing) return "speaking";
		return this.turn ? "thinking" : "listening";
	}

	private refresh(): void {
		if (this.closed) return;
		const playing = this.ports.speaker.playing;
		const deaf = this.muted || this.approvals.size > 0 || (this.tapOnly && (playing || this.tail));
		if (deaf) {
			this.hearing = false;
			this.ahead = null;
			if (this.hold) {
				this.hold = null;
				this.ports.speaker.resume();
			}
		}
		this.ports.setDeaf(deaf);
		this.ports.setGuarded(playing);
		this.ports.changed({
			state: this.state(),
			hearing: this.hearing,
			tapOnly: this.tapOnly,
			canInterrupt: this.canInterrupt(),
			muted: this.muted,
		});
	}
}
