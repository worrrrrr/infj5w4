<script lang="ts">
	import { errorText, executeCommand, quoteArg } from '#lib/api.ts';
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
		onexportmarkdown,
		onfork,
		ontogglearchive,
		onclear,
		onimported
	}: {
		chatSession?: string;
		sessions: SessionSummary[];
		archivedSessions?: string[];
		messages: ChatMessage[];
		onloadhistory: () => Promise<void> | void;
		onnewchat: () => void;
		onrename: (title: string) => Promise<boolean>;
		onexport: () => void;
		onexportmarkdown?: () => Promise<string>;
		onfork: () => Promise<void> | void;
		ontogglearchive: () => void;
		onclear: () => Promise<void> | void;
		onimported?: (sessionId: string) => Promise<void> | void;
	} = $props();

	let sessionQuery = $state('');
	let showArchived = $state(false);
	let sessionTitleInput = $state('');
	let importInputEl: HTMLInputElement | undefined = $state();
	let importBusy = $state(false);
	let importError = $state<string | null>(null);
	let importNotice = $state<string | null>(null);
	let exportNotice = $state<string | null>(null);
	let exportBusy = $state(false);

	async function exportMarkdown(): Promise<void> {
		if (!onexportmarkdown || exportBusy) return;
		exportBusy = true;
		exportNotice = null;
		try {
			exportNotice = await onexportmarkdown();
		} finally {
			exportBusy = false;
		}
	}

	async function onImportFile(event: Event): Promise<void> {
		const input = event.currentTarget as HTMLInputElement;
		const file = input.files?.[0];
		input.value = '';
		importError = null;
		importNotice = null;
		if (!file) return;
		importBusy = true;
		try {
			const text = await file.text();
			const response = await executeCommand(`session import ${quoteArg(text)} --replace`);
			const data = response.data as { session?: string; imported?: number } | null;
			if (!response.ok || !data?.session) {
				importError = response.output || 'นำเข้า session ไม่สำเร็จ';
				return;
			}
			importNotice = `imported ${data.imported ?? 0} messages into '${data.session}'`;
			if (onimported) await onimported(data.session);
			else {
				chatSession = data.session;
				await onloadhistory();
			}
		} catch (err) {
			importError = errorText(err);
		} finally {
			importBusy = false;
		}
	}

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
		{#if onexportmarkdown}
			<button
				type="button"
				class="panel-btn session-export-markdown"
				disabled={exportBusy}
				aria-label="Export session markdown"
				onclick={() => void exportMarkdown()}
			>
				{exportBusy ? '…' : 'Export MD'}
			</button>
		{/if}
		<button
			type="button"
			class="panel-btn"
			disabled={importBusy}
			aria-label="Import session JSON"
			onclick={() => importInputEl?.click()}
		>
			{importBusy ? 'Importing…' : 'Import JSON'}
		</button>
		<input
			bind:this={importInputEl}
			type="file"
			accept="application/json,.json"
			hidden
			aria-label="Import session file"
			onchange={onImportFile}
		/>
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
	{#if importError}
		<p class="files-error small" role="alert">{importError}</p>
	{/if}
	{#if importNotice}
		<p class="muted small" style="margin: 6px 0 0">{importNotice}</p>
	{/if}
	{#if exportNotice}
		<p class="muted small session-export-notice" style="margin: 6px 0 0">{exportNotice}</p>
	{/if}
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
