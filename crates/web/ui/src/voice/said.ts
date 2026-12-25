// ── How far the spoken answer has come in the written one ────

const LETTER = /[\p{L}\p{N}]/u;

/** Letters and digits only, with the place of each in the text. */
function letters(text: string): { letters: string; at: number[] } {
	let out = "";
	const at: number[] = [];
	for (let i = 0; i < text.length; i++) {
		if (!LETTER.test(text[i])) continue;
		// A few capitals grow in lower case, which would shift the places.
		const lower = text[i].toLowerCase();
		out += lower.length === 1 ? lower : text[i];
		at.push(i);
	}
	return { letters: out, at };
}

/** End in `text` of the last of `sentences`, spoken in order. Formatting and links may differ. */
export function saidUpTo(text: string, sentences: readonly string[]): number {
	const written = letters(text);
	let from = 0;
	for (const sentence of sentences) {
		const spoken = letters(sentence).letters;
		const found = spoken ? written.letters.indexOf(spoken, from) : -1;
		if (found >= 0) from = found + spoken.length;
	}
	return from === 0 ? 0 : written.at[from - 1] + 1;
}
