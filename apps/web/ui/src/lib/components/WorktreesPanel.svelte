<script lang="ts">
	import { onMount } from 'svelte';
	import { errorText, executeCommand, quoteArg } from '#lib/api.ts';
	import type { WorktreeRecord } from '#lib/types.ts';

	let {
		session = 'web',
		onrefresh
	}: { session?: string; onrefresh?: () => Promise<void> | void } = $props();

	let records = $state<WorktreeRecord[]>([]);
	let gitPaths = $state<string[]>([]);
	let nameInput = $state('');
	let loading = $state(false);
	let busy = $state(false);
	let error = $state<string | null>(null);
	let notice = $state<string | null>(null);

	async function loadWorktrees(): Promise<void> {
		if (loading) return;
		loading = true;
		try {
			const response = await executeCommand('worktree list');
			const data = response.data as { records?: WorktreeRecord[]; git_worktrees?: string[] | null } | null;
			if (response.ok && data) {
				records = data.records ?? [];
				gitPaths = data.git_worktrees ?? [];
			} else if (!response.ok) {
				error = response.output || 'โหลด worktrees ไม่สำเร็จ';
			}
		} catch (err) {
			error = errorText(err);
		} finally {
			loading = false;
		}
	}

	async function createWorktree(): Promise<void> {
		const name = nameInput.trim();
		if (!name || busy) {
			if (!name) error = 'กรุณาตั้งชื่อ worktree';
			return;
		}
		busy = true;
		error = null;
		notice = null;
		try {
			const response = await executeCommand(
				`worktree create ${quoteArg(name)} --session=${quoteArg(session)}`
			);
			const record = response.data as WorktreeRecord | null;
			if (!response.ok || !record) {
				error = response.output || 'สร้าง worktree ไม่สำเร็จ';
				return;
			}
			notice = `created ${record.name} on ${record.branch}`;
			nameInput = '';
			await loadWorktrees();
			await onrefresh?.();
		} catch (err) {
			error = errorText(err);
		} finally {
			busy = false;
		}
	}

	async function removeWorktree(name: string): Promise<void> {
		if (busy) return;
		busy = true;
		error = null;
		notice = null;
		try {
			const response = await executeCommand(`worktree remove ${quoteArg(name)}`);
			if (!response.ok) {
				error = response.output || 'ลบ worktree ไม่สำเร็จ';
				return;
			}
			notice = `removed ${name}`;
			await loadWorktrees();
			await onrefresh?.();
		} catch (err) {
			error = errorText(err);
		} finally {
			busy = false;
		}
	}

	onMount(() => {
		void loadWorktrees();
		const timer = window.setInterval(() => {
			if (document.visibilityState === 'visible' && !busy) void loadWorktrees();
		}, 5000);
		return () => window.clearInterval(timer);
	});
</script>

<div class="panel-card">
	<div class="panel-label">New git worktree</div>
	<div class="panel-row">
		<input
			type="text"
			class="panel-input mono"
			bind:value={nameInput}
			placeholder="เช่น feature-auth"
			aria-label="Worktree name"
			onkeydown={(event) => {
				if (event.key === 'Enter') {
					event.preventDefault();
					void createWorktree();
				}
			}}
		/>
		<button
			type="button"
			class="panel-btn"
			disabled={busy || !nameInput.trim()}
			aria-label="Create worktree"
			onclick={() => void createWorktree()}
		>
			{busy ? '…' : 'Create'}
		</button>
	</div>
	<p class="muted small" style="margin: 6px 0 0">
		สร้าง branch ใหม่ <code>wor/&lt;name&gt;</code> และ worktree ใน data dir (สำหรับ session นี้)
	</p>
	{#if error}
		<p class="files-error small" role="alert">{error}</p>
	{/if}
	{#if notice}
		<p class="muted small" style="margin: 6px 0 0">{notice}</p>
	{/if}
</div>

<div class="panel-card">
	<div class="panel-row">
		<div class="panel-label" style="margin-bottom: 0">Worktrees ({records.length})</div>
		<span style="flex: 1"></span>
		<button type="button" class="panel-btn" disabled={loading} onclick={() => void loadWorktrees()}>
			Refresh
		</button>
	</div>
	{#if records.length === 0}
		<p class="muted small" style="margin: 9px 0 0">ยังไม่มี managed worktree</p>
	{:else}
		<div class="subagent-list" aria-label="Worktrees">
			{#each records as item (item.name)}
				<div class="subagent-item worktree-item">
					<div class="subagent-top">
						<span class="subagent-goal">{item.name}</span>
						<span class="badge">{item.branch}</span>
					</div>
					<div class="subagent-meta">session {item.session}</div>
					<div class="subagent-meta mono">{item.path}</div>
					<div class="panel-row" style="margin-top: 6px">
						<button
							type="button"
							class="panel-btn danger"
							disabled={busy}
							onclick={() => void removeWorktree(item.name)}
						>
							Remove
						</button>
					</div>
				</div>
			{/each}
		</div>
	{/if}
	<p class="muted small" style="margin: 8px 0 0">git worktrees: {gitPaths.length}</p>
</div>
