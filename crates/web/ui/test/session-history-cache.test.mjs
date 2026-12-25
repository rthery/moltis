import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const photo = (historyIndex) => ({ role: "user", historyIndex, content: "x".repeat(4 << 20) });

test("a chat with large photos is kept whole, the oldest other chats make room", async () => {
	globalThis.window = globalThis;
	globalThis.document = { documentElement: {}, addEventListener() {}, getElementById: () => null };
	globalThis.localStorage = { getItem: (key) => (key === "moltis-session" ? "open" : null), setItem() {}, removeItem() {} };
	const cache = await load("stores/session-history-cache.ts");
	cache.replaceSessionHistory("old", [photo(0)]);
	const open = [0, 1, 2, 3].map(photo);
	cache.replaceSessionHistory("open", open);
	assert.equal(cache.getSessionHistory("open").length, 4);
	assert.equal(cache.getSessionHistory("old"), null);
	cache.upsertSessionHistoryMessage("old", { role: "assistant", content: "late" }, 1);
	assert.equal(cache.getSessionHistory("old"), null);
	cache.upsertSessionHistoryMessage("open", { role: "assistant", content: "read" }, 4);
	assert.equal(cache.getSessionHistory("open").length, 5);
});
