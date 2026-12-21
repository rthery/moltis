// ── SessionList Preact component ─────���───────────────────────
//
// Replaces the imperative renderSessionList() with a reactive Preact
// component that auto-rerenders from sessionStore signals.

import type { VNode } from "preact";
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import { FAMILY_ICONS, type FamilyIconName, familyChatTitle, unarchiveFamilyChat } from "../family-chats";
import { familyMode } from "../gon";
import { sendRpc } from "../helpers";
import { t } from "../i18n";
import {
	makeBranchIcon,
	makeChatIcon,
	makeCronIcon,
	makeDiscordIcon,
	makeMatrixIcon,
	makeProjectIcon,
	makeSlackIcon,
	makeTeamsIcon,
	makeTelegramIcon,
} from "../icons";
import { currentPrefix, navigate, sessionPath } from "../router";
import { fetchSessions, removeSessionFromClientState, switchSession } from "../sessions";
import * as projectStore from "../stores/project-store";
import { type Session, sessionStore } from "../stores/session-store";
import { ChannelType } from "../types";
import { confirmDialog, showToast } from "../ui";

// ── Braille spinner ───────────��─────────────────────────────
const spinnerFrames: string[] = [
	"\u280B",
	"\u2819",
	"\u2839",
	"\u2838",
	"\u283C",
	"\u2834",
	"\u2826",
	"\u2827",
	"\u2807",
	"\u280F",
];

// ── Helpers ─────────���────────────────────────────────────────

function channelSessionType(s: Session): ChannelType | null {
	const key = s.key || "";
	if (key.startsWith(`${ChannelType.Telegram}:`)) return ChannelType.Telegram;
	if (key.startsWith(`${ChannelType.MsTeams}:`)) return ChannelType.MsTeams;
	if (key.startsWith(`${ChannelType.Discord}:`)) return ChannelType.Discord;
	if (key.startsWith(`${ChannelType.Slack}:`)) return ChannelType.Slack;
	if (key.startsWith(`${ChannelType.Matrix}:`)) return ChannelType.Matrix;
	const binding = s.channelBinding || null;
	if (!binding) return null;
	try {
		const parsed = typeof binding === "string" ? JSON.parse(binding) : binding;
		return (parsed.channel_type as ChannelType) || null;
	} catch (_e) {
		return null;
	}
}

const MILLISECONDS_PER_DAY = 24 * 60 * 60 * 1000;

function startOfLocalDay(date: Date): number {
	return new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();
}

function millisecondsUntilNextLocalDay(nowMs: number): number {
	const now = new Date(nowMs);
	const nextDay = new Date(now.getFullYear(), now.getMonth(), now.getDate() + 1);
	return Math.max(0, nextDay.getTime() - nowMs);
}

export function formatSessionTimestamp(epochMs: number, nowMs = Date.now()): string {
	const date = new Date(epochMs);
	const now = new Date(nowMs);
	if (!(Number.isFinite(date.getTime()) && Number.isFinite(now.getTime()))) return "";

	const daysAgo = Math.round((startOfLocalDay(now) - startOfLocalDay(date)) / MILLISECONDS_PER_DAY);
	if (daysAgo === 0) {
		return date.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
	}
	if (daysAgo === 1) {
		return new Intl.RelativeTimeFormat(undefined, { numeric: "auto" }).format(-1, "day");
	}
	if (daysAgo > 1 && daysAgo < 7) {
		return date.toLocaleDateString(undefined, { weekday: "long" });
	}

	return date.toLocaleDateString(undefined, {
		month: "short",
		day: "numeric",
		...(date.getFullYear() === now.getFullYear() ? {} : { year: "numeric" }),
	});
}

// ── Icon component (renders SVG icon into a ref) ────────────

interface SessionIconProps {
	session: Session;
	isBranch: boolean;
}

function SessionIcon({ session, isBranch }: SessionIconProps): VNode {
	const iconRef = useRef<HTMLSpanElement>(null);
	useEffect(() => {
		if (!iconRef.current) return;
		iconRef.current.textContent = "";
		const key = session.key || "";
		let icon: SVGElement | HTMLElement;
		const channelType = channelSessionType(session);
		if (isBranch) icon = makeBranchIcon();
		else if (key.startsWith("cron:")) icon = makeCronIcon();
		else if (channelType === ChannelType.Telegram) icon = makeTelegramIcon();
		else if (channelType === ChannelType.MsTeams) icon = makeTeamsIcon();
		else if (channelType === ChannelType.Discord) icon = makeDiscordIcon();
		else if (channelType === ChannelType.Slack) icon = makeSlackIcon();
		else if (channelType === ChannelType.Matrix) icon = makeMatrixIcon();
		else icon = makeChatIcon();
		iconRef.current.appendChild(icon);
	}, [session.key, isBranch]);

	const channelType = channelSessionType(session);
	const channelBound = Boolean(channelType);
	const iconStyle: Record<string, string> = {};
	if (channelBound) {
		iconStyle.color = session.activeChannel ? "var(--accent)" : "var(--muted)";
		iconStyle.opacity = session.activeChannel ? "1" : "0.5";
	} else {
		iconStyle.color = "var(--muted)";
	}
	const channelLabel =
		channelType === ChannelType.MsTeams
			? "Microsoft Teams"
			: channelType === ChannelType.Discord
				? "Discord"
				: channelType === ChannelType.Slack
					? "Slack"
					: channelType === ChannelType.Matrix
						? "Matrix"
						: "Telegram";
	const title = channelBound
		? session.activeChannel
			? `Active ${channelLabel} session`
			: `${channelLabel} session (inactive)`
		: "";

	// Read the reactive signal — auto-subscribes for badge updates.
	const count = session.badgeCount.value;

	return (
		<span className="session-icon" style={iconStyle} title={title}>
			<span ref={iconRef} />
			<span className="session-spinner" />
			{count > 0 && (
				<span className="session-badge" data-session-key={session.key}>
					{count > 99 ? "99+" : String(count)}
				</span>
			)}
		</span>
	);
}

// ── Session meta (fork, worktree, project) ──────────────────

interface SessionMetaProps {
	session: Session;
}

function SessionMeta({ session }: SessionMetaProps): VNode {
	const ref = useRef<HTMLDivElement>(null);

	useEffect(() => {
		if (!ref.current) return;
		ref.current.textContent = "";

		const parts: string[] = [];
		if (session.forkPoint != null) parts.push(`fork@${session.forkPoint}`);
		const branch = session.worktree_branch || "";
		if (branch) parts.push(`\u2387 ${branch}`);

		const projId = session.projectId || "";
		const proj = projId ? projectStore.getById(projId) : null;

		if (parts.length === 0 && !proj) return;

		ref.current.textContent = parts.join(" \u00b7 ");
		if (proj) {
			if (parts.length > 0) ref.current.appendChild(document.createTextNode(" \u00b7 "));
			const icon = makeProjectIcon();
			icon.style.display = "inline";
			icon.style.verticalAlign = "-1px";
			icon.style.marginRight = "2px";
			icon.style.opacity = "0.7";
			ref.current.appendChild(icon);
			ref.current.appendChild(document.createTextNode((proj.label as string) || proj.id));
		}
	}, [session.projectId, session.forkPoint, session.worktree_branch]);

	return <div className="session-meta" data-session-key={session.key} ref={ref} />;
}

// ── SessionItem component ───────────���───────────────────────

interface KeyMap {
	[key: string]: Session;
}

interface SessionItemProps {
	session: Session;
	activeKey: string;
	depth: number;
	keyMap: KeyMap;
	nowMs: number;
	refreshing: boolean;
}

function SessionItem({ session, activeKey, depth, keyMap, nowMs, refreshing }: SessionItemProps): VNode {
	const isBranch = depth > 0;
	const active = session.key === activeKey;
	// Read per-session signals — auto-subscribes for re-render.
	// dataVersion triggers re-render when plain properties (preview,
	// updatedAt, label) change. Badge updates come from badgeCount
	// signal read inside SessionIcon.
	const replying = session.replying.value;
	void session.dataVersion.value;
	// Unread tint: true when not viewing this session and there are messages
	// beyond what we last saw (badgeCount is reactive, triggers re-render).
	const badge = session.badgeCount.value;
	const unread = session.localUnread.value || (!active && badge > (session.lastSeenMessageCount || 0));

	let className = "session-item";
	if (active) className += " active";
	if (unread) className += " unread";
	if (replying) className += " replying";
	if (refreshing) className += " loading";

	const style = isBranch ? { paddingLeft: `${12 + depth * 16}px` } : {};

	const rawPreview = session.preview || "";
	const parentPreview =
		session.parentSessionKey && keyMap[session.parentSessionKey] ? keyMap[session.parentSessionKey].preview || "" : "";
	const preview = rawPreview && rawPreview === parentPreview ? "" : rawPreview;
	const ts = session.updatedAt || 0;
	const agentId = session.agent_id || "main";
	const showAgentBadge = !!agentId && agentId !== "main";

	const href = sessionPath(session.key);

	function onClick(event: MouseEvent): void {
		if (event.defaultPrevented) return;
		if (event.button !== 0) return;
		if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
		event.preventDefault();
		if (currentPrefix === "/chats") {
			switchSession(session.key);
		} else {
			navigate(href);
		}
	}

	return (
		<a href={href} className={className} data-session-key={session.key} style={style} onClick={onClick}>
			<div className="session-info">
				<div className="session-label">
					<SessionIcon session={session} isBranch={isBranch} />
					<span data-label-text>{session.label || session.key}</span>
					{showAgentBadge && (
						<span
							className="text-[10px] text-[var(--muted)] border border-[var(--border)] rounded px-1 py-0 ml-1"
							title={`Agent: ${agentId}`}
						>
							@{agentId}
						</span>
					)}
					{ts > 0 && (
						<span className="session-time" title={new Date(ts).toLocaleString()}>
							{formatSessionTimestamp(ts, nowMs)}
						</span>
					)}
				</div>
				{preview && <div className="session-preview">{preview}</div>}
				<SessionMeta session={session} />
			</div>
		</a>
	);
}

// ── Family chat list (Vesta) ─────────────────────────────────

type FamilyGroup = "today" | "yesterday" | "earlier";
const FAMILY_GROUPS: readonly FamilyGroup[] = ["today", "yesterday", "earlier"];

function familyActivity(s: Session): number {
	return s.updatedAt || s.createdAt || 0;
}

function familyGroup(ts: number, nowMs: number): FamilyGroup {
	if (!ts) return "today";
	const days = Math.round((startOfLocalDay(new Date(nowMs)) - startOfLocalDay(new Date(ts))) / MILLISECONDS_PER_DAY);
	if (days <= 0) return "today";
	return days === 1 ? "yesterday" : "earlier";
}

function FamilyIcon({ name, small }: { name: FamilyIconName; small?: boolean }): VNode {
	return (
		<svg className={small ? "family-icon family-icon-sm" : "family-icon"} viewBox="0 0 24 24" aria-hidden="true">
			<path d={FAMILY_ICONS[name]} />
		</svg>
	);
}

function rpcError(res: { error?: unknown } | null | undefined, fallback: string): string {
	const err = res?.error as { message?: string } | string | undefined;
	return (typeof err === "string" ? err : err?.message) || fallback;
}

interface FamilyChatRowProps {
	session: Session;
	active: boolean;
	refreshing: boolean;
	menuOpen: boolean;
	renaming: boolean;
	onMenu: (key: string | null) => void;
	onRename: (key: string | null) => void;
	onArchive: (session: Session) => void;
	onDelete: (session: Session) => void;
}

function FamilyChatRow(props: FamilyChatRowProps): VNode {
	const { session, active, menuOpen, renaming } = props;
	void session.dataVersion.value;
	const title = familyChatTitle(session);
	const href = sessionPath(session.key);
	const moreRef = useRef<HTMLButtonElement>(null);
	const menuRef = useRef<HTMLDivElement>(null);
	const inputRef = useRef<HTMLInputElement>(null);
	const [menuUp, setMenuUp] = useState(false);

	useLayoutEffect(() => {
		if (!(menuOpen && menuRef.current && moreRef.current)) return;
		const list = moreRef.current.closest("#sessionList");
		const bottom = list ? list.getBoundingClientRect().bottom : window.innerHeight;
		setMenuUp(moreRef.current.getBoundingClientRect().bottom + menuRef.current.offsetHeight + 8 > bottom);
		menuRef.current.querySelector<HTMLElement>("[role=menuitem]")?.focus();
	}, [menuOpen]);

	useEffect(() => {
		if (!menuOpen) return;
		const onDown = (e: Event): void => {
			const target = e.target as Node;
			if (menuRef.current?.contains(target) || moreRef.current?.contains(target)) return;
			props.onMenu(null);
		};
		document.addEventListener("pointerdown", onDown);
		return () => document.removeEventListener("pointerdown", onDown);
	}, [menuOpen]);

	useLayoutEffect(() => {
		if (!(renaming && inputRef.current)) return;
		inputRef.current.value = (session.label || "").trim() ? title : "";
		inputRef.current.focus();
		inputRef.current.select();
	}, [renaming]);

	function onClick(event: MouseEvent): void {
		if (event.defaultPrevented || event.button !== 0) return;
		if (event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
		event.preventDefault();
		if (currentPrefix === "/chats") switchSession(session.key);
		else navigate(href);
	}

	function closeMenu(): void {
		props.onMenu(null);
		moreRef.current?.focus();
	}

	function onMenuKeyDown(e: KeyboardEvent): void {
		const items = Array.from(menuRef.current?.querySelectorAll<HTMLElement>("[role=menuitem]") || []);
		const idx = items.indexOf(document.activeElement as HTMLElement);
		if (e.key === "Escape") {
			e.preventDefault();
			e.stopPropagation();
			closeMenu();
		} else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
			e.preventDefault();
			const step = e.key === "ArrowDown" ? 1 : -1;
			items[(idx + step + items.length) % items.length]?.focus();
		} else if (e.key === "Tab") {
			props.onMenu(null);
		}
	}

	function commitRename(): void {
		if (!renaming) return;
		const value = inputRef.current?.value.trim() || "";
		props.onRename(null);
		if (!value || value === session.label) return;
		const previous = session.label;
		session.label = value;
		session.dataVersion.value++;
		sendRpc("sessions.patch", { key: session.key, label: value }).then((res) => {
			if (!res?.ok) {
				session.label = previous;
				session.dataVersion.value++;
				showToast(rpcError(res, t("chat:familyChats.renameFailed")), "error");
				return;
			}
			fetchSessions();
		});
	}

	function onRenameKeyDown(e: KeyboardEvent): void {
		e.stopPropagation();
		if (e.key === "Enter" && !e.isComposing) {
			e.preventDefault();
			commitRename();
		} else if (e.key === "Escape") {
			e.preventDefault();
			props.onRename(null);
		}
	}

	let className = "session-item family-chat";
	if (active) className += " active";
	if (props.refreshing) className += " loading";

	return (
		<div className={menuOpen ? "family-chat-row is-menu-open" : "family-chat-row"}>
			{renaming ? (
				<input
					ref={inputRef}
					className="family-chat-rename"
					aria-label={t("chat:familyChats.renameLabel")}
					placeholder={t("chat:familyChats.newChat")}
					maxLength={200}
					onBlur={commitRename}
					onKeyDown={onRenameKeyDown}
				/>
			) : (
				<a
					href={href}
					className={className}
					data-session-key={session.key}
					aria-current={active ? "page" : undefined}
					onClick={onClick}
				>
					<span className="family-chat-title">{title}</span>
				</a>
			)}
			{!renaming && (
				<button
					ref={moreRef}
					type="button"
					className="family-chat-more"
					aria-label={t("chat:familyChats.actions", { title })}
					aria-haspopup="menu"
					aria-expanded={menuOpen ? "true" : "false"}
					onClick={() => props.onMenu(menuOpen ? null : session.key)}
				>
					<FamilyIcon name="more" small />
				</button>
			)}
			{menuOpen && (
				<div
					ref={menuRef}
					className={menuUp ? "family-chat-menu is-up" : "family-chat-menu"}
					role="menu"
					aria-label={t("chat:familyChats.actions", { title })}
					onKeyDown={onMenuKeyDown}
				>
					<button
						type="button"
						role="menuitem"
						onClick={() => {
							props.onMenu(null);
							props.onRename(session.key);
						}}
					>
						<FamilyIcon name="pencil" small />
						{t("chat:familyChats.rename")}
					</button>
					<button type="button" role="menuitem" onClick={() => props.onArchive(session)}>
						<FamilyIcon name="archive" small />
						{t("chat:familyChats.archive")}
					</button>
					<button type="button" role="menuitem" onClick={() => props.onDelete(session)}>
						<FamilyIcon name="trash" small />
						{t("chat:familyChats.delete")}
					</button>
				</div>
			)}
		</div>
	);
}

interface FamilyArchivedProps {
	sessions: readonly Session[];
}

function FamilyArchived({ sessions }: FamilyArchivedProps): VNode {
	const [open, setOpen] = useState(false);
	return (
		<section className="family-archived">
			<button
				type="button"
				className="family-archived-toggle"
				aria-expanded={open ? "true" : "false"}
				onClick={() => setOpen(!open)}
			>
				<FamilyIcon name="archive" small />
				<span className="family-chat-title">{t("chat:familyChats.archived")}</span>
				<FamilyIcon name="chevronDown" small />
			</button>
			{open &&
				sessions.map((s) => {
					const title = familyChatTitle(s);
					return (
						<div key={s.key} className="family-archived-chat" data-session-key={s.key}>
							<span className="family-chat-title">{title}</span>
							<button
								type="button"
								className="family-unarchive"
								aria-label={t("chat:familyChats.unarchiveChat", { title })}
								title={t("settings:familyProfile.unarchive")}
								onClick={() => unarchiveFamilyChat(s)}
							>
								<FamilyIcon name="archiveRestore" small />
							</button>
						</div>
					);
				})}
		</section>
	);
}

interface FamilyChatListProps {
	sessions: Session[];
	activeKey: string;
	refreshingKey: string;
	nowMs: number;
}

function FamilyChatList({ sessions, activeKey, refreshingKey, nowMs }: FamilyChatListProps): VNode {
	const [menuKey, setMenuKey] = useState<string | null>(null);
	const [renameKey, setRenameKey] = useState<string | null>(null);

	const chats = sessions
		.filter((s) => !(s.key || "").startsWith("cron:"))
		.sort((a, b) => familyActivity(b) - familyActivity(a) || a.key.localeCompare(b.key));
	const visible = chats.filter((s) => !s.archived && (s.messageCount > 0 || s.label || s.replying.value));
	const archived = chats.filter((s) => s.archived);

	function nextKey(key: string): string {
		const rest = visible.filter((s) => s.key !== key);
		return rest[0]?.key || "main";
	}

	function leave(session: Session): string {
		const next = nextKey(session.key);
		if (session.key === activeKey) switchSession(next);
		return next;
	}

	function onArchive(session: Session): void {
		setMenuKey(null);
		sendRpc("sessions.patch", { key: session.key, archived: true }).then((res) => {
			if (!res?.ok) {
				showToast(rpcError(res, t("chat:familyChats.archiveFailed")), "error");
				return;
			}
			session.archived = true;
			session.dataVersion.value++;
			sessionStore.notify();
			leave(session);
			fetchSessions();
		});
	}

	function onDelete(session: Session): void {
		setMenuKey(null);
		confirmDialog(t("chat:familyChats.deleteConfirm")).then((yes) => {
			if (!yes) return;
			sendRpc("sessions.delete", { key: session.key }).then((res) => {
				if (!res?.ok) {
					showToast(rpcError(res, t("chat:familyChats.deleteFailed")), "error");
					fetchSessions();
					return;
				}
				const wasActive = session.key === activeKey;
				const next = nextKey(session.key);
				removeSessionFromClientState(session.key, { nextKey: next });
				if (wasActive) switchSession(next);
				fetchSessions();
			});
		});
	}

	const groups: Record<FamilyGroup, Session[]> = { today: [], yesterday: [], earlier: [] };
	for (const s of visible) groups[familyGroup(familyActivity(s), nowMs)].push(s);

	return (
		<div className="family-chat-list">
			{visible.length === 0 && <p className="family-chat-empty">{t("chat:familyChats.empty")}</p>}
			{FAMILY_GROUPS.map((group) =>
				groups[group].length === 0 ? null : (
					<section key={group} className="family-chat-group" aria-labelledby={`familyGroup-${group}`}>
						<h2 id={`familyGroup-${group}`} className="family-chat-group-title" data-group={group}>
							{t(`chat:familyChats.${group}`)}
						</h2>
						{groups[group].map((s) => (
							<FamilyChatRow
								key={s.key}
								session={s}
								active={s.key === activeKey}
								refreshing={s.key === refreshingKey}
								menuOpen={menuKey === s.key}
								renaming={renameKey === s.key}
								onMenu={setMenuKey}
								onRename={setRenameKey}
								onArchive={onArchive}
								onDelete={onDelete}
							/>
						))}
					</section>
				),
			)}
			{archived.length > 0 && <FamilyArchived sessions={archived} />}
		</div>
	);
}

// ── SessionList component ──────────────────���────────────────
export function SessionList(): VNode {
	const allSessions = sessionStore.sessions.value;
	const activeKey = sessionStore.activeSessionKey.value;
	const refreshingKey = sessionStore.refreshInProgressKey.value;
	const filterId = projectStore.projectFilterId.value;
	const tab = sessionStore.sessionListTab.value;
	const showArchived = sessionStore.showArchivedSessions.value;
	const [nowMs, setNowMs] = useState(Date.now);

	// Spinner animation via setInterval
	const spinnersRef = useRef<HTMLDivElement>(null);
	useEffect(() => {
		let idx = 0;
		const timer = setInterval(() => {
			idx = (idx + 1) % spinnerFrames.length;
			if (!spinnersRef.current) return;
			const els = spinnersRef.current.querySelectorAll(
				".session-item.replying .session-spinner, .session-item.loading .session-spinner",
			);
			for (const el of els) el.textContent = spinnerFrames[idx];
		}, 80);
		return () => clearInterval(timer);
	}, []);

	// Session date buckets change at local midnight even when no session data
	// changes. Schedule the next boundary exactly and repeat after each rollover.
	useEffect(() => {
		let timer: ReturnType<typeof setTimeout>;
		const scheduleNextDay = (): void => {
			const currentTime = Date.now();
			timer = setTimeout(() => {
				setNowMs(Date.now());
				scheduleNextDay();
			}, millisecondsUntilNextLocalDay(currentTime));
		};
		scheduleNextDay();
		return () => clearTimeout(timer);
	}, []);

	if (familyMode()) {
		return <FamilyChatList sessions={allSessions} activeKey={activeKey} refreshingKey={refreshingKey} nowMs={nowMs} />;
	}

	let filtered = filterId ? allSessions.filter((s) => s.projectId === filterId) : allSessions;
	if (tab === "sessions") {
		filtered = filtered.filter((s) => !(s.key || "").startsWith("cron:") && (showArchived || !s.archived));
	} else if (tab === "cron") {
		filtered = filtered.filter((s) => (s.key || "").startsWith("cron:") && (showArchived || !s.archived));
	}

	// Build parent→children map for tree rendering
	const childrenMap: Record<string, Session[]> = {};
	const keyMap: KeyMap = {};
	filtered.forEach((s) => {
		keyMap[s.key] = s;
		if (s.parentSessionKey) {
			if (!childrenMap[s.parentSessionKey]) childrenMap[s.parentSessionKey] = [];
			childrenMap[s.parentSessionKey].push(s);
		}
	});
	const roots = filtered.filter((s) => !(s.parentSessionKey && keyMap[s.parentSessionKey]));

	function renderTree(session: Session, depth: number): VNode {
		const children = childrenMap[session.key] || [];
		return (
			<>
				<SessionItem
					key={session.key}
					session={session}
					activeKey={activeKey}
					depth={depth}
					keyMap={keyMap}
					nowMs={nowMs}
					refreshing={session.key === refreshingKey}
				/>
				{children.map((child) => renderTree(child, depth + 1))}
			</>
		);
	}

	return <div ref={spinnersRef}>{roots.map((s) => renderTree(s, 0))}</div>;
}
