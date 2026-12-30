<script lang="ts">
	import { onMount } from 'svelte';
	import { errorText, executeCommand, formatTime, quoteArg } from '#lib/api.ts';
	import type { ScheduleItem } from '#lib/types.ts';

	let { onrefresh }: { onrefresh?: () => Promise<void> | void } = $props();

	let schedules = $state<ScheduleItem[]>([]);
	let loading = $state(false);
	let busy = $state(false);
	let error = $state<string | null>(null);
	let notice = $state<string | null>(null);
	let nameInput = $state('');
	let commandInput = $state('run math.evaluate expression=6*7');
	let mode = $state<'every' | 'once'>('every');
	let secondsInput = $state('60');

	async function loadSchedules(): Promise<void> {
		if (loading) return;
		loading = true;
		try {
			const response = await executeCommand('schedule list');
			if (response.ok && Array.isArray(response.data)) {
				schedules = response.data as ScheduleItem[];
			} else if (response.ok) {
				schedules = [];
			} else {
				error = response.output || 'โหลด schedule ไม่สำเร็จ';
			}
		} catch (err) {
			error = errorText(err);
		} finally {
			loading = false;
		}
	}

	async function addSchedule(): Promise<void> {
		const name = nameInput.trim();
		const command = commandInput.trim();
		const seconds = Number(secondsInput);
		if (!name) {
			error = 'กรุณาตั้งชื่อ automation';
			return;
		}
		if (!command) {
			error = 'กรุณาใส่คำสั่ง WOR ที่จะรัน';
			return;
		}
		if (!Number.isFinite(seconds) || seconds <= 0) {
			error = 'ระยะเวลาต้องเป็นตัวเลขมากกว่า 0 วินาที';
			return;
		}
		busy = true;
		error = null;
		notice = null;
		try {
			const payload: Record<string, unknown> = { command };
			if (mode === 'every') payload.every_secs = Math.floor(seconds);
			else payload.in_secs = Math.floor(seconds);
			const response = await executeCommand(
				`schedule add ${quoteArg(name)} ${quoteArg(JSON.stringify(payload))}`
			);
			if (!response.ok) {
				error = response.output || 'เพิ่ม schedule ไม่สำเร็จ';
				return;
			}
			notice = `เพิ่ม automation '${name}' แล้ว`;
			nameInput = '';
			await loadSchedules();
			await onrefresh?.();
		} catch (err) {
			error = errorText(err);
		} finally {
			busy = false;
		}
	}

	async function runNow(name: string): Promise<void> {
		if (busy) return;
		busy = true;
		error = null;
		notice = null;
		try {
			const response = await executeCommand(`schedule run ${quoteArg(name)}`);
			if (!response.ok) {
				error = response.output || 'รัน schedule ไม่สำเร็จ';
				return;
			}
			notice = `รัน '${name}' แล้ว: ${response.output.slice(0, 120)}`;
			await loadSchedules();
			await onrefresh?.();
		} catch (err) {
			error = errorText(err);
		} finally {
			busy = false;
		}
	}

	async function removeSchedule(name: string): Promise<void> {
		if (busy) return;
		busy = true;
		error = null;
		notice = null;
		try {
			const response = await executeCommand(`schedule remove ${quoteArg(name)}`);
			if (!response.ok) {
				error = response.output || 'ลบ schedule ไม่สำเร็จ';
				return;
			}
			notice = `ลบ automation '${name}' แล้ว`;
			await loadSchedules();
			await onrefresh?.();
		} catch (err) {
			error = errorText(err);
		} finally {
			busy = false;
		}
	}

	onMount(() => {
		void loadSchedules();
		const timer = window.setInterval(() => {
			if (document.visibilityState === 'visible' && !busy) void loadSchedules();
		}, 4000);
		return () => window.clearInterval(timer);
	});
</script>

<div class="panel-card">
	<div class="panel-label">New automation</div>
	<div class="panel-row">
		<input
			type="text"
			class="panel-input mono"
			bind:value={nameInput}
			placeholder="ชื่อ เช่น hourly-check"
			aria-label="Automation name"
		/>
	</div>
	<div class="panel-row" style="margin-top: 6px">
		<input
			type="text"
			class="panel-input mono"
			bind:value={commandInput}
			placeholder="คำสั่ง WOR"
			aria-label="Automation command"
		/>
	</div>
	<div class="panel-row" style="margin-top: 6px">
		<select class="panel-input" bind:value={mode} aria-label="Schedule mode">
			<option value="every">ทุก ๆ</option>
			<option value="once">ครั้งเดียวในอีก</option>
		</select>
		<input
			type="number"
			class="panel-input schedule-seconds"
			min="1"
			bind:value={secondsInput}
			aria-label="Seconds"
		/>
		<span class="muted small">วินาที</span>
		<button type="button" class="panel-btn" disabled={busy} onclick={() => void addSchedule()}>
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
		<div class="panel-label" style="margin-bottom: 0">Automations ({schedules.length})</div>
		<span style="flex: 1"></span>
		<button type="button" class="panel-btn" disabled={loading} onclick={() => void loadSchedules()}>
			Refresh
		</button>
	</div>
	{#if schedules.length === 0}
		<p class="muted small" style="margin: 9px 0 0">ยังไม่มี automation</p>
	{:else}
		<div class="schedule-list" aria-label="Automations">
			{#each schedules as item (item.name)}
				<div class="schedule-item">
					<div class="schedule-top">
						<span class="schedule-name mono">{item.name}</span>
						{#if item.last_ok === true}
							<span class="badge badge-good">ok</span>
						{:else if item.last_ok === false}
							<span class="badge badge-bad">failed</span>
						{:else if !item.enabled}
							<span class="badge">done</span>
						{:else}
							<span class="badge badge-warn">รอรัน</span>
						{/if}
					</div>
					<div class="schedule-meta">
						{item.every_secs ? `ทุก ${item.every_secs}s` : 'ครั้งเดียว'} ·
						{formatTime(item.next_run_ms)} · รัน {item.runs} ครั้ง
					</div>
					<code class="schedule-command">{item.command}</code>
					{#if item.last_output}
						<pre class="schedule-output">{item.last_output}</pre>
					{/if}
					<div class="panel-row" style="margin-top: 6px; flex-wrap: wrap">
						<button
							type="button"
							class="panel-btn"
							disabled={busy}
							onclick={() => void runNow(item.name)}
						>
							Run now
						</button>
						<button
							type="button"
							class="panel-btn danger"
							disabled={busy}
							onclick={() => void removeSchedule(item.name)}
						>
							Remove
						</button>
					</div>
				</div>
			{/each}
		</div>
	{/if}
</div>
