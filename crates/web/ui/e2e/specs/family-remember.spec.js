const { expect, test } = require("../base-test");
const { expectRpcOk, sendRpcFromPage, waitForChatRendered, watchPageErrors } = require("../helpers");

const FACT = "Tom <b>has</b> his mock exam on 14 January";

/** Answers `family.remember` with `answer.now` and passes the rest on. */
async function mockRemember(page, answer) {
	const asked = [];
	await page.routeWebSocket(/\/ws\//, (ws) => {
		const server = ws.connectToServer();
		ws.onMessage((message) => {
			const frame = JSON.parse(message);
			if (frame.method !== "family.remember") return server.send(message);
			asked.push(frame.params);
			ws.send(JSON.stringify({ type: "res", id: frame.id, ...answer.now }));
		});
	});
	return asked;
}

function reply(page, messageIndex, extra) {
	return expectRpcOk(page, "system-event", {
		event: "chat",
		payload: { sessionKey: "main", state: "final", text: `Good luck ${messageIndex}`, messageIndex, ...extra },
	});
}

test.describe("Family: the offer to remember", () => {
	test.use({ viewport: { width: 390, height: 700 } });

	test("one tap saves the fact, a failure can be tapped again", async ({ page }) => {
		const errors = watchPageErrors(page);
		const answer = { now: { ok: false, error: { code: "UNAVAILABLE", message: "no" } } };
		const asked = await mockRemember(page, answer);
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await expectRpcOk(page, "chat.clear", {});

		await reply(page, 999901, { runId: "plain" });
		await expect(page.locator("#messages .msg.assistant").last()).toContainText("Good luck 999901");
		await expect(page.locator(".family-offer")).toHaveCount(0);

		await reply(page, 999902, { runId: "run-1", rememberOffer: FACT });
		const chip = page.locator(".family-offer button");
		await expect(chip).toHaveText(`Remember: \u201c${FACT}\u201d`);
		await expect(chip.locator("b")).toHaveCount(0);
		expect((await chip.boundingBox()).height).toBeGreaterThanOrEqual(44);
		expect(asked).toEqual([]);

		await chip.click();
		await expect(chip).toBeEnabled();
		expect(asked).toEqual([{ sessionKey: "main", runId: "run-1" }]);

		answer.now = { ok: true, payload: { content: `${FACT} (noted 2026-12-24)` } };
		await chip.click();
		await expect(page.locator("#messages .family-memory .family-tool-label")).toHaveText("Saved to your memories");
		await expect(chip).toHaveCount(0);
		expect(asked).toHaveLength(2);
		const wide = await page.evaluate(() => document.documentElement.scrollWidth > window.innerWidth);
		expect(wide).toBe(false);
		expect(errors).toEqual([]);
	});

	test("a second tab's tap says it is saved", async ({ page }) => {
		await mockRemember(page, { now: { ok: true, payload: { alreadySaved: true } } });
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await expectRpcOk(page, "chat.clear", {});
		await reply(page, 999903, { runId: "run-2", rememberOffer: FACT });
		const chip = page.locator(".family-offer button");
		await chip.click();
		await expect(page.locator("#messages .family-memory .family-tool-label")).toHaveText("Saved to your memories");
		await expect(page.locator("#messages .family-memory")).toHaveAttribute("data-content", FACT);
		await expect(chip).toHaveCount(0);
	});

	test("the server saves nothing it did not offer", async ({ page }) => {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		const before = await expectRpcOk(page, "memory.list", {});
		for (const params of [{ sessionKey: "main", runId: "made-up", content: "x" }, { sessionKey: "main" }, {}]) {
			const res = await sendRpcFromPage(page, "family.remember", params);
			expect(res.ok).toBe(false);
		}
		const after = await expectRpcOk(page, "memory.list", {});
		expect(after.payload.entries).toEqual(before.payload.entries);
	});
});
