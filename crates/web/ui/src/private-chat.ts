// Clears what this browser kept of a chat once it turns private.

import { effect } from "@preact/signals";
import { keepInMemory, markOrdinary } from "./family-drafts";
import * as S from "./state";
import { sessionStore } from "./stores/session-store";

const known = new Set<string>();

effect(() => {
	for (const session of sessionStore.sessions.value) {
		void session.dataVersion.value;
		if (!session.private) {
			known.delete(session.key);
			markOrdinary(session.key);
		} else if (!known.has(session.key)) {
			known.add(session.key);
			// Typed lines carry no chat key, so the whole recall list goes.
			S.setChatHistory([]);
			S.setChatHistoryIdx(-1);
			localStorage.removeItem("moltis-chat-history");
			keepInMemory(session.key);
		}
	}
});
