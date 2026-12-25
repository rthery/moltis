import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { Conversation } = await load("voice/conversation.ts");

const settled = () => new Promise((resolve) => setImmediate(resolve));

/** A conversation whose microphone, chat and speaker are all in the test's hands. */
function setup(overrides = {}) {
	const log = { sent: [], aborted: [], spoken: [], failed: [], states: [], deaf: false };
	const heard = [];
	let conversation;
	const speaker = {
		playing: false,
		paused: false,
		async play(audio, began) {
			log.spoken.push(audio);
			this.playing = true;
			began();
		},
		pause() {
			this.paused = true;
		},
		resume() {
			this.paused = false;
		},
		stop() {
			this.playing = false;
			this.paused = false;
		},
	};
	conversation = new Conversation({
		transcribe: async () => heard.shift() ?? { text: "" },
		send: async (text) => {
			log.sent.push(text);
			return `run-${log.sent.length}`;
		},
		abort: async (runId) => log.aborted.push(runId),
		synthesize: async (text) => text,
		wholeClip: async () => assert.fail("nothing broke"),
		approvalNotice: (language) => `notice:${language}`,
		speaker,
		setDeaf: (deaf) => {
			log.deaf = deaf;
		},
		setGuarded: () => undefined,
		changed: (snapshot) => {
			log.snapshot = snapshot;
			if (log.states.at(-1) !== snapshot.state) log.states.push(snapshot.state);
		},
		failed: (reason) => log.failed.push(reason),
		...overrides,
	});
	conversation.start();
	return {
		conversation,
		log,
		speaker,
		async say(text, language = "fr", loudAfterPause = 0) {
			heard.push({ text, language });
			conversation.speech("start", null);
			conversation.level(false, 220);
			if (loudAfterPause) conversation.level(true, loudAfterPause);
			conversation.speech("end", new ArrayBuffer(0));
			await settled();
		},
		async run(event) {
			conversation.run(event);
			await settled();
		},
		async finishPlaying() {
			speaker.playing = false;
			conversation.silent();
			await settled();
		},
	};
}

test("a full turn: listen, transcribe, think, speak, listen again", async () => {
	const c = setup();
	await c.say("Quel temps fait-il ?");
	assert.deepEqual(c.log.sent, ["Quel temps fait-il ?"]);
	assert.equal(c.log.snapshot.state, "thinking");
	await c.run({ state: "delta", runId: "run-1", text: "Il fait beau aujourd'hui. Demain" });
	assert.deepEqual(c.log.spoken, ["Il fait beau aujourd'hui."]);
	assert.equal(c.log.snapshot.state, "speaking");
	await c.run({ state: "delta", runId: "run-1", text: ", il pleuvra beaucoup." });
	await c.run({ state: "final", runId: "run-1", text: "ignored" });
	assert.deepEqual(c.log.spoken, ["Il fait beau aujourd'hui.", "Demain, il pleuvra beaucoup."]);
	assert.equal(c.log.snapshot.state, "speaking");
	await c.finishPlaying();
	assert.deepEqual(c.log.states, ["listening", "transcribing", "thinking", "speaking", "listening"]);
	assert.equal(c.log.snapshot.canInterrupt, false);
});

test("a transcript made ahead during a pause is reused", async () => {
	let calls = 0;
	const c = setup({
		transcribe: async () => {
			calls++;
			return { text: `take ${calls}` };
		},
	});
	c.conversation.speech("start", null);
	c.conversation.speech("pause", new ArrayBuffer(0));
	c.conversation.speech("end", new ArrayBuffer(0));
	await settled();
	assert.deepEqual(c.log.sent, ["take 1"]);

	c.conversation.speech("start", null);
	c.conversation.speech("pause", new ArrayBuffer(0));
	c.conversation.speech("resume", null);
	c.conversation.speech("end", new ArrayBuffer(0));
	await settled();
	assert.equal(c.log.sent.at(-1), "take 3");
});

test("silence is not sent", async () => {
	const c = setup();
	await c.say("  ");
	assert.deepEqual(c.log.sent, []);
	assert.equal(c.log.snapshot.state, "listening");
});

async function speaking(overrides) {
	const c = setup(overrides);
	await c.say("Raconte");
	await c.run({ state: "delta", runId: "run-1", text: "Il était une fois un petit renard. " });
	assert.equal(c.log.snapshot.state, "speaking");
	return c;
}

test("talking over Vesta pauses her at once, then replaces the answer", async () => {
	const c = await speaking();
	c.conversation.speech("start", null);
	assert.equal(c.speaker.paused, true);
	assert.deepEqual(c.log.aborted, []);
	await c.say("Non, une histoire de chat", "fr", 400);
	assert.deepEqual(c.log.aborted, ["run-1"]);
	assert.deepEqual(c.log.sent, ["Raconte", "Non, une histoire de chat"]);
	assert.equal(c.speaker.paused, false);
	await c.run({ state: "delta", runId: "run-1", text: "Le renard dormait profondément. " });
	assert.equal(c.log.spoken.length, 1, "the old answer stays silent");
	await c.run({ state: "delta", runId: "run-2", text: "Il était une fois un chat gris. " });
	assert.equal(c.log.spoken.at(-1), "Il était une fois un chat gris.");
});

test("her own echo resumes the answer and leaves only the tap", async () => {
	const c = await speaking();
	await c.say("était une fois");
	assert.deepEqual(c.log.aborted, []);
	assert.equal(c.speaker.paused, false);
	assert.equal(c.log.snapshot.tapOnly, true);
	assert.equal(c.log.deaf, true);
	await c.run({ state: "final", runId: "run-1" });
	await c.finishPlaying();
	await new Promise((resolve) => setTimeout(resolve, 250));
	assert.equal(c.log.deaf, false, "listens again once she is done");
});

test("wordless noise resumes the answer, twice leaves only the tap", async () => {
	const c = await speaking();
	await c.say("");
	assert.equal(c.speaker.paused, false);
	assert.equal(c.log.snapshot.tapOnly, false);
	c.conversation.speech("start", null);
	c.conversation.speech("cancel", null);
	assert.equal(c.speaker.paused, false);
	assert.equal(c.log.snapshot.tapOnly, true);
});

test("a tap stops the sound and the answer", async () => {
	const c = await speaking();
	c.conversation.tap();
	await settled();
	assert.deepEqual(c.log.aborted, ["run-1"]);
	assert.equal(c.speaker.playing, false);
	assert.equal(c.log.snapshot.state, "listening");
});

test("a tap before the run id is known still aborts the run", async () => {
	let started;
	const c = setup({ send: () => new Promise((resolve) => (started = resolve)) });
	await c.say("Bonjour");
	c.conversation.tap();
	started("run-9");
	await settled();
	assert.deepEqual(c.log.aborted, ["run-9"]);
	assert.equal(c.log.snapshot.state, "listening");
});

test("an answer that arrives while the user talks stays silent", async () => {
	const c = setup();
	await c.say("Bonjour");
	c.conversation.speech("start", null);
	await c.run({ state: "delta", runId: "run-1", text: "Bonjour à toi, Romain. " });
	assert.equal(c.speaker.paused, true);
	c.conversation.speech("cancel", null);
	assert.equal(c.speaker.paused, false);
	assert.equal(c.log.snapshot.tapOnly, false);
});

test("an approval is announced and the microphone ignored until it is answered", async () => {
	const c = setup();
	await c.say("Crée un album", "fr");
	await c.run({ state: "tool_call_start", runId: "run-1" });
	c.conversation.approvalRequested("a1");
	await settled();
	assert.deepEqual(c.log.spoken, ["notice:fr"]);
	assert.equal(c.log.snapshot.state, "approval");
	assert.equal(c.log.deaf, true);
	assert.equal(c.log.snapshot.canInterrupt, false);
	c.conversation.tap();
	assert.deepEqual(c.log.aborted, []);
	c.conversation.approvalResolved("a1");
	await c.finishPlaying();
	assert.equal(c.log.snapshot.state, "thinking");
	assert.equal(c.log.deaf, false);
});

test("a dead speech server ends the conversation once", async () => {
	const boom = async () => {
		throw new Error("down");
	};
	const listening = setup({ transcribe: boom });
	await listening.say("Bonjour");
	assert.deepEqual(listening.log.failed, ["speech"]);
	const answering = setup({ synthesize: boom });
	await answering.say("Bonjour");
	await answering.run({ state: "delta", runId: "run-1", text: "Bonjour à toi. " });
	await answering.run({ state: "final", runId: "run-1" });
	assert.deepEqual(answering.log.failed, ["speech"]);
});

/** Streams that break in the first sentence, before or after it is heard. */
function breaking(heard, wholeClip) {
	const c = setup({
		synthesize: async (text) => ({ text }),
		wholeClip: async (text) => {
			c.log.whole.push(text);
			return wholeClip();
		},
	});
	c.log.whole = [];
	const play = c.speaker.play;
	c.speaker.play = async function (audio, began) {
		if (audio.text !== "Un matin calme.") return play.call(this, audio, began);
		if (heard) began();
		throw new Error("cut");
	};
	return c;
}

const TWO = { state: "delta", runId: "run-1", text: "Un matin calme. Un soir plus calme. " };

test("a stream broken before it is heard is asked again whole", async () => {
	const clip = new ArrayBuffer(8);
	const c = breaking(false, () => clip);
	await c.say("Raconte");
	await c.run(TWO);
	assert.deepEqual(c.log.whole, ["Un matin calme."]);
	assert.deepEqual(c.log.spoken, [clip, { text: "Un soir plus calme." }]);
	assert.deepEqual(c.log.failed, []);
	assert.equal(c.log.snapshot.state, "speaking");
});

test("a stream broken once heard goes on with the next sentence", async () => {
	const c = breaking(true, () => assert.fail("it would be said twice"));
	await c.say("Raconte");
	await c.run(TWO);
	await c.run({ state: "final", runId: "run-1" });
	assert.deepEqual(c.log.spoken, [{ text: "Un soir plus calme." }]);
	assert.deepEqual(c.log.failed, []);
	await c.finishPlaying();
	assert.equal(c.log.snapshot.state, "listening");
});

test("a whole clip that fails too ends the conversation with a notice", async () => {
	const c = breaking(false, () => {
		throw new Error("down");
	});
	await c.say("Raconte");
	await c.run(TWO);
	assert.deepEqual(c.log.failed, ["speech"]);
});

test("an answer stopped while its stream breaks is not asked again", async () => {
	let cut;
	const c = breaking(false, () => assert.fail("nobody waits for it"));
	c.speaker.play = () => new Promise((_, reject) => (cut = reject));
	await c.say("Raconte");
	await c.run(TWO);
	c.conversation.tap();
	cut(new Error("cut"));
	await settled();
	assert.deepEqual(c.log.whole, []);
	assert.deepEqual(c.log.failed, []);
});

test("a message that cannot be sent goes back to listening", async () => {
	const c = setup({
		send: async () => {
			throw new Error("offline");
		},
	});
	await c.say("Bonjour");
	assert.equal(c.log.snapshot.state, "listening");
	assert.deepEqual(c.log.failed, []);
});

test("a failed or stopped run goes back to listening", async () => {
	for (const state of ["error", "aborted"]) {
		const c = setup();
		await c.say("Bonjour");
		await c.run({ state, runId: "run-1" });
		assert.equal(c.log.snapshot.state, "listening");
	}
});

test("talking over the answer stops the speech still being made", async () => {
	const signals = [];
	const c = setup({
		synthesize: async (text, _language, signal) => {
			signals.push(signal);
			return text;
		},
	});
	await c.say("Raconte.");
	await c.run({ state: "delta", runId: "run-1", text: "Il était une fois un chat très curieux. " });
	assert.equal(signals.length, 1);
	assert.equal(signals[0].aborted, false);
	await c.say("Arrête.", "fr", 300);
	assert.equal(signals[0].aborted, true);
});

test("a typed message replaces the answer and is spoken", async () => {
	const c = await speaking();
	c.conversation.typed("Et à Lyon ?");
	await settled();
	assert.equal(c.log.sent.at(-1), "Et à Lyon ?");
	assert.deepEqual(c.log.aborted, ["run-1"]);
	await c.run({ state: "delta", runId: "run-2", text: "Il pleuvra à Lyon demain. " });
	assert.equal(c.log.spoken.at(-1), "Il pleuvra à Lyon demain.");
});

test("a muted microphone hears nothing, and the answer goes on", async () => {
	const c = await speaking();
	c.conversation.speech("start", null);
	assert.equal(c.speaker.paused, true);
	c.conversation.mute(true);
	assert.equal(c.log.deaf, true);
	assert.equal(c.speaker.paused, false);
	assert.equal(c.log.snapshot.state, "speaking");
	await c.run({ state: "final", runId: "run-1" });
	await c.finishPlaying();
	assert.equal(c.log.snapshot.state, "listening");
	assert.equal(c.log.snapshot.muted, true);
	c.conversation.mute(false);
	assert.equal(c.log.deaf, false);
});

test("a typed message still waiting when the conversation ends is handed over", async () => {
	const left = [];
	const c = setup({ transcribe: () => Promise.reject(new Error("down")), left: (text) => left.push(text) });
	c.conversation.speech("start", null);
	c.conversation.speech("end", new ArrayBuffer(0));
	c.conversation.typed("Et à Lyon ?");
	await settled();
	assert.deepEqual(c.log.failed, ["speech"]);
	assert.deepEqual(left, ["Et à Lyon ?"]);
	assert.deepEqual(c.log.sent, []);
});

test("the voice of Vesta is not sent when the microphone is turned off meanwhile", async () => {
	let transcript;
	let first = true;
	const c = setup({
		transcribe: () => {
			if (!first) return new Promise((resolve) => (transcript = resolve));
			first = false;
			return Promise.resolve({ text: "Quel temps fait-il ?", language: "fr" });
		},
	});
	await c.say("");
	await c.run({ state: "delta", runId: "run-1", text: "Il fait beau aujourd'hui à Paris. " });
	c.conversation.speech("start", null);
	c.conversation.speech("end", new ArrayBuffer(0));
	c.conversation.mute(true);
	transcript({ text: "Il fait beau aujourd'hui à Paris", language: "fr" });
	await settled();
	assert.deepEqual(c.log.sent, ["Quel temps fait-il ?"]);
	assert.deepEqual(c.log.aborted, []);
});

test("a sound that began before a typed message does not take its place", async () => {
	const c = await speaking();
	c.conversation.speech("start", null);
	c.conversation.typed("Et à Lyon ?");
	c.conversation.speech("end", new ArrayBuffer(0));
	await settled();
	assert.equal(c.log.sent.at(-1), "Et à Lyon ?");
	assert.equal(c.log.sent.length, 2);
	await c.say("Et à Nantes ?");
	assert.equal(c.log.sent.at(-1), "Et à Nantes ?");
});

test("after a cut, a turn whose run is over ends, and one still running goes on", async () => {
	const c = setup();
	await c.say("Question");
	assert.equal(c.log.snapshot.state, "thinking");
	await c.conversation.resumed(async () => true);
	assert.equal(c.log.snapshot.state, "thinking");
	await c.conversation.resumed(async () => false);
	assert.equal(c.log.snapshot.state, "listening");
});

test("after a cut, a message only just sent is left alone", async () => {
	const c = setup({ send: () => new Promise(() => undefined) });
	await c.say("Question");
	await c.conversation.resumed(async () => false);
	assert.equal(c.log.snapshot.state, "thinking");
});
