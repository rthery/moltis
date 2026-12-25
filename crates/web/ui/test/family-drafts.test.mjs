import assert from "node:assert/strict";
import { beforeEach, test } from "node:test";
import { load } from "./load.mjs";

const DAY = 24 * 60 * 60_000;
let pages = 0;

class Storage {
	getItem(key) {
		return Object.hasOwn(this, key) ? this[key] : null;
	}
	setItem(key, value) {
		this[key] = String(value);
	}
	removeItem(key) {
		delete this[key];
	}
}

/** The page as `user` loads it, on the device all of them share. */
async function as(user) {
	globalThis.window = { __MOLTIS__: { family_mode: true, family: { user } } };
	const drafts = await load(`family-drafts.ts?${++pages}`);
	drafts.claimDevice();
	return drafts;
}

beforeEach(() => {
	globalThis.localStorage = new Storage();
});

test("each chat has its draft, and an empty one is dropped", async () => {
	const lea = await as("lea");
	lea.writeDraft("a", "one", 0);
	lea.writeDraft("b", "two", 2);
	assert.equal(lea.readDraft("a").text, "one");
	assert.equal(lea.readDraft("b").files, 2);
	lea.writeDraft("a", "", 0);
	assert.equal(lea.readDraft("a"), null);
});

test("the next person on the device sees nothing of the one before", async () => {
	const lea = await as("lea");
	lea.writeDraft("main", "for lea", 0);
	lea.addUnsent({ id: "1", key: "main", text: "cut", files: 0, at: Date.now() });
	lea.rememberNewChat("main");
	localStorage.setItem("moltis-chat-history", '["typed by lea"]');
	const tom = await as("tom");
	assert.equal(tom.readDraft("main"), null);
	assert.deepEqual(tom.listUnsent(), []);
	assert.equal(tom.unsentNewChat(), null);
	assert.equal(localStorage.getItem("moltis-chat-history"), null);
	tom.forgetMember();
	assert.equal((await as("lea")).readDraft("main").text, "for lea");
});

test("signing out leaves nothing, and nothing is written after", async () => {
	const lea = await as("lea");
	lea.writeDraft("main", "secret", 0);
	lea.addUnsent({ id: "1", key: "main", text: "secret", files: 0, at: Date.now() });
	lea.forgetMember();
	lea.writeDraft("main", "secret", 0);
	assert.ok(!JSON.stringify(localStorage).includes("secret"));
});

test("a private chat's draft stays in the page", async () => {
	const lea = await as("lea");
	lea.writeDraft("p", "sec", 0);
	lea.keepInMemory("p");
	assert.equal(lea.readDraft("p").text, "sec");
	assert.ok(!JSON.stringify(localStorage).includes("sec"));
	lea.writeDraft("p", "secret", 0);
	assert.equal(lea.readDraft("p").text, "secret");
	assert.ok(!JSON.stringify(localStorage).includes("secret"));
});

test("old and unreadable entries go, whoever they belong to", async () => {
	const at = (days) => JSON.stringify({ text: "x", files: 0, at: Date.now() - days * DAY });
	localStorage.setItem("vesta_draft:tom:old", at(31));
	localStorage.setItem("vesta_draft:tom:recent", at(29));
	localStorage.setItem("vesta_draft:main", "from before, without a name");
	localStorage.setItem("vesta_unsent:tom", "{");
	await as("lea");
	assert.deepEqual(
		Object.keys(localStorage).filter((key) => key !== "vesta_member"),
		["vesta_draft:tom:recent"],
	);
});

test("New chat goes back to the one with a draft, until it is sent", async () => {
	const lea = await as("lea");
	lea.rememberNewChat("session:1");
	assert.equal(lea.unsentNewChat(), null);
	lea.writeDraft("session:1", "half", 0);
	assert.equal(lea.unsentNewChat(), "session:1");
	lea.addUnsent({ id: "1", key: "session:1", text: "half", files: 0, at: Date.now() });
	assert.equal(lea.unsentNewChat(), null);
});
