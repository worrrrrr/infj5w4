<script lang="ts">
	import { onMount } from 'svelte';
	import { errorText, executeCommand, quoteArg } from '#lib/api.ts';
	import type {
		MarketplaceSearchResult,
		PluginInfo,
		RegistryEntry,
		SkillInfo
	} from '#lib/types.ts';

	let {
		session = 'web',
		onrefresh
	}: { session?: string; onrefresh?: () => Promise<void> | void } = $props();

	let skills = $state<SkillInfo[]>([]);
	let plugins = $state<PluginInfo[]>([]);
	let loading = $state(false);
	let busy = $state(false);
	let error = $state<string | null>(null);
	let notice = $state<string | null>(null);
	let skillSource = $state('.agents/skills');
	let skillName = $state('');
	let pluginName = $state('');
	let pluginManifest = $state(
		'{\n  "description": "Example command plugin",\n  "commands": {\n    "quickmath": "run math.evaluate expression=6*7"\n  }\n}'
	);
	let registryUrl = $state('');
	let marketQuery = $state('');
	let marketBusy = $state(false);
	let marketError = $state<string | null>(null);
	let marketNotice = $state<string | null>(null);
	let marketMeta = $state('');
	let marketResults = $state<RegistryEntry[]>([]);

	async function searchMarketplace(): Promise<void> {
		const registry = registryUrl.trim();
		if (!registry || marketBusy) {
			if (!registry) marketError = 'กรุณาใส่ registry URL';
			return;
		}
		marketBusy = true;
		marketError = null;
		marketNotice = null;
		try {
			const query = marketQuery.trim();
			const line = `plugin search${query ? ` ${quoteArg(query)}` : ''} --registry=${quoteArg(registry)}`;
			const response = await executeCommand(line);
			if (!response.ok || !response.data || typeof response.data !== 'object') {
				marketError = response.output || 'ค้นหา plugin ใน registry ไม่สำเร็จ';
				marketResults = [];
				marketMeta = '';
				return;
			}
			const result = response.data as MarketplaceSearchResult;
			marketResults = result.plugins ?? [];
			marketMeta = `${result.registry_name ?? result.registry_url} — ${result.total}/${result.registry_total} plugin(s)`;
		} catch (err) {
			marketError = errorText(err);
		} finally {
			marketBusy = false;
		}
	}

	async function installFromMarketplace(entry: RegistryEntry): Promise<void> {
		const registry = registryUrl.trim();
		if (!registry || marketBusy) return;
		marketBusy = true;
		marketError = null;
		marketNotice = null;
		try {
			const response = await executeCommand(
				`plugin install ${quoteArg(entry.name)} --registry=${quoteArg(registry)}`
			);
			if (!response.ok) {
				marketError = response.output || `ติดตั้ง ${entry.name} จาก registry ไม่สำเร็จ`;
				return;
			}
			marketNotice = response.output;
			marketResults = marketResults.map((item) =>
				item.name === entry.name ? { ...item, installed: true } : item
			);
			await loadAll();
			await onrefresh?.();
		} catch (err) {
			marketError = errorText(err);
		} finally {
			marketBusy = false;
		}
	}

	async function loadAll(): Promise<void> {
		if (loading) return;
		loading = true;
		try {
			const [skillsResponse, pluginsResponse] = await Promise.all([
				executeCommand('skills list'),
				executeCommand('plugin list')
			]);
			if (skillsResponse.ok && Array.isArray(skillsResponse.data)) {
				skills = skillsResponse.data as SkillInfo[];
			}
			if (pluginsResponse.ok && Array.isArray(pluginsResponse.data)) {
				plugins = pluginsResponse.data as PluginInfo[];
			}
		} catch (err) {
			error = errorText(err);
		} finally {
			loading = false;
		}
	}

	async function toggleSkill(skill: SkillInfo): Promise<void> {
		if (busy) return;
		busy = true;
		error = null;
		notice = null;
		try {
			const response = await executeCommand(
				`skills ${skill.enabled ? 'disable' : 'enable'} ${quoteArg(skill.name)}`
			);
			if (!response.ok) error = response.output || 'เปลี่ยนสถานะ skill ไม่สำเร็จ';
			else notice = `skill ${skill.name} ${skill.enabled ? 'disabled' : 'enabled'}`;
			await loadAll();
			await onrefresh?.();
		} catch (err) {
			error = errorText(err);
		} finally {
			busy = false;
		}
	}

	async function installSkill(): Promise<void> {
		const source = skillSource.trim();
		if (!source || busy) {
			if (!source) error = 'กรุณาใส่ path ของ skill (โฟลเดอร์ที่มี SKILL.md)';
			return;
		}
		busy = true;
		error = null;
		notice = null;
		try {
			const line = `skills install ${quoteArg(source)}${skillName.trim() ? ` --name=${quoteArg(skillName.trim())}` : ''}`;
			const response = await executeCommand(line);
			if (!response.ok) {
				error = response.output || 'ติดตั้ง skill ไม่สำเร็จ';
				return;
			}
			notice = response.output;
			skillName = '';
			await loadAll();
			await onrefresh?.();
		} catch (err) {
			error = errorText(err);
		} finally {
			busy = false;
		}
	}

	async function removeSkill(name: string): Promise<void> {
		if (busy) return;
		busy = true;
		error = null;
		notice = null;
		try {
			const response = await executeCommand(`skills remove ${quoteArg(name)}`);
			if (!response.ok) error = response.output || 'ลบ skill ไม่สำเร็จ';
			else notice = `removed skill ${name}`;
			await loadAll();
			await onrefresh?.();
		} catch (err) {
			error = errorText(err);
		} finally {
			busy = false;
		}
	}

	async function installPlugin(): Promise<void> {
		const name = pluginName.trim();
		const manifest = pluginManifest.trim();
		if (!name || busy) {
			if (!name) error = 'กรุณาตั้งชื่อ plugin';
			return;
		}
		try {
			const parsed = JSON.parse(manifest);
			if (parsed === null || typeof parsed !== 'object' || Array.isArray(parsed)) {
				error = 'manifest ต้องเป็น JSON object';
				return;
			}
		} catch (err) {
			error = `manifest ไม่ใช่ JSON ที่ถูกต้อง: ${String(err)}`;
			return;
		}
		busy = true;
		error = null;
		notice = null;
		try {
			const response = await executeCommand(`plugin install ${quoteArg(name)} ${manifest}`);
			if (!response.ok) {
				error = response.output || 'ติดตั้ง plugin ไม่สำเร็จ';
				return;
			}
			notice = response.output;
			pluginName = '';
			await loadAll();
			await onrefresh?.();
		} catch (err) {
			error = errorText(err);
		} finally {
			busy = false;
		}
	}

	async function togglePlugin(plugin: PluginInfo): Promise<void> {
		if (busy) return;
		busy = true;
		error = null;
		notice = null;
		try {
			const response = await executeCommand(
				`plugin ${plugin.enabled ? 'disable' : 'enable'} ${quoteArg(plugin.name)}`
			);
			if (!response.ok) error = response.output || 'เปลี่ยนสถานะ plugin ไม่สำเร็จ';
			else notice = `plugin ${plugin.name} ${plugin.enabled ? 'disabled' : 'enabled'}`;
			await loadAll();
			await onrefresh?.();
		} catch (err) {
			error = errorText(err);
		} finally {
			busy = false;
		}
	}

	async function removePlugin(name: string): Promise<void> {
		if (busy) return;
		busy = true;
		error = null;
		notice = null;
		try {
			const response = await executeCommand(`plugin remove ${quoteArg(name)}`);
			if (!response.ok) error = response.output || 'ลบ plugin ไม่สำเร็จ';
			else notice = `removed plugin ${name}`;
			await loadAll();
			await onrefresh?.();
		} catch (err) {
			error = errorText(err);
		} finally {
			busy = false;
		}
	}

	onMount(() => {
		void loadAll();
	});
</script>

{#if error}
	<div class="panel-card"><p class="files-error small" role="alert">{error}</p></div>
{/if}
{#if notice}
	<div class="panel-card"><p class="muted small" style="margin: 0">{notice}</p></div>
{/if}

<div class="panel-card">
	<div class="panel-row">
		<div class="panel-label" style="margin-bottom: 0">Skills ({skills.length})</div>
		<span style="flex: 1"></span>
		<button type="button" class="panel-btn" disabled={loading} onclick={() => void loadAll()}>Refresh</button>
	</div>
	{#if skills.length === 0}
		<p class="muted small" style="margin: 9px 0 0">ไม่พบ SKILL.md ใน skills/, .agents/skills/ หรือ data dir</p>
	{:else}
		<div class="subagent-list" aria-label="Skills">
			{#each skills as skill (skill.name)}
				<div class="subagent-item skill-item">
					<div class="subagent-top">
						<span class="subagent-goal">{skill.name}</span>
						<span class="badge {skill.enabled ? 'badge-good' : ''}">
							{skill.source} · {skill.enabled ? 'enabled' : 'disabled'}
						</span>
					</div>
					<div class="subagent-meta">{skill.description || '(no description)'}</div>
					<div class="panel-row" style="margin-top: 6px; flex-wrap: wrap">
						<button
							type="button"
							class="panel-btn skill-toggle"
							disabled={busy}
							onclick={() => void toggleSkill(skill)}
						>
							{skill.enabled ? 'Disable' : 'Enable'}
						</button>
						{#if skill.installed}
							<button
								type="button"
								class="panel-btn danger"
								disabled={busy}
								onclick={() => void removeSkill(skill.name)}
							>
								Remove
							</button>
						{/if}
					</div>
				</div>
			{/each}
		</div>
	{/if}
	<div class="panel-row" style="margin-top: 8px">
		<input
			type="text"
			class="panel-input mono"
			bind:value={skillSource}
			placeholder=".agents/skills/ui-sdk หรือ skills/my-skill"
			aria-label="Skill source"
		/>
		<input
			type="text"
			class="panel-input mono skill-name-input"
			bind:value={skillName}
			placeholder="name (optional)"
			aria-label="Skill name"
		/>
		<button type="button" class="panel-btn" disabled={busy} onclick={() => void installSkill()}>
			Install
		</button>
	</div>
</div>

<div class="panel-card">
	<div class="panel-label">Install plugin (JSON manifest)</div>
	<div class="panel-row">
		<input
			type="text"
			class="panel-input mono"
			bind:value={pluginName}
			placeholder="plugin name"
			aria-label="Plugin name"
		/>
	</div>
	<textarea
		class="panel-input plugin-manifest mono"
		rows="5"
		bind:value={pluginManifest}
		aria-label="Plugin manifest"
	></textarea>
	<div class="panel-row" style="margin-top: 6px">
		<button
			type="button"
			class="panel-btn"
			disabled={busy}
			aria-label="Install plugin"
			onclick={() => void installPlugin()}
		>
			{busy ? '…' : 'Install plugin'}
		</button>
	</div>
</div>

<div class="panel-card marketplace-card">
	<div class="panel-label">Plugin marketplace (remote registry)</div>
	<div class="panel-row">
		<input
			type="text"
			class="panel-input mono"
			bind:value={registryUrl}
			placeholder="https://registry.example/plugins.json"
			aria-label="Plugin registry URL"
		/>
	</div>
	<div class="panel-row" style="margin-top: 6px">
		<input
			type="text"
			class="panel-input mono"
			bind:value={marketQuery}
			placeholder="search query (optional)"
			aria-label="Plugin search query"
			onkeydown={(event) => {
				if (event.key === 'Enter') {
					event.preventDefault();
					void searchMarketplace();
				}
			}}
		/>
		<button
			type="button"
			class="panel-btn marketplace-search"
			disabled={marketBusy || !registryUrl.trim()}
			aria-label="Search plugins"
			onclick={() => void searchMarketplace()}
		>
			{marketBusy ? '…' : 'Search'}
		</button>
	</div>
	{#if marketError}
		<p class="files-error small" role="alert">{marketError}</p>
	{/if}
	{#if marketNotice}
		<p class="muted small market-notice" style="margin: 6px 0 0">{marketNotice}</p>
	{/if}
	{#if marketMeta}
		<div class="subagent-meta mono market-meta" style="margin-top: 6px">{marketMeta}</div>
	{/if}
	{#if marketResults.length > 0}
		<div class="subagent-list" aria-label="Marketplace results">
			{#each marketResults as entry (entry.name)}
				<div class="subagent-item marketplace-item">
					<div class="subagent-top">
						<span class="subagent-goal">{entry.name}</span>
						<span class="badge">v{entry.version}</span>
						{#if entry.installed}
							<span class="badge badge-good">installed</span>
						{/if}
					</div>
					<div class="subagent-meta">{entry.description || '(no description)'}</div>
					{#if entry.tags && entry.tags.length > 0}
						<div class="subagent-meta mono">tags: {entry.tags.join(', ')}</div>
					{/if}
					<div class="panel-row" style="margin-top: 6px">
						<button
							type="button"
							class="panel-btn marketplace-install"
							disabled={marketBusy || entry.installed}
							aria-label={`Install marketplace plugin ${entry.name}`}
							onclick={() => void installFromMarketplace(entry)}
						>
							{entry.installed ? 'Installed' : 'Install'}
						</button>
					</div>
				</div>
			{/each}
		</div>
	{/if}
</div>

<div class="panel-card">
	<div class="panel-label">Plugins ({plugins.length})</div>
	{#if plugins.length === 0}
		<p class="muted small" style="margin: 9px 0 0">ยังไม่มี plugin</p>
	{:else}
		<div class="subagent-list" aria-label="Plugins">
			{#each plugins as plugin (plugin.name)}
				<div class="subagent-item plugin-item">
					<div class="subagent-top">
						<span class="subagent-goal">{plugin.name}</span>
						<span class="badge {plugin.enabled ? 'badge-good' : ''}">
							v{plugin.version} · {plugin.enabled ? 'enabled' : 'disabled'}
						</span>
					</div>
					<div class="subagent-meta">{plugin.description || '(no description)'}</div>
					<div class="subagent-meta mono">
						commands: {Object.keys(plugin.commands).join(', ') || '-'}
					</div>
					<div class="panel-row" style="margin-top: 6px; flex-wrap: wrap">
						<button
							type="button"
							class="panel-btn plugin-toggle"
							disabled={busy}
							onclick={() => void togglePlugin(plugin)}
						>
							{plugin.enabled ? 'Disable' : 'Enable'}
						</button>
						<button
							type="button"
							class="panel-btn danger"
							disabled={busy}
							onclick={() => void removePlugin(plugin.name)}
						>
							Remove
						</button>
					</div>
				</div>
			{/each}
		</div>
	{/if}
</div>
