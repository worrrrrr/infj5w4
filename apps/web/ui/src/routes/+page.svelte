<script lang="ts">
	import { onMount, tick } from 'svelte';
	import {
		cancelTask,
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
		quoteArg,
		stateClass,
		submitTask,
		waitTask,
		type BackendInfo,
		type CapabilityInfo,
		type CommandResponse,
		type SystemEvent,
		type SystemHealth,
		type Task,
		type WorStatus
	} from '#lib/api.ts';
	import {
		buildAttachedMessage,
		buildChatCommand,
		buildModelOptions,
		composerPlaceholder as placeholderForMode,
		imageAttachmentUrls
	} from '#lib/format.ts';
	import {
		TABS,
		TAB_ICONS,
		THEMES,
		type ChatAttachment,
		type ChatMessage,
		type ChatMode,
		type ModelReport,
		type PlanReport,
		type SessionSummary,
		type TokenUsage,
		type TabId,
		type ThemeId
	} from '#lib/types.ts';
	import ApprovalsPanel from '#lib/components/ApprovalsPanel.svelte';
	import AutomationsPanel from '#lib/components/AutomationsPanel.svelte';
	import BrowserPanel from '#lib/components/BrowserPanel.svelte';
	import ImagesPanel from '#lib/components/ImagesPanel.svelte';
	import GitPanel from '#lib/components/GitPanel.svelte';
	import ChatThread from '#lib/components/ChatThread.svelte';
	import DocumentsPanel from '#lib/components/DocumentsPanel.svelte';
	import CommandPalette from '#lib/components/CommandPalette.svelte';
	import CommandPanel from '#lib/components/CommandPanel.svelte';
	import Composer from '#lib/components/Composer.svelte';
	import ContextPanel from '#lib/components/ContextPanel.svelte';
	import FilesPanel from '#lib/components/FilesPanel.svelte';
	import McpPanel from '#lib/components/McpPanel.svelte';
	import OverviewPanel from '#lib/components/OverviewPanel.svelte';
	import PluginsPanel from '#lib/components/PluginsPanel.svelte';
	import ReadingPanel from '#lib/components/ReadingPanel.svelte';
	import UsagePanel from '#lib/components/UsagePanel.svelte';
	import SessionsPanel from '#lib/components/SessionsPanel.svelte';
	import SettingsPanel from '#lib/components/SettingsPanel.svelte';
	import SubagentsPanel from '#lib/components/SubagentsPanel.svelte';
	import TerminalPanel from '#lib/components/TerminalPanel.svelte';
	import WorktreesPanel from '#lib/components/WorktreesPanel.svelte';
	import {
		collaborationClientId,
		subscribeCollaboration,
		type CollabClient,
		type CollabDraftEvent
	} from '#lib/collaboration.ts';
	import { Tabs, TabsList, TabsPanel, TabsTab } from '@ui-sdk/svelte/tabs';

	let tab = $state<TabId>('workspace');
	let rightOpen = $state(true);
	let collabClients = $state<CollabClient[]>([]);
	let collabConnected = $state(false);
	let collabClient = $state('');
	let collabDraft = $state<CollabDraftEvent | null>(null);
	let theme = $state<ThemeId>('ocean');
	let customAccent = $state('');
	let density = $state<'comfortable' | 'compact'>('comfortable');
	let appearanceReady = $state(false);
	let railWidth = $state(68);
	let panelWidth = $state(316);
	let railCollapsed = $state(false);
	let dragMode = $state<'rail' | 'panel' | null>(null);
	let dragStartX = 0;
	let dragStartWidth = 0;
	let archivedSessions = $state<string[]>([]);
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
	let chatMessages = $state<ChatMessage[]>([]);
	let chatInput = $state('');
	let chatMode = $state<ChatMode>('build');
	let chatModel = $state('rules');
	let chatEffort = $state('auto');
	let chatModels = $state<string[]>([]);
	let chatModelsBusy = $state(false);
	let chatModelsError = $state<string | null>(null);
	let chatSettingsReady = $state(false);
	let modelsRequested = $state(false);
	let chatPermission = $state('workspace_write');
	let chatFeedback = $state<Record<number, string>>({});
	let chatAttachments = $state<ChatAttachment[]>([]);
	let chatSession = $state('web');
	let chatBusy = $state(false);
	let chatError = $state<string | null>(null);
	let chatHistoryLoaded = $state(false);
	let copiedMessageId = $state<string | null>(null);
	let chatListEl: HTMLDivElement | undefined = $state();
	let chatSessions = $state<SessionSummary[]>([]);
	let panelTab = $state('context');
	let paletteOpen = $state(false);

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
		if (typeof window === 'undefined') return;
		const session = chatSession.trim() || 'web';
		const clientId = collaborationClientId();
		collabClient = clientId;
		collabDraft = null;
		const unsubscribe = subscribeCollaboration(session, {
			onPresence: (clients) => {
				collabClients = clients;
				collabConnected = true;
			},
			onConnection: (connected) => {
				collabConnected = connected;
				if (!connected) collabClients = [];
			},
			onCommand: (event) => {
				if (!event.ok) return;
				// Local commands are already reflected in this window's state;
				// reloading would drop local-only plan cards/usage metadata.
				if (event.client && event.client === clientId) return;
				if (event.session && event.session !== session) return;
				void loadChatHistory();
				void loadSessions();
				void refreshAll(true);
			},
			onDraft: (event) => {
				if (event.session && event.session !== session) return;
				if (event.client === clientId) return;
				collabDraft = event;
			}
		});
		return () => unsubscribe();
	});

	$effect(() => {
		if (typeof document === 'undefined') return;
		const root = document.documentElement;
		root.dataset.theme = theme;
		root.dataset.density = density;
		root.dataset.customAccent = customAccent;
		if (customAccent) {
			root.style.setProperty('--accent', customAccent);
			root.style.setProperty('--ui-primary', customAccent);
			root.style.setProperty('--ui-ring', customAccent);
			root.style.setProperty('--grad-1', customAccent);
			root.style.setProperty('--grad-2', customAccent);
		} else {
			for (const name of ['--accent', '--ui-primary', '--ui-ring', '--grad-1', '--grad-2']) {
				root.style.removeProperty(name);
			}
		}
		try {
			// Do not overwrite saved preferences with defaults before onMount
			// has hydrated them from localStorage.
			if (appearanceReady) {
				localStorage.setItem('wor.theme', theme);
				localStorage.setItem('wor.customAccent', customAccent);
				localStorage.setItem('wor.density', density);
				localStorage.setItem('wor.railWidth', String(railWidth));
				localStorage.setItem('wor.panelWidth', String(panelWidth));
				localStorage.setItem('wor.railCollapsed', railCollapsed ? '1' : '0');
				localStorage.setItem('wor.rightOpen', rightOpen ? '1' : '0');
				localStorage.setItem('wor.archived', JSON.stringify(archivedSessions));
			}
			if (chatSettingsReady) {
				localStorage.setItem('wor.chatMode', chatMode);
				localStorage.setItem('wor.chatModel', chatModel);
				localStorage.setItem('wor.chatEffort', chatEffort);
			}
		} catch {
			// Storage may be unavailable in private browsing.
		}
	});

	let currentTabLabel = $derived(TABS.find((item) => item.id === tab)?.label ?? 'Workspace');
	let currentTabIcon = $derived(TAB_ICONS[tab]);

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
			if (!chatSettingsReady) {
				chatSettingsReady = true;
				chatMode = s.ai.enabled && s.ai.chat_configured ? 'chat' : 'build';
				chatModel = s.ai.model ?? 'rules';
			}
			if (!modelsRequested && s.ai.enabled && s.ai.chat_configured) {
				modelsRequested = true;
				void loadAgentModels();
			}
			lastUpdated = Date.now();
			if (!silent) error = null;
		} catch (err) {
			if (!silent) reportError(err);
		} finally {
			loading = false;
		}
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
		void loadChatHistory();
	}

	async function renameCurrentSession(title: string): Promise<boolean> {
		const session = chatSession.trim() || 'web';
		if (!title.trim()) return false;
		try {
			const response = await executeCommand(`memory rename ${quoteArg(session)} ${quoteArg(title.trim())}`);
			if (!response.ok) {
				chatError = response.output || 'rename failed';
				return false;
			}
			await loadSessions();
			return true;
		} catch (err) {
			chatError = errorText(err);
			return false;
		}
	}

	async function clearCurrentSession(): Promise<void> {
		const session = chatSession.trim() || 'web';
		try {
			await executeCommand(`memory clear ${quoteArg(session)}`);
			chatMessages = [];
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

	async function exportCurrentSessionMarkdown(): Promise<string> {
		const session = chatSession.trim() || 'web';
		try {
			const response = await executeCommand(
				`session export ${quoteArg(session)} --format=markdown`
			);
			if (!response.ok) return response.output || 'export markdown failed';
			const data = response.data as { content?: string } | null;
			const content = typeof data?.content === 'string' ? data.content : response.output;
			const blob = new Blob([content], { type: 'text/markdown;charset=utf-8' });
			const url = URL.createObjectURL(blob);
			const link = document.createElement('a');
			link.href = url;
			link.download = `wor-session-${session}.md`;
			link.click();
			URL.revokeObjectURL(url);
			return `exported markdown · ${content.length} chars · ${session}`;
		} catch (err) {
			return errorText(err);
		}
	}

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

	async function loadSessionPermission(): Promise<void> {
		const session = chatSession.trim() || 'web';
		try {
			const response = await executeCommand(`permission show --session=${quoteArg(session)}`);
			const data = response.data as { preset?: string } | null;
			if (response.ok && data?.preset) chatPermission = data.preset;
		} catch {
			// Keep the currently displayed preset if the lookup fails.
		}
	}

	async function setSessionPermission(preset: string, confirm: boolean): Promise<boolean> {
		const session = chatSession.trim() || 'web';
		try {
			const line = `permission set ${quoteArg(preset)} --session=${quoteArg(session)}${confirm ? ' --confirm' : ''}`;
			const response = await executeCommand(line);
			const data = response.data as { preset?: string } | null;
			if (!response.ok) {
				chatError = response.output || 'เปลี่ยน permission ไม่สำเร็จ';
				return false;
			}
			chatError = null;
			if (data?.preset) chatPermission = data.preset;
			await refreshAll(true);
			return true;
		} catch (err) {
			chatError = errorText(err);
			return false;
		}
	}

	async function loadChatHistory(): Promise<void> {
		chatError = null;
		const session = chatSession.trim() || 'web';
		try {
			const response = await executeCommand(`memory show ${quoteArg(session)}`);
			if (response.ok && response.data && typeof response.data === 'object' && 'messages' in response.data) {
				const messages = (response.data as {
					messages?: Array<{
						role: string;
						content: string;
						timestamp_ms?: number;
						metadata?: { usage?: TokenUsage | null } | null;
					}>;
				}).messages ?? [];
				chatMessages = messages.map((message, index) => ({
					id: `history-${message.timestamp_ms ?? index}-${index}`,
					role: message.role === 'user' ? 'user' : 'assistant',
					content: message.content,
					ok: true,
					usage: message.metadata?.usage ?? null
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
			void loadSessionPermission();
			void loadSessionFeedback();
		}
	}

	async function loadSessionFeedback(): Promise<void> {
		const session = chatSession.trim() || 'web';
		try {
			const response = await executeCommand(`feedback list --session=${quoteArg(session)}`);
			if (response.ok && Array.isArray(response.data)) {
				const next: Record<number, string> = {};
				for (const item of response.data as Array<{ index?: number; value?: string }>) {
					if (typeof item.index === 'number' && (item.value === 'up' || item.value === 'down')) {
						next[item.index] = item.value;
					}
				}
				chatFeedback = next;
			}
		} catch {
			// Keep the existing feedback markers if the lookup fails.
		}
	}

	async function setMessageFeedback(index: number, value: 'up' | 'down'): Promise<void> {
		const session = chatSession.trim() || 'web';
		const removing = chatFeedback[index] === value;
		try {
			const line = removing
				? `feedback clear ${quoteArg(session)} ${index}`
				: `feedback set ${quoteArg(session)} ${index} ${value}`;
			const response = await executeCommand(line);
			if (!response.ok) {
				chatError = response.output || 'บันทึก feedback ไม่สำเร็จ';
				return;
			}
			const next = { ...chatFeedback };
			if (removing) delete next[index];
			else next[index] = value;
			chatFeedback = next;
		} catch (err) {
			chatError = errorText(err);
		}
	}

	async function loadAgentModels(): Promise<void> {
		if (chatModelsBusy) return;
		chatModelsBusy = true;
		chatModelsError = null;
		try {
			const response = await executeCommand('models');
			const report = response.data as ModelReport | null;
			if (response.ok && report && Array.isArray(report.models)) {
				chatModels = report.models;
				if (!chatModel || chatModel === 'rules') {
					chatModel = report.default || report.models[0] || 'rules';
				}
			} else {
				chatModelsError = response.output || 'โหลดรายการโมเดลไม่สำเร็จ';
				if (!chatModel || chatModel === 'rules') chatModel = status?.ai?.model ?? 'rules';
			}
		} catch (err) {
			chatModelsError = errorText(err);
			if (!chatModel || chatModel === 'rules') chatModel = status?.ai?.model ?? 'rules';
		} finally {
			chatModelsBusy = false;
		}
	}

	async function runChatGoal(
		goal: string,
		display?: string,
		images: string[] = []
	): Promise<void> {
		const trimmed = goal.trim();
		if (!trimmed || chatBusy) return;
		chatError = null;
		chatBusy = true;
		chatMessages = [
			...chatMessages,
			{
				id: `u-${Date.now()}`,
				role: 'user',
				content: display ?? trimmed,
				images: images.length > 0 ? [...images] : undefined
			}
		];
		void scrollChatToBottom();
		try {
			const session = chatSession.trim() || 'web';
			let line = buildChatCommand(chatMode, trimmed, session, chatModel, chatEffort);
			if (chatMode === 'chat' && images.length > 0) {
				line += ` --images=${quoteArg(images.join('|'))}`;
			}
			const response = await executeCommand(line);
			const report =
				response.data && typeof response.data === 'object' && 'plan' in response.data
					? (response.data as ChatMessage['report'])
					: null;
			const plan =
				chatMode === 'plan' &&
				response.ok &&
				response.data &&
				typeof response.data === 'object' &&
				Array.isArray((response.data as PlanReport).steps)
					? (response.data as PlanReport)
					: null;
			const usage =
				chatMode === 'chat' && response.ok && response.data && typeof response.data === 'object'
					? ((response.data as { usage?: TokenUsage | null }).usage ?? null)
					: null;
			chatMessages = [
				...chatMessages,
				{
					id: `a-${Date.now()}`,
					role: 'assistant',
					content: response.output || (response.ok ? 'เสร็จแล้ว' : 'ไม่สามารถดำเนินการได้'),
					ok: response.ok,
					report,
					plan,
					planState: plan ? 'pending' : undefined,
					planSession: plan ? session : undefined,
					usage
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

	async function submitChat(): Promise<void> {
		const input = chatInput.trim();
		if (!input) return;
		const attachments = chatAttachments;
		const images = imageAttachmentUrls(attachments);
		if (images.length > 0 && chatMode !== 'chat') {
			chatError = 'แนบรูปภาพได้เฉพาะโหมด Chat (vision) — เปลี่ยน Mode เป็น Chat ก่อน';
			return;
		}
		let goal = input;
		const slash = input.match(/^\/([a-z][a-z0-9_-]{0,31})(?:\s+([\s\S]*))?$/);
		if (slash) {
			const name = slash[1];
			const templateArgs = (slash[2] ?? '').trim();
			try {
				const response = await executeCommand(
					`prompt render ${quoteArg(name)} --args=${quoteArg(templateArgs)}`
				);
				const data = response.data as { text?: string } | null;
				if (!response.ok || !data || typeof data.text !== 'string' || !data.text.trim()) {
					chatError = response.output || `unknown prompt template '/${name}'`;
					return;
				}
				goal = data.text;
			} catch (err) {
				chatError = errorText(err);
				return;
			}
		}
		chatInput = '';
		chatAttachments = [];
		const { goal: fullGoal, display } = buildAttachedMessage(goal, attachments);
		void runChatGoal(fullGoal, display, images);
	}

	function onComposerStatus(): void {
		commandInput = 'status';
		tab = 'command';
		void runCommand();
	}

	function newChat(): void {
		chatSession = `s-${Date.now().toString(36)}`;
		chatMessages = [];
		chatError = null;
		chatHistoryLoaded = true;
		chatInput = '';
		chatAttachments = [];
		chatPermission = 'workspace_write';
		chatFeedback = {};
	}

	async function decidePlan(message: ChatMessage, decision: 'approve' | 'reject'): Promise<void> {
		if (!message.plan || chatBusy) return;
		chatBusy = true;
		chatError = null;
		const session = message.planSession || chatSession.trim() || 'web';
		const label = decision === 'approve' ? 'อนุมัติแผน' : 'ปฏิเสธแผน';
		chatMessages = [
			...chatMessages,
			{ id: `u-${Date.now()}`, role: 'user', content: `${label}: ${message.plan.goal}` }
		];
		void scrollChatToBottom();
		try {
			const response = await executeCommand(`${decision} --session=${quoteArg(session)}`);
			chatMessages = chatMessages.map((item) =>
				item.id === message.id
					? { ...item, planState: decision === 'approve' ? 'approved' : 'rejected' }
					: item
			);
			const report =
				response.data && typeof response.data === 'object' && 'plan' in response.data
					? (response.data as ChatMessage['report'])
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
			const text = errorText(err);
			chatError = text;
			chatMessages = [...chatMessages, { id: `e-${Date.now()}`, role: 'assistant', content: text, ok: false }];
		} finally {
			chatBusy = false;
			void scrollChatToBottom();
			void loadSessions();
		}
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
		const images = chatMessages[userIndex].images ?? [];
		chatMessages = chatMessages.slice(0, userIndex);
		void runChatGoal(goal, undefined, images);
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

	onMount(() => {
		try {
			const savedTheme = localStorage.getItem('wor.theme');
			if (savedTheme && THEMES.some((item) => item.id === savedTheme)) theme = savedTheme as ThemeId;
			const savedAccent = localStorage.getItem('wor.customAccent');
			if (savedAccent && /^#[0-9a-f]{6}$/i.test(savedAccent)) {
				customAccent = savedAccent.toLowerCase();
			}
			const savedDensity = localStorage.getItem('wor.density');
			if (savedDensity === 'comfortable' || savedDensity === 'compact') density = savedDensity;
			const savedRail = Number(localStorage.getItem('wor.railWidth'));
			if (Number.isFinite(savedRail) && savedRail >= 58 && savedRail <= 220) railWidth = savedRail;
			const savedPanel = Number(localStorage.getItem('wor.panelWidth'));
			if (Number.isFinite(savedPanel) && savedPanel >= 240 && savedPanel <= 460) panelWidth = savedPanel;
			railCollapsed = localStorage.getItem('wor.railCollapsed') === '1';
			const savedRight = localStorage.getItem('wor.rightOpen');
			if (savedRight === '0') rightOpen = false;
			const savedArchived = JSON.parse(localStorage.getItem('wor.archived') || '[]');
			if (Array.isArray(savedArchived)) archivedSessions = savedArchived.filter((id) => typeof id === 'string');
			const savedMode = localStorage.getItem('wor.chatMode');
			if (savedMode === 'build' || savedMode === 'chat' || savedMode === 'plan') {
				chatMode = savedMode;
				chatSettingsReady = true;
			}
			const savedModel = localStorage.getItem('wor.chatModel');
			if (savedModel) chatModel = savedModel;
			const savedEffort = localStorage.getItem('wor.chatEffort');
			if (savedEffort) chatEffort = savedEffort;
		} catch {
			// Fall back to defaults when storage has invalid data.
		}
		appearanceReady = true;
		void refreshAll();
		void loadChatHistory();
		void loadSessions();
		window.addEventListener('keydown', onGlobalKeydown);
		const timer = window.setInterval(() => {
			if (document.visibilityState === 'visible' && !commandBusy && !chatBusy) {
				void refreshAll(true);
			}
		}, 4000);
		return () => {
			window.clearInterval(timer);
			window.removeEventListener('keydown', onGlobalKeydown);
		};
	});

	let modelOptions = $derived(buildModelOptions(chatModels, status?.ai?.model, chatModel));
	let composerPlaceholder = $derived(placeholderForMode(chatMode, chatModel));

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

	let activeTaskCount = $derived(
		tasks.filter((task) => task.status === 'queued' || task.status === 'running').length
	);
	let totalTaskCount = $derived(status?.tasks.total ?? tasks.length);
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
						{#if item.id === 'tasks' && activeTaskCount > 0}
							<span
								class="rail-badge"
								title={`${activeTaskCount} active · ${totalTaskCount} total`}
								aria-label={`${activeTaskCount} active tasks`}
							>
								{activeTaskCount}
							</span>
						{/if}
					</TabsTab>
				{/each}
			</TabsList>
			<div class="rail-footer">
				<button type="button" class="rail-util" title="Help" aria-label="Help" onclick={() => (tab = 'command')}>
					?
				</button>
				<button type="button" class="rail-util" title="Settings" aria-label="Settings" onclick={() => (tab = 'settings')}>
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
					<span
						class="badge presence-chip {collabConnected ? 'badge-good' : ''}"
						data-clients={collabClients.length}
						aria-label="Connected windows"
						title={`${collabConnected ? 'Live sync connected' : 'Live sync offline'}${collabClients.length ? ` · ${collabClients.map((item) => `${item.client}${item.session ? ` (${item.session})` : ''}`).join(', ')}` : ''}`}
					>
						{collabClients.length} window{collabClients.length === 1 ? '' : 's'}
					</span>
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
		<OverviewPanel
			status={status}
			health={health}
			loading={loading}
			onrecheck={() => void refreshHealth().then(() => (notice = 'Health re-checked.'))}
			onusecommand={useCommand}
		/>
	</TabsPanel>
	<TabsPanel value="usage">
		<UsagePanel onrefresh={() => refreshAll(true)} />
	</TabsPanel>
	<TabsPanel value="settings">
		<SettingsPanel status={status} onrefresh={() => refreshAll(true)} />
	</TabsPanel>
	<TabsPanel value="reading">
		<ReadingPanel onrefresh={() => refreshAll(true)} />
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
				<span class="badge">total {totalTaskCount}</span>
				{#if activeTaskCount > 0}
					<span class="badge badge-warn">active {activeTaskCount}</span>
				{/if}
				{#each Object.entries(taskCounts) as [state, count] (state)}
					<span class="badge {stateClass(state)}">{count} {state}</span>
				{/each}
			</div>

			<div class="card">
				<h2>Recent tasks <span class="muted small">(แสดงล่าสุด {tasks.length} จากทั้งหมด {totalTaskCount})</span></h2>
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
		<CommandPanel
			bind:input={commandInput}
			response={commandResponse}
			busy={commandBusy}
			onrun={() => void runCommand()}
			onusecommand={useCommand}
		/>
	</TabsPanel>
	<TabsPanel value="workspace">
		<section class="workspace-panel">
			<div class="chat-scroll" bind:this={chatListEl}>
				<ChatThread
					loaded={chatHistoryLoaded}
					messages={chatMessages}
					busy={chatBusy}
					copiedMessageId={copiedMessageId}
					feedback={chatFeedback}
					oncopy={(message) => void copyMessage(message)}
					onregenerate={regenerateFrom}
					onuseprompt={usePrompt}
					onapprove={(message) => void decidePlan(message, 'approve')}
					onreject={(message) => void decidePlan(message, 'reject')}
					onfeedback={(index, value) => void setMessageFeedback(index, value)}
				/>
			</div>
			{#if chatError}
				<div class="banner-error chat-error" role="alert">{chatError}</div>
			{/if}
			<Composer
				bind:value={chatInput}
				bind:mode={chatMode}
				bind:model={chatModel}
				bind:effort={chatEffort}
				bind:attachments={chatAttachments}
				permission={chatPermission}
				modelOptions={modelOptions}
				modelsBusy={chatModelsBusy}
				modelsError={chatModelsError}
				session={chatSession}
				busy={chatBusy}
				placeholder={composerPlaceholder}
				onsubmit={submitChat}
				onnewchat={newChat}
				onrefreshmodels={() => void loadAgentModels()}
				onexport={exportCurrentSession}
				onclear={() => void clearCurrentSession()}
				onstatus={onComposerStatus}
				onpermission={(preset, confirm) => setSessionPermission(preset, confirm)}
				onerror={(message) => (chatError = message)}
			/>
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
						<TabsTab value="docs">Docs</TabsTab>
						<TabsTab value="browser">Browser</TabsTab>
						<TabsTab value="images">Images</TabsTab>
						<TabsTab value="git">Git</TabsTab>
						<TabsTab value="automations">Automations</TabsTab>
						<TabsTab value="approvals">Approvals</TabsTab>
						<TabsTab value="subagents">Subagents</TabsTab>
						<TabsTab value="worktrees">Worktrees</TabsTab>
						<TabsTab value="plugins">Plugins</TabsTab>
						<TabsTab value="mcp">MCP</TabsTab>
						<TabsTab value="terminal">Terminal</TabsTab>
						<TabsTab value="events">Events</TabsTab>
					</TabsList>

					<TabsPanel value="context">
						<ContextPanel
							bind:theme
							bind:customAccent
							bind:density
							status={status}
							onrefresh={() => refreshAll(true)}
							onnavigate={(next) => (tab = next)}
							onopenpalette={() => (paletteOpen = true)}
						/>
					</TabsPanel>

					<TabsPanel value="sessions">
						<SessionsPanel
							bind:chatSession
							bind:archivedSessions
							sessions={chatSessions}
							messages={chatMessages}
							onloadhistory={() => void loadChatHistory()}
							onnewchat={newChat}
							onrename={renameCurrentSession}
							onexport={exportCurrentSession}
							onexportmarkdown={exportCurrentSessionMarkdown}
							onfork={() => void forkCurrentSession()}
							ontogglearchive={toggleArchiveCurrent}
							onclear={() => void clearCurrentSession()}
							onimported={async (sessionId) => {
								chatSession = sessionId;
								chatHistoryLoaded = false;
								await loadChatHistory();
							}}
						/>
					</TabsPanel>

					<TabsPanel value="files">
						<FilesPanel session={chatSession} />
					</TabsPanel>

					<TabsPanel value="docs">
						<DocumentsPanel session={chatSession} />
					</TabsPanel>

					<TabsPanel value="browser">
						<BrowserPanel session={chatSession} />
					</TabsPanel>

					<TabsPanel value="images">
						<ImagesPanel session={chatSession} />
					</TabsPanel>

					<TabsPanel value="git">
						<GitPanel />
					</TabsPanel>

					<TabsPanel value="automations">
						<AutomationsPanel onrefresh={() => refreshAll(true)} />
					</TabsPanel>

					<TabsPanel value="approvals">
						<ApprovalsPanel session={chatSession} onrefresh={() => refreshAll(true)} />
					</TabsPanel>

					<TabsPanel value="subagents">
						<SubagentsPanel session={chatSession} onrefresh={() => refreshAll(true)} />
					</TabsPanel>

					<TabsPanel value="worktrees">
						<WorktreesPanel session={chatSession} onrefresh={() => refreshAll(true)} />
					</TabsPanel>

					<TabsPanel value="plugins">
						<PluginsPanel session={chatSession} onrefresh={() => refreshAll(true)} />
					</TabsPanel>

					<TabsPanel value="mcp">
						<McpPanel onrefresh={() => refreshAll(true)} />
					</TabsPanel>

					<TabsPanel value="terminal">
						<TerminalPanel onrefresh={() => refreshAll(true)} session={chatSession} />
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

				<div class="panel-foot" title={status?.data_dir ?? ''}>
					WOR {status?.version ?? ''} · local workspace
				</div>
			</aside>
		{/if}
	</Tabs>
</div>

<CommandPalette bind:open={paletteOpen} sessions={chatSessions} onaction={runPaletteAction} />
