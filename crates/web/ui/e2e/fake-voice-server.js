// OpenAI-compatible stand-in for the speech server and the model, for family-voice.spec.js.
const http = require("node:http");

const RATE = 16_000;

const STREAM_RATE = 24_000;
const PIECE_S = 0.2;

/** Speech-like sound: a gliding voice with harmonics, in syllables. Tones alone get filtered as noise. */
function speechSamples(seconds, volume = 0.3) {
	const samples = new Float32Array(Math.round(seconds * RATE));
	let phase = 0;
	for (let i = 0; i < samples.length; i++) {
		const at = i / RATE;
		phase += (2 * Math.PI * (150 + 40 * Math.sin(at * 5) + 20 * Math.sin(at * 13))) / RATE;
		const syllable = Math.max(0, Math.sin(at * 2 * Math.PI * 2.2)) ** 0.4;
		let value = 0;
		for (let h = 1; h <= 12; h++) value += Math.sin(phase * h + h) / h;
		samples[i] = volume * syllable * value * 0.5;
	}
	return samples;
}

function rawSamples(seconds) {
	const samples = speechSamples((seconds * STREAM_RATE) / RATE, 0.05);
	const bytes = Buffer.alloc(samples.length * 2);
	for (let i = 0; i < samples.length; i++) bytes.writeInt16LE(Math.round(samples[i] * 32_767), i * 2);
	return bytes;
}

function wav(samples) {
	const out = Buffer.alloc(44 + samples.length * 2);
	out.write("RIFF", 0);
	out.writeUInt32LE(36 + samples.length * 2, 4);
	out.write("WAVEfmt ", 8);
	out.writeUInt32LE(16, 16);
	out.writeUInt16LE(1, 20);
	out.writeUInt16LE(1, 22);
	out.writeUInt32LE(RATE, 24);
	out.writeUInt32LE(RATE * 2, 28);
	out.writeUInt16LE(2, 32);
	out.writeUInt16LE(16, 34);
	out.write("data", 36);
	out.writeUInt32LE(samples.length * 2, 40);
	for (let i = 0; i < samples.length; i++) {
		out.writeInt16LE(Math.round(Math.max(-1, Math.min(1, samples[i])) * 32_767), 44 + i * 2);
	}
	return out;
}

/** A microphone recording: `[start, length]` spans of speech in seconds, silence around them. */
function recording(spans, seconds) {
	const samples = new Float32Array(Math.round(seconds * RATE));
	for (const [start, length] of spans) samples.set(speechSamples(length), Math.round(start * RATE));
	return wav(samples);
}

/** The WAV inside a multipart body, or null when it is not a 16 kHz mono one. */
function uploadedWav(body) {
	const at = body.indexOf("RIFF");
	if (at < 0 || body.readUInt32LE(at + 24) !== RATE || body.readUInt16LE(at + 22) !== 1) return null;
	const bytes = body.readUInt32LE(at + 40);
	let peak = 0;
	for (let i = 0; i < bytes; i += 2) peak = Math.max(peak, Math.abs(body.readInt16LE(at + 44 + i)));
	return { seconds: bytes / 2 / RATE, silent: peak < 300 };
}

function readBody(req) {
	return new Promise((resolve) => {
		const chunks = [];
		req.on("data", (chunk) => chunks.push(chunk));
		req.on("end", () => resolve(Buffer.concat(chunks)));
	});
}

/**
 * `heard` holds the transcripts to return, in order; the last one repeats.
 * `answer(text)` returns `{ deltas, hang }` for a user message, `clipSeconds(text)` the length of a spoken clip, and
 * `cost` the seconds it takes to make one second of a streamed one. `breaks(text)` tells how a stream goes wrong:
 * "refused", "empty", "early" (before it can start playing), "late", or "wav" for another kind of sound.
 */
function startFakeVoiceServer(port, { heard, answer, clipSeconds = () => 0.4, cost = 0, breaks = () => null }) {
	const log = { transcribed: [], spoken: [], streamed: [], whole: [], chats: [] };
	let next = 0;

	async function transcribe(req, res) {
		const upload = uploadedWav(await readBody(req));
		if (!upload) return res.writeHead(400).end("not a 16 kHz mono WAV");
		const text = upload.silent ? "" : heard[Math.min(next++, heard.length - 1)];
		if (!upload.silent) log.transcribed.push({ text, seconds: upload.seconds });
		res.writeHead(200, { "content-type": "application/json" });
		res.end(JSON.stringify({ text, language: "fr", duration: upload.seconds }));
	}

	async function speak(req, res) {
		const body = JSON.parse((await readBody(req)).toString());
		log.spoken.push(body.input);
		const wrong = body.stream ? breaks(body.input) : null;
		if (wrong === "refused") return res.writeHead(500).end();
		if (body.stream && wrong !== "wav") return stream(body, res, wrong);
		if (!body.stream) log.whole.push(body.input);
		res.writeHead(200, { "content-type": "audio/wav" });
		res.end(wav(speechSamples(clipSeconds(body.input), 0.05)));
	}

	/** Raw samples, in pieces that cut some of them in two. */
	async function stream(body, res, wrong) {
		if (body.response_format !== "pcm") return res.writeHead(400).end();
		const seconds = clipSeconds(body.input);
		const entry = { text: body.input, startedAt: Date.now(), endedAt: null, cut: false };
		log.streamed.push(entry);
		res.on("close", () => {
			entry.cut = !entry.endedAt;
		});
		res.writeHead(200, { "content-type": "audio/pcm" });
		const bytes = rawSamples(seconds);
		const piece = PIECE_S * STREAM_RATE * 2 + 1;
		if (wrong === "empty") return res.end();
		const last = { early: piece, late: bytes.length * 0.8 }[wrong] ?? Number.POSITIVE_INFINITY;
		for (let at = 0; at < bytes.length && !res.destroyed; at += piece) {
			if (cost) await new Promise((resolve) => setTimeout(resolve, PIECE_S * cost * 1000));
			if (at >= last) return setTimeout(() => res.destroy(), 300);
			res.write(bytes.subarray(at, at + piece));
		}
		if (res.destroyed) return;
		entry.endedAt = Date.now();
		res.end();
	}

	async function chat(req, res) {
		const body = JSON.parse((await readBody(req)).toString());
		const content = body.messages.findLast((m) => m.role === "user")?.content ?? "";
		const user = typeof content === "string" ? content : content.map((part) => part.text || "").join("");
		const system = JSON.stringify(body.messages.filter((m) => m.role !== "user"));
		log.chats.push({ user, system, prompt: JSON.stringify([body.messages[0], body.tools]) });
		const { deltas, hang } = answer(user);
		if (!body.stream) {
			res.writeHead(200, { "content-type": "application/json" });
			res.end(JSON.stringify({ choices: [{ message: { role: "assistant", content: deltas.join("") } }] }));
			return;
		}
		res.writeHead(200, { "content-type": "text/event-stream" });
		const send = (event) => res.write(`data: ${JSON.stringify(event)}\n\n`);
		for (const text of deltas) send({ choices: [{ index: 0, delta: { content: text }, finish_reason: null }] });
		if (hang) return;
		send({ choices: [{ index: 0, delta: {}, finish_reason: "stop" }] });
		res.end("data: [DONE]\n\n");
	}

	const routes = { "/v1/audio/transcriptions": transcribe, "/v1/audio/speech": speak, "/v1/chat/completions": chat };
	const server = http.createServer((req, res) => {
		if (req.url === "/health") return res.writeHead(200).end();
		const route = routes[req.url];
		if (!route) return res.writeHead(404).end();
		route(req, res).catch(() => res.destroy());
	});
	return new Promise((resolve, reject) => {
		server.on("error", reject);
		// The gateway reuses idle connections: Node's 5 s would cut one under a question.
		server.keepAliveTimeout = 120_000;
		server.listen(port, "127.0.0.1", () => {
			const close = () =>
				new Promise((done) => {
					server.close(() => done());
					server.closeAllConnections();
				});
			resolve({ log, close });
		});
	});
}

module.exports = { recording, startFakeVoiceServer };
