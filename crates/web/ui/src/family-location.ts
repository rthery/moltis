// ── Vesta family UI: where the user is, for the weather ─────
// Off until the person turns it on, on this device. The Penates app sends its own. The front door keeps the nearest town
// for a short time (crates/vesta, Penates PEN-586); the instance never gets the point.
import { familyUserName } from "./family-chats";

const URL = "/_vesta/location";
const HEADERS: Readonly<Record<string, string>> = { "X-Vesta-Request": "1" };
/** Kept while the front door may still know a place this device sent. */
const SENT_KEY = "vesta_location_sent";
const REFRESH_MS = 10 * 60_000;
const OPTIONS: Readonly<PositionOptions> = {
	enableHighAccuracy: false,
	maximumAge: REFRESH_MS,
	timeout: 15_000,
};

let open = false;
let asking = false;
let sentAt = 0;

function ownKey(): string {
	return `vesta_location:${familyUserName()}`;
}

export function locationOn(): boolean {
	return localStorage.getItem(ownKey()) === "1";
}

function position(): Promise<GeolocationPosition> {
	return new Promise((resolve, reject) => navigator.geolocation.getCurrentPosition(resolve, reject, OPTIONS));
}

function refused(error: unknown): boolean {
	return (error as GeolocationPositionError | null)?.code === 1;
}

/** About a kilometre: enough for a town. */
function rounded(degrees: number): number {
	return Math.round(degrees * 100) / 100;
}

async function send({ coords }: GeolocationPosition): Promise<void> {
	localStorage.setItem(SENT_KEY, "1");
	const res = await fetch(URL, {
		method: "POST",
		credentials: "same-origin",
		headers: { ...HEADERS, "Content-Type": "application/json" },
		body: JSON.stringify({ latitude: rounded(coords.latitude), longitude: rounded(coords.longitude) }),
	});
	if (!res.ok) return;
	sentAt = Date.now();
	// Turned off while the place was on its way.
	if (!locationOn()) await forget();
}

async function forget(): Promise<void> {
	sentAt = 0;
	if (localStorage.getItem(SENT_KEY) === null) return;
	const res = await fetch(URL, { method: "DELETE", credentials: "same-origin", headers: HEADERS });
	if (res.ok) localStorage.removeItem(SENT_KEY);
}

/** Sends the place when a chat is open and shown, at most every ten minutes. */
export async function refreshLocation(): Promise<void> {
	if (!open || asking || document.hidden) return;
	asking = true;
	try {
		if (!locationOn()) await forget();
		else if (Date.now() - sentAt >= REFRESH_MS) await send(await position());
	} catch (error) {
		// Taken back in the browser: the switch must not say on.
		if (refused(error)) {
			localStorage.removeItem(ownKey());
			await forget().catch(() => undefined);
		}
	} finally {
		asking = false;
	}
}

/** Turns the switch, asking the browser for permission first. False when it was refused. */
export async function setLocation(on: boolean): Promise<boolean> {
	if (!on) {
		localStorage.removeItem(ownKey());
		await forget().catch(() => undefined);
		return true;
	}
	try {
		const place = await position();
		localStorage.setItem(ownKey(), "1");
		await send(place).catch(() => undefined);
	} catch (error) {
		if (refused(error)) return false;
		localStorage.setItem(ownKey(), "1");
	}
	return true;
}

function onChange(): void {
	void refreshLocation();
}

export function mountFamilyLocation(): void {
	open = true;
	document.addEventListener("visibilitychange", onChange);
	onChange();
}

export function unmountFamilyLocation(): void {
	open = false;
	document.removeEventListener("visibilitychange", onChange);
}
