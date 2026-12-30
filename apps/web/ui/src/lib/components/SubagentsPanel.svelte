<script lang="ts">
	import { onMount } from 'svelte';
	import { errorText, executeCommand, formatTime, quoteArg } from '#lib/api.ts';
	import type { SubagentRecord, TeamRecord } from '#lib/types.ts';

	let {
		session = 'web',
		onrefresh
	}: { session?: string; onrefresh?: () => Promise<void> | void } = $props();

	let subagents = $state<SubagentRecord[]>([]);
	let teams = $state<TeamRecord[]>([]);
	let goalInput = $state('');
	let teamGoalInput = $state('');
	let loading = $state(false);
	let busy = $state(false);
	let error = $state<string | null>(null);
	let notice = $state<string | null>(null);

	let ordered = $derived([...subagents].sort((a, b) => b.created_at_ms - a.created_at_ms));
	let orderedTeams = $derived([...teams].sort((a, b) => b.created_at_ms - a.created_at_ms));

	async function loadSubagents(): Promise<void> {
		if (loading) return;
		loading = true;
		try {
			const [subagentResponse, teamResponse] = await Promise.all([
				executeCommand('subagent list'),
				executeCommand('team list')
			]);
			if (subagentResponse.ok && Array.isArray(subagentResponse.data)) {
				subagents = subagentResponse.data as SubagentRecord[];
			}
			if (teamResponse.ok && Array.isArray(teamResponse.data)) {
				teams = teamResponse.data as TeamRecord[];
			}
		} catch (err) {
			error = errorText(err);
		} finally {
			loading = false;
		}
	}

	async function spawnTeam(): Promise<void> {
		const goals = teamGoalInput
			.split(/\r?\n/)
			.map((goal) => goal.trim())
			.filter(Boolean);
		if (goals.length === 0 || busy) {
			if (goals.length === 0) error = 'ใส่เป้าหมายอย่างน้อย 1 บรรทัด (1 บรรทัด = 1 subagent)';
			return;
		}
		busy = true;
		error = null;
		notice = null;
		try {
			const response = await executeCommand(
				`team spawn ${quoteArg(goals.join(' ;; '))} --session=${quoteArg(session)}`
			);
			const record = response.data as TeamRecord | null;
			if (response.ok && record) {
				notice = `team ${record.id} ${record.status} (${record.members.length} members)`;
				teamGoalInput = '';
			} else if (record) {
				error = `team ${record.id} ${record.status}: ${record.summary.slice(0, 220)}`;
			} else {
				error = response.output || 'รัน team ไม่สำเร็จ';
			}
			await loadSubagents();
			await onrefresh?.();
		} catch (err) {
			error = errorText(err);
		} finally {
			busy = false;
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
	<div class="panel-label">New agent team</div>
	<textarea
		class="panel-input team-goals"
		rows="3"
		bind:value={teamGoalInput}
		placeholder={'calculate 2 + 2\ncalculate 3 * 3'}
		aria-label="Team goals"
	></textarea>
	<p class="muted small" style="margin: 6px 0 0">1 บรรทัด = 1 subagent; รันเป็นทีมแล้วรวมผลลัพธ์ (completed / partial / failed)</p>
	<div class="panel-row" style="margin-top: 6px">
		<button
			type="button"
			class="panel-btn"
			disabled={busy || !teamGoalInput.trim()}
			aria-label="Run team"
			onclick={() => void spawnTeam()}
		>
			{busy ? 'Running…' : 'Run team'}
		</button>
	</div>
</div>

<div class="panel-card">
	<div class="panel-row">
		<div class="panel-label" style="margin-bottom: 0">Agent teams ({teams.length})</div>
		<span style="flex: 1"></span>
	</div>
	{#if orderedTeams.length === 0}
		<p class="muted small" style="margin: 9px 0 0">ยังไม่มีทีม</p>
	{:else}
		<div class="subagent-list" aria-label="Teams">
			{#each orderedTeams as team (team.id)}
				<div class="subagent-item team-item">
					<div class="subagent-top">
						<span class="subagent-goal">{team.goals.join(' + ')}</span>
						<span class="badge {team.ok ? 'badge-good' : team.status === 'partial' ? 'badge-warn' : 'badge-bad'}">
							{team.status}
						</span>
					</div>
					<div class="subagent-meta">
						{team.id} · parent {team.parent_session} · {team.members.length} members · {formatTime(team.created_at_ms)}
					</div>
					<pre class="subagent-summary">{team.summary}</pre>
				</div>
			{/each}
		</div>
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
