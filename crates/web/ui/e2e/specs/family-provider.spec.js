const http = require("node:http");
const { expect, test } = require("../base-test");
const { expectRpcOk, waitForChatRendered } = require("../helpers");

function chunk(delta, finish) {
	const choices = [{ index: 0, delta, finish_reason: finish }];
	return `data: ${JSON.stringify({ id: "1", object: "chat.completion.chunk", choices })}\n\n`;
}

const ANSWER = `${chunk({ role: "assistant", content: "from the big one" }, null)}${chunk({}, "stop")}data: [DONE]\n\n`;

/** The second machine: lists its model and gives every chat the same answer. */
function startHelper() {
	const asked = [];
	const server = http.createServer((req, res) => {
		if (req.method === "GET") {
			res.setHeader("content-type", "application/json");
			res.end('{"object":"list","data":[{"id":"big","object":"model"}]}');
			return;
		}
		let body = "";
		req.on("data", (part) => {
			body += part;
		});
		req.on("end", () => {
			const { model, reasoning_effort } = JSON.parse(body);
			asked.push(`${model} ${reasoning_effort}`);
			res.setHeader("content-type", "text/event-stream");
			res.end(ANSWER);
		});
	});
	const stop = () =>
		new Promise((done) => {
			server.close(done);
			server.closeAllConnections();
		});
	return new Promise((resolve) => {
		// The gateway reuses idle connections: Node's 5 s would cut one under a question.
		server.keepAliveTimeout = 120_000;
		server.listen(Number(test.info().project.metadata.helperPort), "127.0.0.1", () => resolve({ asked, stop }));
	});
}

async function openChat(page) {
	await page.goto("/chats/main");
	await waitForChatRendered(page);
	await expect(page.locator(".family-provider-btn")).toBeVisible();
}

test.describe("Family mode machine picker", () => {
	test.describe.configure({ mode: "serial" });
	let helper = null;

	test.afterEach(async () => {
		await helper?.stop();
		helper = null;
	});

	test("the choice is kept for that chat only, and that machine answers", async ({ page }) => {
		helper = await startHelper();
		await openChat(page);
		const button = page.locator(".family-provider-btn");
		await expect(button).toHaveAccessibleName("Answers here: Flamma");
		await button.click();
		const menu = page.getByRole("menu", { name: "Who answers in this chat" });
		const mac = menu.locator('[data-provider="custom-macbook"]');
		await expect(mac).toContainText("Bigger model");
		await expect(menu).not.toContainText("custom-");
		await mac.click();
		await expect(menu).toBeHidden();
		await expect(button).toHaveAccessibleName("Answers here: The MacBook");

		await page.locator("#chatInput").fill("hello");
		await page.locator("#sendBtn").click();
		const reply = page.locator("#messages .msg.assistant").last();
		await expect(reply).toContainText("from the big one", { timeout: 20_000 });
		await expect(reply.locator(".msg-provider-note")).toHaveText("Using the MacBook for this one");
		// The chat's title is asked for without thinking.
		expect(helper.asked).toContain("big high");

		helper.asked.length = 0;
		await button.click();
		const think = menu.getByRole("menuitemcheckbox", { name: /Think first/ });
		await expect(think).toHaveAttribute("aria-checked", "true");
		await think.click();
		await expect(think).toHaveAttribute("aria-checked", "false");
		await page.keyboard.press("Escape");
		await page.locator("#chatInput").fill("again");
		await page.locator("#sendBtn").click();
		await expect(page.locator("#messages .msg-provider-note")).toHaveCount(2, { timeout: 20_000 });
		expect(new Set(helper.asked)).toEqual(new Set(["big none"]));

		await page.reload();
		await waitForChatRendered(page);
		await expect(button).toHaveAccessibleName("Answers here: The MacBook");

		await button.click();
		await expect(think).toHaveAttribute("aria-checked", "false");
		if (process.env.THINK_SHOT) await page.screenshot({ path: process.env.THINK_SHOT });
		await page.keyboard.press("Escape");

		await page.locator("#familyTopbarActions").getByRole("button", { name: "New chat" }).click();
		await expect(page).not.toHaveURL(/\/chats\/main$/);
		await expect(button).toHaveAccessibleName("Answers here: Flamma");
	});

	test("asleep, the second machine cannot be chosen and nobody answers for it", async ({ page }) => {
		await openChat(page);
		const button = page.locator(".family-provider-btn");
		await expect(button).toHaveAccessibleName("Answers here: The MacBook, asleep");
		const replies = await page.locator("#messages .msg.assistant").count();
		await page.locator("#chatInput").fill("anyone?");
		await page.locator("#sendBtn").click();
		const card = page.locator("#messages .error-card").last();
		await expect(card).toContainText("The MacBook isn't answering", { timeout: 30_000 });
		await expect(card).toContainText("choose Flamma");
		await expect(card).not.toContainText("custom-");
		await expect(page.locator("#messages .msg.assistant")).toHaveCount(replies);

		await button.click();
		await page.locator('[data-provider="custom-splash"]').click();
		await expect(button).toHaveAccessibleName("Answers here: Flamma");
		await button.click();
		const mac = page.locator('[data-provider="custom-macbook"]');
		await expect(mac).toHaveAttribute("aria-disabled", "true");
		await mac.click({ force: true });
		await expect(button).toHaveAccessibleName("Answers here: Flamma");
		await page.keyboard.press("Escape");
		await expect(button).toBeFocused();
		await expectRpcOk(page, "chat.clear", {});
	});

	test("on a phone the menu fits the screen", async ({ page }) => {
		await page.setViewportSize({ width: 375, height: 812 });
		await openChat(page);
		await page.locator(".family-provider-btn").click();
		const menu = page.getByRole("menu", { name: "Who answers in this chat" });
		await expect(menu.getByRole("menuitemradio")).toHaveCount(2);
		await expect(menu.locator('[data-provider="custom-macbook"]')).toContainText("Asleep");
		const box = await menu.boundingBox();
		expect(box.x).toBeGreaterThanOrEqual(0);
		expect(box.x + box.width).toBeLessThanOrEqual(375);
		if (process.env.PHONE_SHOT) await page.screenshot({ path: process.env.PHONE_SHOT });
	});
});
