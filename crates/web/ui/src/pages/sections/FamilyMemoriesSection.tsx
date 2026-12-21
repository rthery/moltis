// ── Family mode memories section ──────────────────────────────

import type { VNode } from "preact";
import { useEffect, useRef, useState } from "preact/hooks";
import * as gon from "../../gon";
import { sendRpc } from "../../helpers";
import { locale, t } from "../../i18n";
import * as S from "../../state";
import { showToast } from "../../ui";

export interface FamilyMemory {
	id: string;
	text: string;
	created_at?: number | null;
	session_key?: string | null;
	session_label?: string | null;
}

interface DeletedMemory {
	entry: FamilyMemory;
	index: number;
}

function savedCaption(memory: FamilyMemory): string {
	const chat = memory.session_label?.trim();
	if (!memory.created_at) return chat ? t("settings:familyMemories.from", { chat }) : "";
	const date = new Intl.DateTimeFormat(locale.value, { day: "numeric", month: "short" }).format(
		new Date(memory.created_at),
	);
	return chat ? t("settings:familyMemories.savedFrom", { date, chat }) : t("settings:familyMemories.savedOn", { date });
}

function FamilyIcon({ name }: { name: string }): VNode {
	return (
		<svg className="family-memory-icon" aria-hidden="true">
			<use href={`#fg-${name}`} />
		</svg>
	);
}

export function FamilyMemoriesSection(): VNode {
	const [memories, setMemories] = useState<FamilyMemory[] | null>(null);
	const [failed, setFailed] = useState(false);
	const botName = gon.get("identity")?.name || "Vesta";

	const mounted = useRef(true);

	function load(): void {
		sendRpc<{ entries: FamilyMemory[] }>("memory.list", {}).then((res) => {
			if (!mounted.current) return;
			if (res?.ok) {
				setFailed(false);
				setMemories(res.payload?.entries || []);
			} else if (S.connected) {
				setFailed(true);
				setMemories([]);
			} else {
				setTimeout(load, 500);
			}
		});
	}

	useEffect(() => {
		mounted.current = true;
		load();
		return () => {
			mounted.current = false;
		};
	}, []);

	function restore(deleted: DeletedMemory): void {
		sendRpc("memory.restore", {
			text: deleted.entry.text,
			index: deleted.index,
			created_at: deleted.entry.created_at ?? null,
			session_key: deleted.entry.session_key ?? null,
		}).then((res) => {
			if (!res?.ok) showToast(t("settings:familyMemories.restoreFailed"), "error");
			load();
		});
	}

	function remove(memory: FamilyMemory): void {
		sendRpc<DeletedMemory>("memory.delete", { id: memory.id }).then((res) => {
			const deleted = res?.payload;
			if (!(res?.ok && deleted)) {
				showToast(t("settings:familyMemories.deleteFailed"), "error");
				load();
				return;
			}
			setMemories((list) => (list || []).filter((m) => m.id !== memory.id));
			showToast(t("settings:familyMemories.deleted"), "info", {
				label: t("settings:familyMemories.undo"),
				run: () => restore(deleted),
			});
		});
	}

	return (
		<div className="family-memories flex-1 flex flex-col min-w-0 p-4 gap-4 overflow-y-auto">
			<h2 className="family-memories-title">{t("settings:familyMemories.title")}</h2>
			<p className="family-memories-intro">{t("settings:familyMemories.description", { name: botName })}</p>
			{memories === null ? (
				<div className="family-memories-intro">{t("settings:familyMemories.loading")}</div>
			) : (
				<div className="family-memories-card">
					{memories.map((memory) => {
						const caption = savedCaption(memory);
						return (
							<div key={memory.id} className="family-memory-row" data-memory-id={memory.id}>
								<FamilyIcon name="bookmark" />
								<div className="family-memory-body">
									<div className="family-memory-text">{memory.text}</div>
									{caption ? <div className="family-memory-meta">{caption}</div> : null}
								</div>
								<button
									type="button"
									className="family-memory-delete"
									aria-label={t("settings:familyMemories.deleteLabel")}
									title={t("settings:familyMemories.delete")}
									onClick={() => remove(memory)}
								>
									<FamilyIcon name="trash" />
								</button>
							</div>
						);
					})}
					{memories.length === 0 ? (
						<div className="family-memory-empty">
							<FamilyIcon name="bookmark" />
							<div>{failed ? t("settings:familyMemories.loadFailed") : t("settings:familyMemories.empty")}</div>
						</div>
					) : null}
				</div>
			)}
		</div>
	);
}
