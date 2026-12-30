<script lang="ts">
	import type { ChatMessage, SessionSummary } from '#lib/types.ts';

	let {
		chatSession = $bindable('web'),
		sessions,
		archivedSessions = $bindable([]),
		messages,
		onloadhistory,
		onnewchat,
		onrename,
		onexport,
		onfork,
		ontogglearchive,
		onclear
	}: {
		chatSession?: string;
		sessions: SessionSummary[];
		archivedSessions?: string[];
		messages: ChatMessage[];
		onloadhistory: () => Promise<void> | void;
		onnewchat: () => void;
		onrename: (title: string) => Promise<boolean>;
		onexport: () => void;
		onfork: () => Promise<void> | void;
		ontogglearchive: () => void;
		onclear: () => Promise<void> | void;
	} = $props();

	let sessionQuery = $state('');
	let showArchived = $state(false);
	let sessionTitleInput = $state('');

	let filteredSessions = $derived.by(() => {
		const query = sessionQuery.trim().toLowerCase();
		return sessions.filter((session) => {
			const archived = archivedSessions.includes(session.id);
			if (showArchived !== archived) return false;
			if (!query) return true;
			const title = (session.title || '').toLowerCase();
			return session.id.toLowerCase().includes(query) || title.includes(query);
		});
	});

	async function submitRename(): Promise<void> {
		const title = sessionTitleInput.trim();
		if (!title) return;
		if (await onrename(title)) sessionTitleInput = '';
	}
</script>

<div class="panel-card">
	<div class="panel-label">Current session</div>
	<div class="panel-row">
		<input
			type="text"
			class="panel-input mono"
			bind:value={chatSession}
			onchange={() => void onloadhistory()}
			placeholder="session name"
			aria-label="Workspace session"
		/>
		<button type="button" class="panel-btn" onclick={onnewchat}>New</button>
	</div>
	<div class="panel-row" style="margin-top: 7px">
		<input
			type="text"
			class="panel-input"
			bind:value={sessionTitleInput}
			onkeydown={(event) => {
				if (event.key === 'Enter') {
					event.preventDefault();
					void submitRename();
				}
			}}
			placeholder="ตั้งชื่อ session..."
			aria-label="Session title"
		/>
		<button
			type="button"
			class="panel-btn"
			disabled={!sessionTitleInput.trim()}
			onclick={() => void submitRename()}
		>
			Rename
		</button>
	</div>
	<div class="panel-row" style="margin-top: 7px; flex-wrap: wrap">
		<button type="button" class="panel-btn" onclick={onexport}>Export JSON</button>
		<button type="button" class="panel-btn" disabled={messages.length === 0} onclick={() => void onfork()}>
			Fork
		</button>
		<button type="button" class="panel-btn" onclick={ontogglearchive}>
			{archivedSessions.includes(chatSession.trim() || 'web') ? 'Unarchive' : 'Archive'}
		</button>
		<button
			type="button"
			class="panel-btn danger"
			disabled={messages.length === 0}
			onclick={() => void onclear()}
		>
			Clear chat
		</button>
	</div>
</div>

<div class="panel-card">
	<div class="panel-label">Sessions ({filteredSessions.length})</div>
	<input
		type="search"
		class="panel-input session-search"
		bind:value={sessionQuery}
		placeholder="ค้นหา session..."
		aria-label="Search sessions"
	/>
	<label class="archived-toggle small muted">
		<input type="checkbox" bind:checked={showArchived} /> แสดงเฉพาะที่ archive
	</label>
	{#if filteredSessions.length > 0}
		<div class="session-list" aria-label="Recent sessions">
			{#each filteredSessions as session (session.id)}
				<button
					type="button"
					class={{ 'session-item': true, active: session.id === chatSession }}
					onclick={() => {
						chatSession = session.id;
						void onloadhistory();
					}}
				>
					<span class="session-name">{session.title || session.id}</span>
					<span class="session-meta">{session.message_count}</span>
				</button>
			{/each}
		</div>
	{:else}
		<p class="muted small" style="margin: 8px 0 0">ไม่พบ session</p>
	{/if}
</div>
