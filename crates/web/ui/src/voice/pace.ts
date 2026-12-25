// ── When a sentence still being made may start playing ───────
// A slow voice falls behind its own playback. Starting late enough hides that: what is
// ready must last until the rest is made.

/** Until a first sentence was measured. */
const CHARS_PER_S = 14;
const COST = 1.5;
/** Sound to receive before the sentence's own speed is trusted. */
const MEASURED_S = 0.8;
const MARGIN = 1.15;
const LEAST_S = 0.25;

/** Remembers how fast the voice was, from one answer to the next. */
export class Pace {
	/** Seconds to make one second of speech, at the start of an answer: the model still writes then. */
	private cost = COST;
	private charsPerS = CHARS_PER_S;

	sentence(chars: number, opening: boolean): SentencePace {
		return new SentencePace(chars / this.charsPerS, this.cost, (cost, seconds) => {
			if (opening && cost !== null) this.cost = cost;
			if (seconds > 1) this.charsPerS = chars / seconds;
		});
	}
}

export class SentencePace {
	private received = 0;
	private first = 0;
	private firstAt = 0;
	private lastAt = 0;

	constructor(
		private readonly expected: number,
		private readonly usual: number,
		private readonly learn: (cost: number | null, seconds: number) => void,
	) {}

	arrived(seconds: number, now: number): void {
		if (this.received === 0) {
			this.first = seconds;
			this.firstAt = now;
		}
		this.received += seconds;
		this.lastAt = now;
	}

	/** Whether `ahead` seconds of sound last until the sentence is complete. */
	ready(ahead: number): boolean {
		const missing = Math.max(0, this.expected - this.received);
		const behind = Math.max(0, (this.measured() ?? this.usual) - 1);
		return ahead >= Math.max(LEAST_S, missing * behind * MARGIN);
	}

	done(): void {
		this.learn(this.measured(), this.received);
	}

	private measured(): number | null {
		const since = this.received - this.first;
		return since >= MEASURED_S ? (this.lastAt - this.firstAt) / 1000 / since : null;
	}
}
