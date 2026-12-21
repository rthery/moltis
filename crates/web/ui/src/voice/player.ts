// ── Gapless playback of the spoken answer ────────────────────

/** Head start for the first clip, so the audio thread never begins late. */
const LEAD_S = 0.02;

export class Player {
	private readonly context = new AudioContext();
	private readonly sources = new Set<AudioBufferSourceNode>();
	private endsAt = 0;
	private generation = 0;

	/** `onIdle` runs when the last queued clip has finished. */
	constructor(private readonly onIdle: () => void) {
		void this.context.resume();
	}

	get playing(): boolean {
		return this.sources.size > 0;
	}

	/** Queues a clip right after the ones before it. Await it to keep clips in order. */
	async play(audio: ArrayBuffer): Promise<void> {
		const generation = this.generation;
		const buffer = await this.context.decodeAudioData(audio);
		if (generation !== this.generation) return;
		const source = this.context.createBufferSource();
		source.buffer = buffer;
		source.connect(this.context.destination);
		const at = Math.max(this.endsAt, this.context.currentTime + LEAD_S);
		this.endsAt = at + buffer.duration;
		this.sources.add(source);
		source.onended = () => {
			if (this.sources.delete(source) && this.sources.size === 0) this.onIdle();
		};
		source.start(at);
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
}
