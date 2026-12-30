<script lang="ts">
	import {
		errorText,
		executeCommand,
		loadToken,
		quoteArg,
		setToken,
		type WorStatus
	} from '#lib/api.ts';
	import { THEMES, type TabId, type ThemeId } from '#lib/types.ts';

	let {
		status,
		theme = $bindable<ThemeId>('ocean'),
		customAccent = $bindable(''),
		density = $bindable<'comfortable' | 'compact'>('comfortable'),
		onrefresh,
		onnavigate,
		onopenpalette
	}: {
		status: WorStatus | null;
		theme?: ThemeId;
		customAccent?: string;
		density?: 'comfortable' | 'compact';
		onrefresh: () => Promise<void> | void;
		onnavigate: (tab: TabId) => void;
		onopenpalette: () => void;
	} = $props();

	let tokenInput = $state('');
	let tokenActive = $state(false);
	let accentInput = $state('');
	let accentError = $state<string | null>(null);
	let accentNotice = $state<string | null>(null);

	$effect(() => {
		accentInput = customAccent;
	});

	async function applyAccent(value?: string): Promise<void> {
		const raw = (value ?? accentInput).trim();
		let normalized = '';
		if (raw && raw.toLowerCase() !== 'default') {
			const match = raw.match(/^#?([0-9a-fA-F]{6})$/);
			if (!match) {
				accentError = 'invalid accent color: expected #rrggbb';
				accentNotice = null;
				return;
			}
			normalized = `#${match[1].toLowerCase()}`;
		}
		const previous = customAccent;
		accentError = null;
		accentNotice = null;
		customAccent = normalized;
		accentInput = normalized;
		try {
			const response = await executeCommand(
				normalized
					? `settings set ui_accent ${quoteArg(normalized)}`
					: 'settings set ui_accent --clear'
			);
			if (!response.ok) {
				accentError = response.output || 'บันทึก accent ไม่สำเร็จ';
				customAccent = previous;
				accentInput = previous;
				return;
			}
			accentNotice = normalized ? `accent ${normalized}` : 'theme default accent';
		} catch (err) {
			accentError = errorText(err);
			customAccent = previous;
			accentInput = previous;
		}
	}

	async function chooseDensity(value: 'comfortable' | 'compact'): Promise<void> {
		const previous = density;
		density = value;
		accentError = null;
		accentNotice = null;
		try {
			const response = await executeCommand(`settings set ui_density ${quoteArg(value)}`);
			if (!response.ok) {
				accentError = response.output || 'บันทึก density ไม่สำเร็จ';
				density = previous;
				return;
			}
			accentNotice = `density ${value}`;
		} catch (err) {
			accentError = errorText(err);
			density = previous;
		}
	}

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

<div class="panel-card appearance-card">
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
	<div class="panel-row accent-row" style="margin-top: 8px">
		<input
			type="text"
			class="panel-input mono"
			bind:value={accentInput}
			placeholder="#ff8800"
			aria-label="Custom accent color"
			onkeydown={(event) => {
				if (event.key === 'Enter') {
					event.preventDefault();
					void applyAccent();
				}
			}}
		/>
		<button
			type="button"
			class="panel-btn accent-apply"
			aria-label="Apply accent color"
			onclick={() => void applyAccent()}
		>
			Apply
		</button>
		<button
			type="button"
			class="panel-btn accent-reset"
			aria-label="Reset accent color"
			onclick={() => void applyAccent('')}
		>
			Reset
		</button>
	</div>
	<div class="panel-row density-row" style="margin-top: 6px; align-items: center">
		<span class="muted small">Density</span>
		<button
			type="button"
			class="panel-btn density-comfortable {density === 'comfortable' ? 'active' : ''}"
			aria-label="Density comfortable"
			aria-pressed={density === 'comfortable'}
			onclick={() => void chooseDensity('comfortable')}
		>
			Comfortable
		</button>
		<button
			type="button"
			class="panel-btn density-compact {density === 'compact' ? 'active' : ''}"
			aria-label="Density compact"
			aria-pressed={density === 'compact'}
			onclick={() => void chooseDensity('compact')}
		>
			Compact
		</button>
	</div>
	{#if accentError}
		<p class="files-error small" role="alert">{accentError}</p>
	{/if}
	{#if accentNotice}
		<p class="muted small appearance-notice" style="margin: 6px 0 0">{accentNotice}</p>
	{/if}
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
