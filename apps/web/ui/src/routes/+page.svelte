<script lang="ts">
	import { onMount, tick } from 'svelte';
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
		Command,
		CommandEmpty,
		CommandGroup,
		CommandGroupLabel,
		CommandInput,
		CommandItem,
		CommandList
	} from '@ui-sdk/svelte/command';
	import { Dialog, DialogBackdrop, DialogContent, DialogTitle } from '@ui-sdk/svelte/dialog';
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
		| 'workspace'
		| 'reading'
		| 'command'
		| 'tasks'
		| 'capabilities'
		| 'backends'
		| 'events'
		| 'overview';

	const TABS: { id: TabId; label: string }[] = [
		{ id: 'workspace', label: 'Workspace' },
		{ id: 'reading', label: 'ดูดวง / Reading' },
		{ id: 'command', label: 'Command' },
		{ id: 'tasks', label: 'Tasks' },
		{ id: 'capabilities', label: 'Capabilities' },
		{ id: 'backends', label: 'Backends' },
		{ id: 'events', label: 'Events' },
		{ id: 'overview', label: 'Overview' }
	];

	const TAB_ICONS: Record<TabId, string> = {
		workspace:
			'<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15a2 2 0 0 1-2 2H8l-5 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/><path d="M8 9h8M8 13h5"/></svg>',
		reading:
			'<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3l1.9 5.1L19 10l-5.1 1.9L12 17l-1.9-5.1L5 10l5.1-1.9z"/><path d="M19 15l.8 2.2L22 18l-2.2.8L19 21l-.8-2.2L16 18l2.2-.8z"/></svg>',
		command:
			'<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 17l6-5-6-5"/><path d="M12 19h8"/></svg>',
		tasks:
			'<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M9 6h11M9 12h11M9 18h11"/><path d="M4 6l1 1 2-2M4 12l1 1 2-2M4 18l1 1 2-2"/></svg>',
		capabilities:
			'<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M13 2L4 14h7l-1 8 9-12h-7z"/></svg>',
		backends:
			'<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="4" width="18" height="6" rx="2"/><rect x="3" y="14" width="18" height="6" rx="2"/><path d="M7 7h.01M7 17h.01"/></svg>',
		events:
			'<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M3 12h4l2-7 4 14 2-7h6"/></svg>',
		overview:
			'<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M12 8v4l3 2"/></svg>'
	};

	let tab = $state<TabId>('workspace');
	let rightOpen = $state(true);
	type ThemeId = 'ocean' | 'violet' | 'emerald' | 'sunset';
	const THEMES: { id: ThemeId; label: string }[] = [
		{ id: 'ocean', label: 'Ocean' },
		{ id: 'violet', label: 'Violet' },
		{ id: 'emerald', label: 'Emerald' },
		{ id: 'sunset', label: 'Sunset' }
	];
	let theme = $state<ThemeId>('ocean');
	let railWidth = $state(68);
	let panelWidth = $state(280);
	let railCollapsed = $state(false);
	let dragMode = $state<'rail' | 'panel' | null>(null);
	let dragStartX = 0;
	let dragStartWidth = 0;
	let archivedSessions = $state<string[]>([]);
	let showArchived = $state(false);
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

	// Workspace chat
	type ChatMessage = {
		id: string;
		role: 'user' | 'assistant';
		content: string;
		ok?: boolean;
		report?: RunReport | null;
	};
	let chatMessages = $state<ChatMessage[]>([]);
	let chatInput = $state('');
	let chatMode = $state<'ask' | 'plan'>('ask');
	let chatModel = $state('auto');
	let chatSession = $state('web');
	let chatBusy = $state(false);
	let chatError = $state<string | null>(null);
	let chatHistoryLoaded = $state(false);
	let copiedMessageId = $state<string | null>(null);
	let chatListEl: HTMLDivElement | undefined = $state();
	type SessionSummary = {
		id: string;
		title?: string | null;
		message_count: number;
		updated_at_ms: number;
	};
	let chatSessions = $state<SessionSummary[]>([]);
	let sessionQuery = $state('');
	let sessionTitleInput = $state('');
	let panelTab = $state('context');
	let paletteOpen = $state(false);
	type TerminalLine = { id: string; kind: 'cmd' | 'out' | 'err'; text: string };
	let terminalInput = $state('');
	let terminalBusy = $state(false);
	let terminalLines = $state<TerminalLine[]>([
		{ id: 'welcome', kind: 'out', text: 'WOR Terminal — พิมพ์คำสั่งแล้วกด Enter (เช่น echo hello)' }
	]);
	let terminalHistory = $state<string[]>([]);
	let terminalHistoryPos = $state(-1);

	type FileEntry = {
		name: string;
		path: string;
		kind: 'dir' | 'file';
		size: number | null;
		modified_ms: number | null;
	};
	type FileReadResult = {
		path: string;
		size: number;
		content: string;
		binary: boolean;
		truncated: boolean;
	};
	let fileRootInput = $state('');
	let fileRoot = $state('');
	let filesPath = $state('');
	let fileEntries = $state<FileEntry[]>([]);
	let filesLoading = $state(false);
	let filesLoaded = $state(false);
	let filesError = $state<string | null>(null);
	let filesTruncated = $state(false);
	let openFile = $state<FileReadResult | null>(null);
	let fileEditContent = $state('');
	let fileDirty = $state(false);
	let fileSaving = $state(false);
	let fileSavedAt = $state<number | null>(null);

	let filteredSessions = $derived.by(() => {
		const query = sessionQuery.trim().toLowerCase();
		return chatSessions.filter((session) => {
			const archived = archivedSessions.includes(session.id);
			if (showArchived !== archived) return false;
			if (!query) return true;
			const title = (session.title || '').toLowerCase();
			return session.id.toLowerCase().includes(query) || title.includes(query);
		});
	});

	function startResize(mode: 'rail' | 'panel', event: PointerEvent): void {
		dragMode = mode;
		dragStartX = event.clientX;
		dragStartWidth = mode === 'rail' ? railWidth : panelWidth;
		(event.currentTarget as HTMLElement).setPointerCapture?.(event.pointerId);
	}

	function onResizeMove(event: PointerEvent): void {
		if (!dragMode) return;
		const dx = event.clientX - dragStartX;
		if (dragMode === 'rail') {
			railWidth = Math.min(220, Math.max(58, Math.round(dragStartWidth + dx)));
		} else {
			panelWidth = Math.min(460, Math.max(240, Math.round(dragStartWidth - dx)));
		}
	}

	function endResize(): void {
		dragMode = null;
	}

	function toggleRail(): void {
		railCollapsed = !railCollapsed;
	}

	function toggleArchiveCurrent(): void {
		const session = chatSession.trim() || 'web';
		if (archivedSessions.includes(session)) {
			archivedSessions = archivedSessions.filter((id) => id !== session);
		} else {
			archivedSessions = [...archivedSessions, session];
			newChat();
		}
	}

	async function forkCurrentSession(): Promise<void> {
		const source = chatSession.trim() || 'web';
		const target = `${source}-fork-${Date.now().toString(36)}`;
		try {
			const response = await executeCommand(`memory fork ${quoteArg(source)} ${quoteArg(target)}`);
			if (!response.ok) {
				chatError = response.output || 'fork failed';
				return;
			}
			chatSession = target;
			chatHistoryLoaded = false;
			await loadChatHistory();
		} catch (err) {
			chatError = errorText(err);
		}
	}

	$effect(() => {
		if (typeof document === 'undefined') return;
		document.documentElement.dataset.theme = theme;
		try {
			localStorage.setItem('wor.theme', theme);
			localStorage.setItem('wor.railWidth', String(railWidth));
			localStorage.setItem('wor.panelWidth', String(panelWidth));
			localStorage.setItem('wor.railCollapsed', railCollapsed ? '1' : '0');
			localStorage.setItem('wor.rightOpen', rightOpen ? '1' : '0');
			localStorage.setItem('wor.archived', JSON.stringify(archivedSessions));
		} catch {
			// Storage may be unavailable in private browsing.
		}
	});

	let currentTabLabel = $derived(TABS.find((item) => item.id === tab)?.label ?? 'Workspace');
	let currentTabIcon = $derived(TAB_ICONS[tab]);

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

	async function scrollChatToBottom(): Promise<void> {
		await tick();
		chatListEl?.scrollTo({ top: chatListEl.scrollHeight, behavior: 'smooth' });
	}

	async function loadSessions(): Promise<void> {
		try {
			const response = await executeCommand('memory sessions');
			if (response.ok && Array.isArray(response.data)) {
				chatSessions = response.data as SessionSummary[];
			}
		} catch {
			// Session list is supplementary; keep the current workspace usable.
		}
	}

	function selectSession(sessionId: string): void {
		if (!sessionId || sessionId === chatSession) return;
		chatSession = sessionId;
		chatHistoryLoaded = false;
		sessionTitleInput = '';
		void loadChatHistory();
	}

	async function renameCurrentSession(): Promise<void> {
		const title = sessionTitleInput.trim();
		const session = chatSession.trim() || 'web';
		if (!title) return;
		try {
			const response = await executeCommand(`memory rename ${quoteArg(session)} ${quoteArg(title)}`);
			if (!response.ok) {
				chatError = response.output || 'rename failed';
				return;
			}
			sessionTitleInput = '';
			await loadSessions();
		} catch (err) {
			chatError = errorText(err);
		}
	}

	async function clearCurrentSession(): Promise<void> {
		const session = chatSession.trim() || 'web';
		try {
			await executeCommand(`memory clear ${quoteArg(session)}`);
			chatMessages = [];
			sessionTitleInput = '';
			chatError = null;
			await loadSessions();
		} catch (err) {
			chatError = errorText(err);
		}
	}

	function exportCurrentSession(): void {
		const payload = JSON.stringify(
			{
				session: chatSession,
				exported_at: new Date().toISOString(),
				messages: chatMessages
			},
			null,
			2
		);
		const blob = new Blob([payload], { type: 'application/json' });
		const url = URL.createObjectURL(blob);
		const link = document.createElement('a');
		link.href = url;
		link.download = `wor-session-${chatSession || 'web'}.json`;
		link.click();
		URL.revokeObjectURL(url);
	}

	async function runTerminalCommand(): Promise<void> {
		const command = terminalInput.trim();
		if (!command || terminalBusy) return;
		terminalInput = '';
		terminalHistory = [command, ...terminalHistory.filter((item) => item !== command)].slice(0, 50);
		terminalHistoryPos = -1;
		terminalBusy = true;
		terminalLines = [...terminalLines, { id: `c-${Date.now()}`, kind: 'cmd', text: command }];
		try {
			const response = await executeCommand(
				`run shell.exec ${quoteArg(JSON.stringify({ command }))}`
			);
			const task = response.data as {
				output?: { stdout?: string; stderr?: string; exit_code?: number; success?: boolean };
				error?: { message?: string };
			} | null;
			const output = task?.output;
			const parts: string[] = [];
			if (output?.stdout?.trim()) parts.push(output.stdout.trimEnd());
			if (output?.stderr?.trim()) parts.push(output.stderr.trimEnd());
			if (task?.error?.message) parts.push(task.error.message);
			if (parts.length === 0) parts.push(response.output || (response.ok ? '(no output)' : 'command failed'));
			const ok = response.ok && !task?.error;
			terminalLines = [
				...terminalLines,
				{ id: `o-${Date.now()}`, kind: ok ? 'out' : 'err', text: parts.join('\n') }
			];
			await refreshAll(true);
		} catch (err) {
			terminalLines = [
				...terminalLines,
				{ id: `e-${Date.now()}`, kind: 'err', text: errorText(err) }
			];
		} finally {
			terminalBusy = false;
			await tick();
			document.getElementById('terminal-output')?.scrollTo({ top: 999999 });
		}
	}

	function onTerminalKeydown(event: KeyboardEvent): void {
		if (event.key === 'Enter' && !event.shiftKey) {
			event.preventDefault();
			void runTerminalCommand();
			return;
		}
		if (event.key === 'ArrowUp' && terminalHistory.length > 0) {
			event.preventDefault();
			const next = Math.min(terminalHistoryPos + 1, terminalHistory.length - 1);
			terminalHistoryPos = next;
			terminalInput = terminalHistory[next] ?? '';
		}
		if (event.key === 'ArrowDown' && terminalHistoryPos >= 0) {
			event.preventDefault();
			const next = terminalHistoryPos - 1;
			terminalHistoryPos = next;
			terminalInput = next >= 0 ? (terminalHistory[next] ?? '') : '';
		}
	}

	type FilesTask = {
		output?: {
			root?: string;
			path?: string;
			entries?: FileEntry[];
			truncated?: boolean;
			size?: number;
			content?: string;
			binary?: boolean;
			created?: boolean;
		};
		error?: { message?: string };
	};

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
			const response = await executeCommand(`run files.list ${filesPayload({ path })}`);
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
			filesLoaded = true;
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
		filesLoaded = false;
		void loadFiles('');
	}

	function parentFilesPath(): string {
		const parts = filesPath.split('/').filter(Boolean);
		parts.pop();
		return parts.join('/');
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
			const response = await executeCommand(`run files.read ${filesPayload({ path: entry.path })}`);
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
				`run files.write ${filesPayload({ path: openFile.path, content: fileEditContent })}`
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

	function formatBytes(size: number | null | undefined): string {
		if (size === null || size === undefined) return '';
		if (size < 1024) return `${size} B`;
		if (size < 1024 * 1024) return `${(size / 1024).toFixed(1)} KB`;
		return `${(size / (1024 * 1024)).toFixed(1)} MB`;
	}

	$effect(() => {
		if (panelTab === 'files' && rightOpen && !filesLoaded && !filesLoading) {
			void loadFiles(filesPath);
		}
	});

	function runPaletteAction(value: string): void {
		paletteOpen = false;
		if (value.startsWith('tab:')) {
			tab = value.slice(4) as TabId;
		} else if (value.startsWith('session:')) {
			tab = 'workspace';
			selectSession(value.slice(8));
		} else if (value === 'action:new-chat') {
			tab = 'workspace';
			newChat();
		} else if (value === 'action:refresh') {
			void onRefresh();
		} else if (value === 'action:toggle-panel') {
			rightOpen = !rightOpen;
		} else if (value === 'action:focus-composer') {
			tab = 'workspace';
			window.setTimeout(() => document.getElementById('workspace-input')?.focus(), 0);
		}
	}

	function onGlobalKeydown(event: KeyboardEvent): void {
		if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 'k') {
			event.preventDefault();
			paletteOpen = !paletteOpen;
		}
	}

	async function loadChatHistory(): Promise<void> {
		chatError = null;
		const session = chatSession.trim() || 'web';
		try {
			const response = await executeCommand(`memory show ${quoteArg(session)}`);
			if (response.ok && response.data && typeof response.data === 'object' && 'messages' in response.data) {
				const messages = (response.data as { messages?: Array<{ role: string; content: string; timestamp_ms?: number }> })
					.messages ?? [];
				chatMessages = messages.map((message, index) => ({
					id: `history-${message.timestamp_ms ?? index}-${index}`,
					role: message.role === 'user' ? 'user' : 'assistant',
					content: message.content,
					ok: true
				}));
			} else {
				chatMessages = [];
			}
		} catch (err) {
			chatMessages = [];
			chatError = errorText(err);
		} finally {
			chatHistoryLoaded = true;
			void scrollChatToBottom();
			void loadSessions();
		}
	}

	async function runChatGoal(goal: string): Promise<void> {
		const trimmed = goal.trim();
		if (!trimmed || chatBusy) return;
		chatError = null;
		chatBusy = true;
		chatMessages = [
			...chatMessages,
			{ id: `u-${Date.now()}`, role: 'user', content: trimmed }
		];
		void scrollChatToBottom();
		try {
			const session = chatSession.trim() || 'web';
			const useAi =
				chatMode === 'ask' &&
				chatModel !== 'rules' &&
				Boolean(status?.ai?.enabled && status?.ai?.chat_configured);
			const command = chatMode === 'plan' ? 'plan' : useAi ? 'chat' : 'ask';
			const line = `${command} ${quoteArg(trimmed)} --session=${quoteArg(session)}`;
			const response = await executeCommand(line);
			const report =
				response.data && typeof response.data === 'object' && 'plan' in response.data
					? (response.data as RunReport)
					: null;
			chatMessages = [
				...chatMessages,
				{
					id: `a-${Date.now()}`,
					role: 'assistant',
					content: response.output || (response.ok ? 'เสร็จแล้ว' : 'ไม่สามารถดำเนินการได้'),
					ok: response.ok,
					report
				}
			];
			await refreshAll(true);
		} catch (err) {
			const message = errorText(err);
			chatError = message;
			chatMessages = [
				...chatMessages,
				{ id: `e-${Date.now()}`, role: 'assistant', content: message, ok: false }
			];
		} finally {
			chatBusy = false;
			void scrollChatToBottom();
			void loadSessions();
		}
	}

	function submitChat(): void {
		const goal = chatInput;
		chatInput = '';
		void runChatGoal(goal);
	}

	function onChatKeydown(event: KeyboardEvent): void {
		if (event.key === 'Enter' && !event.shiftKey) {
			event.preventDefault();
			submitChat();
		}
	}

	function newChat(): void {
		chatSession = `s-${Date.now().toString(36)}`;
		chatMessages = [];
		chatError = null;
		chatHistoryLoaded = true;
		chatInput = '';
	}

	function regenerateFrom(messageId: string): void {
		const index = chatMessages.findIndex((message) => message.id === messageId);
		if (index < 0) return;
		let userIndex = -1;
		for (let i = index - 1; i >= 0; i -= 1) {
			if (chatMessages[i].role === 'user') {
				userIndex = i;
				break;
			}
		}
		if (userIndex < 0) return;
		const goal = chatMessages[userIndex].content;
		chatMessages = chatMessages.slice(0, userIndex);
		void runChatGoal(goal);
	}

	async function copyMessage(message: ChatMessage): Promise<void> {
		try {
			await navigator.clipboard.writeText(message.content);
			copiedMessageId = message.id;
			window.setTimeout(() => {
				if (copiedMessageId === message.id) copiedMessageId = null;
			}, 1500);
		} catch {
			copiedMessageId = null;
		}
	}

	function usePrompt(prompt: string): void {
		chatInput = prompt;
		void runChatGoal(prompt);
		chatInput = '';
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
		try {
			const savedTheme = localStorage.getItem('wor.theme');
			if (savedTheme && THEMES.some((item) => item.id === savedTheme)) theme = savedTheme as ThemeId;
			const savedRail = Number(localStorage.getItem('wor.railWidth'));
			if (Number.isFinite(savedRail) && savedRail >= 58 && savedRail <= 220) railWidth = savedRail;
			const savedPanel = Number(localStorage.getItem('wor.panelWidth'));
			if (Number.isFinite(savedPanel) && savedPanel >= 240 && savedPanel <= 460) panelWidth = savedPanel;
			railCollapsed = localStorage.getItem('wor.railCollapsed') === '1';
			const savedRight = localStorage.getItem('wor.rightOpen');
			if (savedRight === '0') rightOpen = false;
			const savedArchived = JSON.parse(localStorage.getItem('wor.archived') || '[]');
			if (Array.isArray(savedArchived)) archivedSessions = savedArchived.filter((id) => typeof id === 'string');
		} catch {
			// Fall back to defaults when storage has invalid data.
		}
		void refreshAll();
		void loadChatHistory();
		void loadSessions();
		window.addEventListener('keydown', onGlobalKeydown);
		const timer = window.setInterval(() => {
			if (document.visibilityState === 'visible' && !commandBusy && !chatBusy && !readingBusy) {
				void refreshAll(true);
			}
		}, 4000);
		return () => {
			window.clearInterval(timer);
			window.removeEventListener('keydown', onGlobalKeydown);
		};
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

<svelte:window onpointermove={onResizeMove} onpointerup={endResize} />

<div class="app-shell" style={`--rail-w:${railWidth}px; --panel-w:${panelWidth}px;`}>
	<Tabs bind:value={tab} orientation="vertical" class="shell-tabs">
		<aside class={{ rail: true, collapsed: railCollapsed }}>
			<div class="rail-brand" title="WOR">W</div>
			<TabsList class="rail-list" aria-label="Sections">
				{#each TABS as item (item.id)}
					<TabsTab value={item.id} class="rail-item">
						<span class="rail-icon" aria-hidden="true">{@html TAB_ICONS[item.id]}</span>
						<span class="rail-tip">{item.label}</span>
						{#if item.id === 'tasks' && tasks.length > 0}
							<span class="rail-badge">{tasks.length}</span>
						{/if}
					</TabsTab>
				{/each}
			</TabsList>
			<div class="rail-footer">
				<button type="button" class="rail-util" title="Help" aria-label="Help" onclick={() => (tab = 'command')}>
					?
				</button>
				<button type="button" class="rail-util" title="Settings" aria-label="Settings" onclick={() => (tab = 'overview')}>
					⚙
				</button>
			</div>
		</aside>
		{#if !railCollapsed}
			<div
				class="resize-handle rail-handle"
				role="separator"
				aria-label="Resize sidebar"
				aria-orientation="vertical"
				onpointerdown={(event) => startResize('rail', event)}
			></div>
		{/if}

		<div class="main-column">
			<header class="topbar">
				<div class="topbar-title">
					<button
						type="button"
						class="topbar-btn icon-only"
						onclick={toggleRail}
						aria-label={railCollapsed ? 'Show sidebar' : 'Hide sidebar'}
						title={railCollapsed ? 'Show sidebar' : 'Hide sidebar'}
					>
						<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
							<rect x="3" y="4" width="18" height="16" rx="2" />
							<path d="M9 4v16" />
						</svg>
					</button>
					<span class="topbar-icon" aria-hidden="true">{@html currentTabIcon}</span>
					<div>
						<span class="topbar-eyebrow">WOR · {status?.mode ?? 'autonomous'}</span>
						<h1>{currentTabLabel}</h1>
					</div>
				</div>
				<div class="topbar-actions">
					{#if status}
						<span class="badge {stateClass(status.state)}">{status.state}</span>
						<span class="badge {stateClass(health?.overall ?? 'unknown')}">
							{health?.overall ?? statusHealth}
						</span>
					{:else}
						<span class="badge">connecting…</span>
					{/if}
					{#if lastUpdated}
						<span class="muted small topbar-updated">updated {formatTime(lastUpdated)}</span>
					{/if}
					<button class="topbar-btn" onclick={onRefresh} disabled={loading}>Refresh</button>
					<button
						class="topbar-btn icon-only"
						onclick={() => (rightOpen = !rightOpen)}
						aria-label={rightOpen ? 'Hide context panel' : 'Show context panel'}
						aria-pressed={rightOpen}
						title={rightOpen ? 'Hide context panel' : 'Show context panel'}
					>
						<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
							<rect x="3" y="4" width="18" height="16" rx="2" />
							<path d="M15 4v16" />
						</svg>
					</button>
				</div>
			</header>

			{#if error}
				<div class="banner-error" role="alert">{error}</div>
			{/if}
			{#if notice}
				<div class="banner-info">{notice}</div>
			{/if}

			<main class="main-scroll">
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
	<TabsPanel value="workspace">
		<section class="workspace-panel">
			<div class="chat-scroll" bind:this={chatListEl}>
				{#if !chatHistoryLoaded}
					<div class="chat-loading">กำลังโหลดประวัติการสนทนา…</div>
				{:else if chatMessages.length === 0}
					<div class="empty-chat">
						<div class="empty-orb" aria-hidden="true">✦</div>
						<span class="empty-kicker">WOR Workspace</span>
						<h2>วันนี้อยากให้ช่วยอะไร?</h2>
						<p>ถามเป็นภาษาธรรมชาติได้เลย — คำนวณ วางแผน ตรวจสอบระบบ หรือเลือกดูดวงจากวันเกิด</p>
						<div class="prompt-chips">
							<button type="button" onclick={() => usePrompt('calculate 6 * 7')}>คำนวณ 6 × 7</button>
							<button type="button" onclick={() => usePrompt('what is the moon phase on 2024-04-08?')}>
								ดวงจันทร์ 8 เม.ย. 2024
							</button>
							<button type="button" onclick={() => usePrompt('run echo hello from WOR')}>
								ทดสอบ shell
							</button>
						</div>
					</div>
				{:else}
					<div class="chat-messages">
						{#each chatMessages as message (message.id)}
							<div class="chat-row {message.role}">
								{#if message.role === 'assistant'}
									<div class="avatar assistant" aria-hidden="true">W</div>
								{/if}
								<div class="bubble-wrap">
									<div class="chat-bubble {message.role} {message.ok === false ? 'failed' : ''}">
										<pre class="chat-text">{message.content}</pre>
										{#if message.report}
											<div class="chat-plan">
												<div class="chat-plan-meta">
													<span class="badge {stateClass(message.report.ok ? 'succeeded' : 'failed')}">
														{message.report.ok ? 'สำเร็จ' : 'ไม่ครบทุกขั้นตอน'}
													</span>
													<span class="badge">planner: {message.report.plan.planner}</span>
													<span class="badge">session: {message.report.session}</span>
												</div>
												{#if message.report.steps.length > 0}
													<div class="chat-steps">
														{#each message.report.steps as step, index (index)}
															<div class="chat-step">
																<span class="chat-step-index">{index + 1}</span>
																<span class="badge {stateClass(step.status ?? (step.ok ? 'succeeded' : 'failed'))}">
																	{step.status ?? (step.ok ? 'ok' : 'failed')}
																</span>
																<code>{step.step.capability}</code>
																<span class="muted small">{formatCompact(step.step.input)}</span>
															</div>
														{/each}
													</div>
												{/if}
												{#if message.report.plan.unresolved.length > 0}
													<div class="banner-info">
														ยังไม่เข้าใจ: {message.report.plan.unresolved.join('; ')}
													</div>
												{/if}
												{#if message.report.plan.fallback_reason}
													<div class="banner-info">
														External planner ใช้ไม่ได้ ({message.report.plan.fallback_reason}) — ใช้ rule planner แทน
													</div>
												{/if}
											</div>
										{/if}
									</div>
									<div class="chat-actions">
										{#if message.role === 'assistant'}
											<button type="button" title="คัดลอกคำตอบ" onclick={() => void copyMessage(message)}>
												<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
													<rect x="9" y="9" width="11" height="11" rx="2" />
													<path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" />
												</svg>
												{copiedMessageId === message.id ? 'คัดลอกแล้ว' : 'คัดลอก'}
											</button>
											<button
												type="button"
												title="สร้างคำตอบใหม่"
												disabled={chatBusy}
												onclick={() => regenerateFrom(message.id)}
											>
												<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
													<path d="M21 12a9 9 0 1 1-3-6.7" />
													<path d="M21 3v6h-6" />
												</svg>
												สร้างใหม่
											</button>
										{/if}
									</div>
								</div>
								{#if message.role === 'user'}
									<div class="avatar user" aria-hidden="true">You</div>
								{/if}
							</div>
						{/each}
						{#if chatBusy}
							<div class="chat-row assistant">
								<div class="avatar assistant" aria-hidden="true">W</div>
								<div class="typing-bubble" aria-label="กำลังคิด">
									<span></span><span></span><span></span>
								</div>
							</div>
						{/if}
					</div>
				{/if}
			</div>

			{#if chatError}
				<div class="banner-error chat-error" role="alert">{chatError}</div>
			{/if}

			<form
				class="composer-card"
				onsubmit={(event) => {
					event.preventDefault();
					submitChat();
				}}
			>
				<div class="composer-head">
					<label for="workspace-input" class="composer-label">Workspace</label>
					<span class="muted small">session: {chatSession}</span>
				</div>
				<textarea
					id="workspace-input"
					class="composer-input"
					rows="1"
					bind:value={chatInput}
					onkeydown={onChatKeydown}
					placeholder="Ask WOR anything… เช่น calculate 6 * 7 หรือ moon phase on 2024-04-08"
				></textarea>
				<div class="composer-toolbar">
					<div class="composer-tools">
						<button
							type="button"
							class="tool-icon"
							title="เริ่มแชทใหม่"
							aria-label="เริ่มแชทใหม่"
							onclick={newChat}
						>
							+
						</button>
						<label class="tool-select">
							<span>Mode</span>
							<select bind:value={chatMode} aria-label="Mode">
								<option value="ask">Ask</option>
								<option value="plan">Plan</option>
							</select>
						</label>
						<label class="tool-select">
							<span>Model</span>
							<select bind:value={chatModel} aria-label="Model">
								<option value="auto">
									Auto{status?.ai?.model ? ` · ${status.ai.model}` : ''}
								</option>
								<option value="rules">WOR Rules</option>
							</select>
						</label>
					</div>
					<Button
						type="submit"
						class="send-button"
						disabled={chatBusy || !chatInput.trim()}
						aria-label="ส่งข้อความ"
					>
						<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
							<path d="M22 2L11 13" />
							<path d="M22 2l-7 20-4-9-9-4z" />
						</svg>
					</Button>
				</div>
			</form>
		</section>
	</TabsPanel>
			</main>
		</div>

		{#if rightOpen}
			<div
				class="resize-handle panel-handle"
				role="separator"
				aria-label="Resize side panel"
				aria-orientation="vertical"
				onpointerdown={(event) => startResize('panel', event)}
			></div>
			<aside class="context-panel">
				<div class="panel-head">
					<span class="panel-title">Side panel</span>
					<button
						type="button"
						class="panel-close"
						aria-label="ซ่อน Side panel"
						onclick={() => (rightOpen = false)}
					>
						×
					</button>
				</div>

				<Tabs bind:value={panelTab} class="side-tabs">
					<TabsList class="side-tabs-list" aria-label="Side panel">
						<TabsTab value="context">Context</TabsTab>
						<TabsTab value="sessions">Sessions</TabsTab>
						<TabsTab value="files">Files</TabsTab>
						<TabsTab value="terminal">Terminal</TabsTab>
						<TabsTab value="events">Events</TabsTab>
					</TabsList>

					<TabsPanel value="context">
						{#if status}
							<div class="panel-card">
								<div class="panel-label">System</div>
								<div class="panel-kv"><span>State</span><strong>{status.state}</strong></div>
								<div class="panel-kv"><span>Mode</span><strong>{status.mode}</strong></div>
								<div class="panel-kv">
									<span>Backends</span><strong>{status.backends.healthy}/{status.backends.total} healthy</strong>
								</div>
								<div class="panel-kv"><span>Capabilities</span><strong>{status.capabilities}</strong></div>
								<div class="panel-kv"><span>Tasks</span><strong>{status.tasks.total}</strong></div>
								<div class="panel-kv">
									<span>Memory</span><strong>{status.memory.sessions} sessions · {status.memory.messages} msgs</strong>
								</div>
								<div class="panel-kv">
									<span>AI planner</span><strong>
										{status.ai.enabled
											? status.ai.chat_configured
												? `AI · ${status.ai.model ?? 'model'}`
												: status.ai.command_configured
													? 'external'
													: 'rules only'
											: 'rules only'}
									</strong>
								</div>
							</div>
						{/if}

						<div class="panel-card">
							<div class="panel-label">Appearance</div>
							<div class="theme-row">
								{#each THEMES as item (item.id)}
									<button
										type="button"
										class={{ 'theme-dot': true, [`theme-${item.id}`]: true, active: theme === item.id }}
										aria-label={item.label}
										title={item.label}
										aria-pressed={theme === item.id}
										onclick={() => (theme = item.id)}
									></button>
								{/each}
							</div>
						</div>

						<div class="panel-card">
							<div class="panel-label">Quick actions</div>
							<div class="panel-links">
								<button type="button" onclick={() => (tab = 'reading')}>ดูดวง / Reading</button>
								<button type="button" onclick={() => (tab = 'command')}>Command line</button>
								<button type="button" onclick={() => (tab = 'tasks')}>Tasks</button>
								<button type="button" onclick={() => (paletteOpen = true)}>Command palette ⌘K</button>
							</div>
						</div>

						<div class="panel-card">
							<div class="panel-label">API token</div>
							{#if tokenActive}
								<div class="panel-row">
									<span class="badge badge-good">token set</span>
									<button type="button" class="panel-btn" onclick={clearToken}>Clear token</button>
								</div>
							{:else}
								<div class="panel-row">
									<input
										type="text"
										class="panel-input mono"
										placeholder="Bearer token (wor_...)"
										bind:value={tokenInput}
										aria-label="Bearer token"
									/>
									<button
										type="button"
										class="panel-btn"
										onclick={applyToken}
										disabled={!tokenInput.trim()}
									>
										Use
									</button>
								</div>
							{/if}
						</div>
					</TabsPanel>

					<TabsPanel value="sessions">
						<div class="panel-card">
							<div class="panel-label">Current session</div>
							<div class="panel-row">
								<input
									type="text"
									class="panel-input mono"
									bind:value={chatSession}
									onchange={() => void loadChatHistory()}
									placeholder="session name"
									aria-label="Workspace session"
								/>
								<button type="button" class="panel-btn" onclick={newChat}>New</button>
							</div>
							<div class="panel-row" style="margin-top: 7px">
								<input
									type="text"
									class="panel-input"
									bind:value={sessionTitleInput}
									onkeydown={(event) => {
										if (event.key === 'Enter') {
											event.preventDefault();
											void renameCurrentSession();
										}
									}}
									placeholder="ตั้งชื่อ session..."
									aria-label="Session title"
								/>
								<button
									type="button"
									class="panel-btn"
									disabled={!sessionTitleInput.trim()}
									onclick={() => void renameCurrentSession()}
								>
									Rename
								</button>
							</div>
							<div class="panel-row" style="margin-top: 7px; flex-wrap: wrap">
								<button type="button" class="panel-btn" onclick={exportCurrentSession}>Export JSON</button>
								<button
									type="button"
									class="panel-btn"
									disabled={chatMessages.length === 0}
									onclick={() => void forkCurrentSession()}
								>
									Fork
								</button>
								<button type="button" class="panel-btn" onclick={toggleArchiveCurrent}>
									{archivedSessions.includes(chatSession.trim() || 'web') ? 'Unarchive' : 'Archive'}
								</button>
								<button
									type="button"
									class="panel-btn danger"
									disabled={chatMessages.length === 0}
									onclick={() => void clearCurrentSession()}
								>
									Clear chat
								</button>
							</div>
						</div>

						<div class="panel-card">
							<div class="panel-label">Sessions ({filteredSessions.length})</div>
							<input
								type="search"
								class="panel-input session-search"
								bind:value={sessionQuery}
								placeholder="ค้นหา session..."
								aria-label="Search sessions"
							/>
							<label class="archived-toggle small muted">
								<input type="checkbox" bind:checked={showArchived} /> แสดงเฉพาะที่ archive
							</label>
							{#if filteredSessions.length > 0}
								<div class="session-list" aria-label="Recent sessions">
									{#each filteredSessions as session (session.id)}
										<button
											type="button"
											class={{ 'session-item': true, active: session.id === chatSession }}
											onclick={() => selectSession(session.id)}
										>
											<span class="session-name">{session.title || session.id}</span>
											<span class="session-meta">{session.message_count}</span>
										</button>
									{/each}
								</div>
							{:else}
								<p class="muted small" style="margin: 8px 0 0">ไม่พบ session</p>
							{/if}
						</div>
					</TabsPanel>

					<TabsPanel value="files">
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
										onclick={() => void loadFiles(parentFilesPath())}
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
					</TabsPanel>

					<TabsPanel value="terminal">
						<div class="panel-card terminal-card">
							<div class="panel-label">Terminal (shell.exec)</div>
							<div class="terminal-output" id="terminal-output" aria-live="polite">
								{#each terminalLines as line (line.id)}
									<div class="terminal-line {line.kind}">
										{#if line.kind === 'cmd'}<span class="terminal-prompt">›</span>{/if}
										<pre>{line.text}</pre>
									</div>
								{/each}
								{#if terminalBusy}
									<div class="terminal-line out"><pre>กำลังรัน…</pre></div>
								{/if}
							</div>
							<form
								class="terminal-form"
								onsubmit={(event) => {
									event.preventDefault();
									void runTerminalCommand();
								}}
							>
								<span class="terminal-prompt">›</span>
								<input
									type="text"
									class="terminal-input mono"
									bind:value={terminalInput}
									onkeydown={onTerminalKeydown}
									placeholder="echo hello"
									aria-label="Terminal command"
									autocomplete="off"
									spellcheck="false"
								/>
								<button
									type="submit"
									class="panel-btn"
									disabled={terminalBusy || !terminalInput.trim()}
								>
									Run
								</button>
							</form>
						</div>
					</TabsPanel>

					<TabsPanel value="events">
						<div class="panel-card">
							<div class="panel-label">Recent events ({events.length})</div>
							{#if events.length === 0}
								<p class="muted small" style="margin: 0">ยังไม่มี events</p>
							{:else}
								<div class="panel-events">
									{#each [...events].reverse().slice(0, 40) as event (event.id)}
										<div class="panel-event">
											<span class="badge {stateClass(event.kind)}">{event.kind}</span>
											<span class="panel-event-time">{formatTime(event.timestamp_ms)}</span>
											<div class="panel-event-data mono">{formatCompact(event.data)}</div>
										</div>
									{/each}
								</div>
							{/if}
						</div>
					</TabsPanel>
				</Tabs>

				<div class="panel-foot">
					WOR {status?.version ?? ''} · data {status?.data_dir ?? '—'}
				</div>
			</aside>
		{/if}
	</Tabs>
</div>

<Dialog bind:open={paletteOpen}>
	<DialogBackdrop />
	<DialogContent class="palette-dialog">
		<DialogTitle class="palette-title">Command palette</DialogTitle>
		<Command onAction={runPaletteAction}>
			<div class="palette-input-row">
				<CommandInput aria-label="Search commands" placeholder="ค้นหา command, หน้า, session..." />
			</div>
			<CommandEmpty>ไม่พบรายการ</CommandEmpty>
			<CommandList>
				<CommandGroup>
					<CommandGroupLabel>ไปที่หน้า</CommandGroupLabel>
					{#each TABS as item (item.id)}
						<CommandItem value={`tab:${item.id}`} keywords={['go', item.label]}>{item.label}</CommandItem>
					{/each}
				</CommandGroup>
				<CommandGroup>
					<CommandGroupLabel>Actions</CommandGroupLabel>
					<CommandItem value="action:new-chat" keywords={['new', 'chat', 'session']}>เริ่มแชทใหม่</CommandItem>
					<CommandItem value="action:focus-composer" keywords={['focus', 'input']}>โฟกัสช่องแชท</CommandItem>
					<CommandItem value="action:refresh" keywords={['reload']}>Refresh ข้อมูลระบบ</CommandItem>
					<CommandItem value="action:toggle-panel" keywords={['sidebar', 'context']}>เปิด/ซ่อน Side panel</CommandItem>
				</CommandGroup>
				{#if chatSessions.length > 0}
					<CommandGroup>
						<CommandGroupLabel>Sessions</CommandGroupLabel>
						{#each chatSessions as session (session.id)}
							<CommandItem value={`session:${session.id}`} keywords={[session.id, session.title ?? '']}>
								{session.title || session.id}
							</CommandItem>
						{/each}
					</CommandGroup>
				{/if}
			</CommandList>
		</Command>
	</DialogContent>
</Dialog>
