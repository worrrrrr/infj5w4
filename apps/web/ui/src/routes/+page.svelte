<script lang="ts">
	import { onMount } from 'svelte';
	import {
		errorText,
		executeCommand,
		formatCompact,
		formatJson,
		formatTime,
		formatTimestamp,
		getBackends,
		getCapabilities,
		getEvents,
		getHealth,
		getStatus,
		getTasks,
		loadToken,
		quoteArg,
		setToken,
		stateClass,
		submitTask,
		waitTask,
		cancelTask,
		type BackendInfo,
		type CapabilityInfo,
		type CommandResponse,
		type ReadingResult,
		type RunReport,
		type SystemEvent,
		type SystemHealth,
		type Task,
		type WorStatus
	} from '#lib/api.ts';
	import { CITIES } from '#lib/cities.ts';
	import { Button } from '@ui-sdk/svelte/button';
	import { Collapsible, CollapsiblePanel, CollapsibleTrigger } from '@ui-sdk/svelte/collapsible';
	import {
		Combobox,
		ComboboxContent,
		ComboboxEmpty,
		ComboboxInput,
		ComboboxItem,
		ComboboxItemIndicator,
		ComboboxLabel,
		ComboboxList,
		ComboboxTrigger,
		createComboboxController
	} from '@ui-sdk/svelte/combobox';
	import { createDateInputController, DateInput } from '@ui-sdk/svelte/date-input';
	import { Field, FieldLabel } from '@ui-sdk/svelte/field';
	import {
		Select,
		SelectContent,
		SelectItem,
		SelectTrigger,
		SelectValue
	} from '@ui-sdk/svelte/select';
	import { Switch, SwitchThumb } from '@ui-sdk/svelte/switch';
	import { Tabs, TabsList, TabsPanel, TabsTab } from '@ui-sdk/svelte/tabs';
	import { createTimeInputController, TimeInput } from '@ui-sdk/svelte/time-input';

	type TabId =
		| 'overview'
		| 'reading'
		| 'backends'
		| 'capabilities'
		| 'tasks'
		| 'events'
		| 'command'
		| 'agent';

	const TABS: { id: TabId; label: string }[] = [
		{ id: 'overview', label: 'Overview' },
		{ id: 'reading', label: 'ดูดวง / Reading' },
		{ id: 'backends', label: 'Backends' },
		{ id: 'capabilities', label: 'Capabilities' },
		{ id: 'tasks', label: 'Tasks' },
		{ id: 'events', label: 'Events' },
		{ id: 'command', label: 'Command' },
		{ id: 'agent', label: 'Agent' }
	];

	let tab = $state<TabId>('overview');
	let status = $state<WorStatus | null>(null);
	let health = $state<SystemHealth | null>(null);
	let backends = $state<BackendInfo[]>([]);
	let capabilities = $state<CapabilityInfo[]>([]);
	let tasks = $state<Task[]>([]);
	let events = $state<SystemEvent[]>([]);
	let error = $state<string | null>(null);
	let notice = $state<string | null>(null);
	let loading = $state(true);
	let busy = $state(false);
	let lastUpdated = $state<number | null>(null);

	let tokenInput = $state('');
	let tokenActive = $state(false);

	// Command tab
	let commandInput = $state('status');
	let commandResponse = $state<CommandResponse | null>(null);
	let commandBusy = $state(false);

	// Task submit form
	let submitCapability = $state('math.evaluate');
	let submitInput = $state('{\n  "expression": "6 * 7"\n}');
	let submitTimeout = $state('');
	let submitWait = $state(true);
	let selectedTask = $state<Task | null>(null);

	// Agent tab
	let agentGoal = $state('calculate 6 * 7');
	let agentSession = $state('web');
	let agentBusy = $state(false);
	let agentReport = $state<RunReport | null>(null);
	let agentCommandOutput = $state('');
	let agentOk = $state(true);

	// Reading / ดูดวง tab
	let readingDate = $state<string | null>('1992-08-08');
	let readingTime = $state<string | null>('16:49');
	let readingCity = $state('ยะลา');
	let readingGender = $state<string | null>('male');
	let readingHouseSystem = $state<string | null>('porphyry');
	let readingSolarTime = $state(false);
	let readingBusy = $state(false);
	let readingResult = $state<ReadingResult | null>(null);
	let readingError = $state<string | null>(null);
	const readingDateController = createDateInputController();
	const readingTimeController = createTimeInputController();
	const readingCityController = createComboboxController<string>();

	function cityLabel(value: string): string {
		const city = CITIES.find((item) => item.th === value);
		return city ? `${city.th} (${city.en})` : value;
	}

	const genderItems = [
		{ value: 'male', label: 'ชาย' },
		{ value: 'female', label: 'หญิง' },
		{ value: 'none', label: 'ไม่ระบุ' }
	];
	const houseItems = [
		{ value: 'porphyry', label: 'Porphyry' },
		{ value: 'equal', label: 'Equal' },
		{ value: 'whole_sign', label: 'Whole Sign' }
	];

	function onReadingDateValue(value: string | null): void {
		if (value) readingTimeController.focus();
	}

	function onReadingTimeValue(value: string | null): void {
		if (value) readingCityController.focus();
	}

	function reportError(err: unknown): void {
		error = errorText(err);
	}

	async function refreshHealth(): Promise<void> {
		health = await getHealth(true);
	}

	async function refreshAll(silent = false): Promise<void> {
		if (!silent) loading = true;
		try {
			const [s, b, c, t, e] = await Promise.all([
				getStatus(),
				getBackends(),
				getCapabilities(),
				getTasks(50),
				getEvents(100)
			]);
			status = s;
			backends = b;
			capabilities = c;
			tasks = t;
			events = e;
			if (!health) health = await getHealth(false);
			lastUpdated = Date.now();
			if (!silent) error = null;
		} catch (err) {
			if (!silent) reportError(err);
		} finally {
			loading = false;
		}
	}

	function applyToken(): void {
		setToken(tokenInput);
		tokenActive = tokenInput.trim().length > 0;
		tokenInput = '';
		void refreshAll();
	}

	function clearToken(): void {
		setToken('');
		tokenActive = false;
		health = null;
		void refreshAll();
	}

	async function onRefresh(): Promise<void> {
		error = null;
		notice = null;
		try {
			await refreshAll();
			await refreshHealth();
			notice = 'State refreshed.';
		} catch (err) {
			reportError(err);
		}
	}

	async function runCommand(): Promise<void> {
		const line = commandInput.trim();
		if (!line) return;
		commandBusy = true;
		error = null;
		try {
			commandResponse = await executeCommand(line);
			await refreshAll(true);
		} catch (err) {
			reportError(err);
		} finally {
			commandBusy = false;
		}
	}

	function useCommand(line: string): void {
		commandInput = line;
		tab = 'command';
		void runCommand();
	}

	async function onSubmitTask(): Promise<void> {
		let parsed: unknown;
		try {
			parsed = submitInput.trim() ? JSON.parse(submitInput) : {};
		} catch (err) {
			error = `Input is not valid JSON: ${String(err)}`;
			return;
		}
		if (parsed === null || typeof parsed !== 'object' || Array.isArray(parsed)) {
			error = 'Task input must be a JSON object, e.g. {"expression": "1+1"}.';
			return;
		}
		let timeoutMs: number | undefined;
		if (submitTimeout.trim()) {
			const value = Number(submitTimeout);
			if (!Number.isFinite(value) || value <= 0) {
				error = 'Timeout must be a positive number of milliseconds.';
				return;
			}
			timeoutMs = Math.floor(value);
		}
		busy = true;
		error = null;
		notice = null;
		try {
			const task = await submitTask(submitCapability.trim(), parsed as Record<string, unknown>, {
				timeoutMs,
				wait: submitWait
			});
			selectedTask = task;
			notice = `Task ${task.id} is ${task.status}.`;
			await refreshAll(true);
		} catch (err) {
			reportError(err);
		} finally {
			busy = false;
		}
	}

	async function onWaitTask(task: Task): Promise<void> {
		error = null;
		try {
			const done = await waitTask(task.id, 60_000);
			selectedTask = done;
			notice = `Task ${done.id} finished with status ${done.status}.`;
			await refreshAll(true);
		} catch (err) {
			reportError(err);
		}
	}

	async function onCancelTask(task: Task): Promise<void> {
		error = null;
		try {
			const cancelled = await cancelTask(task.id);
			selectedTask = cancelled;
			notice = `Task ${cancelled.id} is ${cancelled.status}.`;
			await refreshAll(true);
		} catch (err) {
			reportError(err);
		}
	}

	async function runAgent(mode: 'ask' | 'plan'): Promise<void> {
		const goal = agentGoal.trim();
		if (!goal) return;
		const session = agentSession.trim() || 'web';
		const line = `${mode} ${quoteArg(goal)} --session=${quoteArg(session)}`;
		agentBusy = true;
		error = null;
		agentReport = null;
		agentCommandOutput = '';
		try {
			const response = await executeCommand(line);
			agentOk = response.ok;
			agentCommandOutput = response.output;
			if (response.data && typeof response.data === 'object' && 'plan' in response.data) {
				agentReport = response.data as RunReport;
			}
			await refreshAll(true);
		} catch (err) {
			reportError(err);
		} finally {
			agentBusy = false;
		}
	}

	async function runReading(): Promise<void> {
		const date = readingDate?.trim() ?? '';
		const city = readingCity.trim();
		if (!date) {
			readingError = 'กรุณาเลือกวันเกิด';
			return;
		}
		if (!city) {
			readingError = 'กรุณาพิมพ์ชื่อจังหวัดหรือเมืองที่เกิด';
			return;
		}
		readingBusy = true;
		readingError = null;
		readingResult = null;
		try {
			const input: Record<string, unknown> = {
				date,
				time: readingTime || '12:00',
				city,
				house_system: readingHouseSystem ?? 'porphyry',
				solar_time: readingSolarTime
			};
			if (readingGender && readingGender !== 'none') input.gender = readingGender;
			const line = `run astro.reading ${quoteArg(JSON.stringify(input))}`;
			const response = await executeCommand(line);
			if (!response.ok) {
				readingError = response.output || 'อ่านดวงไม่สำเร็จ';
				return;
			}
			const task = response.data as { output?: ReadingResult } | null;
			const result = task?.output ?? (response.data as ReadingResult | null);
			if (!result || !Array.isArray(result.sections)) {
				readingError = 'ผลลัพธ์จาก astro.reading ไม่ถูกต้อง';
				return;
			}
			readingResult = result;
			await refreshAll(true);
		} catch (err) {
			readingError = errorText(err);
		} finally {
			readingBusy = false;
		}
	}

	onMount(() => {
		tokenActive = loadToken().length > 0;
		void refreshAll();
		const timer = window.setInterval(() => {
			if (document.visibilityState === 'visible' && !commandBusy && !agentBusy && !readingBusy) {
				void refreshAll(true);
			}
		}, 4000);
		return () => window.clearInterval(timer);
	});

	let statusHealth = $derived.by(() => {
		if (!status) return '—';
		return `${status.backends.healthy}/${status.backends.total} healthy`;
	});

	let taskCounts = $derived.by(() => {
		const counts: Record<string, number> = {};
		for (const task of tasks) {
			counts[task.status] = (counts[task.status] ?? 0) + 1;
		}
		return counts;
	});
</script>

<div class="app">
	<header class="top">
		<h1>WOR</h1>
		{#if status}
			<span class="badge {stateClass(status.state)}">{status.state}</span>
			<span class="badge">v{status.version}</span>
			<span class="badge">{status.mode}</span>
			<span class="badge {stateClass(health?.overall ?? 'unknown')}">
				{health?.overall ?? statusHealth}
			</span>
		{:else}
			<span class="badge">connecting…</span>
		{/if}
		<span class="spacer"></span>
		{#if lastUpdated}
			<span class="muted small">updated {formatTime(lastUpdated)}</span>
		{/if}
		<button onclick={onRefresh} disabled={loading}>Refresh</button>
	</header>

	<Tabs bind:value={tab}>
		<TabsList class="tabs" aria-label="Sections">
			{#each TABS as item (item.id)}
				<TabsTab value={item.id}>
					{item.label}
					{#if item.id === 'tasks' && tasks.length > 0}
						<span class="tab-count">{tasks.length}</span>
					{/if}
				</TabsTab>
			{/each}
		</TabsList>

	{#if error}
		<div class="banner-error" role="alert">{error}</div>
	{/if}
	{#if notice}
		<div class="banner-info">{notice}</div>
	{/if}

	<TabsPanel value="overview">
		<section>
			<div class="card">
				<h2>System</h2>
				{#if status}
					<div class="grid">
						<div class="stat">
							<div class="label">State</div>
							<div class="value">{status.state}</div>
						</div>
						<div class="stat">
							<div class="label">Mode</div>
							<div class="value">{status.mode}</div>
						</div>
						<div class="stat">
							<div class="label">Uptime</div>
							<div class="value">{Math.floor(status.uptime_ms / 1000)}s</div>
						</div>
						<div class="stat">
							<div class="label">Backends</div>
							<div class="value">{status.backends.healthy}/{status.backends.total} healthy</div>
						</div>
						<div class="stat">
							<div class="label">Capabilities</div>
							<div class="value">{status.capabilities}</div>
						</div>
						<div class="stat">
							<div class="label">Tasks</div>
							<div class="value">{status.tasks.total}</div>
						</div>
						<div class="stat">
							<div class="label">Memory</div>
							<div class="value">{status.memory.sessions} sessions · {status.memory.messages} messages</div>
						</div>
						<div class="stat">
							<div class="label">AI planner</div>
							<div class="value">
								{status.ai.enabled && status.ai.command_configured ? 'external' : 'rules only'}
							</div>
						</div>
					</div>
					<h3>Paths</h3>
					<table>
						<tbody>
							<tr>
								<th>Data directory</th>
								<td class="mono">{status.data_dir}</td>
							</tr>
							<tr>
								<th>Config file</th>
								<td class="mono">{status.config_path}</td>
							</tr>
							<tr>
								<th>Scheduler</th>
								<td class="mono">{status.scheduler.workers} workers · {status.scheduler.task_timeout_ms} ms default timeout</td>
							</tr>
							<tr>
								<th>Principal</th>
								<td class="mono">{status.principal.name} ({status.principal.role}, {status.principal.source})</td>
							</tr>
							<tr>
								<th>Started</th>
								<td class="mono">{formatTimestamp(status.started_at_ms)}</td>
							</tr>
						</tbody>
					</table>
				{:else}
					<p class="muted">{loading ? 'Loading status…' : 'No status available.'}</p>
				{/if}
			</div>

			{#if status && status.startup_warnings.length > 0}
				<div class="card">
					<h2>Startup warnings</h2>
					<ul class="plain">
						{#each status.startup_warnings as warning, index (index)}
							<li class="mono">{warning}</li>
						{/each}
					</ul>
				</div>
			{/if}

			<div class="card">
				<h2>Health</h2>
				{#if health}
					<p>
						Overall: <span class="badge {stateClass(health.overall)}">{health.overall}</span>
						<span class="muted small"> checked {formatTimestamp(health.checked_at_ms)}</span>
					</p>
					<div class="scroll-x">
						<table>
							<thead>
								<tr>
									<th>Backend</th>
									<th>Kind</th>
									<th>State</th>
									<th>Message</th>
								</tr>
							</thead>
							<tbody>
								{#each health.backends as entry (entry.backend_id)}
									<tr>
										<td class="mono">{entry.backend_id}</td>
										<td>{entry.kind}</td>
										<td><span class="badge {stateClass(entry.state)}">{entry.state}</span></td>
										<td>{entry.message}</td>
									</tr>
								{/each}
							</tbody>
						</table>
					</div>
					<p>
						<button onclick={() => void refreshHealth().then(() => (notice = 'Health re-checked.'))}>
							Re-check health
						</button>
					</p>
				{:else}
					<p class="muted">Health has not been fetched yet.</p>
				{/if}
			</div>

			<div class="card">
				<h2>Quick actions</h2>
				<div class="row">
					<button onclick={() => useCommand('help')}>help</button>
					<button onclick={() => useCommand('status')}>status</button>
					<button onclick={() => useCommand('backends')}>backends</button>
					<button onclick={() => useCommand('capabilities')}>capabilities</button>
					<button onclick={() => useCommand('run math.evaluate expression=6*7')}>
						run math.evaluate
					</button>
					<button onclick={() => useCommand('run astro.moon_phase date=2024-04-08')}>
						run astro.moon_phase
					</button>
				</div>
			</div>
		</section>
	</TabsPanel>
	<TabsPanel value="reading">
		<section>
			<div class="card">
				<h2>ดูดวง / Detailed Reading</h2>
				<p class="muted small">
					กรอกแค่ <strong>วันเกิด · เวลาเกิด · เมืองที่เกิด</strong> — ระบบหาพิกัดและเวลาท้องถิ่นให้อัตโนมัติ
					(รองรับ 77 จังหวัดของไทยและเมืองใหญ่ทั่วโลก)
				</p>
				<form
					class="reading-form"
					onsubmit={(event) => {
						event.preventDefault();
						void runReading();
					}}
				>
					<div class="reading-grid">
						<Field>
							<FieldLabel>วันเกิด</FieldLabel>
							<DateInput
								bind:value={readingDate}
								controller={readingDateController}
								locale="th-TH"
								onValueChange={onReadingDateValue}
							/>
						</Field>
						<Field>
							<FieldLabel>เวลาเกิด</FieldLabel>
							<TimeInput
								bind:value={readingTime}
								controller={readingTimeController}
								hourCycle={24}
								onValueChange={onReadingTimeValue}
							/>
						</Field>
						<div class="reading-city">
							<Combobox
								bind:value={readingCity}
								controller={readingCityController}
								allowCustomValue
								autoHighlight="always"
								itemToLabel={cityLabel}
							>
								<div class="combobox-head">
									<ComboboxLabel>เมือง/จังหวัดที่เกิด</ComboboxLabel>
								</div>
								<div class="combobox-row">
									<ComboboxInput placeholder="ค้นหาเมือง เช่น ยะลา, Bangkok, Tokyo, London" />
									<ComboboxTrigger aria-label="แสดงรายการเมือง" />
								</div>
								<ComboboxContent>
									<ComboboxEmpty>ไม่พบเมืองในรายการ — พิมพ์ชื่อเมืองแล้วกด Enter ได้เลย</ComboboxEmpty>
									<ComboboxList>
										{#each CITIES as city (`${city.en}-${city.country}`)}
											<ComboboxItem
												value={city.th}
												label={`${city.th} (${city.en})`}
												keywords={[city.en, city.country]}
											>
												{city.th}
												<span class="muted small"> · {city.en}, {city.country}</span>
												<ComboboxItemIndicator />
											</ComboboxItem>
										{/each}
									</ComboboxList>
								</ComboboxContent>
							</Combobox>
						</div>
						<Field>
							<FieldLabel>เพศ</FieldLabel>
							<Select items={genderItems} bind:value={readingGender}>
								<SelectTrigger>
									<SelectValue />
								</SelectTrigger>
								<SelectContent>
									{#each genderItems as item (item.value)}
										<SelectItem value={item.value}>{item.label}</SelectItem>
									{/each}
								</SelectContent>
							</Select>
						</Field>
					</div>
					<div class="advanced">
						<Collapsible>
							<CollapsibleTrigger>ตัวเลือกเพิ่มเติม (ไม่จำเป็น)</CollapsibleTrigger>
							<CollapsiblePanel>
								<div class="advanced-grid">
									<Field>
										<FieldLabel>House system</FieldLabel>
										<Select items={houseItems} bind:value={readingHouseSystem}>
											<SelectTrigger>
												<SelectValue />
											</SelectTrigger>
											<SelectContent>
												{#each houseItems as item (item.value)}
													<SelectItem value={item.value}>{item.label}</SelectItem>
												{/each}
											</SelectContent>
										</Select>
									</Field>
									<Field>
										<div data-slot="stack">
											<FieldLabel>Solar time (BaZi)</FieldLabel>
										</div>
										<Switch bind:checked={readingSolarTime}>
											<SwitchThumb />
										</Switch>
									</Field>
								</div>
							</CollapsiblePanel>
						</Collapsible>
					</div>
					<div class="reading-actions">
						<Button type="submit" disabled={readingBusy}>
							{readingBusy ? 'กำลังคำนวณ...' : 'ทำนายดวง'}
						</Button>
						<span class="muted small">BaZi · Vedic · Western · Human Design</span>
					</div>
				</form>
				{#if readingError}
					<div class="banner-error" role="alert" style="margin-top: 10px">{readingError}</div>
				{/if}
			</div>

			{#if readingResult}
				<div class="card reading-hero">
					<h2>ภาพรวมดวงชะตา</h2>
					<pre>{readingResult.overview}</pre>
					<p class="muted small" style="margin-bottom: 0">
						UTC: {readingResult.utc} · {readingResult.location.city ?? 'ไม่ระบุเมือง'} · พิกัด
						{readingResult.location.latitude}, {readingResult.location.longitude}{readingResult
							.location.assumed
							? ' (สมมติ 0/0)'
							: ''}
					</p>
				</div>
				{#each readingResult.sections as section (section.system)}
					<div class="card reading-section {section.system}">
						<h2>{section.title}</h2>
						<p>{section.summary}</p>
						<ul class="plain">
							{#each section.details as detail, index (index)}
								<li>{detail}</li>
							{/each}
						</ul>
					</div>
				{/each}
			{/if}
		</section>
	</TabsPanel>
	<TabsPanel value="backends">
		<section class="card">
			<h2>Backends</h2>
			{#if backends.length === 0}
				<p class="muted">No backends registered.</p>
			{:else}
				<div class="scroll-x">
					<table>
						<thead>
							<tr>
								<th>ID</th>
								<th>Name</th>
								<th>Kind</th>
								<th>State</th>
								<th>Tasks (ok / total)</th>
								<th>Last used</th>
								<th>Capabilities</th>
								<th>Message</th>
							</tr>
						</thead>
						<tbody>
							{#each backends as backend (backend.descriptor.id)}
								<tr>
									<td class="mono">{backend.descriptor.id}</td>
									<td>
										{backend.descriptor.name}
										<div class="muted small">v{backend.descriptor.version}</div>
									</td>
									<td>{backend.descriptor.kind}</td>
									<td>
										<span class="badge {stateClass(backend.state)}">{backend.state}</span>
									</td>
									<td class="mono">
										{backend.stats.tasks_succeeded} / {backend.stats.tasks_total}
										{#if backend.stats.tasks_failed > 0}
											<span class="badge badge-bad">{backend.stats.tasks_failed} failed</span>
										{/if}
									</td>
									<td class="mono">{formatTimestamp(backend.stats.last_used_ms)}</td>
									<td class="mono">{backend.descriptor.capabilities.join(', ')}</td>
									<td>
										{#if backend.last_error}
											<span class="badge badge-bad">{backend.last_error.code}</span>
											{backend.last_error.message}
										{:else}
											{backend.status_message}
										{/if}
									</td>
								</tr>
							{/each}
						</tbody>
					</table>
				</div>
			{/if}
		</section>
	</TabsPanel>
	<TabsPanel value="capabilities">
		<section class="card">
			<h2>Capabilities</h2>
			{#if capabilities.length === 0}
				<p class="muted">No capabilities available.</p>
			{:else}
				<div class="scroll-x">
					<table>
						<thead>
							<tr>
								<th>Capability</th>
								<th>Backends</th>
								<th>Preferred</th>
								<th></th>
							</tr>
						</thead>
						<tbody>
							{#each capabilities as info (info.capability)}
								<tr>
									<td class="mono">{info.capability}</td>
									<td class="mono">{info.backends.join(', ')}</td>
									<td class="mono">{info.preferred ?? '—'}</td>
									<td>
										<button
											onclick={() => {
												submitCapability = info.capability;
												submitInput = info.capability.startsWith('math.')
													? '{\n  "expression": "6 * 7"\n}'
													: info.capability.startsWith('shell.')
														? '{\n  "command": "echo hello from WOR"\n}'
														: info.capability.startsWith('astro.')
															? '{\n  "date": "2024-04-08"\n}'
															: '{}';
												tab = 'tasks';
											}}
										>
											Use in task form
										</button>
									</td>
								</tr>
							{/each}
						</tbody>
					</table>
				</div>
			{/if}
		</section>
	</TabsPanel>
	<TabsPanel value="tasks">
		<section>
			<div class="card">
				<h2>Submit task</h2>
				<div class="row grow">
					<label for="task-cap" class="muted small">Capability</label>
					<input
						id="task-cap"
						type="text"
						list="capability-list"
						bind:value={submitCapability}
						placeholder="math.evaluate"
					/>
					<datalist id="capability-list">
						{#each capabilities as info (info.capability)}
							<option value={info.capability}></option>
						{/each}
					</datalist>
					<label for="task-timeout" class="muted small">Timeout (ms)</label>
					<input
						id="task-timeout"
						type="text"
						bind:value={submitTimeout}
						placeholder="default"
						style="width: 110px"
					/>
					<label class="row small" style="gap: 4px">
						<input type="checkbox" bind:checked={submitWait} /> wait for result
					</label>
					<button class="primary" onclick={() => void onSubmitTask()} disabled={busy}>
						{submitWait ? 'Run task' : 'Queue task'}
					</button>
				</div>
				<p class="muted small" style="margin-bottom: 4px">Input (JSON object)</p>
				<textarea rows="4" style="width: 100%" bind:value={submitInput}></textarea>
			</div>

			<div class="row" style="margin-bottom: 10px">
				{#each Object.entries(taskCounts) as [state, count] (state)}
					<span class="badge {stateClass(state)}">{count} {state}</span>
				{/each}
			</div>

			<div class="card">
				<h2>Recent tasks</h2>
				{#if tasks.length === 0}
					<p class="muted">No tasks yet. Submit one above or run a command.</p>
				{:else}
					<div class="scroll-x">
						<table>
							<thead>
								<tr>
									<th>ID</th>
									<th>Capability</th>
									<th>Status</th>
									<th>Backend</th>
									<th>Created</th>
									<th>Output / error</th>
									<th>Actions</th>
								</tr>
							</thead>
							<tbody>
								{#each tasks as task (task.id)}
									<tr>
										<td class="mono">{task.id.slice(0, 8)}</td>
										<td class="mono">{task.capability}</td>
										<td><span class="badge {stateClass(task.status)}">{task.status}</span></td>
										<td class="mono">{task.backend_id ?? '—'}</td>
										<td class="mono">{formatTime(task.created_at_ms)}</td>
										<td class="mono">
											{#if task.error}
												<span class="badge badge-bad">{task.error.code}</span> {task.error.message}
											{:else if task.output !== null && task.output !== undefined}
												{formatCompact(task.output)}
											{:else}
												<span class="muted">—</span>
											{/if}
										</td>
										<td>
											<div class="row" style="gap: 4px">
												<button
													onclick={() => {
														selectedTask = task;
													}}
												>
													Inspect
												</button>
												{#if !['succeeded', 'failed', 'cancelled', 'timed_out'].includes(task.status)}
													<button onclick={() => void onWaitTask(task)}>Wait</button>
													<button onclick={() => void onCancelTask(task)}>Cancel</button>
												{/if}
											</div>
										</td>
									</tr>
								{/each}
							</tbody>
						</table>
					</div>
				{/if}
			</div>

			{#if selectedTask}
				<div class="card">
					<div class="row">
						<h2 style="margin: 0">Task {selectedTask.id}</h2>
						<span class="spacer" style="flex: 1"></span>
						<button onclick={() => (selectedTask = null)}>Close</button>
					</div>
					<div class="grid" style="margin-top: 10px">
						<div class="stat">
							<div class="label">Status</div>
							<div class="value">{selectedTask.status}</div>
						</div>
						<div class="stat">
							<div class="label">Backend</div>
							<div class="value">{selectedTask.backend_id ?? '—'}</div>
						</div>
						<div class="stat">
							<div class="label">Requested by</div>
							<div class="value">{selectedTask.requested_by ?? '—'}</div>
						</div>
						<div class="stat">
							<div class="label">Timeout</div>
							<div class="value">{selectedTask.timeout_ms !== null ? `${selectedTask.timeout_ms} ms` : 'default'}</div>
						</div>
					</div>
					{#if selectedTask.error}
						<h3>Error</h3>
						<div class="banner-error">{selectedTask.error.code}: {selectedTask.error.message}</div>
					{/if}
					<h3>Input</h3>
					<pre>{formatJson(selectedTask.input)}</pre>
					<h3>Output</h3>
					<pre>{selectedTask.output !== null && selectedTask.output !== undefined ? formatJson(selectedTask.output) : '—'}</pre>
					<p class="muted small">
						created {formatTimestamp(selectedTask.created_at_ms)} · started
						{formatTimestamp(selectedTask.started_at_ms)} · finished
						{formatTimestamp(selectedTask.finished_at_ms)}
					</p>
				</div>
			{/if}
		</section>
	</TabsPanel>
	<TabsPanel value="events">
		<section class="card">
			<h2>Events</h2>
			{#if events.length === 0}
				<p class="muted">No events recorded yet.</p>
			{:else}
				<div class="scroll-x">
					<table>
						<thead>
							<tr>
								<th>Time</th>
								<th>Kind</th>
								<th>Source</th>
								<th>Data</th>
							</tr>
						</thead>
						<tbody>
							{#each events as event (event.id)}
								<tr>
									<td class="mono">{formatTime(event.timestamp_ms)}</td>
									<td class="mono">{event.kind}</td>
									<td class="mono">{event.source}</td>
									<td class="mono">{formatCompact(event.data)}</td>
								</tr>
							{/each}
						</tbody>
					</table>
				</div>
			{/if}
		</section>
	</TabsPanel>
	<TabsPanel value="command">
		<section>
			<div class="card">
				<h2>Command</h2>
				<p class="muted small">
					Runs the same command language as the CLI, desktop and TUI: try
					<code>help</code>, <code>status</code>, <code>run math.evaluate expression=6*7</code>,
					<code>token list</code>, <code>events --limit=20</code>.
				</p>
				<form
					class="row grow"
					onsubmit={(event) => {
						event.preventDefault();
						void runCommand();
					}}
				>
					<input
						type="text"
						class="mono"
						bind:value={commandInput}
						placeholder="command..."
						aria-label="Command"
					/>
					<button class="primary" type="submit" disabled={commandBusy}>
						{commandBusy ? 'Running…' : 'Run'}
					</button>
				</form>
				<div class="row" style="margin-top: 8px">
					<button onclick={() => useCommand('help')}>help</button>
					<button onclick={() => useCommand('status')}>status</button>
					<button onclick={() => useCommand('tasks --limit=10 --json')}>tasks --json</button>
					<button onclick={() => useCommand('memory sessions')}>memory sessions</button>
					<button onclick={() => useCommand('token list')}>token list</button>
				</div>
			</div>
			{#if commandResponse}
				<div class="card">
					<div class="row">
						<span class="badge {commandResponse.ok ? 'badge-good' : 'badge-bad'}">
							{commandResponse.ok ? 'ok' : 'failed'}
						</span>
						<span class="mono muted small">{commandInput}</span>
					</div>
					{#if commandResponse.output}
						<pre style="margin-top: 10px">{commandResponse.output}</pre>
					{/if}
					{#if commandResponse.data !== null && commandResponse.data !== undefined && commandResponse.data !== ''}
						<h3>data</h3>
						<pre>{formatJson(commandResponse.data)}</pre>
					{/if}
				</div>
			{/if}
		</section>
	</TabsPanel>
	<TabsPanel value="agent">
		<section>
			<div class="card">
				<h2>Agent</h2>
				<p class="muted small">
					The rule planner works fully offline: it maps math, astrology, shell and stored-memory
					phrases to capability tasks. Configure an external planner with
					<code>config set ai.command &lt;program&gt;</code> and <code>config set ai.enabled true</code>.
				</p>
				<form
					onsubmit={(event) => {
						event.preventDefault();
						void runAgent('ask');
					}}
				>
					<div class="row grow">
						<label for="agent-goal" class="muted small">Goal</label>
						<input
							id="agent-goal"
							type="text"
							bind:value={agentGoal}
							placeholder="e.g. what is the moon phase on 2024-04-08?"
						/>
					</div>
					<div class="row" style="margin-top: 8px">
						<label for="agent-session" class="muted small">Session</label>
						<input id="agent-session" type="text" bind:value={agentSession} style="width: 160px" />
						<button class="primary" type="submit" disabled={agentBusy || !agentGoal.trim()}>
							{agentBusy ? 'Working…' : 'Ask (plan + execute)'}
						</button>
						<button type="button" disabled={agentBusy || !agentGoal.trim()} onclick={() => void runAgent('plan')}>
							Plan only
						</button>
					</div>
				</form>
				<div class="row" style="margin-top: 8px">
					<button
						type="button"
						onclick={() => {
							agentGoal = 'calculate 6 * 7';
							void runAgent('ask');
						}}
					>
					calculate 6 * 7
					</button>
					<button
						type="button"
						onclick={() => {
							agentGoal = 'moon phase on 2024-04-08';
							void runAgent('ask');
						}}
					>
					moon phase on 2024-04-08
					</button>
					<button
						type="button"
						onclick={() => {
							agentGoal = 'run echo hello from the agent';
							void runAgent('ask');
						}}
					>
					echo hello from the agent
					</button>
				</div>
			</div>

			{#if agentCommandOutput}
				<div class="card">
					<div class="row">
						<span class="badge {agentOk ? 'badge-good' : 'badge-bad'}">{agentOk ? 'ok' : 'incomplete'}</span>
						{#if agentReport}
							<span class="badge">planner: {agentReport.plan.planner}</span>
							<span class="badge">session: {agentReport.session}</span>
						{/if}
					</div>
					<pre style="margin-top: 10px">{agentCommandOutput}</pre>
				</div>
			{/if}

			{#if agentReport}
				<div class="card">
					<h2>Plan</h2>
					<div class="scroll-x">
						<table>
							<thead>
								<tr>
									<th>#</th>
									<th>Capability</th>
									<th>Input</th>
									<th>Status</th>
									<th>Output / error</th>
								</tr>
							</thead>
							<tbody>
								{#each agentReport.steps as step, index (index)}
									<tr>
										<td class="mono">{index + 1}</td>
										<td class="mono">{step.step.capability}</td>
										<td class="mono">{formatCompact(step.step.input)}</td>
										<td>
											<span class="badge {stateClass(step.status ?? (step.ok ? 'succeeded' : 'failed'))}">
												{step.status ?? (step.ok ? 'ok' : 'failed')}
											</span>
										</td>
										<td class="mono">
											{#if step.error}
												{step.error}
											{:else if step.output !== undefined && step.output !== null}
												{formatCompact(step.output)}
											{:else}
												<span class="muted">not executed</span>
											{/if}
										</td>
									</tr>
								{/each}
							</tbody>
						</table>
					</div>
					{#if agentReport.plan.unresolved.length > 0}
						<h3>Unresolved</h3>
						<ul class="plain">
							{#each agentReport.plan.unresolved as item, index (index)}
								<li>{item}</li>
							{/each}
						</ul>
					{/if}
					{#if agentReport.plan.fallback_reason}
						<p class="banner-info">
							External planner was unavailable ({agentReport.plan.fallback_reason}); the rule planner
							was used instead.
						</p>
					{/if}
				</div>
			{/if}
		</section>
	</TabsPanel>
	</Tabs>

	<footer class="card" style="margin-top: 20px">
		<div class="row">
			<span class="muted small">
				WOR {status?.version ?? ''} · data {status?.data_dir ?? '—'}
			</span>
			<span class="spacer" style="flex: 1"></span>
			{#if tokenActive}
				<span class="badge badge-good">token set</span>
				<button onclick={clearToken}>Clear token</button>
			{:else}
				<input
					type="text"
					class="mono"
					placeholder="Bearer token (wor_...)"
					bind:value={tokenInput}
					style="width: 240px"
					aria-label="Bearer token"
				/>
				<button onclick={applyToken} disabled={!tokenInput.trim()}>Use token</button>
			{/if}
		</div>
	</footer>
</div>
