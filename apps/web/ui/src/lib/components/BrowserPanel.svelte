<script lang="ts">
	import { errorText, executeCommand, quoteArg } from '#lib/api.ts';
	import { formatBytes } from '#lib/format.ts';

	let { session = 'web' }: { session?: string } = $props();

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

	let urlInput = $state('');
	let result = $state<BrowseResult | null>(null);
	let loading = $state(false);
	let error = $state<string | null>(null);
	let view = $state<'text' | 'html'>('text');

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
