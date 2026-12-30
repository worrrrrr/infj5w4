<script lang="ts">
	import {
		formatTimestamp,
		stateClass,
		type SystemHealth,
		type WorStatus
	} from '#lib/api.ts';

	let {
		status,
		health,
		loading,
		onrecheck,
		onusecommand
	}: {
		status: WorStatus | null;
		health: SystemHealth | null;
		loading: boolean;
		onrecheck: () => void;
		onusecommand: (line: string) => void;
	} = $props();
</script>

<section>
	<div class="card">
		<h2>System</h2>
		{#if status}
			<div class="grid">
				<div class="stat">
					<div class="label">State</div>
					<div class="value">{status.state}</div>
				</div>
				<div class="stat">
					<div class="label">Mode</div>
					<div class="value">{status.mode}</div>
				</div>
				<div class="stat">
					<div class="label">Uptime</div>
					<div class="value">{Math.floor(status.uptime_ms / 1000)}s</div>
				</div>
				<div class="stat">
					<div class="label">Backends</div>
					<div class="value">{status.backends.healthy}/{status.backends.total} healthy</div>
				</div>
				<div class="stat">
					<div class="label">Capabilities</div>
					<div class="value">{status.capabilities}</div>
				</div>
				<div class="stat">
					<div class="label">Tasks</div>
					<div class="value">{status.tasks.total}</div>
				</div>
				<div class="stat">
					<div class="label">Memory</div>
					<div class="value">{status.memory.sessions} sessions · {status.memory.messages} messages</div>
				</div>
				<div class="stat">
					<div class="label">AI planner</div>
					<div class="value">
						{status.ai.enabled
							? status.ai.chat_configured
								? `AI · ${status.ai.model ?? 'model'}`
								: status.ai.command_configured
									? 'external'
									: 'rules only'
							: 'rules only'}
					</div>
				</div>
			</div>
			<h3>Paths</h3>
			<table>
				<tbody>
					<tr>
						<th>Data directory</th>
						<td class="mono">{status.data_dir}</td>
					</tr>
					<tr>
						<th>Config file</th>
						<td class="mono">{status.config_path}</td>
					</tr>
					<tr>
						<th>Scheduler</th>
						<td class="mono">
							{status.scheduler.workers} workers · {status.scheduler.task_timeout_ms} ms default timeout
						</td>
					</tr>
					<tr>
						<th>Principal</th>
						<td class="mono">{status.principal.name} ({status.principal.role}, {status.principal.source})</td>
					</tr>
					<tr>
						<th>Started</th>
						<td class="mono">{formatTimestamp(status.started_at_ms)}</td>
					</tr>
				</tbody>
			</table>
		{:else}
			<p class="muted">{loading ? 'Loading status…' : 'No status available.'}</p>
		{/if}
	</div>

	{#if status && status.startup_warnings.length > 0}
		<div class="card">
			<h2>Startup warnings</h2>
			<ul class="plain">
				{#each status.startup_warnings as warning, index (index)}
					<li class="mono">{warning}</li>
				{/each}
			</ul>
		</div>
	{/if}

	<div class="card">
		<h2>Health</h2>
		{#if health}
			<p>
				Overall: <span class="badge {stateClass(health.overall)}">{health.overall}</span>
				<span class="muted small"> checked {formatTimestamp(health.checked_at_ms)}</span>
			</p>
			<div class="scroll-x">
				<table>
					<thead>
						<tr>
							<th>Backend</th>
							<th>Kind</th>
							<th>State</th>
							<th>Message</th>
						</tr>
					</thead>
					<tbody>
						{#each health.backends as entry (entry.backend_id)}
							<tr>
								<td class="mono">{entry.backend_id}</td>
								<td>{entry.kind}</td>
								<td><span class="badge {stateClass(entry.state)}">{entry.state}</span></td>
								<td>{entry.message}</td>
							</tr>
						{/each}
					</tbody>
				</table>
			</div>
			<p>
				<button onclick={onrecheck}>Re-check health</button>
			</p>
		{:else}
			<p class="muted">Health has not been fetched yet.</p>
		{/if}
	</div>

	<div class="card">
		<h2>Quick actions</h2>
		<div class="row">
			<button onclick={() => onusecommand('help')}>help</button>
			<button onclick={() => onusecommand('status')}>status</button>
			<button onclick={() => onusecommand('backends')}>backends</button>
			<button onclick={() => onusecommand('capabilities')}>capabilities</button>
			<button onclick={() => onusecommand('run math.evaluate expression=6*7')}>run math.evaluate</button>
			<button onclick={() => onusecommand('run astro.moon_phase date=2024-04-08')}>run astro.moon_phase</button>
		</div>
	</div>
</section>
