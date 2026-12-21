const { expect, test } = require("../base-test");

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
});
