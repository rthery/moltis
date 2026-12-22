const { expect, test } = require("../base-test");
const { expectRpcOk, waitForWsConnected, watchPageErrors } = require("../helpers");

const VISUM = "https://visum.example.org";
const PIXEL = Buffer.from(
	"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mN8/5+hHgAHggJ/PchI7wAAAABJRU5ErkJggg==",
	"base64",
);

const photo = (n) => ({
	thumbnail: `${VISUM}/api/assets/${n}/thumbnail`,
	url: `${VISUM}/?asset=${n}`,
	alt: `Photo ${n} <b>x</b>`,
});

async function runTool(page, id, result) {
	const event = (state, extra) => ({
		event: "chat",
		payload: {
			sessionKey: "main",
			state,
			runId: "e2e-photos",
			toolCallId: id,
			toolName: "mcp__visum__photos_search",
			...extra,
		},
	});
	await expectRpcOk(page, "system-event", event("tool_call_start", { arguments: {} }));
	await expectRpcOk(page, "system-event", event("tool_call_end", { success: true, result }));
}

async function answer(page, text) {
	await expectRpcOk(page, "system-event", {
		event: "chat",
		payload: { sessionKey: "main", state: "final", runId: "e2e-photos", text },
	});
	return page.locator(".msg.assistant", { hasText: text });
}

test.describe("Family photo strip", () => {
	let errors;

	test.beforeEach(async ({ page }) => {
		errors = watchPageErrors(page);
		await page.route(`${VISUM}/**`, (route) => route.fulfill({ contentType: "image/png", body: PIXEL }));
		await page.goto("/chats/main");
		await waitForWsConnected(page);
		// Tool events are dropped while the session is still loading.
		await expect(page.locator("#welcomeCard")).toBeVisible();
	});

	test("a search result shows six tiles with the rest and the search link", async ({ page }) => {
		const items = Array.from({ length: 8 }, (_, i) => photo(i + 1));
		const searchUrl = `${VISUM}/search?q=beach`;
		await runTool(page, "e2e-strip", { total: 25, items, search_url: searchUrl });
		await expect(page.locator(".family-tool-label")).toHaveText(/ \u00b7 25 results$/);
		const msg = await answer(page, "Found your beach photos.");

		const tiles = msg.locator(".family-photo");
		await expect(tiles).toHaveCount(5);
		await expect(tiles.first()).toHaveAttribute("href", `${VISUM}/?asset=1`);
		await expect(tiles.first()).toHaveAttribute("rel", "noopener noreferrer");
		await expect(tiles.first().locator("img")).toHaveAttribute("alt", "Photo 1 <b>x</b>");
		await expect(msg.locator("b")).toHaveCount(0);
		// Loads only if the page's img-src lists the origin.
		await expect
			.poll(() =>
				tiles
					.first()
					.locator("img")
					.evaluate((img) => img.naturalWidth),
			)
			.toBe(1);
		await expect(msg.locator(".family-photo-more")).toHaveText("+20");
		await expect(msg.getByRole("link", { name: "See all in Visum" })).toHaveAttribute("href", searchUrl);
		expect(errors).toEqual([]);
	});

	test("wrapped structured content drops unlisted and non-HTTPS items", async ({ page }) => {
		const items = [
			photo(1),
			{ ...photo(2), thumbnail: "https://evil.example.com/t.jpg" },
			{ ...photo(3), url: "javascript:alert(1)" },
			{ ...photo(4), url: "http://visum.example.org/?asset=4" },
		];
		await runTool(page, "e2e-unsafe", {
			structuredContent: { items, search_url: "https://evil.example.com/search" },
			content: [{ type: "text", text: "4 photos" }],
		});
		await expect(page.locator(".family-tool-label")).toHaveText(/ \u00b7 4 results$/);
		const msg = await answer(page, "Here is one.");

		await expect(msg.locator(".family-photo")).toHaveCount(1);
		await expect(msg.locator(".family-photo-more")).toHaveText("+3");
		await expect(msg.locator(".family-photos a")).toHaveCount(1);
		expect(errors).toEqual([]);
	});

	test("a result without media leaves the answer as before", async ({ page }) => {
		await runTool(page, "e2e-plain", { items: [{ id: 1, name: "Summer" }], total: 1 });
		const msg = await answer(page, "You have one album.");

		await expect(msg.locator(".msg-action-bar")).toBeVisible();
		await expect(msg.locator(".family-photos")).toHaveCount(0);
		expect(errors).toEqual([]);
	});
});
