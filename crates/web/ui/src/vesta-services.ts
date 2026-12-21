// ── Vesta front door: connected services ─────────────────────
// Endpoints served by the Penates front door (crates/vesta); contract in PEN-231 comment #281.

export type ServiceState = "on" | "off" | "reconnect";
export type ServiceAction = "off" | "on" | "reconnect";

export interface VestaService {
	/** MCP server name in the instance config. */
	name: string;
	label: string;
	description: string | null;
	glyph: string | null;
	state: ServiceState;
}

/** What the front door asked for after an action. */
export type ActionOutcome = { kind: "done" } | { kind: "redirect"; url: string };

export const SERVICES_URL = "/_vesta/services";
const CSRF_HEADERS: Readonly<Record<string, string>> = { "X-Vesta-Request": "1" };
const POLL_MS = 1000;
const WAIT_TIMEOUT_MS = 60_000;

function isState(value: unknown): value is ServiceState {
	return value === "on" || value === "off" || value === "reconnect";
}

function optionalText(value: unknown): string | null {
	return typeof value === "string" && value.trim() ? value : null;
}

export function parseService(raw: unknown): VestaService | null {
	if (!(raw && typeof raw === "object")) return null;
	const obj = raw as Record<string, unknown>;
	if (typeof obj.name !== "string" || !obj.name || !isState(obj.state)) return null;
	return {
		name: obj.name,
		label: optionalText(obj.label) || obj.name,
		description: optionalText(obj.description),
		glyph: optionalText(obj.glyph),
		state: obj.state,
	};
}

/** Lists the user's services; throws when the front door does not answer. */
export async function listServices(): Promise<VestaService[]> {
	const res = await fetch(SERVICES_URL, { credentials: "same-origin", headers: { Accept: "application/json" } });
	if (!res.ok) throw new Error(`services list failed: ${res.status}`);
	const body: unknown = await res.json();
	if (!Array.isArray(body)) throw new Error("services list is not an array");
	const services: VestaService[] = [];
	for (const raw of body) {
		const svc = parseService(raw);
		if (svc) services.push(svc);
	}
	return services;
}

function redirectTarget(body: unknown): string | null {
	if (!(body && typeof body === "object")) return null;
	const url = (body as Record<string, unknown>).location;
	if (typeof url !== "string") return null;
	try {
		const parsed = new URL(url, window.location.href);
		return parsed.protocol === "https:" || parsed.protocol === "http:" ? parsed.href : null;
	} catch {
		return null;
	}
}

/** Local path of the current page, where the front door lands the user after signing in. */
function currentPath(): string {
	return `${window.location.pathname}${window.location.search}`;
}

/**
 * Turns a service off (`done`, the instance restarts), or on and reconnect
 * (`redirect` to Atrium's sign-in, back to `next` afterwards).
 */
export async function serviceAction(name: string, action: ServiceAction, next = currentPath()): Promise<ActionOutcome> {
	const query = action === "off" ? "" : `?next=${encodeURIComponent(next)}`;
	const res = await fetch(`${SERVICES_URL}/${encodeURIComponent(name)}/${action}${query}`, {
		method: "POST",
		credentials: "same-origin",
		headers: CSRF_HEADERS,
	});
	if (res.status === 204) return { kind: "done" };
	if (res.ok) {
		const url = redirectTarget(await res.json().catch(() => null));
		if (url) return { kind: "redirect", url };
		return { kind: "done" };
	}
	throw new Error(`service ${action} failed: ${res.status}`);
}

/** The state a service reaches once `action` has taken effect. */
export function stateAfter(action: ServiceAction): ServiceState {
	return action === "off" ? "off" : "on";
}

function delay(ms: number): Promise<void> {
	return new Promise((resolve) => setTimeout(resolve, ms));
}

/** Polls through the instance restart until `name` reads `want`; false on timeout. */
export async function waitForState(
	name: string,
	want: ServiceState,
	timeoutMs = WAIT_TIMEOUT_MS,
	pollMs = POLL_MS,
): Promise<VestaService[] | null> {
	const deadline = Date.now() + timeoutMs;
	while (Date.now() < deadline) {
		try {
			const services = await listServices();
			if (services.find((s) => s.name === name)?.state === want) return services;
		} catch {
			// The instance or the front door is restarting.
		}
		await delay(pollMs);
	}
	return null;
}

export type RunResult = { kind: "settled"; services: VestaService[] } | { kind: "redirect" } | { kind: "timeout" };

/** Runs an action and waits for it to settle; follows a sign-in redirect when asked. Throws if refused. */
export async function runServiceAction(name: string, action: ServiceAction): Promise<RunResult> {
	const outcome = await serviceAction(name, action);
	if (outcome.kind === "redirect") {
		window.location.assign(outcome.url);
		return { kind: "redirect" };
	}
	const services = await waitForState(name, stateAfter(action));
	return services ? { kind: "settled", services } : { kind: "timeout" };
}
