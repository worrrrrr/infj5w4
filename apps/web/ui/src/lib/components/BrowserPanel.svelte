<script lang="ts">
	import { errorText, executeCommand, quoteArg } from '#lib/api.ts';
	import { formatBytes } from '#lib/format.ts';

	let { session = 'web' }: { session?: string } = $props();

	const AUTOMATION_PLACEHOLDER =
		'[{"type":"fill","selector":"#name","value":"WOR"},{"type":"click","selector":"#go"},{"type":"eval","expression":"document.title"}]';

	type BrowseResult = {
		url: string;
		final_url: string;
		status: number;
		content_type: string;
		title: string;
		content: string;
		text: string;
		binary: boolean;
		truncated: boolean;
		bytes: number;
	};

	type AutomationStep = {
		type: string;
		index: number;
		ok: boolean;
		value?: unknown;
		selector?: string;
	};
	type AutomationResult = {
		url: string;
		final_url: string;
		title: string;
		action_count: number;
		actions: AutomationStep[];
		text: string;
	};

	let urlInput = $state('');
	let result = $state<BrowseResult | null>(null);
	let loading = $state(false);
	let error = $state<string | null>(null);
	let view = $state<'text' | 'html'>('text');

	let jsInput = $state("document.title");
	let stepsInput = $state('');
	let automation = $state<AutomationResult | null>(null);
	let automationBusy = $state(false);
	let automationError = $state<string | null>(null);

	function validUrl(): string | null {
		const target = urlInput.trim();
		if (!target) {
			automationError = 'กรุณาใส่ URL (http:// หรือ https://)';
			return null;
		}
		if (!/^https?:\/\//i.test(target)) {
			automationError = 'รองรับเฉพาะ http:// และ https:// เท่านั้น';
			return null;
		}
		return target;
	}

	async function runAutomation(actions: unknown[]): Promise<void> {
		const target = validUrl();
		if (!target || automationBusy) return;
		automationBusy = true;
		automationError = null;
		try {
			const payload = quoteArg(JSON.stringify({ url: target, actions }));
			const response = await executeCommand(
				`run browser.automate ${payload} --session=${quoteArg(session)}`
			);
			const task = response.data as
				| { output?: AutomationResult; error?: { message?: string } }
				| null;
			if (!response.ok || task?.error || !task?.output) {
				automationError = task?.error?.message ?? (response.output || 'รัน browser automation ไม่สำเร็จ');
				automation = null;
				return;
			}
			automation = task.output;
		} catch (err) {
			automationError = errorText(err);
			automation = null;
		} finally {
			automationBusy = false;
		}
	}

	async function runJs(): Promise<void> {
		const expression = jsInput.trim();
		if (!expression) {
			automationError = 'กรุณาใส่ JavaScript expression';
			return;
		}
		await runAutomation([{ type: 'eval', expression }]);
	}

	async function runSteps(): Promise<void> {
		let parsed: unknown;
		try {
			parsed = JSON.parse(stepsInput.trim());
		} catch (err) {
			automationError = `steps JSON ไม่ถูกต้อง: ${errorText(err)}`;
			return;
		}
		if (!Array.isArray(parsed) || parsed.length === 0) {
			automationError = 'steps ต้องเป็น JSON array ของ action อย่างน้อย 1 รายการ';
			return;
		}
		await runAutomation(parsed);
	}

	function stepValue(step: AutomationStep): string {
		if (step.value === undefined) return step.selector ? `selector ${step.selector}` : '';
		return typeof step.value === 'string' ? step.value : JSON.stringify(step.value);
	}

	let isHtml = $derived.by(() => {
		if (!result) return false;
		const type = result.content_type.toLowerCase();
		return type.includes('html') || /^\s*(<!doctype html|<html)/i.test(result.content);
	});

	async function go(url = urlInput): Promise<void> {
		const target = url.trim();
		if (!target) {
			error = 'กรุณาใส่ URL (http:// หรือ https://)';
			return;
		}
		if (!/^https?:\/\//i.test(target)) {
			error = 'รองรับเฉพาะ http:// และ https:// เท่านั้น';
			return;
		}
		urlInput = target;
		loading = true;
		error = null;
		try {
			const payload = quoteArg(JSON.stringify({ url: target, max_bytes: 262144 }));
			const response = await executeCommand(`run browser.fetch ${payload} --session=${quoteArg(session)}`);
			const task = response.data as { output?: BrowseResult; error?: { message?: string } } | null;
			if (!response.ok || task?.error || !task?.output) {
				error = task?.error?.message ?? (response.output || 'โหลดหน้าเว็บไม่สำเร็จ');
				return;
			}
			result = task.output;
			view = task.output.content_type.toLowerCase().includes('html') ? 'html' : 'text';
		} catch (err) {
			error = errorText(err);
		} finally {
			loading = false;
		}
	}
</script>

<div class="panel-card">
	<div class="panel-label">Browser (browser.fetch)</div>
	<div class="panel-row">
		<input
			type="text"
			class="panel-input mono"
			bind:value={urlInput}
			placeholder="https://example.com"
			aria-label="Browser URL"
			onkeydown={(event) => {
				if (event.key === 'Enter') {
					event.preventDefault();
					void go();
				}
			}}
		/>
		<button type="button" class="panel-btn" disabled={loading} onclick={() => void go()}>
			{loading ? '…' : 'Go'}
		</button>
	</div>
	<p class="muted small" style="margin: 6px 0 0">
		ดึงหน้าเว็บผ่าน backend (ไม่รัน JavaScript, จำกัดขนาด 256 KB, timeout 15 วิ)
	</p>
	{#if error}
		<p class="files-error small" role="alert">{error}</p>
	{/if}
</div>

<div class="panel-card">
	<div class="panel-label">Automation (browser.automate · headless Edge/Chrome)</div>
	<div class="panel-row">
		<input
			type="text"
			class="panel-input mono"
			bind:value={jsInput}
			placeholder="document.title"
			aria-label="Automation JS"
			onkeydown={(event) => {
				if (event.key === 'Enter') {
					event.preventDefault();
					void runJs();
				}
			}}
		/>
		<button
			type="button"
			class="panel-btn automation-run-js"
			disabled={automationBusy}
			aria-label="Run JS"
			onclick={() => void runJs()}
		>
			{automationBusy ? '…' : 'Run JS'}
		</button>
	</div>
	<textarea
		class="panel-input mono automation-steps"
		rows="3"
		bind:value={stepsInput}
		placeholder={AUTOMATION_PLACEHOLDER}
		aria-label="Automation steps"
	></textarea>
	<div class="panel-row" style="margin-top: 6px">
		<span class="muted small" style="flex: 1">
			actions: eval · click · fill · wait · wait_for · text · html · title · url
		</span>
		<button
			type="button"
			class="panel-btn automation-run-steps"
			disabled={automationBusy || !stepsInput.trim()}
			aria-label="Run automation"
			onclick={() => void runSteps()}
		>
			Run automation
		</button>
	</div>
	{#if automationError}
		<p class="files-error small" role="alert">{automationError}</p>
	{/if}
</div>

{#if automation}
	<div class="panel-card automation-result">
		<div class="browser-title">{automation.title || automation.final_url}</div>
		<div class="browser-meta">
			<span class="badge badge-good">{automation.action_count} action(s)</span>
			<a class="browser-url mono" href={automation.final_url} target="_blank" rel="noreferrer noopener">
				{automation.final_url}
			</a>
		</div>
		<ol class="automation-steps-list">
			{#each automation.actions as step (step.index)}
				<li class="automation-step">
					<span class="badge">{step.type}</span>
					<span class="mono automation-value">{stepValue(step)}</span>
				</li>
			{/each}
		</ol>
	</div>
{/if}

{#if result}
	<div class="panel-card browser-result">
		<div class="browser-title">{result.title || result.final_url}</div>
		<div class="browser-meta">
			<span class="badge {result.status >= 200 && result.status < 400 ? 'badge-good' : 'badge-warn'}">
				HTTP {result.status}
			</span>
			<span class="badge">{result.content_type || 'unknown type'}</span>
			<span class="muted small">{formatBytes(result.bytes)}</span>
			{#if result.truncated}<span class="badge badge-warn">truncated</span>{/if}
		</div>
		<a class="browser-url mono" href={result.final_url} target="_blank" rel="noreferrer noopener">
			{result.final_url}
		</a>
		{#if isHtml}
			<div class="browser-view-toggle">
				<button
					type="button"
					class={{ 'panel-btn': true, active: view === 'text' }}
					aria-pressed={view === 'text'}
					onclick={() => (view = 'text')}
				>
					Text
				</button>
				<button
					type="button"
					class={{ 'panel-btn': true, active: view === 'html' }}
					aria-pressed={view === 'html'}
					onclick={() => (view = 'html')}
				>
					HTML preview
				</button>
			</div>
		{/if}
		{#if result.binary}
			<p class="muted small" style="margin: 8px 0 0">เนื้อหาเป็นไบนารี ไม่สามารถแสดงเป็นข้อความได้</p>
		{:else if isHtml && view === 'html'}
			<iframe class="doc-iframe" title="Browser HTML preview" sandbox="" srcdoc={result.content}></iframe>
		{:else}
			<pre class="browser-text mono" aria-label="Fetched page text">{result.text || '(no text content)'}</pre>
		{/if}
	</div>
{/if}
