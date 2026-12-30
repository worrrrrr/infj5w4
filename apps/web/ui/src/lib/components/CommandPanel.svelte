<script lang="ts">
	import { formatJson, type CommandResponse } from '#lib/api.ts';

	let {
		input = $bindable(''),
		response,
		busy,
		onrun,
		onusecommand
	}: {
		input?: string;
		response: CommandResponse | null;
		busy: boolean;
		onrun: () => void;
		onusecommand: (line: string) => void;
	} = $props();
</script>

<section>
	<div class="card">
		<h2>Command</h2>
		<p class="muted small">
			Runs the same command language as the CLI, desktop and TUI: try
			<code>help</code>, <code>status</code>, <code>run math.evaluate expression=6*7</code>,
			<code>token list</code>, <code>events --limit=20</code>.
		</p>
		<form
			class="row grow"
			onsubmit={(event) => {
				event.preventDefault();
				onrun();
			}}
		>
			<input type="text" class="mono" bind:value={input} placeholder="command..." aria-label="Command" />
			<button class="primary" type="submit" disabled={busy}>
				{busy ? 'Running…' : 'Run'}
			</button>
		</form>
		<div class="row" style="margin-top: 8px">
			<button onclick={() => onusecommand('help')}>help</button>
			<button onclick={() => onusecommand('status')}>status</button>
			<button onclick={() => onusecommand('tasks --limit=10 --json')}>tasks --json</button>
			<button onclick={() => onusecommand('memory sessions')}>memory sessions</button>
			<button onclick={() => onusecommand('token list')}>token list</button>
		</div>
	</div>
	{#if response}
		<div class="card">
			<div class="row">
				<span class="badge {response.ok ? 'badge-good' : 'badge-bad'}">
					{response.ok ? 'ok' : 'failed'}
				</span>
				<span class="mono muted small">{input}</span>
			</div>
			{#if response.output}
				<pre style="margin-top: 10px">{response.output}</pre>
			{/if}
			{#if response.data !== null && response.data !== undefined && response.data !== ''}
				<h3>data</h3>
				<pre>{formatJson(response.data)}</pre>
			{/if}
		</div>
	{/if}
</section>
