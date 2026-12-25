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
const box = (page) => page.locator("#chatComposer");
const control = (page, name) => panel(page).getByRole("button", { name, exact: true });

/** The part of the answer in grey, not heard yet. */
const unsaid = (page) =>
	page.evaluate(() => [...(CSS.highlights.get("vesta-unsaid") ?? [])].map((range) => range.toString()).join(""));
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
		await expect(page.locator("#chatInput")).toBeVisible();

		const messages = page.locator("#messages");
		await expect(messages.locator(".msg.user")).toHaveText([FIRST], { timeout: 15_000 });
		await expect(panel(page)).toHaveAttribute("data-state", "speaking");
		await expect(page.locator("#chatInput")).toHaveAttribute("placeholder", "Speaking");
		await expect(control(page, "Stop speaking")).toBeVisible();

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

		await control(page, "End voice").click();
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
		await control(page, "Stop speaking").click();
		await expect(panel(page)).toHaveAttribute("data-state", "listening");
	});

	test("a sentence is heard while the rest of it is still being made", async ({ page }) => {
		server = await startFakeVoiceServer(PORT, { heard: [FIRST], answer, clipSeconds: () => 3, cost: 0.7 });
		await open(page);
		await talk(page).click();
		await expect(panel(page)).toHaveAttribute("data-state", "speaking", { timeout: 15_000 });
		expect(server.log.streamed).toHaveLength(1);
		expect(server.log.streamed[0].endedAt).toBeNull();
		await control(page, "Stop speaking").click();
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
		await expect(page.locator(".family-voice-hint")).toContainText("Turn it up");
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
		await expect(page.locator("#chatInput")).toHaveAttribute("placeholder", "Waiting for your tap");
		await expect(control(page, "Stop speaking")).toBeHidden();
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
		server = await startFakeVoiceServer(PORT, { heard: [FIRST], answer });
		await page.getByRole("button", { name: "Try again" }).click();
		await expect(panel(page)).toHaveAttribute("data-state", "listening");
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
		await expect(box(page)).toHaveAttribute("data-voice", "listening");
		await control(page, "End voice").click();
		await expect(panel(page)).toHaveCount(0);
		await expect(box(page)).not.toHaveAttribute("data-voice");
	});

	test("a message typed during the conversation is answered aloud", async ({ page }) => {
		server = await startFakeVoiceServer(PORT, { heard: [], answer, clipSeconds: () => 2 });
		await open(page);
		await talk(page).click();
		await expect(panel(page)).toHaveAttribute("data-state", "listening");
		await control(page, "Mute the microphone").click();
		await expect(panel(page)).toHaveAttribute("data-state", "muted");
		const input = page.locator("#chatInput");
		await expect(input).toHaveAttribute("placeholder", "Microphone off");
		await expect(page.locator("#sendBtn")).toBeHidden();
		await input.fill("Et à Lyon ?");
		await page.locator("#sendBtn").click();
		await expect(input).toHaveValue("");
		await expect(page.locator("#messages .msg.user")).toHaveText(["Et à Lyon ?"]);
		await expect(panel(page)).toHaveAttribute("data-state", "speaking", { timeout: 15_000 });
		await expect.poll(() => server.log.spoken).toContain("À Lyon, il pleuvra.");
		await expect(panel(page)).toHaveAttribute("data-state", "muted", { timeout: 15_000 });
		expect(await trackStates(page)).toEqual(["live"]);
		expect(await page.evaluate(() => window.voiceTracks[0].enabled)).toBe(false);
		await expect(control(page, "Mute the microphone")).toHaveAttribute("aria-pressed", "true");
		await control(page, "Mute the microphone").click();
		await expect(control(page, "Mute the microphone")).toHaveAttribute("aria-pressed", "false");
		await expect(panel(page)).toHaveAttribute("data-state", "listening");
		expect(await page.evaluate(() => window.voiceTracks[0].enabled)).toBe(true);
	});

	test("signing out closes the microphone first", async ({ page }) => {
		server = await startFakeVoiceServer(PORT, { heard: [], answer });
		await open(page);
		await talk(page).click();
		await expect(panel(page)).toHaveAttribute("data-state", "listening");
		// The front door does not answer.
		await page.route("**/auth/logout", () => undefined);
		await page.evaluate(() => {
			const { fetch } = window;
			window.fetch = (url, ...rest) => {
				if (url === "/auth/logout") window.atSignOut = window.voiceTracks.map((track) => track.readyState);
				return fetch(url, ...rest);
			};
		});
		await page.locator("#familyAccountBtn").click();
		await page.getByRole("menuitem", { name: "Sign out" }).click();
		await expect.poll(() => page.evaluate(() => window.atSignOut)).toEqual(["ended"]);
		await expect(panel(page)).toHaveCount(0);
	});

	for (const lost of [false, true]) {
		const end = lost ? "and one whose answer was missed ends" : "is answered aloud";
		test(`a message typed during a short cut ${end}`, async ({ page }) => {
			server = await startFakeVoiceServer(PORT, { heard: [], answer });
			let socket = null;
			let cut = false;
			await page.routeWebSocket(/\/ws\/chat/, (ws) => {
				if (cut) return ws.close();
				socket = ws;
				const gateway = ws.connectToServer();
				gateway.onMessage((data) => {
					if (!(lost && JSON.parse(data).event === "chat")) ws.send(data);
				});
			});
			await open(page);
			await talk(page).click();
			await expect(panel(page)).toHaveAttribute("data-state", "listening");
			await control(page, "Mute the microphone").click();
			cut = true;
			await socket.close();
			await expect.poll(() => page.evaluate(() => window.__moltis_state.connected)).toBe(false);
			await page.locator("#chatInput").fill("Et à Lyon ?");
			await page.locator("#chatInput").press("Enter");
			await expect(page.locator("#messages .msg.user")).toContainText("as soon as the connection is back");
			await expect(panel(page)).toHaveAttribute("data-state", "thinking");
			cut = false;
			if (!lost) await expect.poll(() => server.log.spoken, { timeout: 15_000 }).toContain("À Lyon, il pleuvra.");
			await expect.poll(() => server.log.chats.filter((chat) => chat.user.includes("Lyon")).length).toBe(1);
			if (lost) {
				await socket.close();
			}
			await expect(panel(page)).toHaveAttribute("data-state", "muted", { timeout: 15_000 });
		});
	}

	test("a message with a file says that it is answered in writing", async ({ page }) => {
		server = await startFakeVoiceServer(PORT, { heard: [], answer });
		await open(page);
		await talk(page).click();
		await expect(panel(page)).toHaveAttribute("data-state", "listening");
		await control(page, "Mute the microphone").click();
		const buffer = Buffer.from("x");
		await page.locator("#attachInput").setInputFiles({ name: "note.txt", mimeType: "text/plain", buffer });
		await page.locator("#chatInput").fill("Et à Lyon ?");
		await page.locator("#chatInput").press("Enter");
		const line = page.getByRole("status").filter({ hasText: "I answer messages with a file in writing." });
		await expect(line).toBeVisible();
		await expect(page.locator("#messages .msg.assistant")).toContainText("il pleuvra");
		await expect(line).toBeVisible();
		expect(server.log.spoken).not.toContain("À Lyon, il pleuvra.");
		await page.locator("#chatInput").fill("Quel temps fait-il ?");
		await page.locator("#chatInput").press("Enter");
		await expect(line).toHaveCount(0);
	});

	test("what was not heard yet is grey, until the end of the answer", async ({ page }) => {
		server = await startFakeVoiceServer(PORT, { heard: [], answer: () => TWO, clipSeconds: () => 2 });
		await open(page);
		await talk(page).click();
		await expect(panel(page)).toHaveAttribute("data-state", "listening");
		await control(page, "Mute the microphone").click();
		await page.locator("#chatInput").fill("Et demain ?");
		await page.locator("#chatInput").press("Enter");
		await expect(panel(page)).toHaveAttribute("data-state", "speaking", { timeout: 15_000 });
		await expect.poll(() => unsaid(page)).toMatch(/^\. Prends quand même un pull\.\s*$/);
		await expect.poll(() => unsaid(page), { timeout: 10_000 }).toMatch(/^\.?\s*$/);
		await expect(panel(page)).toHaveAttribute("data-state", "muted", { timeout: 15_000 });
		expect(await page.evaluate(() => CSS.highlights.has("vesta-unsaid"))).toBe(false);
	});

	test("stopping an answer leaves no grey text, and typing keeps the buttons", async ({ page }) => {
		server = await startFakeVoiceServer(PORT, { heard: [], answer: () => TWO, clipSeconds: () => 2 });
		await open(page);
		await page.setViewportSize({ width: 375, height: 667 });
		await talk(page).click();
		await expect(panel(page)).toHaveAttribute("data-state", "listening");
		await control(page, "Mute the microphone").click();
		const input = page.locator("#chatInput");
		await input.fill("Et demain ?");
		await input.press("Enter");
		await expect(panel(page)).toHaveAttribute("data-state", "speaking", { timeout: 15_000 });
		await input.fill("Et après ?");
		await expect(control(page, "Mute the microphone")).toBeVisible();
		const send = await page.locator("#sendBtn").boundingBox();
		const end = await control(page, "End voice").boundingBox();
		expect((await input.boundingBox()).width).toBeGreaterThan(80);
		expect(send.x + send.width).toBeLessThanOrEqual(375);
		expect(end.x + end.width).toBeLessThanOrEqual(375);
		await expect.poll(() => unsaid(page)).toContain("Prends");
		await control(page, "Stop speaking").click();
		await expect(panel(page)).toHaveAttribute("data-state", "muted");
		await page.waitForTimeout(2_500);
		expect(await unsaid(page)).toBe("");
		await input.focus();
		await page.keyboard.press("Escape");
		await expect(panel(page)).toHaveCount(0);
		await expect(input).toBeFocused();
		await expect(input).toHaveValue("Et après ?");
	});

	test("it does not say it listens before the microphone is open", async ({ page }) => {
		server = await startFakeVoiceServer(PORT, { heard: [], answer });
		await open(page);
		await page.evaluate(() => {
			const ask = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);
			navigator.mediaDevices.getUserMedia = async (wanted) => {
				await new Promise((allow) => {
					window.allowMicrophone = allow;
				});
				return ask(wanted);
			};
		});
		await talk(page).click();
		await control(page, "Mute the microphone").click();
		await expect(control(page, "Mute the microphone")).toHaveAttribute("aria-pressed", "true");
		await control(page, "Mute the microphone").click();
		await expect(control(page, "Mute the microphone")).toHaveAttribute("aria-pressed", "false");
		await expect(panel(page)).toHaveAttribute("data-state", "starting");
		await page.evaluate(() => window.allowMicrophone());
		await expect(panel(page)).toHaveAttribute("data-state", "listening");
	});

	for (const [width, height] of [
		[375, 667],
		[1280, 800],
	]) {
		test(`the message box keeps its place and height, ${width} px wide`, async ({ page }) => {
			server = await startFakeVoiceServer(PORT, { heard: [FIRST], answer, clipSeconds: () => 4 });
			await open(page);
			await page.setViewportSize({ width, height });
			const before = await box(page).boundingBox();
			await talk(page).click();
			const shots = process.env.VOICE_SHOTS;
			for (const state of ["listening", "speaking"]) {
				await expect(panel(page)).toHaveAttribute("data-state", state, { timeout: 15_000 });
				expect(await box(page).boundingBox()).toEqual(before);
				if (shots) await page.screenshot({ path: `${shots}/${width}-${state}.png` });
			}
			for (const name of ["Stop speaking", "Mute the microphone", "End voice"]) {
				const button = await control(page, name).boundingBox();
				expect(button.width).toBeGreaterThanOrEqual(44);
				expect(button.height).toBeGreaterThanOrEqual(44);
				expect(button.x + button.width).toBeLessThanOrEqual(before.x + before.width);
			}
			await control(page, "End voice").click();
			expect(await box(page).boundingBox()).toEqual(before);
		});
	}
});
