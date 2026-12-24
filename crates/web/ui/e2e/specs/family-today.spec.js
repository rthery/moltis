const { expect, test } = require("../base-test");
const { expectPageContentMounted, watchPageErrors } = require("../helpers");

const TITLE = '<img src=x onerror="window.pwned=1"><b>Dentist</b>';

const MORNING = {
	events: [
		{ day: "today", when: { kind: "now" }, title: "School run" },
		{ day: "today", when: { kind: "at", time: "11:00" }, title: "Bank call", place: "Main street" },
		{ day: "tomorrow", when: { kind: "at", time: "09:30" }, title: TITLE },
	],
	more: 2,
	weather: [{ day: "today", sky: "rain", town: "Lyon", range: [3, 8], wet: ["15:00"] }],
	unread: 4,
	unread_capped: false,
};

const EVENING = {
	events: [{ day: "tomorrow", when: { kind: "allDay" }, title: "Holiday" }],
	more: 0,
	weather: [{ day: "tomorrow", sky: "snow", town: "Lyon", range: [-2, 2], wet: [] }],
	unread: 0,
	unread_capped: false,
};

/** Answers `family.today` with `answer.now`; null is an error, undefined is silence. */
async function mockToday(page, answer) {
	const asked = [];
	await page.routeWebSocket(/\/ws\//, (ws) => {
		const server = ws.connectToServer();
		ws.onMessage((message) => {
			const frame = JSON.parse(message);
			if (frame.method !== "family.today") return server.send(message);
			asked.push(frame.params);
			if (answer.now === undefined) return;
			const reply = answer.now
				? { ok: true, payload: answer.now }
				: { ok: false, error: { code: "UNAVAILABLE", message: "no" } };
			ws.send(JSON.stringify({ type: "res", id: frame.id, ...reply }));
		});
	});
	return asked;
}

const rows = (page) => page.locator(".family-today .family-service");

test.describe("Family welcome: the day", () => {
	test.use({ viewport: { width: 390, height: 600 } });

	test("morning, then evening when the page comes back", async ({ page }) => {
		const errors = watchPageErrors(page);
		await page.clock.setFixedTime(new Date("2026-12-21T08:10:00"));
		const answer = { now: MORNING };
		const asked = await mockToday(page, answer);
		await page.goto("/chats/main");
		await expect(rows(page).locator(".family-service-text")).toHaveText([
			"School runNow",
			"Bank callToday at 11:00 \u00b7 Main street",
			`${TITLE}Tomorrow at 09:30`,
			"2 more events by tomorrow evening",
			"Rain, 3 to 8 \u00b0CToday \u00b7 Lyon \u00b7 rain around 15:00",
			"4 unread emails",
		]);
		await expect(page.locator(".family-welcome-title")).toBeInViewport();
		await expect(rows(page).first()).toBeInViewport();
		await expect(page.locator(".family-today :is(img, b)")).toHaveCount(0);
		expect(await page.evaluate(() => window.pwned)).toBeUndefined();
		await expect(page.locator(".family-welcome-title")).toHaveText(/^Good morning/);
		await expect(page.locator(".family-chip").first()).toHaveText("An idea for lunch?");
		expect(asked[0]).toEqual({ sessionKey: "main" });

		answer.now = EVENING;
		await page.clock.setFixedTime(new Date("2026-12-21T20:10:00"));
		await page.evaluate(() => document.dispatchEvent(new Event("visibilitychange")));
		await expect(rows(page).locator(".family-service-text")).toHaveText([
			"HolidayAll day tomorrow",
			"Snow, -2 to 2 \u00b0CTomorrow \u00b7 Lyon",
		]);
		await expect(page.locator(".family-welcome-title")).toHaveText(/^Good evening/);
		await expect(page.locator(".family-chip").first()).toHaveText("Tell me a short story");
		const wide = await page.evaluate(() => document.documentElement.scrollWidth > window.innerWidth);
		expect(wide).toBe(false);
		expect(errors).toEqual([]);
	});

	for (const [name, now] of [
		["silence", undefined],
		["an error", null],
		["nothing to say", { more: 0, weather: [], unread_capped: false }],
	]) {
		test(`${name} leaves the plain screen`, async ({ page }) => {
			const asked = await mockToday(page, { now });
			await page.goto("/chats/main");
			await expect.poll(() => asked.length).toBeGreaterThan(0);
			await expectPageContentMounted(page);
			await expect(page.locator(".family-welcome .family-service")).toHaveCount(2);
			await expect(page.locator(".family-chip").first()).toBeVisible();
			await expect(page.locator(".family-today")).toHaveCount(0);
			await page.locator("#chatInput").fill("Hello");
			await expect(page.locator("#chatInput")).toHaveValue("Hello");
		});
	}
});
