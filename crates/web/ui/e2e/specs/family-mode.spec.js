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
});
