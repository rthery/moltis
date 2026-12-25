const http = require("node:http");
const { expect, test } = require("../base-test");
const { createSession, waitForChatRendered } = require("../helpers");

const SLOW = "count slowly";

/** The second machine of the family gateway: answers at once, or stops after a few words when asked to be slow. */
function startModel() {
	const asked = [];
	const server = http.createServer((req, res) => {
		let body = "";
		req.on("data", (part) => {
			body += part;
		});
		req.on("end", () => {
			if (req.method === "GET") return res.end('{"object":"list","data":[{"id":"big","object":"model"}]}');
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
		server.listen(Number(test.info().project.metadata.helperPort), "127.0.0.1", () => resolve({ times, stop }));
	});
}

const banner = (page) => page.locator("#familySessionBanner");
const users = (page, text) => page.locator("#messages .msg.user", { hasText: text });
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
		await page.route(/\/api\/sessions\/[^/]+\/history\?.*limit=120/, async (route) => {
			asked++;
			await new Promise((done) => setTimeout(done, 4_000));
			await route.continue().catch(() => undefined);
		});
		await connections(page, (ws, number) => {
			ws.connectToServer();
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

test.describe("Family mode: drafts", () => {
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
