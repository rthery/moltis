// ── Streamed answer text to speakable sentences ──────────────

/** Past this length the first piece may end at a comma, so the first sound comes sooner. */
const FIRST_CLAUSE_MIN = 40;
/** Later pieces only break at a comma when they get this long. */
const CLAUSE_MIN = 220;
/** Shorter sentences wait for the next one; tiny clips sound choppy. */
const SENTENCE_MIN = 16;

const ABBREVIATION =
	/(?:^|[\s(])(?:m|mr|mrs|ms|mme|mlle|dr|st|ste|no|vs|env|ex|p|pp|art|cf|e\.g|i\.e|c\.-à-d|\p{Lu})\.$/iu;
const LIST_NUMBER = /(?:^|\n)\s*\d+\.$/;
const SENTENCE_END = /[.!?…]+["'”’»)*_\]]*(?=\s)|\n/gu;
const CLAUSE_END = /[,;:](?=\s)/g;
const FENCE = "```";
/** A line that credits a source: written, never read aloud. */
const SOURCE_LINE = /(?<=^|\n)[\s*_>-]*sources?[*_]*\s*[:：]/iu;

/** Plain words for the speech server: no Markdown, links, code or emojis. */
export function toSpeech(markdown: string): string {
	const text = markdown
		.replace(/```[\s\S]*?(?:```|$)/g, " ")
		.replace(/\[\[[^\]]*\]\]/g, " ")
		.replace(/!\[[^\]]*\]\([^)]*\)/g, " ")
		.replace(/\[([^\]]+)\]\([^)]*\)/g, "$1")
		.replace(/<https?:[^>]*>|https?:\/\/[^\s)]+|\bwww\.[^\s)]+/gi, " ")
		.replace(/<\/?[a-z][^>]*>/gi, " ")
		.replace(/^\s*\|?[\s:|-]*-{3,}[\s:|-]*$/gm, " ")
		.replace(/^\s*(?:#{1,6}\s+|>\s?|[-*+•]\s+|\d+[.)]\s+)+/gm, "")
		.replace(/^\s*\|(.*)\|\s*$/gm, (_row, cells: string) =>
			cells
				.split("|")
				.map((cell) => cell.trim())
				.filter(Boolean)
				.join(", "),
		)
		.replace(/[*`~]+/g, "")
		.replace(/(\p{L}|\p{N})_+(?=\p{L}|\p{N})/gu, "$1 ")
		.replace(/_+/g, "")
		.replace(/\p{Extended_Pictographic}|\p{Regional_Indicator}|\uFE0F|\u200D/gu, "")
		.replace(/\s+/g, " ")
		.replace(/\(\s*\)/g, "")
		.replace(/\s+([.,])/g, "$1")
		.trim();
	return /[\p{L}\p{N}]/u.test(text) ? text : "";
}

/** Cuts streamed deltas into sentences, in order, as soon as each one is complete. */
export class SentenceStream {
	private buffer = "";
	private started = false;

	push(delta: string): string[] {
		this.buffer += delta;
		return this.drain(false);
	}

	/** The rest of the text, at the end of the answer or before a tool runs. */
	flush(): string[] {
		return this.drain(true);
	}

	private drain(end: boolean): string[] {
		const out: string[] = [];
		this.dropCode(end);
		this.dropSource(end);
		for (let cut = this.nextCut(); cut > 0; cut = this.nextCut()) {
			this.emit(this.buffer.slice(0, cut), out);
			this.buffer = this.buffer.slice(cut);
		}
		if (end) {
			this.emit(this.buffer, out);
			this.buffer = "";
		}
		return out;
	}

	private emit(raw: string, out: string[]): void {
		const text = toSpeech(raw);
		if (!text) return;
		this.started = true;
		out.push(text);
	}

	private dropCode(end: boolean): void {
		for (;;) {
			const open = this.buffer.indexOf(FENCE);
			if (open < 0) return;
			const close = this.buffer.indexOf(FENCE, open + FENCE.length);
			if (close < 0) {
				if (end) this.buffer = this.buffer.slice(0, open);
				return;
			}
			this.buffer = `${this.buffer.slice(0, open)}\n${this.buffer.slice(close + FENCE.length)}`;
		}
	}

	private dropSource(end: boolean): void {
		for (;;) {
			const line = SOURCE_LINE.exec(this.buffer);
			if (!line) return;
			const close = this.buffer.indexOf("\n", line.index + line[0].length);
			if (close < 0) {
				if (end) this.buffer = this.buffer.slice(0, line.index);
				return;
			}
			this.buffer = this.buffer.slice(0, line.index) + this.buffer.slice(close + 1);
		}
	}

	/** End of the next piece in `buffer`, or 0 when it is not complete yet. */
	private nextCut(): number {
		// Unfinished code or source line: what comes before may go.
		const open = [this.buffer.indexOf(FENCE), this.buffer.search(SOURCE_LINE)].filter((at) => at >= 0);
		const ready = this.buffer.slice(0, Math.min(this.buffer.length, ...open));
		return this.sentenceCut(ready) || this.clauseCut(ready);
	}

	private sentenceCut(ready: string): number {
		for (const match of ready.matchAll(SENTENCE_END)) {
			const cut = match.index + match[0].length;
			if (match[0] === "\n") return cut;
			const piece = ready.slice(0, cut);
			if (ABBREVIATION.test(piece) || LIST_NUMBER.test(piece)) continue;
			if (!this.started || piece.trim().length >= SENTENCE_MIN) return cut;
		}
		return 0;
	}

	private clauseCut(ready: string): number {
		const min = this.started ? CLAUSE_MIN : FIRST_CLAUSE_MIN;
		for (const match of ready.matchAll(CLAUSE_END)) {
			if (match.index >= min) return match.index + 1;
		}
		return 0;
	}
}

function letters(text: string): string {
	return text
		.normalize("NFD")
		.toLowerCase()
		.replace(/[^\p{L}\p{N}]/gu, "");
}

/** Share of the letter triples of `heard` that also appear in `spoken`, 0 to 1. */
function overlap(heard: string, spoken: string): number {
	if (heard.length < 3) return spoken.includes(heard) ? 1 : 0;
	const triples = new Set<string>();
	for (let i = 0; i + 3 <= spoken.length; i++) triples.add(spoken.slice(i, i + 3));
	let hits = 0;
	const total = heard.length - 2;
	for (let i = 0; i < total; i++) if (triples.has(heard.slice(i, i + 3))) hits++;
	return hits / total;
}

/**
 * True when the microphone picked up Vesta's own voice. `continued` says the sound
 * went on after playback paused, which an echo cannot do.
 */
export function isEcho(heard: string, spoken: string, continued: boolean): boolean {
	const a = letters(heard);
	if (!a) return false;
	return overlap(a, letters(spoken)) >= (continued ? 0.85 : 0.5);
}
