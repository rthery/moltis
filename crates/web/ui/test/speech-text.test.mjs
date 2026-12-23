import assert from "node:assert/strict";
import { test } from "node:test";
import { load } from "./load.mjs";

const { isEcho, SentenceStream, toSpeech } = await load("voice/speech-text.ts");

/** Feeds the text a few characters at a time, like a model does. */
function stream(text, size = 3) {
	const sentences = new SentenceStream();
	const out = [];
	for (let i = 0; i < text.length; i += size) out.push(...sentences.push(text.slice(i, i + size)));
	return [...out, ...sentences.flush()];
}

test("strips Markdown, links, code and emojis", () => {
	assert.equal(toSpeech("## Le **menu** du _soir_ 🍝"), "Le menu du soir");
	assert.equal(toSpeech("See [the album](https://visum.example.org/a/1)."), "See the album.");
	assert.equal(toSpeech("Go to https://example.org/x?y=1 now"), "Go to now");
	assert.equal(toSpeech("Use `snake_case_name` here"), "Use snake case name here");
	assert.equal(toSpeech("![photo](a.png)"), "");
	assert.equal(toSpeech("[[tts:voice=x]] Hello <b>you</b>"), "Hello you");
	assert.equal(toSpeech("| Jour | Repas |"), "Jour, Repas");
	assert.equal(toSpeech("|---|---|"), "");
	assert.equal(toSpeech("- [x](y)\n---"), "x");
	assert.equal(toSpeech("1. Du pain"), "Du pain");
	assert.equal(toSpeech("***"), "");
});

test("cuts complete sentences whatever the delta size", () => {
	const text = "Il fait beau aujourd'hui. Demain, il pleuvra toute la journée ! Tu veux sortir ce soir ?";
	const expected = [
		"Il fait beau aujourd'hui.",
		"Demain, il pleuvra toute la journée !",
		"Tu veux sortir ce soir ?",
	];
	for (const size of [1, 4, 200]) assert.deepEqual(stream(text, size), expected);
});

test("keeps abbreviations, initials and decimals whole", () => {
	assert.deepEqual(stream("Dr. Martin called M. Dupont at 3.5 km. He is fine now."), [
		"Dr. Martin called M. Dupont at 3.5 km.",
		"He is fine now.",
	]);
});

test("joins short sentences, except the first", () => {
	assert.deepEqual(stream("Oui. D'accord. Je m'en occupe tout de suite."), [
		"Oui.",
		"D'accord. Je m'en occupe tout de suite.",
	]);
});

test("starts early on a long first sentence", () => {
	const out = stream("Pour faire une bonne pâte à crêpes bien légère, mélange la farine et les œufs, puis le lait.");
	assert.equal(out[0], "Pour faire une bonne pâte à crêpes bien légère,");
	assert.equal(out.length, 2);
});

test("never speaks a code block, closed or not", () => {
	assert.deepEqual(stream("Voici la commande.\n```bash\nrm -rf x. y\n```\nEt voilà pour toi."), [
		"Voici la commande.",
		"Et voilà pour toi.",
	]);
	assert.deepEqual(stream("Look at this one.\n```js\nlet a = 1. b"), ["Look at this one."]);
});

test("never speaks the line that credits a source", () => {
	const answer = "La demande se fait en mairie.";
	for (const line of [
		"Source : https://www.service-public.gouv.fr/F1 (mis à jour le 2026-04-08)",
		"**Source :** [Service-Public. Carte d'identité](https://www.service-public.gouv.fr/F1), vue hier.",
		"*Sources: Open-Meteo. Météo-France.*",
	]) {
		assert.deepEqual(stream(`${answer}\n\n${line}`), [answer], line);
		assert.deepEqual(stream(`${answer}\n${line}\nBonne journée à toi.`), [answer, "Bonne journée à toi."], line);
	}
	assert.deepEqual(stream("La source de la Loire est au mont Gerbier-de-Jonc."), [
		"La source de la Loire est au mont Gerbier-de-Jonc.",
	]);
});

test("lists become one piece per line", () => {
	assert.deepEqual(stream("Il faut :\n1. De la farine\n2. Des œufs\n"), ["Il faut :", "De la farine", "Des œufs"]);
});

test("tells Vesta's echo from a person", () => {
	const spoken = "Bonjour, demain il fera beau à Paris avec quinze degrés.";
	assert.equal(isEcho("demain il fera beau", spoken, false), true);
	assert.equal(isEcho("Bon", spoken, false), true);
	assert.equal(isEcho("stop", spoken, false), false);
	assert.equal(isEcho("Non, plutôt à Lyon s'il te plaît", spoken, true), false);
	assert.equal(isEcho("Et demain à Paris, il y a quoi à voir ?", spoken, true), false);
	assert.equal(isEcho("", spoken, false), false);
});
