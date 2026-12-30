<script lang="ts">
	import { onMount } from 'svelte';
	import { errorText, executeCommand, quoteArg } from '#lib/api.ts';
	import { formatBytes, parentPath } from '#lib/format.ts';
	import type { FileEntry, FileReadResult, FilesTask } from '#lib/types.ts';

	let { session = 'default' }: { session?: string } = $props();

	let fileRootInput = $state('');
	let fileRoot = $state('');
	let filesPath = $state('');
	let fileEntries = $state<FileEntry[]>([]);
	let filesLoading = $state(false);
	let filesError = $state<string | null>(null);
	let filesTruncated = $state(false);
	let openFile = $state<FileReadResult | null>(null);
	let fileEditContent = $state('');
	let fileDirty = $state(false);
	let fileSaving = $state(false);
	let fileSavedAt = $state<number | null>(null);

	function filesPayload(extra: Record<string, unknown> = {}): string {
		const payload: Record<string, unknown> = { ...extra };
		if (fileRoot.trim()) payload.root = fileRoot.trim();
		return quoteArg(JSON.stringify(payload));
	}

	async function loadFiles(path = filesPath): Promise<void> {
		if (filesLoading) return;
		filesLoading = true;
		filesError = null;
		try {
			const response = await executeCommand(
				`run files.list ${filesPayload({ path })} --session=${quoteArg(session)}`
			);
			const task = response.data as FilesTask | null;
			if (!response.ok || task?.error || !task?.output) {
				filesError = task?.error?.message ?? (response.output || 'cannot list files');
				return;
			}
			filesPath = task.output.path ?? path;
			if (task.output.root) {
				fileRoot = task.output.root;
				fileRootInput = task.output.root;
			}
			fileEntries = task.output.entries ?? [];
			filesTruncated = Boolean(task.output.truncated);
		} catch (err) {
			filesError = errorText(err);
		} finally {
			filesLoading = false;
		}
	}

	function applyFileRoot(): void {
		fileRoot = fileRootInput.trim();
		filesPath = '';
		openFile = null;
		fileDirty = false;
		void loadFiles('');
	}

	async function openFileEntry(entry: FileEntry): Promise<void> {
		if (entry.kind === 'dir') {
			openFile = null;
			fileDirty = false;
			await loadFiles(entry.path);
			return;
		}
		filesError = null;
		try {
			const response = await executeCommand(
				`run files.read ${filesPayload({ path: entry.path })} --session=${quoteArg(session)}`
			);
			const task = response.data as FilesTask | null;
			if (!response.ok || task?.error || !task?.output) {
				filesError = task?.error?.message ?? (response.output || 'cannot read file');
				return;
			}
			const result: FileReadResult = {
				path: task.output.path ?? entry.path,
				size: task.output.size ?? 0,
				content: task.output.content ?? '',
				binary: Boolean(task.output.binary),
				truncated: Boolean(task.output.truncated)
			};
			openFile = result;
			fileEditContent = result.content;
			fileDirty = false;
			fileSavedAt = null;
		} catch (err) {
			filesError = errorText(err);
		}
	}

	async function saveOpenFile(): Promise<void> {
		if (!openFile || fileSaving) return;
		fileSaving = true;
		filesError = null;
		try {
			const response = await executeCommand(
				`run files.write ${filesPayload({ path: openFile.path, content: fileEditContent })} --session=${quoteArg(session)}`
			);
			const task = response.data as FilesTask | null;
			if (!response.ok || task?.error || !task?.output) {
				filesError = task?.error?.message ?? (response.output || 'save failed');
				return;
			}
			openFile = {
				...openFile,
				size: task.output.size ?? fileEditContent.length,
				content: fileEditContent,
				truncated: false
			};
			fileDirty = false;
			fileSavedAt = Date.now();
			await loadFiles(filesPath);
		} catch (err) {
			filesError = errorText(err);
		} finally {
			fileSaving = false;
		}
	}

	onMount(() => {
		void loadFiles('');
	});
</script>

<div class="panel-card">
	<div class="panel-label">Workspace folder</div>
	<div class="panel-row">
		<input
			type="text"
			class="panel-input mono"
			bind:value={fileRootInput}
			placeholder="server working directory"
			aria-label="Workspace folder"
			onkeydown={(event) => {
				if (event.key === 'Enter') {
					event.preventDefault();
					applyFileRoot();
				}
			}}
		/>
		<button type="button" class="panel-btn" onclick={applyFileRoot}>Open</button>
	</div>
	<div class="panel-row" style="margin-top: 7px">
		<button
			type="button"
			class="panel-btn"
			disabled={filesLoading}
			onclick={() => void loadFiles(filesPath)}
		>
			Refresh
		</button>
		{#if filesPath}
			<button
				type="button"
				class="panel-btn"
				disabled={filesLoading}
				onclick={() => void loadFiles(parentPath(filesPath))}
			>
				Up
			</button>
		{/if}
		<span class="files-path mono" title={filesPath || '/'}>{filesPath ? `/${filesPath}` : '/'}</span>
	</div>
	{#if filesError}
		<p class="files-error small">{filesError}</p>
	{/if}
	{#if filesLoading}
		<p class="muted small" style="margin: 8px 0 0">Loading…</p>
	{:else if fileEntries.length === 0}
		<p class="muted small" style="margin: 8px 0 0">โฟลเดอร์ว่าง</p>
	{:else}
		<div class="file-list" aria-label="Workspace files">
			{#each fileEntries as entry (entry.path)}
				<button
					type="button"
					class={{ 'file-item': true, active: openFile?.path === entry.path }}
					onclick={() => void openFileEntry(entry)}
				>
					<span class="file-kind">{entry.kind === 'dir' ? '▸' : '·'}</span>
					<span class="file-name">{entry.name}</span>
					<span class="file-size">{entry.kind === 'dir' ? '' : formatBytes(entry.size)}</span>
				</button>
			{/each}
		</div>
	{/if}
	{#if filesTruncated}
		<p class="muted small" style="margin: 6px 0 0">แสดงบางส่วน — เปิดโฟลเดอร์ย่อยเพื่อดูต่อ</p>
	{/if}
</div>
{#if openFile}
	<div class="panel-card">
		<div class="panel-label">File · {openFile.path}</div>
		<div class="file-meta">
			<span>{formatBytes(openFile.size)}</span>
			{#if fileDirty}<span class="badge badge-warn">แก้ไขแล้ว</span>{/if}
			{#if fileSavedAt}<span class="badge badge-good">บันทึกแล้ว</span>{/if}
		</div>
		{#if openFile.binary}
			<p class="muted small" style="margin: 6px 0 0">ไฟล์ไบนารี ไม่สามารถแสดงเป็นข้อความได้</p>
		{:else}
			{#if openFile.truncated}
				<p class="files-error small">ไฟล์ใหญ่เกินกำหนด แสดงเฉพาะตอนต้น — การบันทึกจะเขียนทับทั้งไฟล์</p>
			{/if}
			<textarea
				class="file-editor mono"
				rows="14"
				aria-label="File content"
				bind:value={fileEditContent}
				oninput={() => {
					fileDirty = true;
					fileSavedAt = null;
				}}
				spellcheck="false"
			></textarea>
			<div class="panel-row" style="margin-top: 7px">
				<button
					type="button"
					class="panel-btn"
					disabled={!fileDirty || fileSaving}
					onclick={() => void saveOpenFile()}
				>
					{fileSaving ? 'Saving…' : 'Save'}
				</button>
				<button
					type="button"
					class="panel-btn"
					disabled={!fileDirty || fileSaving}
					onclick={() => {
						if (openFile) {
							fileEditContent = openFile.content;
							fileDirty = false;
						}
					}}
				>
					Reset
				</button>
			</div>
		{/if}
	</div>
{/if}
