// ── Vesta: what the welcome screen proposes, by hour and by service (PEN-681) ──

export type Period = "morning" | "afternoon" | "evening";

export type Suggestion =
	| "mail"
	| "today"
	| "umbrella"
	| "lunch"
	| "remember"
	| "week"
	| "dinner"
	| "photos"
	| "document"
	| "tomorrow"
	| "playlists"
	| "story";

const MAX = 3;

/** Null needs no service. */
const BY_PERIOD: Record<Period, [server: string | null, Suggestion][]> = {
	morning: [
		["nuntium", "mail"],
		["diarium", "today"],
		["online", "umbrella"],
		[null, "lunch"],
		["visum", "photos"],
		[null, "remember"],
	],
	afternoon: [
		["nuntium", "mail"],
		["diarium", "week"],
		[null, "dinner"],
		["visum", "photos"],
		["tablinum", "document"],
		[null, "remember"],
	],
	evening: [
		["diarium", "tomorrow"],
		["odeum", "playlists"],
		[null, "story"],
		["visum", "photos"],
		[null, "remember"],
	],
};

export function periodOf(hour: number): Period {
	if (hour >= 5 && hour < 12) return "morning";
	return hour >= 12 && hour < 18 ? "afternoon" : "evening";
}

/** `servers` are the member's MCP servers that are on. */
export function suggestionsFor(period: Period, servers: string[], unread: number): Suggestion[] {
	return BY_PERIOD[period]
		.filter(([server, name]) => (server === null || servers.includes(server)) && (name !== "mail" || unread > 0))
		.slice(0, MAX)
		.map(([, name]) => name);
}
