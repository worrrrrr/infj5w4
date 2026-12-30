<script lang="ts">
	import { onMount } from 'svelte';
	import { errorText, executeCommand, quoteArg } from '#lib/api.ts';
	import type { McpServerInfo } from '#lib/types.ts';

	let { onrefresh }: { onrefresh?: () => Promise<void> | void } = $props();

	let servers = $state<McpServerInfo[]>([]);
	let nameInput = $state('');
	let urlInput = $state('');
	let keyEnvInput = $state('');
	let loading = $state(false);
	let busy = $state(false);
	let error = $state<string | null>(null);
	let notice = $state<string | null>(null);
	let testResults = $state<Record<string, string>>({});
	type OAuthFlow = { authorization_url: string; state: string; redirect_uri: string };
	let flows = $state<Record<string, OAuthFlow>>({});
	let codeInputs = $state<Record<string, string>>({});

	async function startLogin(name: string): Promise<void> {
		if (busy) return;
		busy = true;
		error = null;
		notice = null;
		try {
			const response = await executeCommand(`mcp login ${quoteArg(name)}`);
			if (!response.ok) {
				error = response.output || 'เริ่ม OAuth login ไม่สำเร็จ';
				return;
			}
			const data = response.data as Partial<OAuthFlow> | null;
			if (!data?.authorization_url || !data.state) {
				error = 'OAuth login response missing authorization_url/state';
				return;
			}
			flows = {
				...flows,
				[name]: {
					authorization_url: data.authorization_url,
					state: data.state,
					redirect_uri: data.redirect_uri ?? ''
				}
			};
			notice = `เปิด URL นี้ในเบราว์เซอร์แล้ววาง code หรือ redirect URL ด้านล่าง: ${data.authorization_url}`;
		} catch (err) {
			error = errorText(err);
		} finally {
			busy = false;
		}
	}

	async function completeLogin(name: string): Promise<void> {
		const input = (codeInputs[name] ?? '').trim();
		const flow = flows[name];
		if (!input || !flow || busy) {
			if (!input) error = 'กรุณาวาง authorization code หรือ redirect URL';
			return;
		}
		busy = true;
		error = null;
		notice = null;
		try {
			const response = await executeCommand(
				`mcp complete ${quoteArg(name)} ${quoteArg(input)} --state=${quoteArg(flow.state)}`
			);
			if (!response.ok) {
				error = response.output || 'OAuth login ไม่สำเร็จ';
				return;
			}
			notice = response.output;
			const nextFlows = { ...flows };
			delete nextFlows[name];
			flows = nextFlows;
			codeInputs = { ...codeInputs, [name]: '' };
			await loadServers();
			await onrefresh?.();
		} catch (err) {
			error = errorText(err);
		} finally {
			busy = false;
		}
	}

	async function logout(name: string): Promise<void> {
		if (busy) return;
		busy = true;
		error = null;
		notice = null;
		try {
			const response = await executeCommand(`mcp logout ${quoteArg(name)}`);
			if (!response.ok) {
				error = response.output || 'ออกจากระบบ OAuth ไม่สำเร็จ';
				return;
			}
			notice = response.output;
			await loadServers();
			await onrefresh?.();
		} catch (err) {
			error = errorText(err);
		} finally {
			busy = false;
		}
	}

	async function loadServers(): Promise<void> {
		if (loading) return;
		loading = true;
		try {
			const response = await executeCommand('mcp list');
			if (response.ok && Array.isArray(response.data)) {
				servers = response.data as McpServerInfo[];
			}
		} catch (err) {
			error = errorText(err);
		} finally {
			loading = false;
		}
	}

	async function addServer(): Promise<void> {
		const name = nameInput.trim();
		const url = urlInput.trim();
		if (!name || !url || busy) {
			if (!name) error = 'กรุณาตั้งชื่อ MCP server';
			else if (!url) error = 'กรุณาใส่ URL ของ MCP endpoint';
			return;
		}
		busy = true;
		error = null;
		notice = null;
		try {
			const line = `mcp add ${quoteArg(name)} ${quoteArg(url)}${keyEnvInput.trim() ? ` --api-key-env=${quoteArg(keyEnvInput.trim())}` : ''}`;
			const response = await executeCommand(line);
			if (!response.ok) {
				error = response.output || 'เพิ่ม MCP server ไม่สำเร็จ';
				return;
			}
			notice = response.output;
			nameInput = '';
			urlInput = '';
			keyEnvInput = '';
			await loadServers();
			await onrefresh?.();
		} catch (err) {
			error = errorText(err);
		} finally {
			busy = false;
		}
	}

	async function testServer(name: string): Promise<void> {
		if (busy) return;
		busy = true;
		error = null;
		try {
			const response = await executeCommand(`mcp test ${quoteArg(name)}`);
			testResults = {
				...testResults,
				[name]: response.ok ? response.output : response.output || 'test failed'
			};
		} catch (err) {
			testResults = { ...testResults, [name]: errorText(err) };
		} finally {
			busy = false;
		}
	}

	async function toggleServer(server: McpServerInfo): Promise<void> {
		if (busy) return;
		busy = true;
		error = null;
		notice = null;
		try {
			const response = await executeCommand(
				`mcp ${server.enabled ? 'disable' : 'enable'} ${quoteArg(server.name)}`
			);
			if (!response.ok) error = response.output || 'เปลี่ยนสถานะไม่สำเร็จ';
			await loadServers();
			await onrefresh?.();
		} catch (err) {
			error = errorText(err);
		} finally {
			busy = false;
		}
	}

	async function removeServer(name: string): Promise<void> {
		if (busy) return;
		busy = true;
		error = null;
		notice = null;
		try {
			const response = await executeCommand(`mcp remove ${quoteArg(name)}`);
			if (!response.ok) error = response.output || 'ลบ MCP server ไม่สำเร็จ';
			else notice = `removed MCP server ${name}`;
			const next = { ...testResults };
			delete next[name];
			testResults = next;
			await loadServers();
			await onrefresh?.();
		} catch (err) {
			error = errorText(err);
		} finally {
			busy = false;
		}
	}

	onMount(() => {
		void loadServers();
		const timer = window.setInterval(() => {
			if (document.visibilityState === 'visible' && !busy) void loadServers();
		}, 5000);
		return () => window.clearInterval(timer);
	});
</script>

<div class="panel-card">
	<div class="panel-label">New MCP server</div>
	<div class="panel-row">
		<input
			type="text"
			class="panel-input mono"
			bind:value={nameInput}
			placeholder="ชื่อ เช่น docs-mcp"
			aria-label="MCP name"
		/>
	</div>
	<div class="panel-row" style="margin-top: 6px">
		<input
			type="text"
			class="panel-input mono"
			bind:value={urlInput}
			placeholder="https://host/mcp"
			aria-label="MCP URL"
		/>
	</div>
	<div class="panel-row" style="margin-top: 6px">
		<input
			type="text"
			class="panel-input mono"
			bind:value={keyEnvInput}
			placeholder="API key env var (optional)"
			aria-label="MCP key env"
		/>
		<button
			type="button"
			class="panel-btn"
			disabled={busy || !nameInput.trim() || !urlInput.trim()}
			aria-label="Add MCP server"
			onclick={() => void addServer()}
		>
			{busy ? '…' : 'Add'}
		</button>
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
		<div class="panel-label" style="margin-bottom: 0">MCP servers ({servers.length})</div>
		<span style="flex: 1"></span>
		<button type="button" class="panel-btn" disabled={loading} onclick={() => void loadServers()}>
			Refresh
		</button>
	</div>
	{#if servers.length === 0}
		<p class="muted small" style="margin: 9px 0 0">ยังไม่มี MCP server / connector</p>
	{:else}
		<div class="subagent-list" aria-label="MCP servers">
			{#each servers as server (server.name)}
				<div class="subagent-item mcp-item">
					<div class="subagent-top">
						<span class="subagent-goal">{server.name}</span>
						<span class="badge {server.enabled ? 'badge-good' : ''}">
							{server.enabled ? 'enabled' : 'disabled'}
						</span>
					</div>
					<div class="subagent-meta mono">{server.url}</div>
					{#if server.api_key_env}
						<div class="subagent-meta mono">key env: {server.api_key_env}</div>
					{/if}
					{#if server.oauth}
						<div class="subagent-meta mcp-oauth-account">
							<span class="badge {server.oauth.expired ? '' : 'badge-good'}">
								{server.oauth.expired ? 'OAuth expired' : 'OAuth account'}
							</span>
							<span class="mono"> scope: {server.oauth.scope ?? '-'}</span>
						</div>
					{/if}
					<div class="panel-row" style="margin-top: 6px; flex-wrap: wrap">
						<button
							type="button"
							class="panel-btn mcp-test"
							disabled={busy || !server.enabled}
							aria-label={`Test ${server.name}`}
							onclick={() => void testServer(server.name)}
						>
							Test
						</button>
						<button
							type="button"
							class="panel-btn"
							disabled={busy}
							onclick={() => void toggleServer(server)}
						>
							{server.enabled ? 'Disable' : 'Enable'}
						</button>
						<button
							type="button"
							class="panel-btn mcp-login"
							disabled={busy || !server.enabled}
							aria-label={`Login ${server.name}`}
							onclick={() => void startLogin(server.name)}
						>
							Login
						</button>
						{#if server.oauth}
							<button
								type="button"
								class="panel-btn mcp-logout"
								disabled={busy}
								aria-label={`Logout ${server.name}`}
								onclick={() => void logout(server.name)}
							>
								Logout
							</button>
						{/if}
						<button
							type="button"
							class="panel-btn danger"
							disabled={busy}
							onclick={() => void removeServer(server.name)}
						>
							Remove
						</button>
					</div>
					{#if flows[server.name]}
						<div class="mcp-oauth-flow" aria-label={`OAuth flow ${server.name}`}>
							<div class="subagent-meta mono" style="word-break: break-all">
								{flows[server.name].authorization_url}
							</div>
							<div class="panel-row" style="margin-top: 6px">
								<input
									type="text"
									class="panel-input mono"
									placeholder="code หรือ redirect URL"
									aria-label={`OAuth code ${server.name}`}
									bind:value={codeInputs[server.name]}
								/>
								<button
									type="button"
									class="panel-btn mcp-complete"
									disabled={busy || !(codeInputs[server.name] ?? '').trim()}
									aria-label={`Complete OAuth ${server.name}`}
									onclick={() => void completeLogin(server.name)}
								>
									Complete
								</button>
							</div>
						</div>
					{/if}
					{#if testResults[server.name]}
						<pre class="subagent-summary mcp-result">{testResults[server.name]}</pre>
					{/if}
				</div>
			{/each}
		</div>
	{/if}
</div>
