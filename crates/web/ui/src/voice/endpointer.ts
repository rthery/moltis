// ── Speech start and end from microphone loudness ────────────

/** Silence that ends a turn. */
export const END_SILENCE_MS = 700;
/** Silence after which the turn is transcribed ahead, in case it is over. */
export const PAUSE_MS = 300;
/** Loud time needed before it counts as speech. */
const ONSET_MS = 120;
/** Same while Vesta speaks: longer and louder, so leftovers of the echo don't count. */
const GUARDED_ONSET_MS = 240;
const GUARDED_GAIN = 2;
/** Loud time a turn needs at least; less is a cough or a door. */
const MIN_SPEECH_MS = 200;
const MAX_TURN_MS = 60_000;
const MIN_THRESHOLD = 0.01;
/** For microphones whose processing leaves everything faint, silence included. */
const FAINT_THRESHOLD = 0.004;
/** Speech dips below the threshold more often than this; a noisier room doesn't. */
const STEADY_MS = 2000;
const START_FLOOR = 0.004;
const MAX_FLOOR = 0.03;

export type SpeechEvent = "start" | "pause" | "resume" | "end" | "cancel";

/** Feed it one loudness value per audio frame; it returns what changed, if anything. */
export class Endpointer {
	/** Set while Vesta's voice is playing. */
	guarded = false;
	private floor = START_FLOOR;
	private speaking = false;
	private paused = false;
	private onset = 0;
	private loud = 0;
	private silence = 0;
	private length = 0;
	private steady = 0;

	/** `faint`: a source where speech can stay below the usual threshold. */
	constructor(private readonly faint = false) {}

	get inSpeech(): boolean {
		return this.speaking;
	}

	reset(): void {
		this.speaking = false;
		this.paused = false;
		this.onset = 0;
		this.loud = 0;
		this.silence = 0;
		this.length = 0;
		this.steady = 0;
	}

	isLoud(rms: number): boolean {
		if (this.guarded && !this.speaking) return rms > Math.max(MIN_THRESHOLD, this.floor * 3) * GUARDED_GAIN;
		return rms > Math.max(this.faint ? FAINT_THRESHOLD : MIN_THRESHOLD, this.floor * 3);
	}

	push(rms: number, ms: number): SpeechEvent | null {
		const loud = this.isLoud(rms);
		return this.speaking ? this.during(loud, ms) : this.before(loud, rms, ms);
	}

	private before(loud: boolean, rms: number, ms: number): SpeechEvent | null {
		if (!loud) {
			this.onset = Math.max(0, this.onset - ms);
			if (!this.guarded) this.floor = Math.min(MAX_FLOOR, this.floor + (rms - this.floor) * Math.min(1, ms / 1000));
			return null;
		}
		this.onset += ms;
		if (this.onset < (this.guarded ? GUARDED_ONSET_MS : ONSET_MS)) return null;
		this.speaking = true;
		this.loud = this.onset;
		this.length = this.onset;
		this.silence = 0;
		this.onset = 0;
		return "start";
	}

	private during(loud: boolean, ms: number): SpeechEvent | null {
		this.length += ms;
		if (loud) {
			this.loud += ms;
			this.silence = 0;
			this.steady += ms;
			if (this.faint && this.steady >= STEADY_MS) this.floor = Math.max(this.floor, START_FLOOR);
			if (this.length >= MAX_TURN_MS) return this.finish();
			if (!this.paused) return null;
			this.paused = false;
			return "resume";
		}
		this.silence += ms;
		this.steady = 0;
		if (this.silence >= END_SILENCE_MS) return this.finish();
		if (this.paused || this.silence < PAUSE_MS || this.loud < MIN_SPEECH_MS) return null;
		this.paused = true;
		return "pause";
	}

	private finish(): SpeechEvent {
		const event = this.loud >= MIN_SPEECH_MS ? "end" : "cancel";
		this.reset();
		return event;
	}
}
