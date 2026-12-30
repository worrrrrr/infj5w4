<script lang="ts">
	import { onMount } from 'svelte';
	import { errorText, executeCommand, quoteArg, type WorStatus } from '#lib/api.ts';
	import type { ShortcutItem } from '#lib/types.ts';

	let {
		status,
		onrefresh
	}: { status: WorStatus | null; onrefresh?: () => Promise<void> | void } = $props();

	let customInstructions = $state('');
	let shortcuts = $state<ShortcutItem[]>([]);
	let saving = $state(false);
	let error = $state<string | null>(null);
	let notice = $state<string | null>(null);

	let aiBaseUrl = $state('');
	let aiModel = $state('');
	let aiKeyEnv = $state('');
	let aiEnabled = $state(false);
	let aiSaving = $state(false);
	let aiError = $state<string | null>(null);
	let aiNotice = $state<string | null>(null);

	type PromptTemplate = {
		name: string;
		title: string;
		description: string;
		body: string;
		tags: string[];
		created_at_ms: number;
		updated_at_ms: number;
	};
	let promptTemplates = $state<PromptTemplate[]>([]);
	let promptName = $state('');
	let promptTitle = $state('');
	let promptBody = $state('');
	let promptBusy = $state(false);
	let promptError = $state<string | null>(null);
	let promptNotice = $state<string | null>(null);

	let updateManifest = $state('');
	let updateBusy = $state(false);
	let updateError = $state<string | null>(null);
	let updateResult = $state<{
		current: string;
		latest: string;
		channel: string;
		update_available: boolean;
		up_to_date: boolean;
		notes?: string | null;
		manifest_url: string;
	} | null>(null);

	async function checkUpdates(): Promise<void> {
		if (updateBusy) return;
		updateBusy = true;
		updateError = null;
		try {
			const manifest = updateManifest.trim();
			const response = await executeCommand(
				manifest ? `update check --manifest=${quoteArg(manifest)}` : 'update check'
			);
			if (!response.ok || !response.data || typeof response.data !== 'object') {
				updateError = response.output || 'ตรวจสอบอัปเดตไม่สำเร็จ';
				updateResult = null;
				return;
			}
			updateResult = response.data as typeof updateResult;
		} catch (err) {
			updateError = errorText(err);
			updateResult = null;
		} finally {
			updateBusy = false;
		}
	}

	async function loadSettings(): Promise<void> {
		try {
			const response = await executeCommand('settings get');
			const data = response.data as { custom_instructions?: string; shortcuts?: ShortcutItem[] } | null;
			if (response.ok && data) {
				customInstructions = data.custom_instructions ?? '';
				shortcuts = data.shortcuts ?? [];
			}
		} catch (err) {
			error = errorText(err);
		}
		try {
			const config = await executeCommand('config show');
			const data = config.data as { ai?: Record<string, unknown> } | null;
			if (config.ok && data?.ai) {
				aiBaseUrl = String(data.ai.base_url ?? '');
				aiModel = String(data.ai.model ?? '');
				aiKeyEnv = String(data.ai.api_key_env ?? '');
				aiEnabled = Boolean(data.ai.enabled);
			}
		} catch {
			// Config snapshot is optional on this page.
		}
		try {
			const prompts = await executeCommand('prompt list');
			if (prompts.ok && Array.isArray(prompts.data)) {
				promptTemplates = prompts.data as PromptTemplate[];
			}
		} catch {
			// Prompt templates are supplementary on this page.
		}
	}

	async function savePromptTemplate(): Promise<void> {
		const name = promptName.trim();
		const body = promptBody.trim();
		if (!name || !body || promptBusy) {
			if (!name) promptError = 'กรุณาตั้งชื่อ prompt template';
			else if (!body) promptError = 'กรุณาใส่เนื้อหา prompt template';
			return;
		}
		promptBusy = true;
		promptError = null;
		promptNotice = null;
		try {
			let line = `prompt set ${quoteArg(name)} ${quoteArg(body)}`;
			if (promptTitle.trim()) line += ` --title=${quoteArg(promptTitle.trim())}`;
			const response = await executeCommand(line);
			if (!response.ok) {
				promptError = response.output || 'บันทึก prompt template ไม่สำเร็จ';
				return;
			}
			promptNotice = response.output;
			promptName = '';
			promptTitle = '';
			promptBody = '';
			await loadSettings();
		} catch (err) {
			promptError = errorText(err);
		} finally {
			promptBusy = false;
		}
	}

	function editPromptTemplate(template: PromptTemplate): void {
		promptError = null;
		promptNotice = null;
		promptName = template.name;
		promptTitle = template.title ?? '';
		promptBody = template.body;
	}

	async function removePromptTemplate(name: string): Promise<void> {
		if (promptBusy) return;
		promptBusy = true;
		promptError = null;
		promptNotice = null;
		try {
			const response = await executeCommand(`prompt remove ${quoteArg(name)}`);
			if (!response.ok) {
				promptError = response.output || 'ลบ prompt template ไม่สำเร็จ';
				return;
			}
			promptNotice = response.output;
			await loadSettings();
		} catch (err) {
			promptError = errorText(err);
		} finally {
			promptBusy = false;
		}
	}

	async function saveInstructions(): Promise<void> {
		if (saving) return;
		saving = true;
		error = null;
		notice = null;
		try {
			const line =
				customInstructions.trim() === ''
					? 'settings set custom_instructions --clear'
					: `settings set custom_instructions ${quoteArg(customInstructions)}`;
			const response = await executeCommand(line);
			const data = response.data as { length?: number } | null;
			if (!response.ok) {
				error = response.output || 'บันทึก custom instructions ไม่สำเร็จ';
				return;
			}
			notice = `บันทึกแล้ว (${data?.length ?? customInstructions.length} ตัวอักษร) — จะถูกส่งเป็น system prompt ในโหมด Chat`;
			await loadSettings();
			await onrefresh?.();
		} catch (err) {
			error = errorText(err);
		} finally {
			saving = false;
		}
	}

	async function saveAiConfig(): Promise<void> {
		if (aiSaving) return;
		aiSaving = true;
		aiError = null;
		aiNotice = null;
		try {
			const updates: Array<[string, string]> = [
				['ai.base_url', aiBaseUrl.trim()],
				['ai.model', aiModel.trim()],
				['ai.api_key_env', aiKeyEnv.trim()],
				['ai.enabled', aiEnabled ? 'true' : 'false']
			];
			for (const [key, value] of updates) {
				if ((key === 'ai.base_url' || key === 'ai.model' || key === 'ai.api_key_env') && !value) {
					continue;
				}
				const response = await executeCommand(`config set ${key} ${quoteArg(value)}`);
				if (!response.ok) {
					aiError = response.output || `ตั้งค่า ${key} ไม่สำเร็จ`;
					return;
				}
			}
			aiNotice = 'บันทึก AI settings แล้ว';
			await onrefresh?.();
		} catch (err) {
			aiError = errorText(err);
		} finally {
			aiSaving = false;
		}
	}

	onMount(() => {
		void loadSettings();
	});
</script>

<section>
	<div class="card">
		<h2>Settings</h2>
		<p class="muted small">
			ตั้งค่า custom instructions ที่ส่งเข้า AI chat, ดู/แก้ AI provider config และดู keyboard shortcuts
		</p>
		<table>
			<tbody>
				<tr>
					<th>Version</th>
					<td class="mono">{status?.version ?? '—'}</td>
				</tr>
				<tr>
					<th>Data directory</th>
					<td class="mono">{status?.data_dir ?? '—'}</td>
				</tr>
				<tr>
					<th>Config file</th>
					<td class="mono">{status?.config_path ?? '—'}</td>
				</tr>
				<tr>
					<th>AI chat</th>
					<td class="mono">
						{status?.ai?.chat_configured
							? `${status.ai.model ?? 'model'} (enabled=${status.ai.enabled})`
							: 'not configured'}
					</td>
				</tr>
			</tbody>
		</table>
	</div>

	<div class="card">
		<h2>Custom instructions</h2>
		<p class="muted small">
			ข้อความนี้จะถูกเพิ่มใน system prompt ของทุกครั้งที่คุยกับ AI ในโหมด Chat (สูงสุด 4,000 ตัวอักษร)
		</p>
		<textarea
			class="settings-textarea"
			rows="5"
			bind:value={customInstructions}
			aria-label="Custom instructions"
			placeholder="เช่น ตอบเป็นภาษาไทยเสมอ และอธิบายสั้น ๆ"
		></textarea>
		<div class="row" style="margin-top: 8px">
			<button
				type="button"
				class="primary"
				disabled={saving}
				aria-label="Save custom instructions"
				onclick={() => void saveInstructions()}
			>
				{saving ? 'Saving…' : 'บันทึก custom instructions'}
			</button>
			{#if error}<span class="files-error small" role="alert">{error}</span>{/if}
			{#if notice}<span class="muted small">{notice}</span>{/if}
		</div>
	</div>

	<div class="card">
		<h2>AI provider config</h2>
		<p class="muted small">
			แก้ผ่าน <code>config set</code> (ต้องใช้ admin token หรือ CLI) — API key ไม่ถูกเก็บในไฟล์ config
			จะเก็บแค่ชื่อ environment variable
		</p>
		<div class="settings-grid">
			<label class="settings-field">
				<span>Base URL (chat completions endpoint)</span>
				<input
					type="text"
					class="mono"
					bind:value={aiBaseUrl}
					aria-label="AI base URL"
					placeholder="https://api.groq.com/openai/v1/chat/completions"
				/>
			</label>
			<label class="settings-field">
				<span>Model</span>
				<input
					type="text"
					class="mono"
					bind:value={aiModel}
					aria-label="AI model"
					placeholder="openai/gpt-oss-120b"
				/>
			</label>
			<label class="settings-field">
				<span>API key env var</span>
				<input
					type="text"
					class="mono"
					bind:value={aiKeyEnv}
					aria-label="AI key env var"
					placeholder="GROQ_API_KEY"
				/>
			</label>
			<label class="settings-field settings-check">
				<input type="checkbox" bind:checked={aiEnabled} aria-label="AI enabled" />
				<span>AI enabled</span>
			</label>
		</div>
		<div class="row" style="margin-top: 8px">
			<button
				type="button"
				class="primary"
				disabled={aiSaving}
				aria-label="Save AI settings"
				onclick={() => void saveAiConfig()}
			>
				{aiSaving ? 'Saving…' : 'บันทึก AI settings'}
			</button>
			{#if aiError}<span class="files-error small" role="alert">{aiError}</span>{/if}
			{#if aiNotice}<span class="muted small">{aiNotice}</span>{/if}
		</div>
	</div>

	<div class="card prompt-templates-card">
		<h2>Prompt templates</h2>
		<p class="muted small">
			สร้าง template แล้วเรียกในช่องแชทด้วย <code>/name args</code> — รองรับ <code>{'{args}'}</code> หรือ
			<code>{'{{args}}'}</code> ในเนื้อหา (ถ้าไม่มี placeholder จะต่อ args ต่อท้าย)
		</p>
		{#if promptTemplates.length === 0}
			<p class="muted small">ยังไม่มี prompt template</p>
		{:else}
			<div class="prompt-template-list" aria-label="Prompt templates">
				{#each promptTemplates as item (item.name)}
					<div class="prompt-template-item">
						<div class="subagent-top">
							<span class="subagent-goal mono">/{item.name}</span>
							{#if item.title}<span class="badge">{item.title}</span>{/if}
							{#if item.tags.length > 0}<span class="muted small">{item.tags.join(', ')}</span>{/if}
						</div>
						<div class="subagent-meta">{item.body.slice(0, 140)}</div>
						<div class="panel-row" style="margin-top: 5px">
							<button
								type="button"
								class="panel-btn prompt-edit"
								aria-label={`Edit prompt ${item.name}`}
								onclick={() => editPromptTemplate(item)}
							>
								Edit
							</button>
							<button
								type="button"
								class="panel-btn danger prompt-delete"
								disabled={promptBusy}
								aria-label={`Delete prompt ${item.name}`}
								onclick={() => void removePromptTemplate(item.name)}
							>
								Delete
							</button>
						</div>
					</div>
				{/each}
			</div>
		{/if}
		<div class="settings-grid" style="margin-top: 10px">
			<label class="settings-field">
				<span>Name (lowercase, digits, _ or -)</span>
				<input
					type="text"
					class="mono"
					bind:value={promptName}
					aria-label="Prompt name"
					placeholder="summarize"
				/>
			</label>
			<label class="settings-field">
				<span>Title (optional)</span>
				<input
					type="text"
					bind:value={promptTitle}
					aria-label="Prompt title"
					placeholder="Summarize in 3 bullets"
				/>
			</label>
		</div>
		<label class="settings-field" style="margin-top: 6px">
			<span>Body</span>
			<textarea
				class="settings-textarea"
				rows="4"
				bind:value={promptBody}
				aria-label="Prompt body"
				placeholder={'Summarize the following in 3 bullets:\n{args}'}
			></textarea>
		</label>
		<div class="row" style="margin-top: 8px">
			<button
				type="button"
				class="primary"
				disabled={promptBusy}
				aria-label="Save prompt template"
				onclick={() => void savePromptTemplate()}
			>
				{promptBusy ? 'Saving…' : 'บันทึก prompt template'}
			</button>
			{#if promptError}<span class="files-error small" role="alert">{promptError}</span>{/if}
			{#if promptNotice}<span class="muted small prompt-notice">{promptNotice}</span>{/if}
		</div>
	</div>

	<div class="card">
		<h2>Updates</h2>
		<p class="muted small">
			ตรวจ release manifest (JSON ที่มี <code>version</code>, <code>channel</code>, <code>notes</code>, <code>url</code>,
			<code>sha256</code>) เทียบกับเวอร์ชันปัจจุบัน — เว้นว่างเพื่อใช้ env <code>WOR_UPDATE_MANIFEST_URL</code>
		</p>
		<div class="row" style="margin-top: 8px">
			<input
				type="text"
				class="mono settings-manifest"
				bind:value={updateManifest}
				aria-label="Update manifest URL"
				placeholder="https://releases.example.com/update.json"
			/>
			<button
				type="button"
				class="primary"
				disabled={updateBusy}
				aria-label="Check for updates"
				onclick={() => void checkUpdates()}
			>
				{updateBusy ? 'Checking…' : 'ตรวจสอบอัปเดต'}
			</button>
		</div>
		{#if updateError}
			<p class="files-error small" role="alert" style="margin-top: 6px">{updateError}</p>
		{/if}
		{#if updateResult}
			<div class="update-result" style="margin-top: 8px">
				<span class="badge {updateResult.update_available ? 'badge-warn' : 'badge-good'}">
					{updateResult.update_available ? 'update available' : 'up to date'}
				</span>
				<span class="mono" style="margin-left: 6px">
					current {updateResult.current} · latest {updateResult.latest} · {updateResult.channel}
				</span>
				{#if updateResult.notes}
					<span class="muted small" style="display: block; margin-top: 4px">{updateResult.notes}</span>
				{/if}
			</div>
		{/if}
	</div>

	<div class="card">
		<h2>Keyboard shortcuts</h2>
		<div class="shortcut-list" aria-label="Keyboard shortcuts">
			{#each shortcuts as item (item.keys)}
				<div class="shortcut-row">
					<code class="shortcut-keys">{item.keys}</code>
					<span>{item.action}</span>
				</div>
			{/each}
		</div>
	</div>
</section>
