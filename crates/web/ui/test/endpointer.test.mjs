import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { END_SILENCE_MS, Endpointer, PAUSE_MS } = await load("voice/endpointer.ts");
const { downsample, encodeWav, rms } = await load("voice/wav.ts");

const FRAME = 20;

function feed(endpointer, level, ms) {
	const events = [];
	for (let at = FRAME; at <= ms; at += FRAME) {
		const event = endpointer.push(level, FRAME);
		if (event) events.push([event, at]);
	}
	return events;
}

test("a sentence starts, pauses, and ends after the silence", () => {
	const endpointer = new Endpointer();
	assert.deepEqual(feed(endpointer, 0.002, 1000), []);
	assert.deepEqual(feed(endpointer, 0.1, 600), [["start", 120]]);
	assert.deepEqual(feed(endpointer, 0.002, 1500), [
		["pause", PAUSE_MS],
		["end", END_SILENCE_MS],
	]);
});

test("a breath inside a sentence resumes it", () => {
	const endpointer = new Endpointer();
	feed(endpointer, 0.1, 600);
	assert.deepEqual(feed(endpointer, 0.002, 400), [["pause", PAUSE_MS]]);
	assert.deepEqual(feed(endpointer, 0.1, 400), [["resume", FRAME]]);
	assert.deepEqual(feed(endpointer, 0.002, 800).at(-1), ["end", END_SILENCE_MS]);
});

test("a click is not speech", () => {
	const endpointer = new Endpointer();
	assert.deepEqual(feed(endpointer, 0.3, 60), []);
	assert.deepEqual(feed(endpointer, 0.002, 1000), []);
	feed(endpointer, 0.3, 140);
	assert.deepEqual(feed(endpointer, 0.002, 1000), [["cancel", END_SILENCE_MS]]);
});

test("follows a noisy room", () => {
	const endpointer = new Endpointer();
	feed(endpointer, 0.009, 5000);
	assert.deepEqual(feed(endpointer, 0.02, 1000), []);
	assert.equal(feed(endpointer, 0.1, 300)[0][0], "start");
});

test("asks for more while Vesta speaks", () => {
	const endpointer = new Endpointer();
	endpointer.guarded = true;
	assert.deepEqual(feed(endpointer, 0.018, 1000), []);
	assert.deepEqual(feed(endpointer, 0.1, 400), [["start", 240]]);
});

test("a turn cannot last forever", () => {
	const endpointer = new Endpointer();
	assert.deepEqual(feed(endpointer, 0.1, 60_000), [
		["start", 120],
		["end", 60_000],
	]);
});

test("encodes a 16 kHz mono WAV", () => {
	const input = new Float32Array(48_000).fill(0.5);
	assert.equal(rms(input), 0.5);
	const samples = downsample([input.subarray(0, 1000), input.subarray(1000)], 48_000);
	assert.equal(samples.length, 16_000);
	assert.ok(samples.every((s) => s === 0.5));
	const view = new DataView(encodeWav(samples, 16_000));
	assert.equal(view.byteLength, 44 + 32_000);
	assert.equal(view.getUint32(0), 0x52494646);
	assert.equal(view.getUint32(24, true), 16_000);
	assert.equal(view.getInt16(44, true), Math.trunc(0.5 * 0x7fff));
});

test("a faint microphone is heard once the room is known", () => {
	const usual = new Endpointer();
	const faint = new Endpointer(true);
	for (const endpointer of [usual, faint]) feed(endpointer, 0.0015, 2500);
	assert.deepEqual(feed(usual, 0.008, 600), []);
	assert.deepEqual(feed(faint, 0.008, 600), [["start", 120]]);
	assert.equal(feed(faint, 0.0015, 800).at(-1)[0], "end");
});

test("a faint microphone still asks for the usual loudness while Vesta speaks", () => {
	const endpointer = new Endpointer(true);
	feed(endpointer, 0.0015, 2500);
	endpointer.guarded = true;
	assert.deepEqual(feed(endpointer, 0.018, 1000), []);
	assert.deepEqual(feed(endpointer, 0.1, 400), [["start", 240]]);
});

test("a room that gets louder is not one long turn", () => {
	const endpointer = new Endpointer(true);
	feed(endpointer, 0.0012, 3000);
	assert.deepEqual(feed(endpointer, 0.008, 3000).map(([event]) => event), ["start", "pause", "end"]);
	assert.deepEqual(feed(endpointer, 0.008, 3000), []);
});
