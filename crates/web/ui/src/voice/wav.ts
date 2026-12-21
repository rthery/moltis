// ── Microphone samples to a 16 kHz mono WAV ──────────────────

export const SPEECH_RATE = 16_000;

export function rms(samples: Float32Array): number {
	let sum = 0;
	for (const sample of samples) sum += sample * sample;
	return samples.length > 0 ? Math.sqrt(sum / samples.length) : 0;
}

/** Averages source samples per output sample, which is filter enough for speech. */
export function downsample(chunks: readonly Float32Array[], rate: number, target = SPEECH_RATE): Float32Array {
	let total = 0;
	for (const chunk of chunks) total += chunk.length;
	const input = new Float32Array(total);
	let offset = 0;
	for (const chunk of chunks) {
		input.set(chunk, offset);
		offset += chunk.length;
	}
	if (rate <= target) return input;
	const ratio = rate / target;
	const output = new Float32Array(Math.floor(total / ratio));
	for (let i = 0; i < output.length; i++) {
		const from = Math.floor(i * ratio);
		const to = Math.min(total, Math.max(from + 1, Math.floor((i + 1) * ratio)));
		let sum = 0;
		for (let j = from; j < to; j++) sum += input[j];
		output[i] = sum / (to - from);
	}
	return output;
}

export function encodeWav(samples: Float32Array, rate: number): ArrayBuffer {
	const buffer = new ArrayBuffer(44 + samples.length * 2);
	const view = new DataView(buffer);
	const ascii = (at: number, text: string): void => {
		for (let i = 0; i < text.length; i++) view.setUint8(at + i, text.charCodeAt(i));
	};
	ascii(0, "RIFF");
	view.setUint32(4, 36 + samples.length * 2, true);
	ascii(8, "WAVEfmt ");
	view.setUint32(16, 16, true);
	view.setUint16(20, 1, true);
	view.setUint16(22, 1, true);
	view.setUint32(24, rate, true);
	view.setUint32(28, rate * 2, true);
	view.setUint16(32, 2, true);
	view.setUint16(34, 16, true);
	ascii(36, "data");
	view.setUint32(40, samples.length * 2, true);
	for (let i = 0; i < samples.length; i++) {
		const s = Math.max(-1, Math.min(1, samples[i]));
		view.setInt16(44 + i * 2, s < 0 ? s * 0x8000 : s * 0x7fff, true);
	}
	return buffer;
}
