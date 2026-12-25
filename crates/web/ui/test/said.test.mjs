import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { saidUpTo } = await load("voice/said.ts");

const TEXT = "Demain, il fera beau à Paris. Prends quand même un pull. \u{1F9E5} À Lyon, il pleuvra.";

test("nothing is said at first", () => {
	assert.equal(saidUpTo(TEXT, []), 0);
});

test("the place follows the sentences in order", () => {
	assert.equal(TEXT.slice(0, saidUpTo(TEXT, ["Demain, il fera beau à Paris."])), "Demain, il fera beau à Paris");
	const all = ["Demain, il fera beau à Paris.", "Prends quand même un pull.", "À Lyon, il pleuvra."];
	assert.equal(saidUpTo(TEXT, all), TEXT.length - 1);
});

test("a sentence said twice is found twice, and one that is not written is passed over", () => {
	const text = "Oui. Bien sûr. Oui. Fin.";
	assert.equal(text.slice(0, saidUpTo(text, ["Oui.", "Touche ton choix.", "Bien sûr.", "Oui."])), "Oui. Bien sûr. Oui");
});

test("a capital that grows in lower case does not shift the place", () => {
	const text = "\u0130zmir est loin. Fin.";
	assert.equal(text.slice(0, saidUpTo(text, ["\u0130zmir est loin."])), "\u0130zmir est loin");
});
