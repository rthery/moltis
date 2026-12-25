const http = require("node:http");
const { expect, test } = require("../base-test");
const { createSession, waitForChatRendered } = require("../helpers");

const SLOW = "count slowly";
const NOTE = { name: "note.txt", mimeType: "text/plain", buffer: Buffer.from("x") };

/** The second machine of the family gateway: answers at once, or stops after a few words when asked to be slow. */
function startModel() {
	const asked = [];
	const model = { blind: false, last: () => last };
	let last = "";
	const server = http.createServer((req, res) => {
		let body = "";
		req.on("data", (part) => {
			body += part;
		});
		req.on("end", () => {
			if (req.method === "GET") return res.end('{"object":"list","data":[{"id":"big","object":"model"}]}');
			if (model.blind && body.includes('"image_url"')) {
				res.statusCode = 400;
				return res.end('{"error":{"message":"image input is not supported: this model is serving without vision"}}');
			}
			last = body;
			const { content } = JSON.parse(body).messages.at(-1);
			const text = typeof content === "string" ? content : JSON.stringify(content);
			asked.push(text);
			const chunk = (delta, finish = null) =>
				res.write(
					`data: ${JSON.stringify({
						id: "1",
						object: "chat.completion.chunk",
						choices: [{ index: 0, delta, finish_reason: finish }],
					})}\n\n`,
				);
			res.setHeader("content-type", "text/event-stream");
			chunk({ role: "assistant", content: `Heard: ${text.slice(-60)} ` });
			if (text.includes(SLOW)) return;
			chunk({}, "stop");
			res.end("data: [DONE]\n\n");
		});
	});
	const times = (text) => asked.filter((message) => message.includes(text)).length;
	const stop = () =>
		new Promise((done) => {
			server.close(done);
			server.closeAllConnections();
		});
	return new Promise((resolve) => {
		// The gateway reuses idle connections: Node's 5 s would cut one under a question.
		server.keepAliveTimeout = 120_000;
		server.listen(Number(test.info().project.metadata.helperPort), "127.0.0.1", () =>
			resolve(Object.assign(model, { times, stop })),
		);
	});
}

const banner = (page) => page.locator("#familySessionBanner");
const users = (page, text) => page.locator("#messages .msg.user", { hasText: text });
/** Drafts and unsent messages, without what the arrow keys find again. */
const kept = (page) =>
	page.evaluate(() => JSON.stringify(Object.entries(localStorage).filter(([key]) => key.startsWith("vesta_"))));
const stored = (page) => page.evaluate(() => JSON.stringify({ ...localStorage }));

function restart(page, { signal = "SIGTERM", down = 0 } = {}) {
	return page.request.get(`/__e2e__/restart?signal=${signal}&down=${down}`, { timeout: 60_000 });
}

async function connected(page) {
	await expect.poll(() => page.evaluate(() => window.__moltis_state.connected), { timeout: 60_000 }).toBe(true);
	await expect(banner(page)).toHaveCount(0);
}

const cut = (page) => expect.poll(() => page.evaluate(() => window.__moltis_state.connected)).toBe(false);

async function newChat(page) {
	await page.goto("/chats/main");
	await waitForChatRendered(page);
	await createSession(page);
	await page.locator(".family-provider-btn").click();
	await page.locator('[data-provider="custom-macbook"]').click();
}

async function say(page, text) {
	const replies = page.locator("#messages .msg.assistant:not(.thinking)");
	const before = await replies.count();
	await page.locator("#chatInput").fill(text);
	await page.locator("#sendBtn").click();
	await expect.poll(() => replies.count(), { timeout: 30_000 }).toBeGreaterThan(before);
	await expect(page.locator("#sendBtn")).toHaveAttribute("data-mode", "send");
}

test.describe("Family mode: the server restarts", () => {
	let model = null;

	test.beforeEach(async () => {
		test.setTimeout(150_000);
		model = await startModel();
	});

	test.afterEach(async () => {
		await model?.stop();
		model = null;
	});

	test("the new chat and the text being typed stay in place", async ({ page }) => {
		await newChat(page);
		const input = page.locator("#chatInput");
		await input.fill("half a sentence");
		await input.evaluate((el) => {
			el.dataset.same = "yes";
			el.setSelectionRange(4, 4);
		});
		const address = page.url();

		const back = restart(page, { down: 3_000 });
		await expect(banner(page)).toContainText(/Reconnecting/, { timeout: 15_000 });
		expect(page.url()).toBe(address);
		await expect(input).toHaveValue("half a sentence");
		await back;
		await connected(page);

		expect(page.url()).toBe(address);
		await expect(input).toHaveValue("half a sentence");
		expect(await input.evaluate((el) => [el.dataset.same, el.selectionStart])).toEqual(["yes", 4]);
		await page.reload();
		await waitForChatRendered(page);
		await expect(input).toHaveValue("half a sentence");
	});

	test("on a phone, with a late sign-in answer, the new chat stays", async ({ page }) => {
		await newChat(page);
		await page.setViewportSize({ width: 390, height: 844 });
		const input = page.locator("#chatInput");
		await input.fill("typed on the phone");
		const address = page.url();
		await page.route("**/api/auth/status", async (route) => {
			await new Promise((done) => setTimeout(done, 3_000));
			await route.continue().catch(() => undefined);
		});
		const back = restart(page, { down: 3_000 });
		await expect(banner(page)).toContainText(/Reconnecting/, { timeout: 15_000 });
		const line = await banner(page).boundingBox();
		const box = await input.boundingBox();
		expect(line.x).toBeGreaterThanOrEqual(0);
		expect(line.x + line.width).toBeLessThanOrEqual(390);
		expect(box.y + box.height).toBeLessThanOrEqual(844);
		if (process.env.RESTART_SHOT) await page.screenshot({ path: process.env.RESTART_SHOT });
		await back;
		await connected(page);
		expect(page.url()).toBe(address);
		await expect(input).toHaveValue("typed on the phone");
		await page.reload();
		await waitForChatRendered(page);
		expect(page.url()).toBe(address);
		await expect(input).toHaveValue("typed on the phone");
	});

	test("a message sent during the cut is sent once", async ({ page }) => {
		await newChat(page);
		await say(page, "before");
		const back = restart(page, { down: 2_000 });
		await cut(page);
		await page.locator("#chatInput").fill("sent while away");
		await page.locator("#chatInput").press("Enter");
		await expect(users(page, "sent while away")).toContainText("as soon as the connection is back");
		await expect(page.locator("#chatInput")).toHaveValue("");
		await back;
		await connected(page);

		await expect.poll(() => model.times("sent while away"), { timeout: 30_000 }).toBe(1);
		await expect(page.locator("#messages .msg.assistant", { hasText: "sent while away" })).toBeVisible();
		await expect(users(page, "sent while away")).toHaveCount(1);
		await expect(users(page, "sent while away")).not.toContainText("connection");
		await page.reload();
		await waitForChatRendered(page);
		await expect(users(page, "sent while away")).toHaveCount(1);
		expect(model.times("sent while away")).toBe(1);
		expect(await stored(page)).not.toContain("vesta_unsent");
	});

	test("an answer that ends while the chat is loaded again stays", async ({ page }) => {
		await newChat(page);
		await say(page, "before");
		const answer = page.locator("#messages .msg.assistant", { hasText: "sent while away" });
		const back = restart(page, { down: 1_000 });
		await cut(page);
		let held = 0;
		// As when the server has not written the answer yet.
		await page.route(/\/api\/sessions\/.*history/, async (route) => {
			if (held++) return route.continue();
			await expect(answer).toBeVisible({ timeout: 30_000 });
			const response = await route.fetch();
			const body = await response.json();
			body.history = body.history.filter(
				(m) => !(m.role === "assistant" && JSON.stringify(m).includes("sent while away")),
			);
			await route.fulfill({ response, json: body });
		});
		await page.locator("#chatInput").fill("sent while away");
		await page.locator("#chatInput").press("Enter");
		await back;
		await connected(page);
		await expect.poll(() => held, { timeout: 30_000 }).toBeGreaterThan(0);
		await page.waitForTimeout(2_000);
		await expect(answer).toHaveCount(1);
		await expect(users(page, "sent while away")).toHaveCount(1);
	});

	test("a message sent during the cut leaves after the tab was closed", async ({ page, context }) => {
		await newChat(page);
		const address = page.url();
		const back = restart(page, { down: 2_000 });
		await cut(page);
		await page.locator("#chatInput").fill("then the tab closed");
		await page.locator("#chatInput").press("Enter");
		await page.close();
		await back.catch(() => undefined);

		const next = await context.newPage();
		await expect(async () => {
			await next.goto(address);
			await waitForChatRendered(next);
		}).toPass({ timeout: 60_000 });
		await expect(users(next, "then the tab closed")).toHaveCount(1);
		await expect.poll(() => model.times("then the tab closed"), { timeout: 30_000 }).toBe(1);
	});

	test("a message sent again while the chat opens is on screen", async ({ page }) => {
		await newChat(page);
		const key = await page.evaluate(() => window.__moltis_state.activeSessionKey);
		const user = await page.evaluate(() => window.__MOLTIS__.family.user);
		const id = "0d9f6f0e-0000-4000-8000-00000000000a";
		await leave(page, { user, id, key, text: "written before", files: 0, at: Date.now() });
		await connections(page, (ws) => {
			const server = ws.connectToServer();
			ws.onMessage((data) => {
				if (JSON.parse(data).method !== "chat.send") return server.send(data);
				// The page opens the chat first.
				setTimeout(() => server.send(data), 1_500);
			});
		});
		await page.reload();
		await page.evaluate((chat) => window.__moltis_modules.sessions.switchSession(chat), key);
		await expect(page.locator("#messages .msg.assistant", { hasText: "written before" })).toBeVisible({
			timeout: 30_000,
		});
		await page.waitForTimeout(1_000);
		await expect(users(page, "written before")).toHaveCount(1);
		await page.evaluate(() => window.__moltis_modules.sessions.switchSession("main"));
		await expect(users(page, "written before")).toHaveCount(0);
		await page.evaluate((chat) => window.__moltis_modules.sessions.switchSession(chat), key);
		await expect(users(page, "written before")).toHaveCount(1);
		expect(model.times("written before")).toBe(1);
	});

	test("an answer that begins while the chat opens is shown whole", async ({ page }) => {
		await newChat(page);
		await say(page, "first question");
		const key = await page.evaluate(() => window.__moltis_state.activeSessionKey);
		const open = (chat) => page.evaluate((to) => window.__moltis_modules.sessions.switchSession(to), chat);
		await open("main");
		await expect(users(page, "first question")).toHaveCount(0);
		const event = (state, more) =>
			page.evaluate(
				(payload) => {
					const data = JSON.stringify({ type: "event", event: "chat", payload });
					window.__moltis_state.ws.dispatchEvent(new MessageEvent("message", { data }));
				},
				{ state, sessionKey: key, runId: "r", ...more },
			);
		// From another device, so that the page has something to draw again.
		await event("user_message", { text: "second question" });
		let release = null;
		const held = new Promise((done) => {
			release = done;
		});
		await page.route(/\/history\?/, async (route) => {
			const response = await route.fetch();
			const body = await response.json();
			body.history.push({ role: "user", content: "second question", historyIndex: body.history.length });
			await held;
			await route.fulfill({ response, json: body });
		});
		const asked = page.waitForRequest(/\/history\?/);
		await open(key);
		await asked;
		const answer = page.locator("#messages .msg.assistant", { hasText: "It begins" });
		await event("delta", { text: "It begins" });
		await expect(answer).toHaveCount(1);
		const got = page.waitForResponse(/\/history\?/);
		release();
		await got;
		await page.waitForTimeout(300);
		await expect(answer).toHaveCount(1);
		await event("delta", { text: " and it goes on" });
		await expect(answer).toHaveText(/It begins and it goes on/);
		await event("final", { text: "It begins and it ends.", messageIndex: 3 });
		await expect(answer).toHaveCount(1);
		await expect(answer).toContainText("It begins and it ends.");

		// The history can be ahead of the events: this answer is on screen already.
		await event("delta", { text: "It begins and it ends." });
		await expect(answer).toHaveCount(2);
		await event("final", { text: "It begins and it ends.", messageIndex: 3 });
		await expect(answer).toHaveCount(1);
	});

	test("a message the server got before the cut does not run twice", async ({ page }) => {
		let server = null;
		let hold = null;
		await page.routeWebSocket(/\/ws\/chat/, (ws) => {
			server = ws.connectToServer();
			ws.onMessage((data) => {
				const frame = JSON.parse(data);
				if (frame.method === "chat.send") hold = frame.id;
				server.send(data);
			});
			server.onMessage((data) => {
				if (hold && JSON.parse(data).id === hold) {
					hold = null;
					server.close();
					ws.close();
				} else ws.send(data);
			});
		});
		await newChat(page);
		await page.locator("#chatInput").fill("got it already");
		await page.locator("#sendBtn").click();
		await cut(page);
		await connected(page);
		await expect(page.locator("#messages .msg.assistant", { hasText: "got it already" })).toBeVisible({
			timeout: 30_000,
		});
		await expect(users(page, "got it already")).toHaveCount(1);
		expect(model.times("got it already")).toBe(1);
		expect(await stored(page)).not.toContain("vesta_unsent");
	});

	test("a restart in the middle of an answer keeps the question and says so", async ({ page }) => {
		await newChat(page);
		await page.locator("#chatInput").fill(SLOW);
		await page.locator("#sendBtn").click();
		await expect(page.locator("#messages .msg.assistant", { hasText: SLOW })).toBeVisible({ timeout: 30_000 });
		await page.locator("#chatInput").fill("the next one");

		await restart(page, { signal: "SIGKILL", down: 500 });
		await connected(page);
		await expect(page.locator("#messages")).toContainText("restarted before answering", { timeout: 30_000 });
		await expect(users(page, SLOW)).toHaveCount(1);
		await expect(page.locator("#thinkingIndicator")).toHaveCount(0);
		await expect(page.locator("#chatInput")).toHaveValue("the next one");
		expect(model.times(SLOW)).toBe(1);
		await page.locator("#sendBtn").click();
		await expect(page.locator("#messages .msg.assistant", { hasText: "the next one" })).toBeVisible({
			timeout: 30_000,
		});
	});

	test("a message waiting behind an answer survives the restart", async ({ page }) => {
		await newChat(page);
		await page.locator("#chatInput").fill(SLOW);
		await page.locator("#sendBtn").click();
		await expect(page.locator("#messages .msg.assistant", { hasText: SLOW })).toBeVisible({ timeout: 30_000 });
		await page.locator("#chatInput").fill("second in line");
		await page.locator("#chatInput").press("Enter");
		await expect(page.locator("#queuedMessages .msg.user")).toContainText("second in line");

		await restart(page, { signal: "SIGKILL" });
		await connected(page);
		await expect.poll(() => model.times("second in line"), { timeout: 30_000 }).toBe(1);
		await expect(users(page, "second in line")).toHaveCount(1);
		await expect(page.locator("#queuedMessages .msg")).toHaveCount(0);
		expect(model.times(SLOW)).toBe(1);
	});

	test("a message with a file waiting behind an answer runs once after a reload", async ({ page }) => {
		await newChat(page);
		await page.locator("#chatInput").fill(SLOW);
		await page.locator("#sendBtn").click();
		await expect(page.locator("#messages .msg.assistant", { hasText: SLOW })).toBeVisible({ timeout: 30_000 });
		await page.locator("#attachInput").setInputFiles(NOTE);
		await page.locator("#chatInput").fill("read my note");
		await page.locator("#chatInput").press("Enter");
		await expect(page.locator("#queuedMessages .msg.user")).toContainText("read my note");

		await page.reload();
		await waitForChatRendered(page);
		await connected(page);
		await expect(page.locator("#queuedMessages .msg.user")).toContainText("read my note");
		await expect(page.locator("#chatInput")).toHaveValue("");
		await page.evaluate(() =>
			window.__moltis_modules.helpers.sendRpc("chat.abort", { sessionKey: window.__moltis_state.activeSessionKey }),
		);
		await expect.poll(() => model.times("read my note"), { timeout: 30_000 }).toBe(1);
		await expect(users(page, "read my note")).toHaveCount(1);
		await expect(page.locator("#queuedMessages .msg")).toHaveCount(0);
		expect(await kept(page)).not.toContain("read my note");
	});

	test("the chat does not scroll", async ({ page }) => {
		await newChat(page);
		for (let i = 0; i < 4; i++) await say(page, Array.from({ length: 25 }, (_, n) => `line ${i}.${n}`).join("\n\n"));
		const box = page.locator("#messages");
		const top = await box.evaluate((el) => {
			el.scrollTop = Math.round(el.scrollHeight / 3);
			return el.scrollTop;
		});
		expect(top).toBeGreaterThan(200);
		await restart(page);
		await connected(page);
		await page.waitForTimeout(1_000);
		expect(Math.abs((await box.evaluate((el) => el.scrollTop)) - top)).toBeLessThan(3);
	});
});

/** The page's connections, one after the other. `each` gets the page's side, the server's, and its number. */
async function connections(page, each) {
	let count = 0;
	await page.routeWebSocket(/\/ws\/chat/, (ws) => each(ws, count++));
}

/** An unsent message already on the device. */
function leave(page, message) {
	return page.addInitScript((entry) => {
		if (sessionStorage.getItem("left")) return;
		sessionStorage.setItem("left", "1");
		const user = encodeURIComponent(window.__MOLTIS__?.family?.user || entry.user);
		localStorage.setItem("vesta_member", user);
		localStorage.setItem(`vesta_unsent:${user}`, JSON.stringify([entry]));
	}, message);
}

test.describe("Family mode: messages on a bad connection", () => {
	test("before the connection, the box is the one of the chat in the address", async ({ page }) => {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await page.locator("#chatInput").fill("for the main chat");
		await createSession(page);
		const other = new URL(page.url()).pathname;
		await page.locator("#chatInput").fill("for the other chat");
		await page.evaluate(() => window.__moltis_modules.sessions.switchSession("main"));

		let open = false;
		const sent = [];
		await connections(page, (ws) => {
			if (!open) return ws.close();
			const server = ws.connectToServer();
			ws.onMessage((data) => {
				const frame = JSON.parse(data);
				if (frame.method !== "chat.send") return server.send(data);
				sent.push(frame.params);
				ws.send(JSON.stringify({ type: "res", id: frame.id, ok: true, payload: { runId: "r" } }));
			});
		});
		await page.goto(other);
		const input = page.locator("#chatInput");
		await expect(input).toHaveValue("for the other chat");
		await input.fill("for the other chat, sent");
		await input.press("Enter");
		open = true;
		await expect.poll(() => sent.length, { timeout: 30_000 }).toBe(1);
		expect(sent[0].text).toBe("for the other chat, sent");
		expect(other).toContain(sent[0]._session_key.replace("session:", ""));
		await page.evaluate(() => window.__moltis_modules.sessions.switchSession("main"));
		await expect(input).toHaveValue("for the main chat");
	});

	test("a connection that stops answering is replaced, and the message runs once", async ({ page }) => {
		test.setTimeout(90_000);
		const model = await startModel();
		try {
			const ids = [];
			const unanswered = new Set();
			await connections(page, (ws, number) => {
				const server = ws.connectToServer();
				ws.onMessage((data) => {
					const frame = JSON.parse(data);
					if (frame.method === "chat.send") {
						ids.push([number, frame.params._message_id]);
						if (number === 0) unanswered.add(frame.id);
					}
					server.send(data);
				});
				server.onMessage((data) => {
					if (!(number === 0 && unanswered.size)) ws.send(data);
				});
			});
			await newChat(page);
			await page.evaluate(() => {
				window.__moltisTestRpcTimeoutMs = 700;
			});
			await page.locator("#chatInput").fill("into the void");
			await page.locator("#sendBtn").click();
			await expect.poll(() => ids.map(([number]) => number), { timeout: 30_000 }).toEqual([0, 0, 0, 1]);
			expect(new Set(ids.map(([, id]) => id)).size).toBe(1);
			await connected(page);
			await expect(page.locator("#messages .msg.assistant", { hasText: "into the void" })).toBeVisible();
			await expect(page.locator("#chatInput")).toHaveValue("");
			await expect(users(page, "into the void")).toHaveCount(1);
			expect(model.times("into the void")).toBe(1);
			await expect.poll(() => stored(page)).not.toContain("vesta_unsent");
		} finally {
			await model.stop();
		}
	});

	test("someone else's Vesta gets nothing of this page, which reloads", async ({ page }) => {
		const asked = [];
		await connections(page, (ws, number) => {
			const server = ws.connectToServer();
			ws.onMessage((data) => {
				const frame = JSON.parse(data);
				if (number === 1) asked.push(frame.method);
				if (frame.method !== "chat.send") return server.send(data);
				if (number === 0) return ws.close();
				ws.send(JSON.stringify({ type: "res", id: frame.id, ok: true, payload: { runId: "r" } }));
			});
			server.onMessage((data) => {
				const frame = JSON.parse(data);
				if (number === 1 && frame.payload?.type === "hello-ok") {
					expect(frame.payload.extensions.vestaUser).toBeTruthy();
					frame.payload.extensions.vestaUser = "someone-else";
				}
				ws.send(JSON.stringify(frame));
			});
		});
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await page.evaluate(() => {
			window.samePage = true;
		});
		await page.locator("#chatInput").fill("not for them");
		await page.locator("#sendBtn").click();
		await expect
			.poll(() => page.evaluate(() => window.samePage).catch(() => true), { timeout: 30_000 })
			.toBeUndefined();
		expect(asked).toEqual(["connect"]);
	});

	test("someone who signs in from another tab gets nothing of this page", async ({ page }) => {
		const asked = [];
		let socket = null;
		await connections(page, (ws, number) => {
			socket = ws;
			const server = ws.connectToServer();
			ws.onMessage((data) => {
				if (number === 1) asked.push(JSON.parse(data).method);
				server.send(data);
			});
			server.onMessage((data) => {
				const frame = JSON.parse(data);
				if (number === 1 && frame.payload?.type === "hello-ok") frame.payload.extensions.vestaUser = "someone-else";
				ws.send(JSON.stringify(frame));
			});
		});
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await page.route("**/api/gon?*", async (route) => {
			const data = await (await route.fetch()).json();
			data.family.user = "someone-else";
			await route.fulfill({ json: data });
		});
		// What turning a service off does.
		await page.evaluate(() => window.__moltis_modules.gon.refresh());
		expect(await page.evaluate(() => window.__MOLTIS__.family.user)).toBe("someone-else");
		await page.evaluate(() => {
			window.samePage = true;
		});
		await socket.close();
		await expect
			.poll(() => page.evaluate(() => window.samePage).catch(() => true), { timeout: 30_000 })
			.toBeUndefined();
		expect(asked).toEqual(["connect"]);
	});

	test("a full storage does not lose what is sent during a cut", async ({ page }) => {
		let open = true;
		const sent = [];
		let current = null;
		await connections(page, (ws) => {
			if (!open) return ws.close();
			current = ws;
			const server = ws.connectToServer();
			ws.onMessage((data) => {
				const frame = JSON.parse(data);
				if (frame.method !== "chat.send") return server.send(data);
				sent.push(frame.params.text);
				ws.send(JSON.stringify({ type: "res", id: frame.id, ok: true, payload: { runId: "r" } }));
			});
		});
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await page.evaluate(() => {
			const { setItem } = Storage.prototype;
			Storage.prototype.setItem = function (key, value) {
				if (key.startsWith("vesta_")) throw new DOMException("full", "QuotaExceededError");
				setItem.call(this, key, value);
			};
		});
		open = false;
		await current.close();
		await cut(page);
		await page.locator("#chatInput").fill("no room for this");
		await page.locator("#chatInput").press("Enter");
		await expect(users(page, "no room for this")).toContainText("as soon as the connection is back");
		open = true;
		await expect.poll(() => sent, { timeout: 30_000 }).toEqual(["no room for this"]);
	});

	test("a command stays in the box during a cut", async ({ page }) => {
		let open = true;
		const sent = [];
		let current = null;
		await connections(page, (ws) => {
			if (!open) return ws.close();
			current = ws;
			const server = ws.connectToServer();
			ws.onMessage((data) => {
				if (JSON.parse(data).method === "chat.send") sent.push(data);
				else server.send(data);
			});
		});
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		open = false;
		await current.close();
		await cut(page);
		const input = page.locator("#chatInput");
		await input.fill("/sh date");
		await input.press("Enter");
		await expect(page.getByText("Commands can be run once the connection is back")).toBeVisible();
		await expect(input).toHaveValue("/sh date");
		await expect(users(page, "date")).toHaveCount(0);
		expect(await stored(page)).not.toContain("vesta_unsent");
		open = true;
		await connected(page);
		await expect(input).toHaveValue("/sh date");
		expect(sent).toEqual([]);
	});

	test("two quick reconnections give an old message back once", async ({ page }) => {
		const text = "written this morning";
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		const user = await page.evaluate(() => window.__MOLTIS__.family.user);
		await leave(page, { user, id: "old-1", key: "main", text, files: 0, at: Date.now() - 2 * 60 * 60_000 });
		let asked = 0;
		await connections(page, (ws, number) => {
			const server = ws.connectToServer();
			ws.onMessage((data) => {
				if (JSON.parse(data).method !== "chat.peek") return server.send(data);
				asked++;
				setTimeout(() => server.send(data), 4_000);
			});
			if (number === 0) setTimeout(() => ws.close(), 1_500);
		});
		await page.reload();
		const input = page.locator("#chatInput");
		await expect(input).toHaveValue(text, { timeout: 30_000 });
		await connected(page);
		await page.waitForTimeout(5_000);
		await expect(input).toHaveValue(text);
		expect(asked).toBeGreaterThan(0);
	});
});

test.describe("Family mode: a file on its way", () => {
	let model = null;
	let arrive = null;

	test.beforeEach(async ({ page }) => {
		test.setTimeout(150_000);
		model = await startModel();
		await newChat(page);
		const arrived = new Promise((done) => {
			arrive = done;
		});
		await page.route("**/api/sessions/*/upload", async (route) => {
			const fails = await arrived;
			await (fails ? route.fulfill({ status: 500 }) : route.continue()).catch(() => undefined);
		});
		await page.locator("#attachInput").setInputFiles(NOTE);
		await page.locator("#chatInput").fill("read my note");
		const asked = page.waitForRequest("**/api/sessions/*/upload");
		await page.locator("#chatInput").press("Enter");
		await asked;
	});

	test.afterEach(async () => {
		arrive();
		await model?.stop();
		model = null;
	});

	/** Sent once, and nothing of it left in the box. */
	async function sentOnce(page) {
		await expect.poll(() => model.times("read my note"), { timeout: 30_000 }).toBe(1);
		await expect(users(page, "read my note")).toHaveCount(1);
		await expect(users(page, "read my note")).toContainText("note.txt");
		await expect(page.locator(".media-preview-item, .family-lost-files")).toHaveCount(0);
		await expect.poll(() => kept(page)).not.toContain("read my note");
	}

	test("leaving the chat page does not stop the message", async ({ page }) => {
		await page.locator(".family-sidebar-foot").getByRole("button", { name: "Settings" }).click();
		await expect(page.locator("#chatInput")).toHaveCount(0);
		arrive();
		await expect.poll(() => model.times("read my note"), { timeout: 30_000 }).toBe(1);
		await page.goBack();
		await waitForChatRendered(page);
		await expect(page.locator("#chatInput")).toHaveValue("");
		await sentOnce(page);
	});

	test("opening another chat leaves no draft of it", async ({ page }) => {
		const chat = await page.evaluate(() => window.__moltis_state.activeSessionKey);
		await page.evaluate(() => window.__moltis_modules.sessions.switchSession("main"));
		await expect(page.locator("#chatInput")).toHaveValue("");
		arrive();
		await expect.poll(() => model.times("read my note"), { timeout: 30_000 }).toBe(1);
		await expect(users(page, "read my note")).toHaveCount(0);
		await page.evaluate((key) => window.__moltis_modules.sessions.switchSession(key), chat);
		await expect(page.locator("#chatInput")).toHaveValue("");
		await sentOnce(page);
	});

	test("what is typed meanwhile stays", async ({ page }) => {
		const input = page.locator("#chatInput");
		await expect(input).toHaveValue("");
		await expect(users(page, "read my note")).toHaveCount(1);
		await input.fill("and one more thing");
		arrive();
		await sentOnce(page);
		await expect(input).toHaveValue("and one more thing");
		await page.reload();
		await waitForChatRendered(page);
		await expect(input).toHaveValue("and one more thing");
	});

	test("another tab leaves it alone", async ({ page, context }) => {
		const next = await context.newPage();
		await next.goto(page.url());
		await waitForChatRendered(next);
		await connected(next);
		await expect(users(next, "read my note")).toHaveCount(1);
		await expect(next.locator("#chatInput")).toHaveValue("");
		await expect(next.locator(".family-lost-files")).toHaveCount(0);
		arrive();
		await sentOnce(page);
		await expect(users(next, "read my note")).toHaveCount(1);
	});

	test("another tab gives it back once this one is closed", async ({ page, context }) => {
		const next = await context.newPage();
		await next.goto(page.url());
		await waitForChatRendered(next);
		await expect(users(next, "read my note")).toHaveCount(1);
		await page.close();
		await expect(next.locator("#chatInput")).toHaveValue("read my note");
		await expect(next.locator(".family-lost-files")).toContainText("Add it again");
		expect(model.times("read my note")).toBe(0);
	});

	test("a failed upload gives the message and its file back", async ({ page }) => {
		const input = page.locator("#chatInput");
		await input.fill("and one more thing");
		arrive("fails");
		await expect(page.locator("[data-chat-send-error]")).toBeVisible();
		await expect(input).toHaveValue("read my note\nand one more thing");
		await expect(page.locator(".media-preview-item")).toHaveCount(1);
		await expect(users(page, "read my note")).toHaveCount(0);
		expect(model.times("read my note")).toBe(0);
	});

	test("a failed upload gives them back to a chat left meanwhile", async ({ page }) => {
		const chat = await page.evaluate(() => window.__moltis_state.activeSessionKey);
		await page.evaluate(() => window.__moltis_modules.sessions.switchSession("main"));
		await expect(page.locator("#chatInput")).toHaveValue("");
		arrive("fails");
		await expect.poll(() => stored(page)).toContain("read my note");
		await expect(page.locator(".media-preview-item")).toHaveCount(0);
		await page.evaluate((key) => window.__moltis_modules.sessions.switchSession(key), chat);
		await expect(page.locator("#chatInput")).toHaveValue("read my note");
		await expect(page.locator(".media-preview-item")).toHaveCount(1);
	});

	test("a reload before the end gives the text back and asks for the file", async ({ page }) => {
		await page.reload();
		await waitForChatRendered(page);
		await expect(page.locator("#chatInput")).toHaveValue("read my note");
		await expect(page.locator(".family-lost-files")).toContainText("Add it again");
		expect(model.times("read my note")).toBe(0);
	});
});

test.describe("Family mode: drafts", () => {
	test("a storage without any room left does not stop a message", async ({ page }) => {
		const sent = [];
		await page.routeWebSocket(/\/ws\/chat/, (ws) => {
			const server = ws.connectToServer();
			ws.onMessage((data) => {
				const { id, method, params } = JSON.parse(data);
				if (method !== "chat.send") return server.send(data);
				sent.push(params.text);
				ws.send(JSON.stringify({ type: "res", id, ok: true, payload: { runId: "r" } }));
			});
		});
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await page.evaluate(() => {
			for (let size = 1 << 20; size; size >>= 1) {
				try {
					for (let n = 0; ; n++) localStorage.setItem(`fill-${size}-${n}`, "x".repeat(size));
				} catch {
					// No room for this size.
				}
			}
		});
		await page.locator("#chatInput").fill("there is no room left for this");
		await page.locator("#sendBtn").click();
		await expect.poll(() => sent).toEqual(["there is no room left for this"]);
		await expect(page.locator("#messages .msg.error")).toHaveCount(0);
	});

	test("each chat keeps its own, and New chat goes back to the unsent one", async ({ page, context }) => {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		const input = page.locator("#chatInput");
		await input.fill("for the first chat");
		await createSession(page);
		await expect(input).toHaveValue("");
		await input.fill("for a new chat");
		const address = page.url();

		await page.evaluate(() => window.__moltis_modules.sessions.switchSession("main"));
		await expect(input).toHaveValue("for the first chat");
		await createSession(page);
		await expect(input).toHaveValue("for a new chat");
		expect(page.url()).toBe(address);

		await page.close();
		const next = await context.newPage();
		await next.goto(address);
		await waitForChatRendered(next);
		await expect(next.locator("#chatInput")).toHaveValue("for a new chat");
		await next.goto("/chats/main");
		await waitForChatRendered(next);
		await expect(next.locator("#chatInput")).toHaveValue("for the first chat");
	});

	test("a refused message goes back to the box", async ({ page }) => {
		await page.routeWebSocket(/\/ws\/chat/, (ws) => {
			const server = ws.connectToServer();
			ws.onMessage((data) => {
				const { id, method } = JSON.parse(data);
				if (method !== "chat.send") return server.send(data);
				ws.send(JSON.stringify({ type: "res", id, ok: false, error: { code: "INTERNAL", message: "no" } }));
			});
		});
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await page.locator("#chatInput").fill("please keep this");
		await page.locator("#sendBtn").click();
		await expect(page.locator("[data-chat-send-error]")).toBeVisible();
		await expect(page.locator("#chatInput")).toHaveValue("please keep this");
		await expect(users(page, "please keep this")).toHaveCount(0);
		await page.reload();
		await waitForChatRendered(page);
		await expect(page.locator("#chatInput")).toHaveValue("please keep this");
	});

	test("files are asked for again after a reload", async ({ page }) => {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await page.locator("#chatInput").fill("look at this");
		const file = { name: "note.txt", mimeType: "text/plain", buffer: Buffer.from("x") };
		await page.locator("#attachInput").setInputFiles(file);
		await expect(page.locator(".media-preview-item")).toHaveCount(1);
		await page.reload();
		await waitForChatRendered(page);
		await expect(page.locator(".family-lost-files")).toContainText("Add it again");
		await expect(page.locator("#chatInput")).toHaveValue("look at this");
		await page.locator("#attachInput").setInputFiles(file);
		await expect(page.locator(".family-lost-files")).toHaveCount(0);
	});

	test("a file stays with its chat when another one opens during a cut", async ({ page }) => {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await createSession(page);
		const chat = page.url();
		let server = null;
		let off = false;
		await page.routeWebSocket(/\/ws\/chat/, (ws) => {
			if (off) return ws.close();
			server = ws;
			ws.connectToServer();
		});
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await page.evaluate((to) => {
			history.pushState(null, "", to);
			window.dispatchEvent(new PopStateEvent("popstate"));
		}, chat);
		await expect(page).toHaveURL(chat);
		await page.locator("#attachInput").setInputFiles(NOTE);
		await expect(page.locator(".media-preview-item")).toHaveCount(1);
		off = true;
		await server.close();
		await cut(page);
		await page.goBack();
		await expect(page).toHaveURL(/chats\/main$/);
		await expect(page.locator(".media-preview-item")).toHaveCount(0);
		await page.goForward();
		await expect(page).toHaveURL(chat);
		await expect(page.locator(".media-preview-item")).toHaveCount(1);
	});

	test("two tabs on one chat keep what each has", async ({ page, context }) => {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		const other = await context.newPage();
		await other.goto("/chats/main");
		await waitForChatRendered(other);
		await page.locator("#chatInput").fill("a long thought");
		await other.locator("#chatInput").fill("ok");
		await other.locator("#chatInput").fill("");
		await page.reload();
		await waitForChatRendered(page);
		await expect(page.locator("#chatInput")).toHaveValue("a long thought");
		await other.reload();
		await waitForChatRendered(other);
		await expect(other.locator("#chatInput")).toHaveValue("a long thought");
	});

	test("signing out clears them", async ({ page }) => {
		await page.route("**/auth/logout", (route) => route.fulfill({ status: 204 }));
		await page.route("https://atrium.example.org/**", (route) => route.fulfill({ body: "signed out" }));
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await page.locator("#chatInput").fill("a word of mine");
		expect(await stored(page)).toContain("a word of mine");
		await page.locator("#familyAccountBtn").click();
		await page.getByRole("menuitem", { name: "Sign out" }).click();
		await page.waitForURL(/atrium\.example\.org/);
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await expect(page.locator("#chatInput")).toHaveValue("");
		expect(await stored(page)).not.toContain("a word of mine");
	});
});

test.describe("Family mode: more than one request can hold", () => {
	let model = null;
	let frames = [];
	let opened = 0;

	test.beforeEach(async ({ page }) => {
		test.setTimeout(90_000);
		model = await startModel();
		frames = [];
		opened = 0;
		page.on("websocket", (ws) => {
			opened++;
			ws.on("framesent", ({ payload }) => frames.push(String(payload)));
		});
		await newChat(page);
	});

	test.afterEach(async ({ page }) => {
		await page.request.get("/__e2e__/speed?bytes=0");
		await model?.stop();
		model = null;
	});

	/** A photo that does not compress well, like one from a phone. */
	async function photo(page, name, width, height) {
		const data = await page.evaluate(
			([w, h]) => {
				const canvas = document.createElement("canvas");
				canvas.width = w;
				canvas.height = h;
				const pixels = new ImageData(w, h);
				for (let i = 0; i < pixels.data.length; i++) pixels.data[i] = i % 4 === 3 ? 255 : Math.random() * 256;
				canvas.getContext("2d").putImageData(pixels, 0, 0);
				return canvas.toDataURL("image/jpeg", 0.9).split(",")[1];
			},
			[width, height],
		);
		return { name, mimeType: "image/jpeg", buffer: Buffer.from(data, "base64") };
	}

	async function send(page, text, files) {
		const before = opened;
		if (files) await page.locator("#attachInput").setInputFiles(files);
		if (files) await expect(page.locator(".media-preview-item")).toHaveCount(files.length);
		await page.locator("#chatInput").fill(text);
		await page.locator("#chatInput").press("Enter");
		return before;
	}

	// Playwright may tell of a large frame after the server has answered it.
	const request = async (text = "") => {
		const sent = () => frames.find((frame) => frame.includes('"chat.send"') && frame.includes(text));
		await expect.poll(() => Boolean(sent())).toBe(true);
		return JSON.parse(sent()).params;
	};

	test("large photos are made smaller", async ({ page }) => {
		const files = [
			await photo(page, "one.jpg", 1600, 1200),
			await photo(page, "two.jpg", 3000, 2400),
			await photo(page, "tiny.jpg", 40, 30),
		];
		expect(files[0].buffer.length).toBeGreaterThan(600_000);
		expect(files[1].buffer.length).toBeGreaterThan(5 * 1024 * 1024);
		const before = await send(page, "what is on these", files);
		await expect.poll(() => model.times("what is on these"), { timeout: 30_000 }).toBe(1);
		expect(opened).toBe(before);
		const images = (await request()).content.filter((part) => part.type === "image_url");
		expect(images).toHaveLength(3);
		expect(images[2].image_url.url).toContain(files[2].buffer.toString("base64"));
		const sizes = await page.evaluate(
			(urls) =>
				Promise.all(
					urls.map(async (src) => {
						const img = new Image();
						img.src = src;
						await img.decode();
						return img.width / img.height;
					}),
				),
			images.map((part) => part.image_url.url),
		);
		expect(sizes[0]).toBeCloseTo(4 / 3, 1);
		expect(sizes[1]).toBeCloseTo(5 / 4, 1);
		await expect(users(page, "what is on these").locator("img")).toHaveCount(3);
		const history = page.waitForResponse((response) => response.url().includes("/history?"));
		await page.reload();
		await waitForChatRendered(page);
		expect((await (await history).body()).length).toBeLessThan(20_000);
		const shown = users(page, "what is on these").locator("img");
		await expect(shown).toHaveCount(3);
		const widths = () => shown.evaluateAll((all) => all.map((img) => img.naturalWidth));
		await expect.poll(async () => (await widths()).every((width) => width >= 40)).toBe(true);
	});

	test("a slow connection carries five photos, another chat and a reconnection", async ({ page }) => {
		test.setTimeout(150_000);
		const files = [];
		for (let i = 0; i < 5; i++) files.push(await photo(page, `${i}.jpg`, 2000, 1500));
		let loads = 0;
		page.on("request", (sent) => {
			if (sent.url().includes("/photos/")) loads++;
		});
		const late = [];
		page.on("console", (line) => {
			if (line.text().includes("timed out")) late.push(line.text());
		});
		await say(page, "short one");
		const first = await page.evaluate(() => window.__moltis_state.activeSessionKey);
		const before = opened;
		await page.request.get("/__e2e__/speed?bytes=125000");
		await send(page, "five on a phone", files);
		await expect(users(page, "five on a phone")).toHaveCount(1);
		await createSession(page);
		await page.locator("#chatInput").fill("typed meanwhile");
		await expect.poll(() => model.times("five on a phone"), { timeout: 60_000 }).toBe(1);
		expect(opened).toBe(before);
		expect(late).toEqual([]);
		const { content } = await request("five on a phone");
		const images = content.filter((part) => part.type === "image_url");
		expect(images).toHaveLength(5);
		expect(images.reduce((sum, part) => sum + part.image_url.url.length, 0)).toBeLessThan(2_100_000);

		const shown = users(page, "five on a phone").locator("img");
		const loaded = () => shown.evaluateAll((all) => all.every((img) => img.complete && img.naturalWidth > 0));
		const reconnect = async () => {
			await expect(shown).toHaveCount(5);
			await expect.poll(loaded, { timeout: 60_000 }).toBe(true);
			loads = 0;
			const history = page.waitForResponse((response) => response.url().includes("/history?"));
			await page.evaluate(() => window.__moltis_state.ws.close());
			await cut(page);
			await connected(page);
			expect((await (await history).body()).length).toBeLessThan(20_000);
		};
		await page.evaluate((chat) => window.__moltis_modules.sessions.switchSession(chat), first);
		await reconnect();
		await expect.poll(loaded).toBe(true);
		expect(loads).toBe(0);
		await page.reload();
		await waitForChatRendered(page);
		await reconnect();
		await say(page, "and now");
		await expect.poll(loaded).toBe(true);
		expect(loads).toBe(0);
		expect(model.times("five on a phone")).toBe(1);
	});

	test("a model without vision answers, and the photo stays for the others", async ({ page }) => {
		model.blind = true;
		await send(page, "what is on this", [await photo(page, "one.jpg", 1600, 1200)]);
		await expect(page.locator("#messages .msg.assistant").last()).toContainText("Heard:");
		await send(page, "and what day is it");
		await expect.poll(() => model.times("what day is it")).toBe(1);
		await expect(page.locator("#messages .msg.assistant")).toHaveCount(2);
		await expect(page.locator("#messages")).not.toContainText("not supported");
		expect(model.last()).toContain("You cannot open it right now");

		model.blind = false;
		await send(page, "look again now");
		await expect.poll(() => model.times("look again now")).toBe(1);
		expect(model.last()).toContain('"image_url"');
	});

	test("one the browser cannot open is refused with a reason", async ({ page }) => {
		const file = { name: "raw.heic", mimeType: "image/heic", buffer: Buffer.alloc(70_000, 7) };
		await page.locator("#attachInput").setInputFiles([file, NOTE]);
		await expect(page.getByText("I can't open raw.heic. Save it as a JPEG")).toBeVisible();
		await expect(page.locator(".media-preview-item")).toHaveCount(1);
		await expect(page.locator(".media-preview-item")).toContainText("note.txt");
	});

	test("a text that is too long comes back to the box", async ({ page }) => {
		const before = await send(page, `too long ${"é".repeat(2_200_000)}`);
		await expect(page.locator("[data-chat-send-error]")).toContainText("too long");
		await expect(page.locator("#chatInput")).toHaveValue(/^too long é/);
		expect(opened).toBe(before);
		expect(model.times("too long")).toBe(0);
	});
});
