const { expect, test } = require("../base-test");
const { expectRpcOk, waitForChatRendered } = require("../helpers");

/** The page shows a new chat before the server has made it. */
async function serverHas(page, key) {
	await expect
		.poll(async () => {
			const listed = await expectRpcOk(page, "sessions.list", {});
			return listed.payload.some((session) => session.key === key);
		})
		.toBe(true);
}

test.describe("Family mode (Vesta front door)", () => {
	test("hidden pages redirect to the chat", async ({ page }) => {
		await page.goto("/monitoring");
		await expect(page).toHaveURL(/\/chats\//);
	});

	test("settings list only the family sections", async ({ page }) => {
		await page.goto("/settings/agents");
		await expect(page).toHaveURL(/\/settings\/profile$/);
		const sections = page.locator(".settings-sidebar [data-section]");
		await expect(sections).toHaveCount(4);
		await expect(page.locator('.settings-sidebar [data-section="memory"]')).toBeVisible();
		await expect(page.locator('.settings-sidebar [data-section="mcp"]')).toBeVisible();
		await expect(page.locator('.settings-sidebar [data-section="about"] .family-settings-nav-label')).toHaveText(
			"About",
		);
		await expect(page.getByRole("button", { name: "Back to chats" })).toBeVisible();
		await expect(page.locator("#familyNewChatBtn")).toBeHidden();
	});

	test("top bar is the Penates shell: brand, new chat, launcher, account", async ({ page }) => {
		await page.goto("/chats/main");
		await expect(page.locator("html")).toHaveAttribute("data-family", "");
		await expect(page.locator(".family-brand")).toHaveText("e2e-botAssistant");
		await expect(page.locator("#settingsBtn")).toHaveCount(0);
		await expect(page.locator(".theme-btn")).toHaveCount(0);
		await expect(page.locator("#memoryInfo")).toHaveCount(0);
		await expect(page.locator("#sessionTabBar")).toBeHidden();
		const actions = page.locator("#familyTopbarActions");
		await expect(actions.getByRole("button", { name: "New chat" })).toBeVisible();

		const launcherBtn = actions.getByRole("button", { name: "Services" });
		await launcherBtn.click();
		const launcher = page.locator("#familyLauncher");
		await expect(launcher).toBeVisible();
		await expect(launcher.getByRole("link")).toHaveText(["Visum", "RecipesGarum", "VestaAssistant"]);
		const glyph = (name) => launcher.getByRole("link", { name }).locator("use");
		await expect(glyph("Visum")).toHaveAttribute("href", "#fg-visum");
		await expect(glyph("Recipes")).toHaveAttribute("href", "#fg-soup");
		await expect(launcher.getByRole("link", { name: "Vesta" })).toHaveAttribute("aria-current", "page");
		await expect(launcher.getByRole("link", { name: "Visum" })).not.toHaveAttribute("aria-current");
		await expect(launcher.getByRole("link", { name: "Visum" })).toHaveAttribute("href", "https://visum.example.org");
		await page.keyboard.press("Escape");
		await expect(launcher).toBeHidden();
		await expect(launcherBtn).toBeFocused();

		await actions.getByRole("button", { name: "Account" }).click();
		const menu = page.getByRole("menu");
		await expect(menu).toBeVisible();
		await expect(menu.locator(".family-menu-name")).toHaveText("e2e-user");
		await expect(menu.getByRole("menuitem")).toHaveText(["e2e-bot settings", "Penates account", "Sign out"]);
		await expect(menu.getByRole("menuitem", { name: "Penates account" })).toHaveAttribute(
			"href",
			"https://atrium.example.org/account",
		);
		await menu.getByRole("menuitem", { name: "e2e-bot settings" }).click();
		await expect(page).toHaveURL(/\/settings\/profile$/);
		await expect(menu).toBeHidden();
	});

	test("an installed app's link is offered to install once", async ({ page }) => {
		const fire = () =>
			page.evaluate(() => {
				const event = new Event("beforeinstallprompt", { cancelable: true });
				event.prompt = () => Promise.resolve();
				window.dispatchEvent(event);
			});
		await page.goto("/chats/main#install");
		await expect(page.locator("#familyLauncherBtn")).toBeVisible();
		await expect(page).toHaveURL(/\/chats\/main$/);
		await fire();
		const offer = page.locator("#familyInstallOffer");
		await expect(offer).toContainText("Install e2e-bot as an app?");
		await offer.getByRole("button", { name: "Install" }).click();
		await expect(offer).toHaveCount(0);
		await fire();
		await expect(offer).toHaveCount(0);
	});

	test("Sign out logs out of the front door, then Atrium", async ({ page }) => {
		await page.route("https://atrium.example.org/**", (route) => route.fulfill({ body: "signed out" }));
		await page.goto("/chats/main");
		const logout = page.waitForRequest((r) => r.url().endsWith("/auth/logout") && r.method() === "POST");
		await page.getByRole("button", { name: "Account" }).click();
		await page.getByRole("menuitem", { name: "Sign out" }).click();
		await logout;
		await expect(page).toHaveURL("https://atrium.example.org/signout");
	});

	test("Settings sits at the bottom of the sidebar, composer shows the hint", async ({ page }) => {
		await page.goto("/chats/main");
		const foot = page.locator(".family-sidebar-foot");
		await expect(foot.getByRole("button", { name: "Settings" })).toBeVisible();
		await expect(page.locator("#newSessionBtn")).toBeHidden();
		await expect(page.locator("#chatInput")).toHaveAttribute("placeholder", "Ask e2e-bot\u2026");
		await expect(page.locator(".family-composer-hint")).toHaveText(
			"e2e-bot can be wrong. She asks before sending, deleting or sharing anything.",
		);
		await expect(page.locator("#attachBtn")).toBeHidden();
	});

	test("Vesta branding: glyph, favicon and Inter", async ({ page }) => {
		await page.goto("/chats/main");
		await expect(page.locator("#titleLink .vesta-glyph")).toBeVisible();
		await expect(page.locator('link[rel="icon"]')).toHaveAttribute("href", /vesta\.svg$/);
		const font = await page.evaluate(() => getComputedStyle(document.body).fontFamily);
		expect(font).toMatch(/^"?Inter/);
	});

	for (const [theme, bg, accent] of [
		["dark", "rgb(0, 0, 0)", "#ededed"],
		["light", "rgb(255, 255, 255)", "#0a0a0a"],
	]) {
		test(`${theme} theme follows penates_prefs, monochrome`, async ({ page, context, baseURL }) => {
			await context.addCookies([{ name: "penates_prefs", value: `theme=${theme}&lang=en`, url: baseURL }]);
			await page.goto("/chats/main");
			await expect(page.locator("html")).toHaveAttribute("data-theme", theme);
			const vars = await page.evaluate(() => {
				const cs = getComputedStyle(document.documentElement);
				const v = (n) => cs.getPropertyValue(n).trim();
				return { accent: v("--accent"), ok: v("--ok"), error: v("--error"), warn: v("--warn") };
			});
			expect(vars).toEqual({ accent, ok: accent, error: accent, warn: accent });
			const bodyBg = await page.evaluate(() => getComputedStyle(document.body).backgroundColor);
			expect(bodyBg).toBe(bg);
		});
	}

	test("welcome renders the family config", async ({ page }) => {
		await page.goto("/chats/main");
		const card = page.locator("#welcomeCard.family-welcome");
		await expect(card).toBeVisible();
		await expect(card.locator(".family-welcome-title")).toHaveText(/^Good (morning|afternoon|evening) e2e-user$/);
		await expect(card.locator(".family-welcome-intro")).toHaveText("I'm Vesta, the family assistant. I run at home.");
		const rows = card.locator(".family-service");
		await expect(rows).toHaveCount(2);
		await expect(rows.nth(0)).not.toHaveClass(/is-off/);
		await expect(rows.nth(0).locator("use")).toHaveAttribute("href", "#fg-bookmark");
		await expect(rows.nth(1)).toHaveClass(/is-off/);
		await expect(rows.nth(1)).toContainText("Coming with Odeum.");
		await expect(card.locator(".family-today")).toHaveCount(0);
		const chips = await card.locator(".family-chip").allTextContents();
		expect(chips.length).toBeGreaterThan(0);
		expect(chips.join()).not.toMatch(/photos|playlists|mail/i);
		await expect(card).not.toContainText("Hatch a new agent");
		await expect(card).not.toContainText("sandbox");
		await expect(page.locator("[data-welcome-agents]")).toHaveCount(0);
	});

	test("a suggestion chip fills the composer", async ({ page }) => {
		await page.goto("/chats/main");
		const chip = page.locator(".family-chip", { hasText: "Remember something for me" });
		await chip.click();
		await expect(page.locator("#chatInput")).toHaveValue("Remember something for me");
		await expect(page.locator("#chatInput")).toBeFocused();
	});

	test("composer has no model picker or context bar", async ({ page }) => {
		await page.goto("/chats/main");
		await expect(page.locator("#chatInput")).toBeVisible();
		await expect(page.locator("#modelCombo")).toBeHidden();
		await expect(page.locator("#reasoningCombo")).toBeHidden();
		await expect(page.locator("#tokenBar")).toBeHidden();
	});

	test("replies show no metadata, a second provider gets a status line", async ({ page }) => {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await expectRpcOk(page, "chat.clear", {});
		const reply = (provider, text, messageIndex) =>
			expectRpcOk(page, "system-event", {
				event: "chat",
				payload: {
					sessionKey: "main",
					state: "final",
					text,
					messageIndex,
					model: "qwen",
					provider,
					inputTokens: 100,
					outputTokens: 40,
					durationMs: 2000,
				},
			});

		await reply("custom-splash", "from flamma", 999801);
		const first = page.locator("#messages .msg.assistant").last();
		await expect(first).toContainText("from flamma");
		await expect(first.locator(".msg-model-footer")).toBeHidden();
		await expect(first).not.toContainText("tok/s");
		await expect(first.locator(".msg-provider-note")).toHaveCount(0);

		await reply("custom-macbook", "from the macbook", 999802);
		const second = page.locator("#messages .msg.assistant").last();
		await expect(second).toContainText("from the macbook");
		await expect(second.locator(".msg-provider-note")).toHaveText("Using the MacBook for this one");
		await expect(second.locator(":scope > :first-child")).toHaveClass(/msg-provider-note/);
		await expect(second).not.toContainText("custom-macbook");
	});
	test("answer duration sits in the action row, no tokens", async ({ page }) => {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await expectRpcOk(page, "chat.clear", {});
		await expectRpcOk(page, "system-event", {
			event: "chat",
			payload: {
				sessionKey: "main",
				state: "final",
				text: "took a while",
				messageIndex: 999811,
				model: "qwen",
				provider: "custom-splash",
				inputTokens: 100,
				outputTokens: 40,
				durationMs: 72000,
			},
		});
		const msg = page.locator("#messages .msg.assistant").last();
		await expect(msg).toContainText("took a while");
		await expect(msg.locator(".msg-action-bar .msg-answer-duration")).toHaveText("1 min 12 s");
		await expect(msg.locator(".msg-action-bar").getByRole("button", { name: "Copy as Markdown" })).toBeVisible();
		await expect(msg.locator(".msg-action-bar").getByRole("button", { name: "Retry" })).toBeVisible();
		await expect(msg.getByRole("button", { name: "Fork into new session" })).toHaveCount(0);
		await expect(msg).not.toContainText("tok/s");
	});

	test("formatAnswerDuration", async ({ page }) => {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		const out = await page.evaluate(async () => {
			const appScript = document.querySelector('script[type="module"][src*="js/app.js"]');
			const appUrl = new URL(appScript.src, window.location.origin);
			const prefix = appUrl.href.slice(0, appUrl.href.length - "js/app.js".length);
			const { formatAnswerDuration: f } = await import(`${prefix}js/helpers.js`);
			return [0, undefined, 40, 4200, 12000, 59940, 59960, 60000, 72000, 125000, 3600000].map(f);
		});
		expect(out).toEqual([
			null,
			null,
			"0.1 s",
			"4.2 s",
			"12.0 s",
			"59.9 s",
			"1 min",
			"1 min",
			"1 min 12 s",
			"2 min 5 s",
			"60 min",
		]);
	});

	const mcpApproval = (requestId, overrides = {}) => ({
		event: "exec.approval.requested",
		payload: {
			requestId,
			command: "visum.album_create",
			sessionKey: "main",
			details: {
				kind: "mcp",
				server: "visum",
				tool: "album_create",
				title: "Create an album",
				summary: "Album No\u00ebl 2025 with 25 photos",
				args: [
					{ key: "name", title: "Name", value: "No\u00ebl \u202e2025\u202c" },
					{ key: "photo_ids", title: null, value: "a1, b2\nc3" },
				],
				openWorld: false,
				timeoutSecs: 60,
				...overrides,
			},
		},
	});

	test("a shown approval card is reported as seen", async ({ page }) => {
		const sent = [];
		page.on("websocket", (ws) => ws.on("framesent", (frame) => sent.push(String(frame.payload))));
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await expectRpcOk(page, "system-event", mcpApproval("e2e-mcp-seen"));
		const seen = () => sent.filter((f) => f.includes("exec.approval.seen") && f.includes("e2e-mcp-seen"));
		await expect.poll(() => seen().length).toBe(1);
	});

	test("MCP approval card shows the question, summary and details", async ({ page }) => {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await expectRpcOk(page, "system-event", mcpApproval("e2e-mcp-render"));
		const card = page.locator("#approval-e2e-mcp-render");
		await expect(card).toBeVisible();
		await expect(card).toHaveAttribute("role", "group");
		await expect(card).toHaveAttribute("aria-label", "Create an album?");
		await expect(card.locator(".mcp-approval-question")).toHaveText("Create an album?");
		await expect(card.locator(".mcp-approval-server")).toHaveText("visum");
		await expect(card.locator(".mcp-approval-glyph use")).toHaveAttribute("href", "#fg-visum");
		await expect(card.locator(".mcp-approval-summary")).toHaveText("Album No\u00ebl 2025 with 25 photos");

		const toggle = card.locator(".mcp-approval-toggle");
		await expect(toggle).toHaveAttribute("aria-expanded", "false");
		await expect(card.locator(".mcp-approval-details")).toBeHidden();
		await toggle.click();
		await expect(toggle).toHaveAttribute("aria-expanded", "true");
		const rows = card.locator(".mcp-approval-row");
		await expect(rows).toHaveCount(2);
		await expect(rows.nth(0).locator("dt")).toHaveText("Name");
		await expect(rows.nth(0).locator("dd")).toHaveText("No\u00ebl \u202e2025\u202c");
		await expect(rows.nth(1).locator("dt")).toHaveText("photo_ids");

		const buttons = card.locator(".mcp-approval-actions button");
		await expect(buttons).toHaveText(["Allow", "Allow in this chat", "Don't allow"]);
		await expect(card.locator(".mcp-approval-countdown")).toHaveText(/^\d+s$/);
	});

	test("open-world MCP approval asks to send, details shown", async ({ page }) => {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await expectRpcOk(page, "system-event", mcpApproval("e2e-mcp-open", { openWorld: true, title: "Send an email" }));
		const card = page.locator("#approval-e2e-mcp-open");
		await expect(card.locator(".mcp-approval-question")).toHaveText("Send an email?");
		await expect(card.locator(".mcp-approval-details")).toBeVisible();
		await expect(card.locator(".mcp-approval-toggle")).toHaveCount(0);
		await expect(card.locator(".mcp-approval-actions button")).toHaveText(["Send", "Don't send"]);
		await expect(card).not.toContainText("Allow in this chat");
	});

	for (const [lang, fr, question, summary] of [
		["fr", true, "Cr\u00e9er <b>un album</b> ?", "Album <img src=x> avec 25 photos"],
		["fr", false, "Create an album ?", "Album No\u00ebl 2025 with 25 photos"],
		["en", true, "Create an album?", "Album No\u00ebl 2025 with 25 photos"],
	]) {
		test(`MCP approval card in ${lang}, server ${fr ? "with" : "without"} French text`, async ({ page }) => {
			await page.addInitScript((value) => localStorage.setItem("moltis-locale", value), lang);
			await page.goto("/chats/main");
			await waitForChatRendered(page);
			const id = `e2e-mcp-${lang}-${fr}`;
			const french = { title: "Cr\u00e9er <b>un album</b>", summary: "Album <img src=x> avec 25 photos" };
			await expectRpcOk(page, "system-event", mcpApproval(id, { fr: fr ? french : null }));
			const card = page.locator(`#approval-${id}`);
			await expect(card.locator(".mcp-approval-question")).toHaveText(question);
			await expect(card.locator(".mcp-approval-summary")).toHaveText(summary);
			await expect(card.locator("b, img")).toHaveCount(0);
			await card.locator(".mcp-approval-toggle").click();
			await expect(card.locator(".mcp-approval-row dd").first()).toHaveText("No\u00ebl \u202e2025\u202c");
		});
	}

	test("an approval that asks every time offers Allow and Don't allow only", async ({ page }) => {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		const always = mcpApproval("e2e-mcp-always", { canRemember: false, title: "Move or rename" });
		await expectRpcOk(page, "system-event", always);
		const card = page.locator("#approval-e2e-mcp-always");
		await expect(card.locator(".mcp-approval-question")).toHaveText("Move or rename?");
		await expect(card.locator(".mcp-approval-actions button")).toHaveText(["Allow", "Don't allow"]);
	});

	test("Allow in this chat sends remember=session, unknown request expires", async ({ page }) => {
		const sent = [];
		page.on("websocket", (ws) => {
			ws.on("framesent", (frame) => {
				if (typeof frame.payload !== "string") return;
				const msg = JSON.parse(frame.payload);
				if (msg.method === "exec.approval.resolve") sent.push(msg);
			});
		});
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await expectRpcOk(page, "system-event", mcpApproval("e2e-mcp-session"));
		const card = page.locator("#approval-e2e-mcp-session");
		await card.getByRole("button", { name: "Allow in this chat" }).click();
		await expect.poll(() => sent.length).toBe(1);
		expect(sent[0].params).toEqual({ requestId: "e2e-mcp-session", decision: "approved", remember: "session" });
		await expect(card.locator(".mcp-approval-status")).toHaveText("Expired: nothing was done");
		await expect(card.locator(".mcp-approval-actions")).toHaveCount(0);
	});

	test("an approval for another session stays out of the open chat", async ({ page }) => {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		const other = mcpApproval("e2e-mcp-other");
		other.payload.sessionKey = "session:e2e-elsewhere";
		await expectRpcOk(page, "system-event", other);
		await expectRpcOk(page, "system-event", mcpApproval("e2e-mcp-here"));
		await expect(page.locator("#approval-e2e-mcp-here")).toBeVisible();
		await expect(page.locator("#approval-e2e-mcp-other")).toHaveCount(0);
	});
	const toolEvent = (state, toolCallId, extra = {}) => ({
		event: "chat",
		payload: {
			sessionKey: "main",
			runId: "e2e-run",
			state,
			toolCallId,
			toolName: "mcp__visum__photos_search",
			...extra,
		},
	});
	const toolArgs = { query: "No\u00ebl", year: 2025 };

	test("an MCP tool call shows as one status line with a spinner", async ({ page }) => {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await expectRpcOk(page, "chat.clear", {});
		await expectRpcOk(page, "system-event", toolEvent("tool_call_start", "e2e-run1", { arguments: toolArgs }));
		const line = page.locator("#tool-e2e-run-e2e-run1");
		await expect(line).toBeVisible();
		await expect(line.locator(".family-tool-label")).toHaveText("Photos search\u2026");
		await expect(line.locator(".family-tool-icon-running")).toBeVisible();
		await expect(line.locator(".family-tool-line")).toHaveAttribute("aria-expanded", "false");
		await expect(page.locator("#messages .exec-card")).toHaveCount(0);
		await expect(page.locator("#messages")).not.toContainText("mcp__");
	});

	test("a finished MCP tool call shows its count and expands to details", async ({ page }) => {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await expectRpcOk(page, "chat.clear", {});
		await expectRpcOk(
			page,
			"system-event",
			toolEvent("tool_call_start", "e2e-ok", { arguments: toolArgs, toolTitle: "Search photos" }),
		);
		const items = Array.from({ length: 25 }, (_, i) => ({ id: `p${i}` }));
		await expectRpcOk(page, "system-event", toolEvent("tool_call_end", "e2e-ok", { success: true, result: { items } }));
		const line = page.locator("#tool-e2e-run-e2e-ok");
		await expect(line.locator(".family-tool-label")).toHaveText("Search photos \u00b7 25 results");
		await expect(line.locator(".family-tool-icon-ok")).toBeVisible();
		await expect(line.locator(".family-tool-icon-running")).toHaveCount(0);
		await expect(line.locator(".family-tool-retry")).toHaveCount(0);

		const toggle = line.locator(".family-tool-line");
		const details = line.locator(".family-tool-details");
		await expect(details).toBeHidden();
		await toggle.click();
		await expect(toggle).toHaveAttribute("aria-expanded", "true");
		await expect(details).toBeVisible();
		const rows = details.locator(".family-tool-row");
		await expect(rows).toHaveCount(3);
		await expect(rows.nth(0).locator("dt")).toHaveText("query");
		await expect(rows.nth(0).locator("dd")).toHaveText("No\u00ebl");
		await expect(rows.nth(1).locator("dd")).toHaveText("2025");
		await expect(rows.nth(2).locator("dt")).toHaveText("Result");
		await expect(rows.nth(2).locator("dd")).toContainText('"items"');
		await expect(page.locator("#messages .exec-card")).toHaveCount(0);
		await expect(page.locator("#messages")).not.toContainText("$ mcp__");
	});

	test("the answer after a rejected tool call is shown", async ({ page }) => {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await expectRpcOk(page, "chat.clear", {});
		const answer = (text, messageIndex) => ({
			event: "chat",
			payload: { sessionKey: "main", runId: `e2e-${messageIndex}`, state: "final", text, messageIndex },
		});
		const rejected = { success: false, rejected: true, error: { detail: "missing field" } };
		await expectRpcOk(page, "system-event", toolEvent("tool_call_end", "e2e-rejected", rejected));
		// Nothing of a rejected call is stored: the answer comes right after the question.
		await expectRpcOk(page, "system-event", answer("First answer", 1));
		await expect(page.locator("#messages .msg.assistant").last()).toContainText("First answer");
		await expectRpcOk(page, "system-event", answer("Second answer", 3));
		await expect(page.locator("#messages .msg.assistant").last()).toContainText("Second answer");
	});

	test("a failed MCP tool call says the service didn't answer, Try again refills", async ({ page }) => {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await expectRpcOk(page, "chat.clear", {});
		await expectRpcOk(page, "system-event", {
			event: "chat",
			payload: { sessionKey: "main", state: "user_message", text: "Mes photos de la plage", seq: 999901 },
		});
		await expectRpcOk(page, "system-event", toolEvent("tool_call_start", "e2e-err", { arguments: toolArgs }));
		await expectRpcOk(
			page,
			"system-event",
			toolEvent("tool_call_end", "e2e-err", {
				success: false,
				error: { detail: "MCP tool error: connection refused" },
			}),
		);
		const line = page.locator("#tool-e2e-run-e2e-err");
		await expect(line.locator(".family-tool-label")).toHaveText("Visum didn't answer");
		await expect(line.locator(".family-tool-icon-err")).toBeVisible();
		await expect(line.locator(".family-tool-details")).toBeHidden();
		await expect(line.locator(".family-tool-line")).not.toContainText("MCP tool error");

		await line.locator(".family-tool-line").click();
		const errRow = line.locator(".family-tool-row").last();
		await expect(errRow.locator("dt")).toHaveText("Error");
		await expect(errRow.locator("dd")).toHaveText("MCP tool error: connection refused");

		await line.getByRole("button", { name: "Try again" }).click();
		await expect(page.locator("#chatInput")).toHaveValue("Mes photos de la plage");
		await expect(page.locator("#chatInput")).toBeFocused();
		await expect(page.locator("#messages .exec-card")).toHaveCount(0);
	});

	for (const [state, message, en, fr] of [
		["denied", "the user refused this call to", "Photos search \u00b7 not allowed", "Photos search \u00b7 refus\u00e9"],
		[
			"expired",
			"nobody answered the approval request for",
			"Photos search \u00b7 you didn't answer",
			"Photos search \u00b7 tu n'as pas r\u00e9pondu",
		],
	]) {
		for (const [lang, text] of [
			["en", en],
			["fr", fr],
		]) {
			test(`a ${state} approval is not shown as a service failure (${lang})`, async ({ page }) => {
				await page.addInitScript((value) => localStorage.setItem("moltis-locale", value), lang);
				await page.goto("/chats/main");
				await waitForChatRendered(page);
				await expectRpcOk(page, "chat.clear", {});
				const id = `e2e-${state}-${lang}`;
				await expectRpcOk(page, "system-event", toolEvent("tool_call_start", id, { arguments: toolArgs }));
				await expectRpcOk(
					page,
					"system-event",
					toolEvent("tool_call_end", id, {
						success: false,
						error: { detail: `${message} mcp__visum__photos_search; it did not run` },
					}),
				);
				const line = page.locator(`#tool-e2e-run-${id}`);
				await expect(line.locator(".family-tool-label")).toHaveText(text);
				await expect(line.locator(`svg.family-tool-icon-${state}`)).toBeVisible();
				await expect(line.locator(".family-tool-retry")).toHaveCount(0);
				await expect(line.locator(".family-tool-icon-err")).toHaveCount(0);
			});
		}
	}
});

test.describe("Family chat list and phone layout", () => {
	const { createSession } = require("../helpers");
	const activeKey = (page) => page.evaluate(() => window.__moltis_stores.sessionStore.activeSessionKey.value);
	const row = (page, key) => page.locator(`.family-chat-row:has(a[data-session-key="${key}"])`);

	async function newLabeledChat(page, label) {
		await createSession(page);
		const key = await activeKey(page);
		await serverHas(page, key);
		await expectRpcOk(page, "sessions.patch", { key, label });
		await expect(row(page, key).locator(".family-chat-title")).toHaveText(label);
		return key;
	}

	async function openRowMenu(page, key) {
		const r = row(page, key);
		await r.hover();
		await r.locator(".family-chat-more").click();
		const menu = r.getByRole("menu");
		await expect(menu).toBeVisible();
		return menu;
	}

	test("chats are grouped by day and never titled with a session key", async ({ page }) => {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		const older = await newLabeledChat(page, "Recette des cr\u00eapes");
		const oldest = await newLabeledChat(page, "Photos de No\u00ebl");
		await newLabeledChat(page, "Menu du soir");
		await createSession(page);
		const untitled = await activeKey(page);

		await page.evaluate(
			({ older, oldest }) => {
				const store = window.__moltis_stores.sessionStore;
				const day = 24 * 60 * 60 * 1000;
				for (const [key, ago] of [
					[older, day],
					[oldest, 10 * day],
				]) {
					const s = store.getByKey(key);
					s.updatedAt = Date.now() - ago;
					s.createdAt = s.updatedAt;
					s.dataVersion.value++;
				}
				store.notify();
			},
			{ older, oldest },
		);
		await expect(page.locator(".family-chat-group-title")).toHaveText(["Today", "Yesterday", "Earlier"]);
		await expect(page.locator('.family-chat-group:has([data-group="yesterday"]) .family-chat-title')).toHaveText([
			"Recette des cr\u00eapes",
		]);
		await expect(row(page, untitled)).toHaveCount(0);
		await expect(row(page, "main")).toHaveCount(0);
		for (const title of await page.locator(".family-chat-title").allTextContents()) {
			expect(title).not.toMatch(/^(main|session:|cron:)/);
		}
		await expect(page.locator("#sessionList")).not.toContainText("session:");
		await expect(page.locator("#archivedSessionsRow")).toBeHidden();
		await expect(page.locator("#sessionSearch")).toHaveAttribute("placeholder", "Search chats");
		await expect(page.locator(".family-chat .session-icon, .family-chat .session-badge")).toHaveCount(0);
	});

	test("rename from the row menu updates the title", async ({ page }) => {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		const key = await newLabeledChat(page, "Before rename");
		const menu = await openRowMenu(page, key);
		await expect(menu.getByRole("menuitem")).toHaveText(["Rename", "Archive", "Delete"]);
		await menu.getByRole("menuitem", { name: "Rename" }).click();
		const input = page.getByRole("textbox", { name: "Chat name" });
		await expect(input).toBeFocused();
		await expect(input).toHaveValue("Before rename");
		await input.fill("Vacances \u00e0 la mer");
		await input.press("Enter");
		await expect(row(page, key).locator(".family-chat-title")).toHaveText("Vacances \u00e0 la mer");
		await page.reload();
		await expect(row(page, key).locator(".family-chat-title")).toHaveText("Vacances \u00e0 la mer");
	});

	test("delete asks for confirmation, archive hides the chat", async ({ page }) => {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		const doomed = await newLabeledChat(page, "To delete");
		const shelved = await newLabeledChat(page, "To archive");

		await (await openRowMenu(page, doomed)).getByRole("menuitem", { name: "Delete" }).click();
		const dialog = page.locator(".provider-modal", { hasText: "Delete this chat?" });
		await expect(dialog).toBeVisible();
		await dialog.getByRole("button", { name: "Cancel" }).click();
		await expect(dialog).toBeHidden();
		await expect(row(page, doomed)).toHaveCount(1);

		await (await openRowMenu(page, doomed)).getByRole("menuitem", { name: "Delete" }).click();
		await dialog.getByRole("button", { name: "Delete" }).click();
		await expect(row(page, doomed)).toHaveCount(0);

		await (await openRowMenu(page, shelved)).getByRole("menuitem", { name: "Archive" }).click();
		await expect(row(page, shelved)).toHaveCount(0);
		await expect(page).not.toHaveURL(new RegExp(shelved.replace(/:/g, "/")));
	});

	test("Archived at the bottom of the list brings a chat back to its day group", async ({ page }) => {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		const key = await newLabeledChat(page, "Liste de courses");
		const toggle = page.getByRole("button", { name: "Archived", exact: true });
		const group = page.locator('.family-chat-group:has([data-group="today"]) .family-chat-title');

		await (await openRowMenu(page, key)).getByRole("menuitem", { name: "Archive" }).click();
		await expect(row(page, key)).toHaveCount(0);
		await expect(toggle).toHaveAttribute("aria-expanded", "false");

		await toggle.click();
		const archived = page.locator(`.family-archived-chat[data-session-key="${key}"]`);
		await expect(archived).toHaveText("Liste de courses");
		await archived.getByRole("button", { name: "Unarchive Liste de courses" }).click();
		await expect(archived).toHaveCount(0);
		await expect(group.filter({ hasText: "Liste de courses" })).toHaveCount(1);
		if ((await page.locator(".family-archived-chat").count()) === 0) await expect(toggle).toHaveCount(0);
	});

	test("phone: drawer opens and closes with the scrim and Esc, send stays visible", async ({ page }) => {
		await page.setViewportSize({ width: 390, height: 844 });
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		const panel = page.locator("#sessionsPanel");
		const scrim = page.locator("#sessionsOverlay");
		const menuBtn = page.getByRole("button", { name: "Open chats" });

		await expect(page.locator("body > header")).toBeHidden();
		await expect(menuBtn).toBeVisible();
		const headerBox = await page.locator(".family-chat-header").boundingBox();
		expect(headerBox?.height).toBe(56);
		await expect(page.locator(".family-chat-header #sessionNameMount")).toHaveText("New chat");
		await expect(page.locator(".family-chat-header .family-header-new")).toBeVisible();
		await expect(panel).toBeHidden();

		await menuBtn.click();
		await expect(panel).toBeVisible();
		await expect(scrim).toBeVisible();
		await expect(menuBtn).toHaveAttribute("aria-expanded", "true");
		await expect(page.getByRole("button", { name: "Close chats" })).toBeFocused();
		await expect(panel.locator(".family-chat-group-title").first()).toHaveText("Today");

		await scrim.click({ position: { x: 370, y: 420 } });
		await expect(panel).toBeHidden();
		await expect(scrim).toBeHidden();
		await expect(menuBtn).toBeFocused();

		await menuBtn.click();
		await expect(panel).toBeVisible();
		await page.keyboard.press("Escape");
		await expect(panel).toBeHidden();
		await expect(menuBtn).toBeFocused();
		await expect(menuBtn).toHaveAttribute("aria-expanded", "false");

		const send = page.locator("#sendBtn");
		await expect(send).toBeVisible();
		await page
			.locator("#chatInput")
			.fill("Un message assez long pour remplir toute la ligne du compositeur sur un t\u00e9l\u00e9phone");
		const box = await send.boundingBox();
		expect(box).not.toBeNull();
		expect(box.x + box.width).toBeLessThanOrEqual(390);
		expect(box.y + box.height).toBeLessThanOrEqual(844);
		const fontSize = await page.locator("#chatInput").evaluate((el) => getComputedStyle(el).fontSize);
		expect(fontSize).toBe("16px");
	});
	test("phone: Settings opens as a list, a page goes back to the list, then to the chats", async ({ page }) => {
		await page.setViewportSize({ width: 375, height: 812 });
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await page.getByRole("button", { name: "Open chats" }).click();
		await page.locator(".family-sidebar-foot").getByRole("button", { name: "Settings" }).click();
		const head = page.locator(".family-settings-phead");
		await expect(head.getByRole("heading")).toHaveText("Settings");
		await expect(page.locator("body > header")).toBeHidden();
		const about = page.locator('.settings-sidebar [data-section="about"]');
		await expect(about.locator(".family-settings-nav-sub")).toHaveText("Model and versions");
		await about.click();
		await expect(head.getByRole("heading")).toHaveText("About");
		await expect(page.locator(".settings-sidebar")).toBeHidden();
		await head.getByRole("button").click();
		await expect(head.getByRole("heading")).toHaveText("Settings");
		await head.getByRole("button").click();
		await expect(page).toHaveURL(/\/chats\//);
	});
});

test.describe("Family mode memories", () => {
	async function clearMemories(page) {
		const listed = await expectRpcOk(page, "memory.list", {});
		for (const entry of listed.payload.entries) {
			await expectRpcOk(page, "memory.delete", { id: entry.id });
		}
	}

	async function openMemories(page) {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await clearMemories(page);
	}

	test("Memories page lists saved memories, Delete then Undo restores one", async ({ page }) => {
		await openMemories(page);
		const savedAt = Date.UTC(2026, 11, 12, 12);
		await expectRpcOk(page, "memory.restore", { text: "L\u00e9a est allergique aux noix", created_at: savedAt });
		await expectRpcOk(page, "memory.restore", { text: "Camille pr\u00e9f\u00e8re les albums par mois" });

		await page.goto("/settings/memory");
		await expect(page.locator('.settings-sidebar [data-section="memory"] .family-settings-nav-label')).toHaveText(
			"Memories",
		);
		await expect(page.locator(".family-memories-title")).toHaveText("Memories");
		const rows = page.locator(".family-memory-row");
		await expect(rows).toHaveCount(2);
		await expect(rows.nth(0).locator(".family-memory-text")).toHaveText("L\u00e9a est allergique aux noix");
		await expect(rows.nth(0).locator(".family-memory-meta")).toHaveText(/^Saved (12 Dec|Dec 12)$/);
		await expect(rows.nth(1).locator(".family-memory-meta")).toHaveCount(0);

		await rows.nth(0).getByRole("button", { name: "Delete memory" }).click();
		await expect(rows).toHaveCount(1);
		await expect(rows.nth(0).locator(".family-memory-text")).toHaveText(
			"Camille pr\u00e9f\u00e8re les albums par mois",
		);
		const toast = page.locator(".app-toast", { hasText: "Memory deleted" });
		await expect(toast).toBeVisible();
		await toast.getByRole("button", { name: "Undo" }).click();
		await expect(rows).toHaveCount(2);
		await expect(rows.nth(0).locator(".family-memory-text")).toHaveText("L\u00e9a est allergique aux noix");
		await expect(rows.nth(0).locator(".family-memory-meta")).toHaveText(/^Saved (12 Dec|Dec 12)$/);
	});

	test("Memories page explains how to save when empty, no backend settings", async ({ page }) => {
		await openMemories(page);
		await page.goto("/settings/memory");
		await expect(page.locator(".family-memory-empty")).toHaveText(
			"Nothing yet. Say \u201cremember that\u2026\u201d in a chat.",
		);
		await expect(page.locator(".family-memory-row")).toHaveCount(0);
		const main = page.locator("body");
		await expect(main).not.toContainText("QMD");
		await expect(main).not.toContainText("Embedding");
		await expect(page.locator(".family-memories select, .family-memories input")).toHaveCount(0);
	});

	const memoryEvent = (state, extra = {}) => ({
		event: "chat",
		payload: {
			sessionKey: "main",
			runId: "e2e-mem",
			state,
			toolCallId: "e2e-mem-save",
			toolName: "memory_save",
			...extra,
		},
	});

	test("memory_save in a chat reads Saved to your memories, Undo removes it", async ({ page }) => {
		await openMemories(page);
		await expectRpcOk(page, "chat.clear", {});
		const content = "Le portail se ferme \u00e0 22 h";
		await expectRpcOk(page, "memory.restore", { text: content });
		await expectRpcOk(page, "system-event", memoryEvent("tool_call_start", { arguments: { content } }));
		const line = page.locator("#tool-e2e-mem-e2e-mem-save");
		await expect(line.locator(".family-tool-label")).toHaveText("Remembering\u2026");
		await expectRpcOk(page, "system-event", memoryEvent("tool_call_end", { success: true, result: { saved: true } }));
		await expect(line.locator(".family-tool-label")).toHaveText("Saved to your memories");
		await expect(line.locator(".family-tool-icon-ok")).toBeVisible();
		await expect(page.locator("#messages .exec-card")).toHaveCount(0);
		await expect(page.locator("#messages")).not.toContainText("memory_save");

		const toast = page.locator(".app-toast", { hasText: "Saved to your memories" });
		await toast.getByRole("button", { name: "Undo" }).click();
		await expect(line.locator(".family-tool-label")).toHaveText("Memory removed");
		const listed = await expectRpcOk(page, "memory.list", {});
		expect(listed.payload.entries.map((e) => e.text)).not.toContain(content);
	});

	test("a save made after the reply goes above it and leaves one reply", async ({ page }) => {
		await openMemories(page);
		await expectRpcOk(page, "chat.clear", {});
		await expectRpcOk(page, "system-event", memoryEvent("delta", { text: "Noted.", toolCallId: undefined }));
		const reply = page.locator("#messages .msg.assistant");
		await expect(reply).toHaveText("Noted.");
		const start = { arguments: { content: "The code is 12" }, afterReply: true };
		await expectRpcOk(page, "system-event", memoryEvent("tool_call_start", start));
		await expectRpcOk(page, "system-event", memoryEvent("tool_call_end", { success: true, result: { saved: true } }));
		await expectRpcOk(page, "system-event", memoryEvent("final", { text: "Noted.", messageIndex: 999999 }));
		await expect(reply).toHaveCount(1);
		await expect(reply).toContainText("Noted.");
		await expect(page.locator("#messages .family-memory + .msg.assistant")).toHaveCount(1);
	});
});

test.describe("Family mode profile and about", () => {
	const { createSession } = require("../helpers");
	const activeKey = (page) => page.evaluate(() => window.__moltis_stores.sessionStore.activeSessionKey.value);

	async function openProfile(page) {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await expectRpcOk(page, "user.preferences.update", { answer_language: null });
		await page.goto("/settings/profile");
		await expect(page.locator(".family-settings-title")).toHaveText("Profile");
	}

	test("Profile shows the read-only name, answer language persists after reload", async ({ page }) => {
		await openProfile(page);
		await expect(page.locator('.settings-sidebar [data-section="profile"] .family-settings-nav-label')).toHaveText(
			"Profile",
		);
		await expect(page.locator("[data-profile-name]")).toHaveText("e2e-user");
		await expect(page.locator(".family-settings input")).toHaveCount(0);

		const answer = page.getByRole("group", { name: "Answer language" });
		await expect(answer.getByRole("button", { name: "Same as my message" })).toHaveAttribute("aria-pressed", "true");
		await answer.getByRole("button", { name: "French" }).click();
		await expect(answer.getByRole("button", { name: "French" })).toHaveAttribute("aria-pressed", "true");
		await expect
			.poll(async () => (await expectRpcOk(page, "user.preferences.get", {})).payload.answer_language)
			.toBe("fr");

		await page.reload();
		await expect(answer.getByRole("button", { name: "French" })).toHaveAttribute("aria-pressed", "true");
		await expect(answer.getByRole("button", { name: "Same as my message" })).toHaveAttribute("aria-pressed", "false");
		await answer.getByRole("button", { name: "Same as my message" }).click();
		await expect
			.poll(async () => (await expectRpcOk(page, "user.preferences.get", {})).payload.answer_language)
			.toBeNull();
	});

	test("Profile theme buttons write penates_prefs and data-theme", async ({ page, context }) => {
		const saved = { name: "penates_prefs", value: "lang=en&icons=latin", domain: "127.0.0.1", path: "/" };
		await context.addCookies([saved]);
		await openProfile(page);
		const theme = page.getByRole("group", { name: "Theme" });
		await theme.getByRole("button", { name: "Dark" }).click();
		await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
		await expect(theme.getByRole("button", { name: "Dark" })).toHaveAttribute("aria-pressed", "true");
		let cookie = (await context.cookies()).find((c) => c.name === "penates_prefs");
		expect(cookie?.value).toMatch(/^theme=dark&lang=en&icons=latin$/);

		await theme.getByRole("button", { name: "Light" }).click();
		await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
		cookie = (await context.cookies()).find((c) => c.name === "penates_prefs");
		expect(cookie?.value).toMatch(/^theme=light&lang=/);
		await theme.getByRole("button", { name: "Auto" }).click();
		cookie = (await context.cookies()).find((c) => c.name === "penates_prefs");
		expect(cookie?.value).toMatch(/^theme=system&lang=/);
	});

	test("archived chat is listed and Unarchive brings it back to the chat list", async ({ page }) => {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await createSession(page);
		const key = await activeKey(page);
		await serverHas(page, key);
		await expectRpcOk(page, "sessions.patch", { key, label: "Vieille recette", archived: true });

		await page.goto("/settings/profile");
		await page.getByRole("button", { name: "Show", exact: true }).click();
		const row = page.locator(`.family-archived-row[data-session-key="${key}"]`);
		await expect(row).toHaveText(/Vieille recette/);
		await row.getByRole("button", { name: "Unarchive" }).click();
		await expect(row).toHaveCount(0);
		await expect
			.poll(async () => {
				const res = await expectRpcOk(page, "sessions.list", {});
				return res.payload.find((s) => s.key === key)?.archived;
			})
			.toBe(false);

		await page.goto("/chats/main");
		await expect(page.locator(`.family-chat-row:has(a[data-session-key="${key}"])`)).toHaveCount(1);
	});

	test("Delete all chats asks for confirmation", async ({ page }) => {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await createSession(page);
		const key = await activeKey(page);
		await serverHas(page, key);
		await expectRpcOk(page, "sessions.patch", { key, label: "\u00c0 effacer" });

		await page.goto("/settings/profile");
		await page.getByRole("button", { name: "Delete all\u2026" }).click();
		const dialog = page.locator(".provider-modal", { hasText: "Delete all your chats?" });
		await expect(dialog).toBeVisible();
		await dialog.getByRole("button", { name: "Cancel" }).click();
		await expect(dialog).toBeHidden();
		let listed = await expectRpcOk(page, "sessions.list", {});
		expect(listed.payload.some((s) => s.key === key)).toBe(true);

		await page.getByRole("button", { name: "Delete all\u2026" }).click();
		await dialog.getByRole("button", { name: "Delete" }).click();
		await expect(dialog).toBeHidden();
		await expect
			.poll(async () => {
				listed = await expectRpcOk(page, "sessions.list", {});
				return listed.payload.some((s) => s.key === key);
			})
			.toBe(false);
	});

	test("About shows the model label, the MacBook line and versions", async ({ page }) => {
		await page.goto("/settings/about");
		await expect(page.locator(".family-settings-title")).toHaveText(/^About /);
		await expect(page.locator('[data-about="model"] .family-settings-value')).toHaveText(/Flamma$/);
		const helper = page.locator('[data-about="helper"]');
		await expect(helper.locator(".family-settings-label")).toHaveText("The MacBook");
		await expect(helper.locator(".family-settings-value")).toHaveText("Asleep");
		await expect(page.locator('[data-about="version"] .family-settings-value')).toHaveText(
			/^Vesta 0\.1\.0 \u00b7 Moltis \S+$/,
		);
		const credits = page.locator('[data-about="credits"]');
		await expect(credits).toContainText("Open-Meteo.com");
		await expect(credits).toContainText("GeoNames");
	});

	for (const [state, label] of [
		["awake", "Awake"],
		["asleep", "Asleep"],
	]) {
		test(`About asks once and shows the MacBook ${state}`, async ({ page }) => {
			const asked = [];
			await page.routeWebSocket(/\/ws\//, (ws) => {
				const server = ws.connectToServer();
				ws.onMessage((message) => {
					const frame = JSON.parse(message);
					if (frame.method !== "family.helper.status") return server.send(message);
					asked.push(frame.params);
					ws.send(JSON.stringify({ type: "res", id: frame.id, ok: true, payload: { state } }));
				});
			});
			await page.goto("/settings/about");
			await expect(page.locator('[data-about="helper"] .family-settings-value')).toHaveText(label);
			expect(asked).toEqual([{}]);
		});
	}
});

test.describe("Family mode connected services", () => {
	/** Stands in for the front door's `/_vesta/services` endpoints. */
	async function mockFrontDoor(page, services, { failList = false } = {}) {
		const calls = [];
		await page.route(
			(url) => url.pathname === "/_vesta/services",
			(route) => {
				if (failList) return route.fulfill({ status: 503, body: "" });
				return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(services) });
			},
		);
		await page.route(
			(url) => url.pathname.startsWith("/_vesta/services/"),
			(route) => {
				const request = route.request();
				const url = new URL(request.url());
				const [name, action] = url.pathname.split("/").slice(-2);
				const next = url.searchParams.get("next");
				calls.push({ name, action, next, method: request.method(), csrf: request.headers()["x-vesta-request"] });
				const svc = services.find((s) => s.name === name);
				if (!svc) return route.fulfill({ status: 404, body: "" });
				svc.state = action === "off" ? "off" : "on";
				if (action === "off") return route.fulfill({ status: 204, body: "" });
				// Atrium's sign-in would land the user back on `next`.
				const location = `${next}${next.includes("?") ? "&" : "?"}signed-in=1`;
				return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ location }) });
			},
		);
		return calls;
	}

	const sample = () => [
		{ name: "visum", label: "Photos", description: "Search your photos and make albums.", glyph: "visum", state: "on" },
		{ name: "odeum", label: "Music", description: "Play your music.", glyph: "odeum", state: "reconnect" },
	];

	test("Connected services lists each service, Turn off restarts, Turn on goes through sign-in", async ({ page }) => {
		const services = sample();
		const calls = await mockFrontDoor(page, services);
		await page.goto("/settings/mcp");
		await expect(page.locator('.settings-sidebar [data-section="mcp"] .family-settings-nav-label')).toHaveText(
			"Connected services",
		);
		await expect(page.locator(".family-settings-title")).toHaveText("Connected services");
		await expect(page.locator("#mcpServers, .mcp-add-form")).toHaveCount(0);
		await expect(page.getByText("Popular MCP servers")).toHaveCount(0);

		const photos = page.locator('[data-service="visum"]');
		await expect(photos.locator(".family-settings-label")).toHaveText("Photos");
		await expect(photos.locator(".family-settings-caption")).toHaveText("Search your photos and make albums.");
		await expect(photos.locator("use")).toHaveAttribute("href", "#fg-visum");
		const music = page.locator('[data-service="odeum"]');
		await expect(music).toHaveAttribute("data-state", "reconnect");
		await expect(music.getByRole("button", { name: "Reconnect" })).toBeVisible();

		await photos.getByRole("button", { name: "Turn off" }).click();
		await expect(photos).toHaveAttribute("data-state", "off");
		await expect(photos.locator(".family-settings-caption")).toHaveText("Off. e2e-bot can't use Photos.");
		await photos.getByRole("button", { name: "Turn on" }).click();
		await expect(page).toHaveURL(/\/settings\/mcp\?signed-in=1$/, { timeout: 20_000 });
		await expect(page.locator('[data-service="visum"]')).toHaveAttribute("data-state", "on");
		expect(calls).toEqual([
			{ name: "visum", action: "off", next: null, method: "POST", csrf: "1" },
			{ name: "visum", action: "on", next: "/settings/mcp", method: "POST", csrf: "1" },
		]);
	});

	test("Connected services says so when the front door does not answer", async ({ page }) => {
		await mockFrontDoor(page, [], { failList: true });
		await page.goto("/settings/mcp");
		await expect(page.locator(".family-services-empty")).toHaveText("Your services didn't load. Try again later.");
	});

	const authEvent = (state, toolCallId, extra = {}) => ({
		event: "chat",
		payload: {
			sessionKey: "main",
			runId: "e2e-auth",
			state,
			toolCallId,
			toolName: "mcp__visum__photos_search",
			...extra,
		},
	});

	test("a 401 from a service shows a Reconnect card that goes through sign-in", async ({ page }) => {
		const services = sample();
		services[0].state = "reconnect";
		const calls = await mockFrontDoor(page, services);
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await expectRpcOk(page, "chat.clear", {});
		await expectRpcOk(page, "system-event", {
			event: "chat",
			payload: { sessionKey: "main", state: "user_message", text: "Mes photos de Noël", seq: 999911 },
		});
		await expectRpcOk(page, "system-event", authEvent("tool_call_start", "e2e-401", { arguments: {} }));
		await expectRpcOk(
			page,
			"system-event",
			authEvent("tool_call_end", "e2e-401", {
				success: false,
				error: { type: "auth_error", status: 401, detail: "Your session may have expired." },
			}),
		);
		const line = page.locator("#tool-e2e-auth-e2e-401");
		const card = line.locator(".family-reconnect");
		await expect(card.getByRole("heading")).toHaveText("Visum is disconnected");
		await expect(line.getByRole("button", { name: "Try again" })).toHaveCount(0);

		// The chat page drops the query from the address as it opens.
		const back = page.waitForRequest(/\/chats\/main\?signed-in=1$/, { timeout: 20_000 });
		await card.getByRole("button", { name: "Reconnect Visum" }).click();
		await back;
		await expect(page).toHaveURL(/\/chats\/main(\?signed-in=1)?$/);
		expect(calls).toEqual([{ name: "visum", action: "reconnect", next: "/chats/main", method: "POST", csrf: "1" }]);
	});

	test("a 403 from a service keeps the plain failure line", async ({ page }) => {
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await expectRpcOk(page, "chat.clear", {});
		await expectRpcOk(page, "system-event", authEvent("tool_call_start", "e2e-403", { arguments: {} }));
		await expectRpcOk(
			page,
			"system-event",
			authEvent("tool_call_end", "e2e-403", { success: false, error: { type: "auth_error", status: 403 } }),
		);
		const line = page.locator("#tool-e2e-auth-e2e-403");
		await expect(line.locator(".family-tool-label")).toHaveText("Visum didn't answer");
		await expect(line.locator(".family-reconnect")).toHaveCount(0);
		await expect(line.getByRole("button", { name: "Try again" })).toBeVisible();
	});
});

test.describe("Family mode location", () => {
	const LYON = { latitude: 45.76404, longitude: 4.83566 };

	/** Stands in for the front door's `/_vesta/location`. */
	async function mockLocation(page) {
		const calls = [];
		await page.route(
			(url) => url.pathname === "/_vesta/location",
			(route) => {
				const request = route.request();
				calls.push([request.method(), request.headers()["x-vesta-request"], request.postDataJSON()]);
				return request.method() === "DELETE"
					? route.fulfill({ status: 204, body: "" })
					: route.fulfill({ status: 200, contentType: "application/json", body: '{"town":"Lyon"}' });
			},
		);
		return calls;
	}

	const SENT = ["POST", "1", { latitude: 45.76, longitude: 4.84 }];
	const FORGOTTEN = ["DELETE", "1", null];
	const choice = (page, name) => page.locator("[data-profile-location]").getByRole("button", { name, exact: true });

	test("off by default; on sends a rounded place, off forgets it", async ({ page, context }) => {
		await context.setGeolocation(LYON);
		await context.grantPermissions(["geolocation"]);
		const calls = await mockLocation(page);
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		await page.goto("/settings/profile");
		await expect(choice(page, "Off")).toHaveAttribute("aria-pressed", "true");
		expect(calls).toEqual([]);

		await choice(page, "On").click();
		await expect.poll(() => calls).toEqual([SENT]);
		await page.goto("/chats/main");
		await expect.poll(() => calls).toEqual([SENT, SENT]);

		await page.goto("/settings/profile");
		await expect(choice(page, "On")).toHaveAttribute("aria-pressed", "true");
		await choice(page, "Off").click();
		await expect.poll(() => calls).toEqual([SENT, SENT, FORGOTTEN]);
		await page.goto("/chats/main");
		await waitForChatRendered(page);
		expect(calls).toHaveLength(3);
	});

	test("a refusal leaves the switch off and sends nothing", async ({ page, context }) => {
		await context.clearPermissions();
		const calls = await mockLocation(page);
		await page.addInitScript(() => {
			navigator.geolocation.getCurrentPosition = (_done, failed) => failed({ code: 1 });
		});
		await page.goto("/settings/profile");
		await choice(page, "On").click();
		await expect(page.getByText("Your browser refused.")).toBeVisible();
		await expect(choice(page, "Off")).toHaveAttribute("aria-pressed", "true");
		expect(calls).toEqual([]);
	});
});

test.describe("Family mode interface language", () => {
	test.use({ locale: "en-US" });

	const sendLang = (context, baseURL, lang) =>
		context.addCookies([{ name: "e2e_vesta_lang", value: lang, url: baseURL }]);
	const row = (page) => page.locator("[data-profile-ui-language]");
	const langPost = (page) => page.waitForRequest((r) => r.url().endsWith("/auth/lang") && r.method() === "POST");

	test("fr from the front door beats the browser and the stored locale, from the first render", async ({
		page,
		context,
		baseURL,
	}) => {
		await sendLang(context, baseURL, "fr");
		await page.addInitScript(() => {
			localStorage.setItem("moltis-locale", "en");
			window.__sawEnglish = false;
			new MutationObserver(() => {
				const placeholder = document.getElementById("chatInput")?.getAttribute("placeholder");
				const text = `${placeholder} ${document.getElementById("pageContent")?.textContent}`;
				if (/Ask e2e-bot|Good (morning|afternoon|evening)/.test(text)) window.__sawEnglish = true;
			}).observe(document, { subtree: true, childList: true, characterData: true, attributes: true });
		});
		await page.goto("/chats/main");
		await expect(page.locator("html")).toHaveAttribute("lang", "fr");
		await expect(page.locator(".family-welcome-title")).toHaveText(/^(Bonjour|Bonsoir)/);
		expect(await page.evaluate(() => window.__sawEnglish)).toBe(false);
	});

	test("without the header the stored locale applies and no interface language is offered", async ({ page }) => {
		await page.addInitScript(() => localStorage.setItem("moltis-locale", "fr"));
		await page.goto("/settings/profile");
		await expect(page.locator(".family-settings-title")).toHaveText("Profil");
		await expect(page.locator("html")).toHaveAttribute("lang", "fr");
		await expect(row(page)).toHaveCount(0);
		await expect(page.getByRole("button", { name: "Utiliser cette langue partout" })).toHaveCount(0);
	});

	test("choosing a language posts it to the front door and reloads", async ({ page, context, baseURL }) => {
		await sendLang(context, baseURL, "en");
		await page.goto("/settings/profile");
		await expect(row(page).getByRole("button")).toHaveText(["English", "Français"]);
		const post = langPost(page);
		await row(page).getByRole("button", { name: "Français", exact: true }).click();
		expect((await post).postDataJSON()).toEqual({ lang: "fr" });
		await expect(page.locator(".family-settings-title")).toHaveText("Profil");

		const everywhere = langPost(page);
		const reloaded = page.waitForEvent("load");
		await page.getByRole("button", { name: "Utiliser cette langue partout" }).click();
		expect((await everywhere).postDataJSON()).toEqual({ lang: "fr", everywhere: true });
		await reloaded;
		await expect(page.locator(".family-settings-title")).toHaveText("Profil");
		expect(await page.evaluate(() => localStorage.getItem("moltis-locale"))).toBeNull();
	});

	test("a refused language change shows an error", async ({ page, context, baseURL }) => {
		await sendLang(context, baseURL, "en");
		await page.route("**/auth/lang", (route) => route.fulfill({ status: 503 }));
		await page.goto("/settings/profile");
		await row(page).getByRole("button", { name: "Français", exact: true }).click();
		await expect(page.getByText("The language did not change. Try again.", { exact: true })).toBeVisible();
		await expect(page.locator(".family-settings-title")).toHaveText("Profile");
	});

	test("the theme button keeps the other preferences", async ({ page, context, baseURL }) => {
		await context.addCookies([{ name: "penates_prefs", value: "lang=fr&icons=latin&extra=1", url: baseURL }]);
		await page.goto("/settings/profile");
		await page.getByRole("group", { name: "Theme" }).getByRole("button", { name: "Dark" }).click();
		const cookie = (await context.cookies()).find((c) => c.name === "penates_prefs");
		expect(cookie?.value).toBe("theme=dark&lang=fr&icons=latin&extra=1");
	});
});
