<script lang="ts">
	import { onMount } from 'svelte';
	import { errorText, executeCommand, formatTime, quoteArg } from '#lib/api.ts';
	import type { SubagentRecord } from '#lib/types.ts';

	let {
		session = 'web',
		onrefresh
	}: { session?: string; onrefresh?: () => Promise<void> | void } = $props();

	let subagents = $state<SubagentRecord[]>([]);
	let goalInput = $state('');
	let loading = $state(false);
	let busy = $state(false);
	let error = $state<string | null>(null);
	let notice = $state<string | null>(null);

	let ordered = $derived([...subagents].sort((a, b) => b.created_at_ms - a.created_at_ms));

	async function loadSubagents(): Promise<void> {
		if (loading) return;
		loading = true;
		try {
			const response = await executeCommand('subagent list');
			if (response.ok && Array.isArray(response.data)) {
				subagents = response.data as SubagentRecord[];
			}
		} catch (err) {
			error = errorText(err);
		} finally {
			loading = false;
		}
	}

	async function spawnSubagent(): Promise<void> {
		const goal = goalInput.trim();
		if (!goal || busy) {
			if (!goal) error = 'กรุณาใส่เป้าหมายของ subagent';
			return;
		}
		busy = true;
		error = null;
		notice = null;
		try {
			const response = await executeCommand(
				`subagent spawn ${quoteArg(goal)} --session=${quoteArg(session)}`
			);
			const record = response.data as SubagentRecord | null;
			if (response.ok && record) {
				notice = `subagent ${record.id} completed (${record.steps} steps)`;
				goalInput = '';
			} else if (record) {
				error = `subagent ${record.id} failed: ${record.summary.slice(0, 200)}`;
			} else {
				error = response.output || 'รัน subagent ไม่สำเร็จ';
			}
			await loadSubagents();
			await onrefresh?.();
		} catch (err) {
			error = errorText(err);
		} finally {
			busy = false;
		}
	}

	onMount(() => {
		void loadSubagents();
		const timer = window.setInterval(() => {
			if (document.visibilityState === 'visible' && !busy) void loadSubagents();
		}, 4000);
		return () => window.clearInterval(timer);
	});
</script>

<div class="panel-card">
	<div class="panel-label">New subagent</div>
	<input
		type="text"
		class="panel-input"
		bind:value={goalInput}
		placeholder="เช่น calculate 12 * 12"
		aria-label="Subagent goal"
		onkeydown={(event) => {
			if (event.key === 'Enter') {
				event.preventDefault();
				void spawnSubagent();
			}
		}}
	/>
	<p class="muted small" style="margin: 6px 0 0">
		รันใน child session แยกต่างหาก (สืบทอด permission preset + approval mode จาก session นี้)
	</p>
	<div class="panel-row" style="margin-top: 6px">
		<button
			type="button"
			class="panel-btn"
			disabled={busy || !goalInput.trim()}
			aria-label="Run subagent"
			onclick={() => void spawnSubagent()}
		>
			{busy ? 'Running…' : 'Run subagent'}
		</button>
		<span style="flex: 1"></span>
		<span class="muted small">parent: {session}</span>
	</div>
	{#if error}
		<p class="files-error small" role="alert">{error}</p>
	{/if}
	{#if notice}
		<p class="muted small" style="margin: 6px 0 0">{notice}</p>
	{/if}
</div>

<div class="panel-card">
	<div class="panel-row">
		<div class="panel-label" style="margin-bottom: 0">Subagents ({subagents.length})</div>
		<span style="flex: 1"></span>
		<button type="button" class="panel-btn" disabled={loading} onclick={() => void loadSubagents()}>
			Refresh
		</button>
	</div>
	{#if ordered.length === 0}
		<p class="muted small" style="margin: 9px 0 0">ยังไม่มี subagent</p>
	{:else}
		<div class="subagent-list" aria-label="Subagents">
			{#each ordered as item (item.id)}
				<div class="subagent-item">
					<div class="subagent-top">
						<span class="subagent-goal">{item.goal}</span>
						<span class="badge {item.ok ? 'badge-good' : 'badge-bad'}">{item.status}</span>
					</div>
					<div class="subagent-meta">
						{item.id} · parent {item.parent_session} · {item.steps} steps · {formatTime(item.created_at_ms)}
					</div>
					<pre class="subagent-summary">{item.summary}</pre>
				</div>
			{/each}
		</div>
	{/if}
</div>
