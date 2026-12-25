// ── Gapless playback of the spoken answer ────────────────────

import { Pace } from "./pace";
import { type SpeechStream, STREAM_RATE } from "./speech-stream";
import { rms } from "./wav";

/** Head start for the first clip, so the audio thread never begins late. */
const LEAD_S = 0.02;

/** Samples received and not queued yet. */
class Samples {
	length = 0;
	private parts: Float32Array[] = [];

	add(samples: Float32Array): void {
		this.parts.push(samples);
		this.length += samples.length;
	}

	take(context: AudioContext): AudioBuffer {
		const buffer = context.createBuffer(1, this.length, STREAM_RATE);
		const channel = buffer.getChannelData(0);
		let offset = 0;
		for (const samples of this.parts) {
			channel.set(samples, offset);
			offset += samples.length;
		}
		this.parts = [];
		this.length = 0;
		return buffer;
	}
}

export class Player {
	/** At the stream's own rate: resampling each piece alone would click where they meet. */
	private readonly context = new AudioContext({ sampleRate: STREAM_RATE });
	private readonly sources = new Set<AudioBufferSourceNode>();
	private readonly pace = new Pace();
	private readonly meter = this.context.createAnalyser();
	private readonly wave = new Float32Array(this.meter.fftSize);
	private endsAt = 0;
	private generation = 0;
	/** A sentence has begun and more of it is still to come. */
	private midSentence = false;
	private startsAt = 0;

	/** `onIdle` runs when the last queued clip has finished. */
	constructor(private readonly onIdle: () => void) {
		this.meter.connect(this.context.destination);
		void this.context.resume();
	}

	/** The audio clock, which stands still in a pause. */
	get now(): number {
		return this.context.currentTime;
	}

	/** When the sentence that just began is heard, on that clock. */
	get beganAt(): number {
		return this.startsAt;
	}

	/** Loudness of what is heard right now. */
	get level(): number {
		this.meter.getFloatTimeDomainData(this.wave);
		return rms(this.wave);
	}

	get playing(): boolean {
		return this.midSentence || this.sources.size > 0;
	}

	/**
	 * Queues a clip right after the ones before it; `began` runs as it is queued. Await it
	 * to keep clips in order.
	 */
	async play(audio: ArrayBuffer | SpeechStream, began: () => void): Promise<void> {
		if (!(audio instanceof ArrayBuffer)) return this.playStream(audio, began);
		const generation = this.generation;
		const buffer = await this.context.decodeAudioData(audio);
		if (generation !== this.generation) return;
		if (buffer.length === 0) throw new Error("empty clip");
		this.startsAt = this.queue(buffer);
		began();
	}

	pause(): void {
		void this.context.suspend();
	}

	resume(): void {
		void this.context.resume();
	}

	/** Drops everything queued. */
	stop(): void {
		this.generation++;
		this.midSentence = false;
		for (const source of this.sources) {
			source.onended = null;
			source.stop();
		}
		this.sources.clear();
		this.endsAt = 0;
		void this.context.resume();
	}

	close(): void {
		this.stop();
		this.context.close().catch(() => undefined);
	}

	/** Sound queued and not yet heard, in seconds. */
	private get ahead(): number {
		return Math.max(0, this.endsAt - this.context.currentTime);
	}

	private async playStream(speech: SpeechStream, began: () => void): Promise<void> {
		const generation = this.generation;
		const pace = this.pace.sentence(speech.chars, !this.playing);
		const waiting = new Samples();
		let started = false;
		const flush = (): void => {
			if (waiting.length === 0) return;
			const at = this.queue(waiting.take(this.context));
			if (started) return;
			started = true;
			this.startsAt = at;
			began();
		};
		try {
			for await (const samples of speech.samples) {
				if (generation !== this.generation) return;
				waiting.add(samples);
				pace.arrived(samples.length / STREAM_RATE, performance.now());
				const flowing = started && this.ahead > LEAD_S;
				if (!(flowing || pace.ready(this.ahead + waiting.length / STREAM_RATE))) continue;
				this.midSentence = true;
				flush();
			}
			if (generation !== this.generation) return;
			if (!started && waiting.length === 0) throw new Error("empty speech stream");
			pace.done();
			flush();
		} catch (error) {
			if (generation === this.generation) throw error;
		} finally {
			if (generation === this.generation) this.sentenceOver(started);
		}
	}

	private sentenceOver(started: boolean): void {
		this.midSentence = false;
		if (started && this.sources.size === 0) this.onIdle();
	}

	private queue(buffer: AudioBuffer): number {
		const source = this.context.createBufferSource();
		source.buffer = buffer;
		source.connect(this.meter);
		const at = Math.max(this.endsAt, this.context.currentTime + LEAD_S);
		this.endsAt = at + buffer.duration;
		this.sources.add(source);
		source.onended = () => {
			if (this.sources.delete(source) && !this.playing) this.onIdle();
		};
		source.start(at);
		return at;
	}
}
