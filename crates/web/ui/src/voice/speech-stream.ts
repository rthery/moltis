// ── A sentence's sound, as the speech server makes it ────────

/** What `/api/sessions/{key}/speech` answers: mono, signed 16-bit little-endian. */
export const STREAM_RATE = 24_000;

export interface SpeechStream {
	/** Length of the text, to guess how long the sound will be. */
	readonly chars: number;
	readonly samples: AsyncIterable<Float32Array<ArrayBuffer>>;
}

/** Whole samples from chunks that may cut one in two. */
export async function* pcmSamples(chunks: AsyncIterable<Uint8Array>): AsyncGenerator<Float32Array<ArrayBuffer>> {
	let odd: number | null = null;
	for await (const chunk of chunks) {
		const carried: number = odd === null ? 0 : 1;
		const bytes = new Uint8Array(chunk.length + carried);
		if (odd !== null) bytes[0] = odd;
		bytes.set(chunk, carried);
		odd = bytes.length % 2 ? bytes[bytes.length - 1] : null;
		const samples = new Float32Array(bytes.length >> 1);
		const view = new DataView(bytes.buffer);
		for (let i = 0; i < samples.length; i++) samples[i] = view.getInt16(i * 2, true) / 0x8000;
		if (samples.length > 0) yield samples;
	}
}

/** Reads a response, and cancels it after `idleMs` without anything new. */
async function* bodyChunks(body: ReadableStream<Uint8Array>, stop: AbortController, idleMs: number) {
	const reader = body.getReader();
	let timer = setTimeout(() => stop.abort(), idleMs);
	try {
		for (let next = await reader.read(); !next.done; next = await reader.read()) {
			clearTimeout(timer);
			timer = setTimeout(() => stop.abort(), idleMs);
			yield next.value;
		}
	} finally {
		clearTimeout(timer);
		reader.cancel().catch(() => undefined);
	}
}

/** The response when it is not a stream of samples. */
export class SpeechRefused extends Error {
	constructor(readonly status: number) {
		super(`speech stream refused: HTTP ${status}`);
	}
}

export async function openSpeech(
	url: string,
	request: { text: string; voiceId?: string },
	signal: AbortSignal,
	idleMs: number,
): Promise<SpeechStream> {
	const stop = new AbortController();
	if (signal.aborted) stop.abort();
	signal.addEventListener("abort", () => stop.abort(), { once: true });
	const timer = setTimeout(() => stop.abort(), idleMs);
	try {
		const res = await fetch(url, {
			method: "POST",
			headers: { "Content-Type": "application/json" },
			body: JSON.stringify(request),
			signal: stop.signal,
		});
		if (!(res.ok && res.body)) throw new SpeechRefused(res.status);
		return { chars: request.text.length, samples: pcmSamples(bodyChunks(res.body, stop, idleMs)) };
	} finally {
		clearTimeout(timer);
	}
}
