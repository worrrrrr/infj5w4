<script lang="ts">
	import { onMount } from 'svelte';
	import { errorText, executeCommand, quoteArg } from '#lib/api.ts';

	type GitEntry = {
		path: string;
		index: string;
		worktree: string;
		status: string;
		staged: boolean;
	};
	type GitStatus = {
		repo_root: string;
		branch: string;
		detached: boolean;
		upstream?: string | null;
		ahead: number;
		behind: number;
		clean: boolean;
		entries: GitEntry[];
	};
	type GitDiff = {
		path?: string | null;
		staged: boolean;
		diff: string;
		lines: number;
		truncated: boolean;
	};
	type GitCommitResult = { hash: string; short_hash: string; message: string; branch: string };
	type GitCommit = {
		hash: string;
		short_hash: string;
		author: string;
		email: string;
		date: string;
		timestamp_ms: number;
		refs: string[];
		subject: string;
	};
	type GitBranch = {
		name: string;
		current: boolean;
		upstream?: string | null;
		head: string;
		subject: string;
	};
	type GitBranches = { current: string; branches: GitBranch[] };
	type GitCheckoutResult = { branch: string; previous: string; status: GitStatus };

	let repoInput = $state('');
	let status = $state<GitStatus | null>(null);
	let diff = $state<GitDiff | null>(null);
	let commits = $state<GitCommit[]>([]);
	let branches = $state<GitBranch[]>([]);
	let selectedBranch = $state('');
	let selectedPath = $state('');
	let commitMessage = $state('');
	let loading = $state(false);
	let busy = $state(false);
	let error = $state<string | null>(null);
	let notice = $state<string | null>(null);
	let loadSeq = 0;

	function repoFlag(): string {
		const repo = repoInput.trim();
		return repo ? ` --repo=${quoteArg(repo)}` : '';
	}

	async function loadStatus(): Promise<void> {
		const seq = ++loadSeq;
		loading = true;
		error = null;
		try {
			const repo = repoFlag();
			const [response, logResponse, branchesResponse] = await Promise.all([
				executeCommand(`git status${repo}`),
				executeCommand(`git log --limit=15${repo}`),
				executeCommand(`git branches${repo}`)
			]);
			if (seq !== loadSeq) return;
			if (!response.ok || !response.data || typeof response.data !== 'object') {
				error = response.output || 'โหลด git status ไม่สำเร็จ';
				status = null;
				diff = null;
				commits = [];
				branches = [];
				return;
			}
			status = response.data as GitStatus;
			commits = logResponse.ok && Array.isArray(logResponse.data) ? (logResponse.data as GitCommit[]) : [];
			if (branchesResponse.ok && branchesResponse.data && typeof branchesResponse.data === 'object') {
				const data = branchesResponse.data as GitBranches;
				branches = Array.isArray(data.branches) ? data.branches : [];
				selectedBranch = status.detached ? '' : status.branch;
			} else {
				branches = [];
				selectedBranch = status.branch;
			}
			if (selectedPath) {
				const entry = status.entries.find((item) => item.path === selectedPath);
				if (!entry) {
					selectedPath = '';
					diff = null;
				}
			}
		} catch (err) {
			if (seq === loadSeq) error = errorText(err);
		} finally {
			if (seq === loadSeq) loading = false;
		}
	}

	async function openDiff(path: string, stagedOverride?: boolean): Promise<void> {
		const entry = status?.entries.find((item) => item.path === path);
		const staged = stagedOverride ?? Boolean(entry && entry.staged && entry.worktree.trim() === '');
		selectedPath = path;
		error = null;
		try {
			const response = await executeCommand(
				`git diff ${quoteArg(path)}${staged ? ' --staged' : ''}${repoFlag()}`
			);
			if (!response.ok || !response.data || typeof response.data !== 'object') {
				error = response.output || 'โหลด git diff ไม่สำเร็จ';
				diff = null;
				return;
			}
			diff = response.data as GitDiff;
		} catch (err) {
			error = errorText(err);
		}
	}

	async function setStaged(entry: GitEntry, stage: boolean): Promise<void> {
		if (busy) return;
		busy = true;
		error = null;
		notice = null;
		try {
			const response = await executeCommand(
				`git ${stage ? 'stage' : 'unstage'} ${quoteArg(entry.path)}${repoFlag()}`
			);
			if (!response.ok || !response.data || typeof response.data !== 'object') {
				error = response.output || (stage ? 'stage ไม่สำเร็จ' : 'unstage ไม่สำเร็จ');
				return;
			}
			status = response.data as GitStatus;
			notice = response.output;
			if (selectedPath === entry.path) {
				await openDiff(entry.path, stage);
			}
		} catch (err) {
			error = errorText(err);
		} finally {
			busy = false;
		}
	}

	async function commit(): Promise<void> {
		const message = commitMessage.trim();
		if (!message) {
			error = 'กรุณาใส่ commit message';
			return;
		}
		if (busy) return;
		busy = true;
		error = null;
		notice = null;
		try {
			const response = await executeCommand(`git commit ${quoteArg(message)}${repoFlag()}`);
			if (!response.ok || !response.data || typeof response.data !== 'object') {
				error = response.output || 'commit ไม่สำเร็จ';
				return;
			}
			const result = response.data as GitCommitResult;
			commitMessage = '';
			selectedPath = '';
			diff = null;
			notice = `committed ${result.short_hash} on ${result.branch}: ${result.message}`;
			await loadStatus();
		} catch (err) {
			error = errorText(err);
		} finally {
			busy = false;
		}
	}

	async function checkoutBranch(): Promise<void> {
		const target = selectedBranch.trim();
		if (!target || busy) return;
		busy = true;
		error = null;
		notice = null;
		try {
			const response = await executeCommand(`git checkout ${quoteArg(target)}${repoFlag()}`);
			if (!response.ok || !response.data || typeof response.data !== 'object') {
				error = response.output || 'checkout สาขาไม่สำเร็จ';
				return;
			}
			const result = response.data as GitCheckoutResult;
			status = result.status;
			selectedPath = '';
			diff = null;
			notice = `switched branch ${result.previous || '-'} -> ${result.branch}`;
			await loadStatus();
		} catch (err) {
			error = errorText(err);
		} finally {
			busy = false;
		}
	}

	onMount(() => {
		void loadStatus();
	});
</script>

<div class="panel-card">
	<div class="panel-label">Git repository</div>
	<div class="panel-row" style="margin-top: 6px">
		<input
			type="text"
			class="panel-input mono"
			bind:value={repoInput}
			placeholder="workspace repo (default)"
			aria-label="Git repo"
			onkeydown={(event) => {
				if (event.key === 'Enter') {
					event.preventDefault();
					void loadStatus();
				}
			}}
		/>
		<button
			type="button"
			class="panel-btn git-refresh"
			disabled={loading}
			aria-label="Refresh git status"
			onclick={() => void loadStatus()}
		>
			{loading ? '…' : 'Refresh'}
		</button>
	</div>
	{#if error}
		<p class="files-error small" role="alert">{error}</p>
	{/if}
	{#if notice}
		<p class="muted small git-notice" style="margin: 6px 0 0">{notice}</p>
	{/if}
</div>

{#if status}
	<div class="panel-card git-status">
		<div class="panel-row" style="flex-wrap: wrap; gap: 6px">
			<span class="badge git-branch">{status.detached ? `detached ${status.branch}` : status.branch}</span>
			<span class="badge {status.clean ? 'badge-good' : 'badge-warn'}">
				{status.clean ? 'clean' : `${status.entries.length} change(s)`}
			</span>
			{#if status.upstream}
				<span class="muted small mono">↑{status.ahead} ↓{status.behind} {status.upstream}</span>
			{/if}
		</div>
		<div class="subagent-meta mono" style="margin-top: 4px">{status.repo_root}</div>
		<div class="panel-row git-branch-row" style="margin-top: 6px">
			<select
				class="panel-input mono"
				aria-label="Git branch"
				bind:value={selectedBranch}
				disabled={busy || branches.length === 0}
			>
				{#if branches.length === 0}
					<option value={status.branch}>{status.branch}</option>
				{:else}
					{#each branches as branch (branch.name)}
						<option value={branch.name}>{branch.name}{branch.current ? ' (current)' : ''}</option>
					{/each}
				{/if}
			</select>
			<button
				type="button"
				class="panel-btn git-checkout-btn"
				disabled={busy || !selectedBranch || selectedBranch === status.branch}
				aria-label="Checkout branch"
				onclick={() => void checkoutBranch()}
			>
				{busy ? '…' : 'Switch'}
			</button>
		</div>
		{#if status.entries.length > 0}
			<div class="git-entries" aria-label="Git changes">
				{#each status.entries as entry (entry.path)}
					<div class="git-entry {entry.staged ? 'staged' : ''}">
						<button
							type="button"
							class="panel-btn git-open-diff"
							title={`Show diff for ${entry.path}`}
							onclick={() => void openDiff(entry.path)}
						>
							{entry.status}
						</button>
						<span class="mono git-entry-path">{entry.path}</span>
						<button
							type="button"
							class="panel-btn git-stage-btn"
							disabled={busy}
							aria-label={`${entry.staged ? 'Unstage' : 'Stage'} ${entry.path}`}
							onclick={() => void setStaged(entry, !entry.staged)}
						>
							{entry.staged ? 'Unstage' : 'Stage'}
						</button>
					</div>
				{/each}
			</div>
		{:else}
			<p class="muted small" style="margin: 8px 0 0">clean working tree</p>
		{/if}
		<div class="panel-row" style="margin-top: 8px">
			<input
				type="text"
				class="panel-input"
				bind:value={commitMessage}
				placeholder="commit message"
				aria-label="Commit message"
				onkeydown={(event) => {
					if (event.key === 'Enter') {
						event.preventDefault();
						void commit();
					}
				}}
			/>
			<button
				type="button"
				class="panel-btn git-commit-btn"
				disabled={busy || !commitMessage.trim() || status.clean}
				aria-label="Git commit"
				onclick={() => void commit()}
			>
				{busy ? '…' : 'Commit'}
			</button>
		</div>
		<p class="muted small" style="margin: 5px 0 0">stage ไฟล์ก่อนแล้วจึง commit (commit ฝั่งเซิร์ฟเวอร์ใช้ git ใน repo นั้น)</p>
	</div>
{/if}

{#if status}
	<div class="panel-card git-history-card">
		<div class="panel-label">Commit history ({commits.length})</div>
		{#if commits.length === 0}
			<p class="muted small" style="margin: 8px 0 0">ยังไม่มี commit</p>
		{:else}
			<div class="git-history" aria-label="Git history">
				{#each commits as commit (commit.hash)}
					<div class="git-commit-row">
						<span class="badge mono git-commit-hash">{commit.short_hash}</span>
						<div class="git-commit-body">
							<div class="git-commit-subject">{commit.subject || '(no subject)'}</div>
							<div class="muted small">
								{commit.author} · {commit.date.slice(0, 16).replace('T', ' ')}
							</div>
							{#if commit.refs && commit.refs.length > 0}
								<div class="git-commit-refs">
									{#each commit.refs as ref (ref)}
										<span class="badge">{ref}</span>
									{/each}
								</div>
							{/if}
						</div>
					</div>
				{/each}
			</div>
		{/if}
	</div>
{/if}

{#if diff}
	<div class="panel-card git-diff-card">
		<div class="panel-label">
			Diff · {diff.path ?? 'all'} {diff.staged ? '(staged)' : '(working tree)'}
		</div>
		<pre class="git-diff mono" aria-label="Git diff">{diff.diff || '(no diff)'}</pre>
	</div>
{/if}
