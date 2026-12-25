const { mkdirSync, writeFileSync } = require("node:fs");
const path = require("node:path");
const { expect, test } = require("../base-test");
const { recording, startFakeVoiceServer } = require("../fake-voice-server");
const { createSession, waitForWsConnected, watchPageErrors } = require("../helpers");

const PORT = Number(process.env.MOLTIS_E2E_SPEECH_PORT);
const FIRST = "Quel temps fait-il demain ?";
const SECOND = "Stop, parle-moi plutôt de Lyon";
const LONG = "Demain, il fera **beau** à [Paris](https://meteo.example.org). ";

// One question at 1 s, and another at 7 s, while the long first answer plays.
const target = path.resolve(__dirname, "../../../../../target");
mkdirSync(target, { recursive: true });
const microphone = path.join(target, "e2e-voice-microphone.wav");
writeFileSync(
	microphone,
	recording(
		[
			[1, 1.5],
			[7, 1.5],
		],
		60,
	),
);

test.use({
	launchOptions: {
		args: [
			"--use-fake-device-for-media-stream",
			"--use-fake-ui-for-media-stream",
			`--use-file-for-fake-audio-capture=${microphone}%noloop`,
			"--autoplay-policy=no-user-gesture-required",
		],
	},
	permissions: ["microphone"],
});

const TWO = { deltas: ["Demain, il fera beau. ", "Prends quand même un pull. "] };

function answer(user) {
	if (user.includes("Lyon")) return { deltas: ["À Lyon, il ", "pleuvra."] };
	if (user.includes("album")) return { deltas: ["Je crée l'album. "], hang: true };
	return { deltas: [LONG, LONG.repeat(3), "```sh\nrm -rf\n```"] };
}

/** Requests that only read the prompt and the calendar. A late one of the test before, such as a chat title, is none. */
function warmUps(server) {
	return server.log.chats.filter((chat) => /^\[Calendar .* coming days: tomorrow .*\n\.$/s.test(chat.user));
}

/** The part of the next message that the warm-up reads: the calendar. */
const warmed = (chat) => chat.user.slice(0, -1);

const panel = (page) => page.getByRole("region", { name: "Voice conversation" });
const talk = (page) => page.getByRole("button", { name: "Talk", exact: true });

/** Records every state the panel goes through, and the microphone tracks. */
async function open(page) {
	await page.addInitScript(() => {
		window.voiceStates = [];
		window.voiceTracks = [];
		new MutationObserver(() => {
			const state = document.getElementById("familyVoice")?.dataset.state;
			if (state && window.voiceStates.at(-1) !== state) window.voiceStates.push(state);
		}).observe(document, { subtree: true, childList: true, attributes: true, attributeFilter: ["data-state"] });
		const media = navigator.mediaDevices;
		const getUserMedia = media.getUserMedia.bind(media);
		media.getUserMedia = async (constraints) => {
			window.voiceConstraints = constraints;
			const stream = await getUserMedia(constraints);
			window.voiceTracks.push(...stream.getTracks());
			return stream;
		};
	});
	await page.goto("/chats/main");
	await waitForWsConnected(page);
	await createSession(page);
}

const trackStates = (page) => page.evaluate(() => window.voiceTracks.map((track) => track.readyState));

test.describe("Family voice conversation", () => {
	let server;

	test.afterEach(async () => {
		await server?.close();
		server = null;
	});

	test("speaks the streamed answer, stops when talked over, and listens again", async ({ page }) => {
		test.setTimeout(60_000);
		const errors = watchPageErrors(page);
		server = await startFakeVoiceServer(PORT, {
			heard: [FIRST, SECOND],
			answer,
			clipSeconds: (text) => (text.includes("Paris") ? 4 : 0.4),
		});
		await open(page);
		await talk(page).click();
		await expect(panel(page)).toBeVisible();
		await expect(page.locator("#chatComposer")).toBeHidden();

		const messages = page.locator("#messages");
		await expect(messages.locator(".msg.user")).toHaveText([FIRST], { timeout: 15_000 });
		await expect(panel(page)).toHaveAttribute("data-state", "speaking");
		await expect(panel(page).getByText("Talk or tap here to interrupt.")).toBeVisible();

		await expect(messages.locator(".msg.user")).toHaveText([FIRST, SECOND], { timeout: 15_000 });
		await expect(messages.locator(".msg.assistant").last()).toContainText("À Lyon, il pleuvra.");
		await expect(panel(page)).toHaveAttribute("data-state", "listening", { timeout: 15_000 });

		expect(await page.evaluate(() => window.voiceStates)).toEqual([
			"starting",
			"listening",
			"transcribing",
			"thinking",
			"speaking",
			"listening",
			"transcribing",
			"thinking",
			"speaking",
			"listening",
		]);
		const said = server.log.spoken.filter((text) => text !== "OK.");
		expect(said[0]).toBe("Demain, il fera beau à Paris.");
		expect(said.at(-1)).toBe("À Lyon, il pleuvra.");
		expect(said.join(" ")).not.toMatch(/https?:|\*|`|rm -rf/);
		const turn = server.log.chats.find((chat) => chat.user.includes(FIRST));
		expect(turn.user).toContain("talking with you out loud");
		expect(turn.user).toContain("(Reply in French");
		// Opening the page had the model read this same prompt already.
		const [warm] = warmUps(server);
		expect(turn.user.startsWith(warmed(warm))).toBe(true);
		expect(warm.prompt).toBe(turn.prompt);
		expect(await page.evaluate(() => window.voiceConstraints.audio.echoCancellation)).toBe(true);
		await expect(page.locator("#messages audio")).toHaveCount(0);
		await expect(page.locator('#messages [title="Voice it"]')).toHaveCount(0);

		await panel(page).getByRole("button", { name: "End" }).click();
		await expect(panel(page)).toHaveCount(0);
		await expect(page.locator("#chatInput")).toBeVisible();
		await expect(talk(page)).toBeFocused();
		expect(await trackStates(page)).toEqual(["ended"]);
		expect(errors).toEqual([]);
	});

	test("opening a chat warms the prompt every chat shares, once", async ({ page }) => {
		const errors = watchPageErrors(page);
		server = await startFakeVoiceServer(PORT, { heard: [], answer });
		await page.goto("/chats/main");
		await waitForWsConnected(page);
		await expect.poll(() => warmUps(server)).toHaveLength(1);

		for (const text of ["Bonjour Lyon", "Encore Lyon"]) {
			await createSession(page);
			await page.locator("#chatInput").fill(text);
			await page.locator("#chatInput").press("Enter");
			await expect(page.locator("#messages .msg.assistant").last()).toContainText("À Lyon, il pleuvra.");
		}
		expect(warmUps(server)).toHaveLength(1);
		const [warm] = warmUps(server);
		const turns = server.log.chats.filter((chat) => chat.user.includes("The current user datetime"));
		expect(turns).toHaveLength(2);
		for (const turn of turns) {
			expect(turn.prompt).toBe(warm.prompt);
			expect(turn.user.startsWith(warmed(warm))).toBe(true);
		}
		expect(errors).toEqual([]);
	});

	test("a tap interrupts the answer", async ({ page }) => {
		server = await startFakeVoiceServer(PORT, { heard: [FIRST], answer, clipSeconds: () => 4 });
		await open(page);
		await talk(page).click();
		await expect(panel(page)).toHaveAttribute("data-state", "speaking", { timeout: 15_000 });
		await panel(page)
			.getByRole("button", { name: /Speaking/ })
			.click();
		await expect(panel(page)).toHaveAttribute("data-state", "listening");
	});

	test("a sentence is heard while the rest of it is still being made", async ({ page }) => {
		server = await startFakeVoiceServer(PORT, { heard: [FIRST], answer, clipSeconds: () => 3, cost: 0.7 });
		await open(page);
		await talk(page).click();
		await expect(panel(page)).toHaveAttribute("data-state", "speaking", { timeout: 15_000 });
		expect(server.log.streamed).toHaveLength(1);
		expect(server.log.streamed[0].endedAt).toBeNull();
		await panel(page)
			.getByRole("button", { name: /Speaking/ })
			.click();
		await expect.poll(() => server.log.streamed[0].cut).toBe(true);
		await expect(panel(page)).toHaveAttribute("data-state", "listening");
	});

	for (const wrong of ["refused", "too many", "empty", "early", "wav"]) {
		test(`a stream that goes wrong before it is heard is asked again whole: ${wrong}`, async ({ page }) => {
			server = await startFakeVoiceServer(PORT, { heard: [FIRST], answer: () => TWO, breaks: () => wrong });
			if (wrong === "too many")
				await page.route("**/speech", (route) => route.fulfill({ status: 429, json: { ok: false } }));
			await open(page);
			await talk(page).click();
			await expect(panel(page)).toHaveAttribute("data-state", "speaking", { timeout: 15_000 });
			await expect(panel(page)).toHaveAttribute("data-state", "listening", { timeout: 15_000 });
			const said = server.log.whole.filter((text) => text !== "OK.");
			expect(said).toEqual(["Demain, il fera beau.", "Prends quand même un pull."]);
		});
	}

	test("a stream cut while it is heard goes on with the next sentence", async ({ page }) => {
		server = await startFakeVoiceServer(PORT, {
			heard: [FIRST],
			answer: () => TWO,
			clipSeconds: () => 2,
			breaks: (text) => (text.startsWith("Demain") ? "late" : null),
		});
		await open(page);
		await talk(page).click();
		await expect(panel(page)).toHaveAttribute("data-state", "speaking", { timeout: 15_000 });
		await expect(panel(page)).toHaveAttribute("data-state", "listening", { timeout: 15_000 });
		expect(server.log.streamed.map((s) => s.text)).toEqual(["Demain, il fera beau.", "Prends quand même un pull."]);
		expect(server.log.whole.filter((text) => text !== "OK.")).toEqual([]);
	});

	test("an Android phone is told once to turn the volume up", async ({ page }) => {
		server = await startFakeVoiceServer(PORT, { heard: [FIRST], answer, clipSeconds: () => 4 });
		await page.addInitScript(() => {
			Object.defineProperty(navigator, "userAgent", { get: () => "Mozilla/5.0 (Android 13; Mobile) Firefox/162.0" });
		});
		await open(page);
		await talk(page).click();
		await expect(panel(page)).toHaveAttribute("data-state", "speaking", { timeout: 15_000 });
		await expect(panel(page)).toContainText("Turn it up");
		expect(await page.evaluate(() => localStorage.getItem("vesta_voice_volume_hint"))).toBe("1");
	});

	test("an approval asks for a tap and ignores the voice", async ({ page }) => {
		server = await startFakeVoiceServer(PORT, { heard: ["Crée un album"], answer });
		await open(page);
		await talk(page).click();
		await expect(panel(page)).toHaveAttribute("data-state", /thinking|speaking/, { timeout: 15_000 });
		await page.evaluate(() => {
			const { events, state } = window.__moltis_modules;
			const details = { kind: "mcp", server: "visum", tool: "albums_create", title: "Create an album", args: [] };
			const payload = { requestId: "voice-1", command: "albums_create", sessionKey: state.activeSessionKey, details };
			window.__moltis_modules["chat-ui"].renderApprovalCard(payload.requestId, payload.command, details);
			for (const listener of events.eventListeners["exec.approval.requested"]) listener(payload);
		});
		await expect(panel(page)).toHaveAttribute("data-state", "approval");
		await expect(page.locator("#approval-voice-1")).toBeVisible();
		await expect(panel(page).getByRole("button", { name: /Waiting for your OK/ })).toBeDisabled();
		await expect.poll(() => server.log.spoken).toContain("J'ai besoin de ton accord. Touche ton choix sur l'écran.");
		await page.evaluate(() => document.getElementById("approval-voice-1").classList.add("is-resolved"));
		await expect(panel(page)).not.toHaveAttribute("data-state", "approval");
	});

	test("a dead speech server ends the conversation and leaves typing", async ({ page }) => {
		await open(page);
		await talk(page).click();
		await expect(page.getByRole("alert")).toHaveText("My voice isn't working right now. You can keep typing.");
		await expect(panel(page)).toHaveCount(0);
		await expect(page.locator("#chatInput")).toBeVisible();
		expect((await trackStates(page)).every((state) => state === "ended")).toBe(true);
		await page.locator("#chatInput").fill("Bonjour");
		await expect(page.getByRole("alert")).toHaveCount(0);
	});

	test("a refused microphone says how to allow it", async ({ page }) => {
		server = await startFakeVoiceServer(PORT, { heard: [FIRST], answer });
		await open(page);
		await page.evaluate(() => {
			navigator.mediaDevices.getUserMedia = async () => {
				throw new DOMException("denied", "NotAllowedError");
			};
		});
		await talk(page).click();
		await expect(page.getByRole("alert")).toContainText("The microphone is blocked.");
		await expect(page.locator("#chatInput")).toBeVisible();
	});

	test("a microphone without any sound is named, until it gives some", async ({ page }) => {
		server = await startFakeVoiceServer(PORT, { heard: [FIRST], answer });
		await open(page);
		await page.evaluate(() => {
			navigator.mediaDevices.getUserMedia = async () => {
				const context = new AudioContext();
				window.voiceGain = context.createGain();
				window.voiceGain.gain.value = 0;
				const tone = context.createOscillator();
				const out = context.createMediaStreamDestination();
				tone.connect(window.voiceGain).connect(out);
				tone.start();
				return out.stream;
			};
		});
		await talk(page).click();
		await expect(panel(page)).toContainText("Listening");
		await expect(panel(page)).toContainText("The microphone is silent", { timeout: 10_000 });
		await expect(panel(page)).toHaveAttribute("data-state", "listening");
		await page.evaluate(() => {
			window.voiceGain.gain.value = 0.001;
		});
		await expect(panel(page)).toContainText("Listening");
	});

	test("leaving the page or the chat closes the microphone", async ({ page }) => {
		server = await startFakeVoiceServer(PORT, { heard: [FIRST], answer });
		await open(page);
		await talk(page).click();
		await expect(panel(page)).toHaveAttribute("data-state", "listening");
		await page.evaluate(() => {
			Object.defineProperty(document, "hidden", { configurable: true, get: () => true });
			document.dispatchEvent(new Event("visibilitychange"));
		});
		await expect(panel(page)).toHaveCount(0);
		expect(await trackStates(page)).toEqual(["ended"]);
	});

	test("a conversation started as the page connects keeps its panel", async ({ page }) => {
		server = await startFakeVoiceServer(PORT, { heard: [FIRST], answer });
		// As the app does: pressed as soon as the page answers, before it draws the chat again.
		await page.addInitScript(() => {
			const timer = setInterval(() => {
				document.getElementById("familyVoiceBtn")?.click();
				if (document.getElementById("familyVoice")) clearInterval(timer);
			}, 1);
		});
		await page.goto("/chats/main");
		await waitForWsConnected(page);
		await expect(page.locator("#messages")).toBeVisible();
		await expect(panel(page)).toHaveAttribute("data-state", "listening");
		await page.waitForTimeout(500);
		await expect(panel(page)).toHaveCount(1);
		await expect(page.locator("#chatComposer")).toBeHidden();
		await panel(page).getByRole("button", { name: "End" }).click();
		await expect(panel(page)).toHaveCount(0);
		await expect(page.locator("#chatComposer")).toBeVisible();
	});

	test("fits a 375 px phone", async ({ page }) => {
		server = await startFakeVoiceServer(PORT, { heard: [FIRST], answer });
		await open(page);
		await page.setViewportSize({ width: 375, height: 667 });
		await talk(page).click();
		await expect(panel(page)).toHaveAttribute("data-state", "listening");
		const box = await panel(page).boundingBox();
		expect(box.x).toBeGreaterThanOrEqual(0);
		expect(box.x + box.width).toBeLessThanOrEqual(375);
		const end = await panel(page).getByRole("button", { name: "End" }).boundingBox();
		expect(end.height).toBeGreaterThanOrEqual(44);
	});
});
