// Real-time multi-window collaboration client (Server-Sent Events).
//
// Each browser tab/window gets a stable per-tab client id (sessionStorage) and
// subscribes to `/api/collaboration/stream` for the active session. The stream
// delivers presence snapshots (which windows are connected), command events
// (when another window mutates session memory) and shared draft updates.
import { getToken } from '#lib/api.ts';

export type CollabClient = {
	client: string;
	session?: string | null;
	connected_at_ms: number;
};

export type CollabCommandEvent = {
	command: string;
	session?: string | null;
	client?: string | null;
	ok: boolean;
	timestamp_ms: number;
};

export type CollabDraftEvent = {
	client: string;
	session?: string | null;
	text: string;
	updated_at_ms: number;
};

export type CollabHandlers = {
	onPresence?: (clients: CollabClient[]) => void;
	onCommand?: (event: CollabCommandEvent) => void;
	onDraft?: (event: CollabDraftEvent) => void;
	onConnection?: (connected: boolean) => void;
};

const CLIENT_KEY = 'wor.collab.client';

export function collaborationClientId(): string {
	if (typeof window === 'undefined') return 'win-server';
	try {
		let existing = window.sessionStorage.getItem(CLIENT_KEY);
		if (!existing) {
			const random =
				typeof crypto !== 'undefined' && 'randomUUID' in crypto
					? crypto.randomUUID().slice(0, 8)
					: Math.random().toString(36).slice(2, 10);
			existing = `win-${random}`;
			window.sessionStorage.setItem(CLIENT_KEY, existing);
		}
		return existing;
	} catch {
		return `win-${Math.random().toString(36).slice(2, 10)}`;
	}
}

function parseEvent<T>(event: Event): T | null {
	try {
		const data = (event as MessageEvent).data;
		if (typeof data !== 'string') return null;
		return JSON.parse(data) as T;
	} catch {
		return null;
	}
}

/** Subscribe to collaboration events for `session`; returns an unsubscribe fn. */
export function subscribeCollaboration(session: string, handlers: CollabHandlers): () => void {
	if (typeof window === 'undefined' || typeof EventSource === 'undefined') {
		return () => {};
	}
	const client = collaborationClientId();
	const params = new URLSearchParams({ client, session: session || 'web' });
	const token = getToken();
	if (token) params.set('token', token);
	const source = new EventSource(`/api/collaboration/stream?${params.toString()}`);

	source.addEventListener('open', () => handlers.onConnection?.(true));
	source.addEventListener('hello', (event) => {
		const data = parseEvent<{ presence?: CollabClient[] }>(event);
		if (data?.presence) handlers.onPresence?.(data.presence);
		handlers.onConnection?.(true);
	});
	source.addEventListener('presence', (event) => {
		const data = parseEvent<{ clients?: CollabClient[] }>(event);
		if (data?.clients) handlers.onPresence?.(data.clients);
	});
	source.addEventListener('command', (event) => {
		const data = parseEvent<CollabCommandEvent>(event);
		if (data) handlers.onCommand?.(data);
	});
	source.addEventListener('draft', (event) => {
		const data = parseEvent<CollabDraftEvent>(event);
		if (data) handlers.onDraft?.(data);
	});
	source.onerror = () => handlers.onConnection?.(false);

	return () => {
		source.close();
	};
}

/** Publish this window's draft text to peer windows (best effort). */
export async function publishCollaborationDraft(
	session: string,
	text: string
): Promise<boolean> {
	if (typeof fetch === 'undefined') return false;
	const token = getToken();
	const headers: Record<string, string> = { 'Content-Type': 'application/json' };
	if (token) headers.Authorization = `Bearer ${token}`;
	try {
		const response = await fetch('/api/collaboration/draft', {
			method: 'POST',
			headers,
			body: JSON.stringify({ client: collaborationClientId(), session, text })
		});
		return response.ok;
	} catch {
		return false;
	}
}
