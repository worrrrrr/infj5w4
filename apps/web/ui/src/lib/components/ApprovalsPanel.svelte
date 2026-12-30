<script lang="ts">
	import { onMount, untrack } from 'svelte';
	import { errorText, executeCommand, formatTime, quoteArg } from '#lib/api.ts';
	import type { ApprovalItem } from '#lib/types.ts';

	let {
		session = 'web',
		onrefresh
	}: { session?: string; onrefresh?: () => Promise<void> | void } = $props();

	let approvals = $state<ApprovalItem[]>([]);
	let mode = $state('auto');
	let loading = $state(false);
	let busy = $state(false);
	let error = $state<string | null>(null);
	let notice = $state<string | null>(null);
	let loadSeq = 0;

	let pending = $derived(approvals.filter((item) => item.status === 'pending'));
	let resolved = $derived(approvals.filter((item) => item.status !== 'pending'));

	async function loadAll(): Promise<void> {
		const seq = ++loadSeq;
		loading = true;
		try {
			const [listResponse, modeResponse] = await Promise.all([
				executeCommand(`approvals list --session=${quoteArg(session)}`),
				executeCommand(`approvals mode --session=${quoteArg(session)}`)
			]);
			if (seq !== loadSeq) return;
			if (listResponse.ok && Array.isArray(listResponse.data)) {
				approvals = listResponse.data as ApprovalItem[];
			}
			const modeData = modeResponse.data as { mode?: string } | null;
			if (modeResponse.ok && modeData?.mode) mode = modeData.mode;
		} catch (err) {
			if (seq === loadSeq) error = errorText(err);
		} finally {
			if (seq === loadSeq) loading = false;
		}
	}

	async function setMode(next: 'auto' | 'ask'): Promise<void> {
		if (busy || next === mode) return;
		busy = true;
		error = null;
		notice = null;
		try {
			const response = await executeCommand(`approvals mode ${next} --session=${quoteArg(session)}`);
			if (!response.ok) {
				error = response.output || 'เปลี่ยน approval mode ไม่สำเร็จ';
				return;
			}
			const data = response.data as { mode?: string } | null;
			mode = data?.mode ?? next;
			notice = next === 'ask' ? 'Ask mode: tools ที่เขียนข้อมูลจะรออนุมัติก่อนรัน' : 'Auto mode: tools รันได้ทันที';
			await loadAll();
			await onrefresh?.();
		} catch (err) {
			error = errorText(err);
		} finally {
			busy = false;
		}
	}

	async function decide(id: string, action: 'allow' | 'deny'): Promise<void> {
		if (busy) return;
		busy = true;
		error = null;
		notice = null;
		try {
			const response = await executeCommand(`approvals ${action} ${quoteArg(id)}`);
			if (!response.ok) {
				error = response.output || `${action} ไม่สำเร็จ`;
			} else {
				notice =
					action === 'allow'
						? `อนุญาต ${id} แล้ว: ${response.output.slice(0, 160)}`
						: `ปฏิเสธ ${id} แล้ว`;
			}
			await loadAll();
			await onrefresh?.();
		} catch (err) {
			error = errorText(err);
		} finally {
			busy = false;
		}
	}

	function formatInput(input: unknown): string {
		try {
			return typeof input === 'string' ? input : JSON.stringify(input, null, 2);
		} catch {
			return String(input);
		}
	}

	onMount(() => {
		void loadAll();
		const timer = window.setInterval(() => {
			if (document.visibilityState === 'visible' && !busy) void loadAll();
		}, 3000);
		return () => window.clearInterval(timer);
	});

	$effect(() => {
		const current = session;
		if (current) untrack(() => void loadAll());
	});
</script>

<div class="panel-card">
	<div class="panel-label">Tool approval mode</div>
	<div class="approval-modes" role="group" aria-label="Approval mode">
		<button
			type="button"
			class={{ 'panel-btn': true, active: mode === 'auto' }}
			aria-pressed={mode === 'auto'}
			disabled={busy}
			onclick={() => void setMode('auto')}
		>
			Auto
		</button>
		<button
			type="button"
			class={{ 'panel-btn': true, active: mode === 'ask' }}
			aria-pressed={mode === 'ask'}
			disabled={busy}
			onclick={() => void setMode('ask')}
		>
			Ask before tools
		</button>
	</div>
	<p class="muted small" style="margin: 7px 0 0">
		{mode === 'ask'
			? 'Ask: shell.exec และ files.write จะถูกพักเป็นคำขออนุมัติก่อนรัน'
			: 'Auto: tools รันได้ทันที (ตาม permission preset)'}
	</p>
	{#if error}
		<p class="files-error small" role="alert">{error}</p>
	{/if}
	{#if notice}
		<p class="muted small" style="margin: 6px 0 0">{notice}</p>
	{/if}
</div>

<div class="panel-card">
	<div class="panel-row">
		<div class="panel-label" style="margin-bottom: 0">Pending approvals ({pending.length})</div>
		<span style="flex: 1"></span>
		<button type="button" class="panel-btn" disabled={loading} onclick={() => void loadAll()}>
			Refresh
		</button>
	</div>
	{#if pending.length === 0}
		<p class="muted small" style="margin: 9px 0 0">ไม่มีคำขออนุมัติค้างอยู่</p>
	{:else}
		<div class="approval-list" aria-label="Pending approvals">
			{#each pending as item (item.id)}
				<div class="approval-item pending">
					<div class="approval-top">
						<span class="approval-cap mono">{item.capability}</span>
						<span class="badge badge-warn">pending</span>
					</div>
					<div class="approval-meta">
						{item.id} · {item.requested_by ?? 'unknown'} · {formatTime(item.created_at_ms)}
					</div>
					<pre class="approval-input">{formatInput(item.input)}</pre>
					<div class="panel-row" style="margin-top: 6px">
						<button
							type="button"
							class="approval-allow"
							disabled={busy}
							onclick={() => void decide(item.id, 'allow')}
						>
							Allow &amp; run
						</button>
						<button
							type="button"
							class="approval-deny"
							disabled={busy}
							onclick={() => void decide(item.id, 'deny')}
						>
							Deny
						</button>
					</div>
				</div>
			{/each}
		</div>
	{/if}
</div>

{#if resolved.length > 0}
	<div class="panel-card">
		<div class="panel-label">Recent decisions ({resolved.length})</div>
		<div class="approval-list" aria-label="Recent approvals">
			{#each resolved.slice(0, 8) as item (item.id)}
				<div class="approval-item">
					<div class="approval-top">
						<span class="approval-cap mono">{item.capability}</span>
						{#if item.status === 'allowed'}
							<span class="badge {item.result_ok === false ? 'badge-bad' : 'badge-good'}">
								{item.result_ok === false ? 'allowed · failed' : 'allowed'}
							</span>
						{:else}
							<span class="badge badge-bad">denied</span>
						{/if}
					</div>
					<div class="approval-meta">{item.id} · {formatTime(item.resolved_at_ms ?? item.created_at_ms)}</div>
					{#if item.result_output}
						<pre class="approval-output">{item.result_output}</pre>
					{/if}
				</div>
			{/each}
		</div>
	</div>
{/if}
