// ── Microphone capture for the voice conversation ────────────

import { Endpointer, type SpeechEvent } from "./endpointer";
import { downsample, encodeWav, rms, SPEECH_RATE } from "./wav";

/** Kept from before speech is detected, so the first syllable isn't cut. */
const PREROLL_FRAMES = 20;

export interface CaptureEvents {
	/** Speech events carry the turn so far for "pause" and "end". */
	speech(event: SpeechEvent, wav: ArrayBuffer | null): void;
	/** Loudness of every frame, for the level animation and the echo check. */
	level(rms: number, loud: boolean, ms: number): void;
	/** The microphone went away (unplugged, permission withdrawn). */
	lost(): void;
}

function workletUrl(): string {
	return import.meta.url.replace(/dist\/.*$/, "js/voice-capture-worklet.js");
}

export class Capture {
	readonly endpointer = new Endpointer();
	/** Drops the sound without closing the microphone. */
	private deaf = false;
	private frames: Float32Array[] = [];
	private context: AudioContext | null = null;
	private stream: MediaStream | null = null;
	private closed = false;

	constructor(private readonly events: CaptureEvents) {}

	/** Opens the microphone. Call it from a click, browsers require one. */
	async open(): Promise<void> {
		const context = new AudioContext();
		this.context = context;
		try {
			const stream = await navigator.mediaDevices.getUserMedia({
				audio: { echoCancellation: true, noiseSuppression: true, autoGainControl: true, channelCount: 1 },
			});
			this.stream = stream;
			if (this.closed) throw new DOMException("closed", "AbortError");
			stream.getAudioTracks()[0]?.addEventListener("ended", () => {
				if (!this.closed) this.events.lost();
			});
			await context.audioWorklet.addModule(workletUrl());
			if (this.closed) throw new DOMException("closed", "AbortError");
			const node = new AudioWorkletNode(context, "voice-capture", { numberOfOutputs: 0 });
			node.port.onmessage = (e: MessageEvent<Float32Array>) => this.onFrame(e.data, context.sampleRate);
			context.createMediaStreamSource(stream).connect(node);
			await context.resume();
		} catch (err) {
			this.close();
			throw err;
		}
	}

	setDeaf(deaf: boolean): void {
		if (deaf === this.deaf) return;
		this.deaf = deaf;
		this.endpointer.reset();
		this.frames = [];
	}

	close(): void {
		this.closed = true;
		for (const track of this.stream?.getTracks() ?? []) track.stop();
		this.stream = null;
		this.context?.close().catch(() => undefined);
		this.context = null;
		this.frames = [];
	}

	private onFrame(frame: Float32Array, rate: number): void {
		if (this.closed) return;
		const level = rms(frame);
		const ms = (frame.length / rate) * 1000;
		this.events.level(level, this.endpointer.isLoud(level), ms);
		if (this.deaf) return;
		this.frames.push(frame);
		const event = this.endpointer.push(level, ms);
		if (!(this.endpointer.inSpeech || event) && this.frames.length > PREROLL_FRAMES) this.frames.shift();
		if (!event) return;
		const wav = event === "pause" || event === "end" ? this.wav(rate) : null;
		if (event === "end" || event === "cancel") this.frames = [];
		this.events.speech(event, wav);
	}

	private wav(rate: number): ArrayBuffer {
		const target = Math.min(rate, SPEECH_RATE);
		return encodeWav(downsample(this.frames, rate, target), target);
	}
}
