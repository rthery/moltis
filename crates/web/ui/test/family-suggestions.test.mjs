import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { periodOf, suggestionsFor } = await load("family-suggestions.ts");

const ALL = ["visum", "odeum", "diarium", "nuntium", "tablinum", "online"];

test("the hour picks the period", () => {
	const periods = [0, 4, 5, 11, 12, 17, 18, 23].map(periodOf);
	assert.deepEqual(periods, [
		"evening",
		"evening",
		"morning",
		"morning",
		"afternoon",
		"afternoon",
		"evening",
		"evening",
	]);
});

test("suggestions fit the hour, three at most", () => {
	assert.deepEqual(suggestionsFor("morning", ALL, 2), ["mail", "today", "umbrella"]);
	assert.deepEqual(suggestionsFor("afternoon", ALL, 0), ["week", "dinner", "photos"]);
	assert.deepEqual(suggestionsFor("evening", ALL, 2), ["tomorrow", "playlists", "story"]);
});

test("a service the member does not have is never suggested", () => {
	assert.deepEqual(suggestionsFor("morning", [], 5), ["lunch", "remember"]);
	assert.deepEqual(suggestionsFor("evening", ["visum"], 0), ["story", "photos", "remember"]);
});
