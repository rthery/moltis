const { expect, test } = require("../base-test");
const { expectRpcOk, waitForWsConnected } = require("../helpers");

test.describe("Family mode (Vesta front door)", () => {
	test("hidden pages redirect to the chat", async ({ page }) => {
		await page.goto("/monitoring");
		await expect(page).toHaveURL(/\/chats\//);
	});

	test("settings list only the family sections", async ({ page }) => {
		await page.goto("/settings/agents");
		await expect(page).toHaveURL(/\/settings\/profile$/);
		const sections = page.locator(".settings-sidebar [data-section]");
		await expect(sections).toHaveCount(3);
		await expect(page.locator('.settings-sidebar [data-section="memory"]')).toBeVisible();
		await expect(page.locator('.settings-sidebar [data-section="mcp"]')).toBeVisible();
	});

	test("header keeps only settings, theme and chat", async ({ page }) => {
		await page.goto("/chats/main");
		await expect(page.locator("html")).toHaveAttribute("data-family", "");
		await expect(page.locator("#memoryInfo")).toBeHidden();
		await expect(page.locator("#commandPaletteBtn")).toBeHidden();
		await expect(page.locator('.header-actions a[title="Changelog"]')).toBeHidden();
		await expect(page.locator("#sessionTabBar")).toBeHidden();
		await expect(page.locator("#settingsBtn")).toBeVisible();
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

	test("theme switch writes penates_prefs", async ({ page, context }) => {
		await page.goto("/chats/main");
		await page.locator('.theme-btn[data-theme-val="dark"]').click();
		await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
		const cookie = (await context.cookies()).find((c) => c.name === "penates_prefs");
		expect(cookie?.value).toMatch(/^theme=dark&lang=/);
		expect(await page.evaluate(() => localStorage.getItem("moltis-theme"))).toBeNull();
	});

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
		await expect(card.locator(".family-chip")).toHaveCount(3);
		await expect(card).not.toContainText("Hatch a new agent");
		await expect(card).not.toContainText("sandbox");
		await expect(page.locator("[data-welcome-agents]")).toHaveCount(0);
	});

	test("a suggestion chip fills the composer", async ({ page }) => {
		await page.goto("/chats/main");
		await page.locator(".family-chip", { hasText: "Photos from last Christmas" }).click();
		await expect(page.locator("#chatInput")).toHaveValue("Photos from last Christmas");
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
		await waitForWsConnected(page);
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
});
