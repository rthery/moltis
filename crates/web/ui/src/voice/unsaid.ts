// ── The part of the answer that was not heard yet, in grey ───

import { saidUpTo } from "./said";

const NAME = "vesta-unsaid";
const NOT_ANSWER = ".msg-reasoning, .msg-action-bar, .msg-model-footer";

interface Saying {
	readonly text: string;
	/** On the player's clock. */
	readonly at: number;
}

/** Text nodes of the messages Vesta wrote since the last one of the user. */
function answerNodes(box: HTMLElement): Text[] {
	const nodes: Text[] = [];
	for (let el = box.lastElementChild; el && !el.matches(".msg.user"); el = el.previousElementSibling) {
		if (!el.matches(".msg.assistant:not(.thinking)")) continue;
		const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
		const own: Text[] = [];
		while (walker.nextNode()) {
			const node = walker.currentNode as Text;
			if (!node.parentElement?.closest(NOT_ANSWER)) own.push(node);
		}
		nodes.unshift(...own);
	}
	return nodes;
}

/** Does nothing in a browser without the CSS highlight API: the answer is then never grey. */
export class Unsaid {
	private readonly sayings: Saying[] = [];
	private heard = 0;
	private frame = 0;

	constructor(private readonly box: () => HTMLElement | null) {}

	/** No answer is being spoken. */
	reset(): void {
		this.sayings.length = 0;
		this.heard = 0;
		this.clear();
	}

	add(text: string, at: number): void {
		this.sayings.push({ text, at });
	}

	/** The player's clock moved. */
	tick(now: number): void {
		let heard = this.heard;
		while (heard < this.sayings.length && this.sayings[heard].at <= now) heard++;
		if (heard === this.heard) return;
		this.heard = heard;
		this.draw();
	}

	/** After the page wrote more of the answer. */
	changed(): void {
		if (this.frame) return;
		this.frame = requestAnimationFrame(() => {
			this.frame = 0;
			this.draw();
		});
	}

	private clear(): void {
		cancelAnimationFrame(this.frame);
		this.frame = 0;
		if (typeof Highlight !== "undefined") CSS.highlights.delete(NAME);
	}

	private draw(): void {
		const box = this.box();
		if (typeof Highlight === "undefined" || !box) return;
		const nodes = answerNodes(box);
		const last = nodes.at(-1);
		if (!last) return;
		const said = this.sayings.slice(0, this.heard).map((saying) => saying.text);
		let left = saidUpTo(nodes.map((node) => node.data).join(""), said);
		let first = 0;
		while (first < nodes.length - 1 && left >= nodes[first].length) left -= nodes[first++].length;
		const range = document.createRange();
		range.setStart(nodes[first], Math.min(left, nodes[first].length));
		range.setEnd(last, last.length);
		CSS.highlights.set(NAME, new Highlight(range));
	}
}
