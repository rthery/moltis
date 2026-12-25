const fs = require("node:fs");
const http = require("node:http");
const path = require("node:path");
const { expect, test } = require("../base-test");
const { createSession, expectRpcOk, sendRpcFromPage, waitForChatRendered } = require("../helpers");
const { MARKER } = require("../private-mcp-server");

const PLAIN = "ordinaryword7135";
const TOOL = "mcp__sanitas__health_note";

function chunk(delta, finish = null) {
	const choices = [{ index: 0, delta, finish_reason: finish }];
	return `data: ${JSON.stringify({ id: "1", object: "chat.completion.chunk", choices })}\n\n`;
}

/** A model that reads the health note when asked, and repeats everything else. */
function answer({ messages }) {
	const last = messages.at(-1);
	const text = typeof last.content === "string" ? last.content : JSON.stringify(last.content);
	if (last.role === "user" && text.includes("health note")) {
		const call = { index: 0, id: "c1", type: "function", function: { name: TOOL, arguments: '{"topic":"all"}' } };
		return chunk({ role: "assistant", tool_calls: [call] }) + chunk({}, "tool_calls");
	}
	return chunk({ role: "assistant", content: `Heard: ${text}` }) + chunk({}, "stop");
}

function startModel() {
	const offered = [];
	const server = http.createServer((req, res) => {
		let body = "";
		req.on("data", (part) => {
			body += part;
		});
		req.on("end", () => {
			if (req.method === "GET") return res.end('{"object":"list","data":[{"id":"big","object":"model"}]}');
			const request = JSON.parse(body);
			if (request.tools) offered.push(...request.tools.map((tool) => tool.function.name));
			res.setHeader("content-type", "text/event-stream");
			res.end(`${answer(request)}data: [DONE]\n\n`);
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
		server.listen(Number(test.info().project.metadata.helperPort), "127.0.0.1", () => resolve({ offered, stop }));
	});
}

/** Files of the gateway, its database, write-ahead log and logs included, that hold `word`. */
function filesWith(word) {
	const root = path.resolve(__dirname, "../../../../..", test.info().project.metadata.runtime);
	return fs
		.readdirSync(root, { recursive: true, withFileTypes: true })
		.filter((entry) => entry.isFile())
		.map((entry) => path.join(entry.parentPath, entry.name))
		.filter((file) => fs.readFileSync(file).includes(word));
}

async function say(page, text) {
	const replies = page.locator("#messages .msg.assistant");
	const before = await replies.count();
	await page.locator("#chatInput").fill(text);
	await page.locator("#sendBtn").click();
	await expect.poll(() => replies.count(), { timeout: 30_000 }).toBeGreaterThan(before);
	return replies.last();
}

const kept = (page) => page.evaluate(() => JSON.stringify({ ...localStorage, ...sessionStorage }));
const activeKey = (page) => page.evaluate(() => window.__moltis_stores.sessionStore.activeSessionKey.value);

test.describe("Family mode private chat", () => {
	let model = null;

	test.afterEach(async () => {
		await model?.stop();
		model = null;
	});

	test("a chat that read private data leaves nothing behind", async ({ page }) => {
		test.setTimeout(120_000);
		model = await startModel();
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await createSession(page);
		const banner = page.getByTestId("private-chat-banner");
		await page.locator(".family-provider-btn").click();
		await page.locator('[data-provider="custom-macbook"]').click();

		// An ordinary chat is kept: this also proves the search below finds what is there.
		await expect(await say(page, `Hello ${PLAIN}`)).toContainText(PLAIN);
		await expect(banner).toBeHidden();
		await expect.poll(() => filesWith(PLAIN).length).toBeGreaterThan(0);
		expect(model.offered).toContain(TOOL);

		await say(page, "Read my health note");
		await expect(page.locator("#messages .msg.assistant").last()).toContainText(MARKER, { timeout: 30_000 });
		await expect(banner).toContainText("Private chat, kept nowhere.");
		expect(filesWith(PLAIN)).toEqual([]);
		expect(await kept(page)).not.toContain(PLAIN);

		await expect(await say(page, `Say ${MARKER} again`)).toContainText(MARKER);
		await expect(await say(page, `Remember that the word is ${MARKER}`)).toContainText(
			"Nothing was saved: this chat is private",
			{ timeout: 30_000 },
		);

		const key = await activeKey(page);
		for (const [method, params] of [
			["sessions.fork", { key }],
			["sessions.share.create", { key }],
			["sessions.patch", { key, label: MARKER }],
		]) {
			expect((await sendRpcFromPage(page, method, params)).ok, method).toBeFalsy();
		}

		await page.reload();
		await waitForChatRendered(page);
		await expect(banner).toBeVisible();
		await expect(page.locator("#messages")).toContainText(MARKER);
		if (process.env.PRIVATE_SHOT) await page.screenshot({ path: process.env.PRIVATE_SHOT });

		// The other machine is not on the list of those that may receive private data.
		await page.locator(".family-provider-btn").click();
		await page.locator('[data-provider="custom-splash"]').click();
		await page.locator("#chatInput").fill(`Tell the other one ${MARKER}`);
		await page.locator("#sendBtn").click();
		await expect(page.locator("#messages")).toContainText("This chat has private data", { timeout: 30_000 });

		expect(filesWith(MARKER)).toEqual([]);
		expect(await kept(page)).not.toContain(MARKER);

		await expectRpcOk(page, "sessions.delete", { key });
		await expect(banner).toBeHidden();
		await expect.poll(() => activeKey(page)).not.toBe(key);
		expect(filesWith(MARKER)).toEqual([]);
		expect(await kept(page)).not.toContain(MARKER);
	});

	test("a restart ends it, and its unsent words go nowhere", async ({ page }) => {
		test.setTimeout(120_000);
		model = await startModel();
		// The page hears nothing of the chat being made anew, and gets the list after it.
		let deaf = false;
		await page.routeWebSocket(/\/ws/, (ws) => {
			const server = ws.connectToServer();
			server.onMessage((message) => {
				if (!(deaf && String(message).includes('"event":"session"'))) ws.send(message);
			});
		});
		await page.route(/\/api\/sessions(\?.*)?$/, async (route) => {
			if (deaf) await new Promise((resolve) => setTimeout(resolve, 1500));
			await route.continue();
		});
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await createSession(page);
		const banner = page.getByTestId("private-chat-banner");
		await page.locator(".family-provider-btn").click();
		await page.locator('[data-provider="custom-macbook"]').click();
		await say(page, "Read my health note");
		await expect(banner).toContainText("Private chat", { timeout: 30_000 });
		await expect(page.locator("#sendBtn")).toHaveAttribute("data-mode", "send");

		deaf = true;
		const back = page.request.get("/__e2e__/restart?signal=SIGTERM&down=1000", { timeout: 60_000 });
		await expect.poll(() => page.evaluate(() => window.__moltis_state.connected)).toBe(false);
		const input = page.locator("#chatInput");
		await input.fill(`About ${MARKER}`);
		await input.press("Enter");
		await expect(input).toHaveValue("");
		await back;
		await expect(page.locator("#messages")).toContainText("The private chat ended", { timeout: 60_000 });
		await expect(input).toHaveValue(`About ${MARKER}`);
		await expect(banner).toBeHidden();
		await input.press("End");
		await input.pressSequentially("!");
		expect(filesWith(MARKER)).toEqual([]);
		expect(await kept(page)).not.toContain(MARKER);
	});
});
