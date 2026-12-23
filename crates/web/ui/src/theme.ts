// ── Theme ────────────────────────────────────────────────────
import { familyMode } from "./gon";
import { $ } from "./state";

const THEMES = ["system", "light", "dark"];

/** Penates `penates_prefs` cookie, shared by every service on the parent domain. */
function readPrefs(): Record<string, string> {
	const prefs: Record<string, string> = {};
	for (const part of document.cookie.split("; ")) {
		if (!part.startsWith("penates_prefs=")) continue;
		for (const pair of part.slice("penates_prefs=".length).split("&")) {
			const [k, v] = pair.split("=");
			if (k && v) prefs[k] = v;
		}
	}
	return prefs;
}

export function savedMode(): string {
	if (familyMode()) {
		const theme = readPrefs().theme;
		return theme && THEMES.includes(theme) ? theme : "system";
	}
	return localStorage.getItem("moltis-theme") || "system";
}

export function saveMode(mode: string): void {
	if (!familyMode()) {
		localStorage.setItem("moltis-theme", mode);
		return;
	}
	const prefs = readPrefs();
	const lang = prefs.lang || document.documentElement.lang || "en";
	const icons = prefs.icons ? `&icons=${prefs.icons}` : "";
	const host = location.hostname;
	const labels = host.split(".");
	const domain = labels.length > 2 && !/^[\d.]+$/.test(host) ? `; Domain=${labels.slice(1).join(".")}` : "";
	const secure = location.protocol === "https:" ? "; Secure" : "";
	document.cookie = `penates_prefs=theme=${mode}&lang=${lang}${icons}; Path=/; Max-Age=31536000; SameSite=Lax${domain}${secure}`;
}

function getSystemTheme(): "dark" | "light" {
	return window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}

export function applyTheme(mode: string): void {
	const resolved = mode === "system" ? getSystemTheme() : mode;
	document.documentElement.setAttribute("data-theme", resolved);
	document.documentElement.style.colorScheme = resolved;
	updateThemeButtons(mode);
}

function updateThemeButtons(activeMode: string): void {
	const buttons = document.querySelectorAll(".theme-btn");
	buttons.forEach((btn) => {
		btn.classList.toggle("active", btn.getAttribute("data-theme-val") === activeMode);
	});
}

export function initTheme(): void {
	applyTheme(savedMode());
	const mediaQuery = window.matchMedia("(prefers-color-scheme: dark)");
	const onSystemThemeChange = (): void => {
		if (savedMode() === "system") applyTheme("system");
	};
	if (typeof mediaQuery.addEventListener === "function") {
		mediaQuery.addEventListener("change", onSystemThemeChange);
	} else if (
		typeof (mediaQuery as MediaQueryList & { addListener?: (fn: () => void) => void }).addListener === "function"
	) {
		// Legacy Safari fallback.
		(mediaQuery as MediaQueryList & { addListener: (fn: () => void) => void }).addListener(onSystemThemeChange);
	}

	const themeToggle = $("themeToggle");
	if (!themeToggle) return;
	themeToggle.addEventListener("click", (e: Event) => {
		const btn = (e.target as HTMLElement).closest(".theme-btn");
		if (!btn) return;
		const mode = btn.getAttribute("data-theme-val");
		if (!mode) return;
		saveMode(mode);
		applyTheme(mode);
	});
}

// ── Markdown body styles (for skill detail panel) ───────────
export function injectMarkdownStyles(): void {
	const ms = document.createElement("style");
	ms.textContent =
		".skill-body-md h1{font-size:1.25rem;font-weight:700;margin:16px 0 8px;padding-bottom:4px;border-bottom:1px solid var(--border)}" +
		".skill-body-md h2{font-size:1.1rem;font-weight:600;margin:14px 0 6px;padding-bottom:3px;border-bottom:1px solid var(--border)}" +
		".skill-body-md h3{font-size:.95rem;font-weight:600;margin:12px 0 4px}" +
		".skill-body-md h4{font-size:.88rem;font-weight:600;margin:10px 0 4px}" +
		".skill-body-md h5,.skill-body-md h6{font-size:.82rem;font-weight:600;margin:8px 0 4px}" +
		".skill-body-md p{margin:6px 0;line-height:1.6}" +
		".skill-body-md ul,.skill-body-md ol{margin:6px 0 6px 20px;padding:0}" +
		".skill-body-md ul{list-style:disc}" +
		".skill-body-md ol{list-style:decimal}" +
		".skill-body-md li{margin:2px 0;line-height:1.5}" +
		".skill-body-md li>ul,.skill-body-md li>ol{margin:2px 0 2px 16px}" +
		".skill-body-md code{background:var(--surface);padding:1px 5px;border-radius:4px;font-size:.82em;font-family:var(--font-mono)}" +
		".skill-body-md pre{background:var(--surface);border:1px solid var(--border);border-radius:var(--radius-sm);padding:10px 12px;overflow-x:auto;margin:8px 0;line-height:1.45}" +
		".skill-body-md pre code{background:none;padding:0;font-size:.78rem}" +
		".skill-body-md blockquote{border-left:3px solid var(--border);margin:8px 0;padding:4px 12px;color:var(--muted)}" +
		".skill-body-md a{color:var(--accent);text-decoration:underline}" +
		".skill-body-md a:hover{opacity:.8}" +
		".skill-body-md hr{border:none;border-top:1px solid var(--border);margin:12px 0}" +
		".skill-body-md table{border-collapse:collapse;width:100%;margin:8px 0;font-size:.8rem}" +
		".skill-body-md th,.skill-body-md td{border:1px solid var(--border);padding:5px 8px;text-align:left}" +
		".skill-body-md th{background:var(--surface);font-weight:600}" +
		".skill-body-md strong{font-weight:600}" +
		".skill-body-md em{font-style:italic}" +
		".skill-body-md img{max-width:100%;border-radius:var(--radius-sm)}" +
		".skill-body-md input[type=checkbox]{margin-right:4px}";
	document.head.appendChild(ms);
}
