<script lang="ts">
	import { loadToken, setToken, type WorStatus } from '#lib/api.ts';
	import { THEMES, type TabId, type ThemeId } from '#lib/types.ts';

	let {
		status,
		theme = $bindable<ThemeId>('ocean'),
		onrefresh,
		onnavigate,
		onopenpalette
	}: {
		status: WorStatus | null;
		theme?: ThemeId;
		onrefresh: () => Promise<void> | void;
		onnavigate: (tab: TabId) => void;
		onopenpalette: () => void;
	} = $props();

	let tokenInput = $state('');
	let tokenActive = $state(false);

	$effect(() => {
		tokenActive = loadToken().length > 0;
	});

	function applyToken(): void {
		setToken(tokenInput);
		tokenActive = tokenInput.trim().length > 0;
		tokenInput = '';
		void onrefresh();
	}

	function clearToken(): void {
		setToken('');
		tokenActive = false;
		void onrefresh();
	}
</script>

{#if status}
	<div class="panel-card">
		<div class="panel-label">System</div>
		<div class="panel-kv"><span>State</span><strong>{status.state}</strong></div>
		<div class="panel-kv"><span>Mode</span><strong>{status.mode}</strong></div>
		<div class="panel-kv">
			<span>Backends</span><strong>{status.backends.healthy}/{status.backends.total} healthy</strong>
		</div>
		<div class="panel-kv"><span>Capabilities</span><strong>{status.capabilities}</strong></div>
		<div class="panel-kv"><span>Tasks</span><strong>{status.tasks.total}</strong></div>
		<div class="panel-kv">
			<span>Memory</span><strong>{status.memory.sessions} sessions · {status.memory.messages} msgs</strong>
		</div>
		<div class="panel-kv">
			<span>AI planner</span><strong>
				{status.ai.enabled
					? status.ai.chat_configured
						? `AI · ${status.ai.model ?? 'model'}`
						: status.ai.command_configured
							? 'external'
							: 'rules only'
					: 'rules only'}
			</strong>
		</div>
	</div>
{/if}

<div class="panel-card">
	<div class="panel-label">Appearance</div>
	<div class="theme-row">
		{#each THEMES as item (item.id)}
			<button
				type="button"
				class={{ 'theme-dot': true, [`theme-${item.id}`]: true, active: theme === item.id }}
				aria-label={item.label}
				title={item.label}
				aria-pressed={theme === item.id}
				onclick={() => (theme = item.id)}
			></button>
		{/each}
	</div>
</div>

<div class="panel-card">
	<div class="panel-label">Quick actions</div>
	<div class="panel-links">
		<button type="button" onclick={() => onnavigate('reading')}>ดูดวง / Reading</button>
		<button type="button" onclick={() => onnavigate('command')}>Command line</button>
		<button type="button" onclick={() => onnavigate('tasks')}>Tasks</button>
		<button type="button" onclick={onopenpalette}>Command palette ⌘K</button>
	</div>
</div>

<div class="panel-card">
	<div class="panel-label">API token</div>
	{#if tokenActive}
		<div class="panel-row">
			<span class="badge badge-good">token set</span>
			<button type="button" class="panel-btn" onclick={clearToken}>Clear token</button>
		</div>
	{:else}
		<div class="panel-row">
			<input
				type="text"
				class="panel-input mono"
				placeholder="Bearer token (wor_...)"
				bind:value={tokenInput}
				aria-label="Bearer token"
			/>
			<button type="button" class="panel-btn" onclick={applyToken} disabled={!tokenInput.trim()}>
				Use
			</button>
		</div>
	{/if}
</div>
