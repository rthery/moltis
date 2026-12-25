const { expect, test } = require("../base-test");
const { waitForChatRendered } = require("../helpers");

test.describe("Family mode: the sign-in ends", () => {
	test("the text being typed is back after signing in again", async ({ page }) => {
		let signedOut = false;
		let socket = null;
		await page.route("**/api/auth/status", (route) =>
			signedOut ? route.fulfill({ json: { authenticated: false } }) : route.continue(),
		);
		// The front door closes the socket with the session and refuses the next ones.
		await page.routeWebSocket(/\/ws\/chat/, (ws) => {
			if (signedOut) return ws.close();
			socket = ws;
			ws.connectToServer();
		});
		await page.route("**/auth/login?**", (route) => {
			signedOut = false;
			const next = new URL(route.request().url()).searchParams.get("next");
			return route.fulfill({ status: 303, headers: { location: next } });
		});
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		const input = page.locator("#chatInput");
		await input.fill("half a sentence");

		signedOut = true;
		await socket.close();
		const banner = page.locator("#familySessionBanner");
		await expect(banner).toContainText("You're signed out. Sign in again");
		await expect(input).toHaveValue("half a sentence");

		await banner.getByRole("button", { name: "Sign in" }).click();
		await waitForChatRendered(page);
		await expect(page).toHaveURL(/\/chats\/main$/);
		await expect(input).toHaveValue("half a sentence");
		await expect(banner).toHaveCount(0);
	});

	test("no service worker is registered", async ({ page }) => {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		expect(await page.evaluate(async () => (await navigator.serviceWorker.getRegistrations()).length)).toBe(0);
	});

	test("an unavailable instance shows as restarting until it answers", async ({ page }) => {
		let down = false;
		let socket = null;
		await page.route("**/api/auth/status", (route) => (down ? route.fulfill({ status: 503 }) : route.continue()));
		await page.routeWebSocket(/\/ws\/chat/, (ws) => {
			if (down) return ws.close();
			socket = ws;
			ws.connectToServer();
		});
		await page.goto("/chats/main");
		await waitForChatRendered(page);

		down = true;
		await socket.close();
		const banner = page.locator("#familySessionBanner");
		await expect(banner).toContainText("restarting");
		down = false;
		await expect(banner).toHaveCount(0, { timeout: 30_000 });
	});
});
