<script lang="ts">
	import { onMount } from 'svelte';
	import { errorText, executeCommand, quoteArg } from '#lib/api.ts';
	import { formatBytes } from '#lib/format.ts';
	import { renderMarkdown } from '#lib/markdown.ts';
	import type { FilesTask } from '#lib/types.ts';

	let { session = 'web' }: { session?: string } = $props();

	type Doc = { path: string; size: number; content: string; binary: boolean; truncated: boolean };
	let pathInput = $state('README.md');
	let doc = $state<Doc | null>(null);
	let loading = $state(false);
	let error = $state<string | null>(null);
	let view = $state<'preview' | 'source'>('preview');

	let kind = $derived.by(() => {
		if (!doc) return 'text';
		const path = doc.path.toLowerCase();
		if (path.endsWith('.md') || path.endsWith('.markdown')) return 'markdown';
		if (path.endsWith('.json')) return 'json';
		if (path.endsWith('.html') || path.endsWith('.htm')) return 'html';
		return 'text';
	});
	let lineCount = $derived(doc ? doc.content.split('\n').length : 0);
	let markdownHtml = $derived(doc && kind === 'markdown' ? renderMarkdown(doc.content) : '');
	let jsonPretty = $derived.by(() => {
		if (!doc) return '';
		if (kind !== 'json') return doc.content;
		try {
			return JSON.stringify(JSON.parse(doc.content), null, 2);
		} catch {
			return doc.content;
		}
	});

	async function openDoc(path = pathInput): Promise<void> {
		const target = path.trim();
		if (!target) {
			error = 'กรุณาใส่ path ของไฟล์ใน workspace';
			return;
		}
		pathInput = target;
		loading = true;
		error = null;
		try {
			const payload = quoteArg(JSON.stringify({ path: target, max_bytes: 262144 }));
			const response = await executeCommand(`run files.read ${payload} --session=${quoteArg(session)}`);
			const task = response.data as FilesTask | null;
			if (!response.ok || task?.error || !task?.output) {
				error = task?.error?.message ?? (response.output || 'เปิดเอกสารไม่สำเร็จ');
				return;
			}
			doc = {
				path: task.output.path ?? target,
				size: task.output.size ?? 0,
				content: task.output.content ?? '',
				binary: Boolean(task.output.binary),
				truncated: Boolean(task.output.truncated)
			};
			view = 'preview';
		} catch (err) {
			error = errorText(err);
		} finally {
			loading = false;
		}
	}

	onMount(() => {
		void openDoc('README.md');
	});
</script>

<div class="panel-card">
	<div class="panel-label">Document preview</div>
	<div class="panel-row">
		<input
			type="text"
			class="panel-input mono"
			bind:value={pathInput}
			placeholder="README.md / docs/FEATURES.md / data.json"
			aria-label="Document path"
			onkeydown={(event) => {
				if (event.key === 'Enter') {
					event.preventDefault();
					void openDoc();
				}
			}}
		/>
		<button type="button" class="panel-btn" disabled={loading} onclick={() => void openDoc()}>
			{loading ? '…' : 'Open'}
		</button>
	</div>
	<div class="panel-row" style="margin-top: 6px; flex-wrap: wrap">
		<button type="button" class="panel-btn" onclick={() => void openDoc('README.md')}>README.md</button>
		<button type="button" class="panel-btn" onclick={() => void openDoc('docs/FEATURES.md')}>FEATURES.md</button>
		<button type="button" class="panel-btn" onclick={() => void openDoc('Cargo.toml')}>Cargo.toml</button>
	</div>
	{#if error}
		<p class="files-error small" role="alert">{error}</p>
	{/if}
</div>

{#if doc}
	<div class="panel-card">
		<div class="doc-head">
			<span class="doc-path mono" title={doc.path}>{doc.path}</span>
			<span class="badge">{kind}</span>
		</div>
		<div class="doc-meta">
			<span>{formatBytes(doc.size)}</span>
			<span>{lineCount} lines</span>
			{#if doc.truncated}<span class="badge badge-warn">truncated</span>{/if}
			<span style="flex: 1"></span>
			<button
				type="button"
				class={{ 'panel-btn': true, active: view === 'preview' }}
				aria-pressed={view === 'preview'}
				onclick={() => (view = 'preview')}
			>
				Preview
			</button>
			<button
				type="button"
				class={{ 'panel-btn': true, active: view === 'source' }}
				aria-pressed={view === 'source'}
				onclick={() => (view = 'source')}
			>
				Source
			</button>
		</div>
		{#if doc.binary}
			<p class="muted small" style="margin: 8px 0 0">ไฟล์ไบนารี ไม่สามารถ preview เป็นข้อความได้</p>
		{:else if view === 'source'}
			<pre class="doc-source mono" aria-label="Document source">{doc.content}</pre>
		{:else if kind === 'markdown'}
			<div class="doc-rendered md" aria-label="Markdown preview">{@html markdownHtml}</div>
		{:else if kind === 'html'}
			<iframe class="doc-iframe" title="HTML preview" sandbox="" srcdoc={doc.content}></iframe>
		{:else if kind === 'json'}
			<pre class="doc-source mono" aria-label="JSON preview">{jsonPretty}</pre>
		{:else}
			<pre class="doc-source mono" aria-label="Text preview">{doc.content}</pre>
		{/if}
	</div>
{/if}
