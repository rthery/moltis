import assert from "node:assert/strict";
import { beforeEach, test } from "node:test";
import { load } from "./load.mjs";

const { Player } = await load("voice/player.ts");
const { pcmSamples } = await load("voice/speech-stream.ts");
const { Pace } = await load("voice/pace.ts");

const RATE = 24_000;
const settled = () => new Promise((resolve) => setImmediate(resolve));

/** The audio clock, moved by the test. */
class FakeAudio {
	static last;
	currentTime = 0;
	destination = {};
	playing = [];
	constructor({ sampleRate }) {
		assert.equal(sampleRate, RATE);
		FakeAudio.last = this;
	}
	resume = async () => undefined;
	suspend = async () => undefined;
	close = async () => undefined;
	createAnalyser = () => ({ fftSize: 4, connect: () => undefined, getFloatTimeDomainData: () => undefined });
	createBuffer(_channels, length, rate) {
		const data = new Float32Array(length);
		return { length, duration: length / rate, getChannelData: () => data };
	}
	createBufferSource() {
		const source = { connect: () => undefined, stop: () => undefined };
		source.start = (at) => this.playing.push({ at, end: at + source.buffer.duration, source });
		return source;
	}
	advance(seconds) {
		this.currentTime += seconds;
		for (const clip of this.playing) {
			if (clip.end > this.currentTime || clip.over) continue;
			clip.over = true;
			clip.source.onended?.();
		}
	}
}

/** Sound handed over by the test, piece by piece. */
function stream(chars) {
	const waiting = [];
	let wake = () => undefined;
	const give = (item) => {
		waiting.push(item);
		wake();
		return settled();
	};
	async function* samples() {
		for (;;) {
			while (waiting.length === 0) await new Promise((resolve) => (wake = resolve));
			const next = waiting.shift();
			if (next === null) return;
			if (next instanceof Error) throw next;
			yield next;
		}
	}
	return {
		speech: { chars, samples: samples() },
		seconds: (s) => give(new Float32Array(Math.round(s * RATE))),
		end: () => give(null),
		cut: () => give(new Error("cut")),
	};
}

let clock = 0;
beforeEach((t) => {
	globalThis.AudioContext = FakeAudio;
	clock = 0;
	t.mock.method(performance, "now", () => clock);
});

function setup() {
	const log = { idle: 0, began: 0 };
	const player = new Player(() => log.idle++);
	const play = (speech) => player.play(speech, () => log.began++);
	return { log, player, play, audio: FakeAudio.last };
}

test("a fast voice starts before its sentence is complete, without a gap", async () => {
	const { log, player, play, audio } = setup();
	const s = stream(56);
	const done = play(s.speech);
	for (let i = 0; i < 4; i++) {
		clock += 50;
		await s.seconds(0.5);
	}
	assert.equal(log.began, 1);
	assert.equal(player.playing, true);
	await s.seconds(0.5);
	await s.end();
	await done;
	for (let i = 1; i < audio.playing.length; i++) assert.equal(audio.playing[i].at, audio.playing[i - 1].end);
	audio.advance(10);
	assert.equal(log.idle, 1);
	assert.equal(player.playing, false);
});

test("a voice slower than its own speech starts late enough to never run dry", async () => {
	const { log, play, audio } = setup();
	const s = stream(56);
	const done = play(s.speech);
	let startedAt = null;
	// 4 seconds of speech, each second made in two.
	for (let i = 0; i < 16; i++) {
		clock += 500;
		audio.advance(0.5);
		await s.seconds(0.25);
		if (log.began && startedAt === null) startedAt = clock;
	}
	await s.end();
	await done;
	assert.ok(startedAt > 3000 && startedAt < 6500, `started at ${startedAt} ms of 8000`);
	for (let i = 1; i < audio.playing.length; i++) assert.equal(audio.playing[i].at, audio.playing[i - 1].end);
});

test("a sentence that runs dry waits again, and the turn is not over", async () => {
	const { log, player, play, audio } = setup();
	const s = stream(56);
	const done = play(s.speech);
	for (let i = 0; i < 4; i++) {
		clock += 50;
		await s.seconds(0.4);
	}
	assert.equal(log.began, 1);
	audio.advance(5);
	assert.equal(log.idle, 0);
	assert.equal(player.playing, true);
	await s.seconds(2.4);
	assert.ok(audio.playing.at(-1).at >= 5);
	await s.end();
	await done;
	audio.advance(5);
	assert.equal(log.idle, 1);
	assert.equal(log.began, 1);
});

test("stopping drops what comes later", async () => {
	const { log, player, play, audio } = setup();
	const s = stream(20);
	const done = play(s.speech);
	await s.seconds(1.5);
	assert.equal(log.began, 1);
	player.stop();
	const queued = audio.playing.length;
	await s.seconds(1);
	await done;
	assert.equal(audio.playing.length, queued);
	assert.equal(player.playing, false);
	assert.equal(log.idle, 0);
});

test("a cut stream is an error, unless the answer was stopped", async () => {
	const { player, play } = setup();
	const cut = stream(20);
	const failing = play(cut.speech);
	failing.catch(() => undefined);
	await cut.seconds(0.1);
	await cut.cut();
	await assert.rejects(failing, /cut/);
	assert.equal(player.playing, false);

	const stopped = stream(20);
	const quiet = play(stopped.speech);
	await stopped.seconds(0.1);
	player.stop();
	await stopped.cut();
	await quiet;
});

test("a stream or a clip without sound is an error", async () => {
	const { log, player, play, audio } = setup();
	const empty = stream(20);
	const failing = assert.rejects(play(empty.speech), /empty/);
	await empty.end();
	await failing;
	audio.decodeAudioData = async () => audio.createBuffer(1, 0, RATE);
	await assert.rejects(play(new ArrayBuffer(44)), /empty/);
	assert.equal(log.began, 0);
	assert.equal(player.playing, false);
});

test("a sentence cut after its start plays what came, and frees the player", async () => {
	const { log, player, play, audio } = setup();
	const s = stream(20);
	const failing = assert.rejects(play(s.speech), /cut/);
	await s.seconds(1.5);
	assert.equal(log.began, 1);
	await s.cut();
	await failing;
	assert.equal(player.playing, true);
	audio.advance(5);
	assert.equal(player.playing, false);
	assert.equal(log.idle, 1);
});

test("the next answer uses the speed of the last one", () => {
	const pace = new Pace();
	const first = pace.sentence(56, true);
	for (let i = 1; i <= 10; i++) first.arrived(0.4, i * 200);
	first.done();
	const next = pace.sentence(56, true);
	next.arrived(0.4, 0);
	assert.equal(next.ready(0.4), true);

	const slow = new Pace().sentence(56, true);
	slow.arrived(0.4, 0);
	assert.equal(slow.ready(0.4), false);
});

test("samples cut between two chunks are put back together", async () => {
	async function* chunks() {
		yield new Uint8Array([0x00]);
		yield new Uint8Array([0x40, 0x00, 0xc0, 0xff]);
		yield new Uint8Array([]);
		yield new Uint8Array([0x7f, 0x01]);
	}
	const out = [];
	for await (const samples of pcmSamples(chunks())) out.push(...samples);
	assert.deepEqual(out, [0.5, -0.5, 0x7fff / 0x8000]);
});
