import type { RunReport, SystemEvent, Task, WorStatus } from './api';

export type ShortcutItem = { keys: string; action: string };

export type TabId =
	| 'workspace'
	| 'reading'
	| 'command'
	| 'tasks'
	| 'capabilities'
	| 'backends'
	| 'events'
	| 'overview'
	| 'usage'
	| 'settings';

export const TABS: { id: TabId; label: string }[] = [
	{ id: 'workspace', label: 'Workspace' },
	{ id: 'reading', label: 'ดูดวง / Reading' },
	{ id: 'command', label: 'Command' },
	{ id: 'tasks', label: 'Tasks' },
	{ id: 'capabilities', label: 'Capabilities' },
	{ id: 'backends', label: 'Backends' },
	{ id: 'events', label: 'Events' },
	{ id: 'overview', label: 'Overview' },
	{ id: 'usage', label: 'Usage' },
	{ id: 'settings', label: 'Settings' }
];

export const TAB_ICONS: Record<TabId, string> = {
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
		'<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="9"/><path d="M12 8v4l3 2"/></svg>',
	usage:
		'<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M4 20V10M10 20V4M16 20v-7M22 20H2"/></svg>',
	settings:
		'<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.9l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.9-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.9.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.9 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.9l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.9.3h.1a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.9-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.9v.1a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z"/></svg>'
};

export type ThemeId = 'ocean' | 'violet' | 'emerald' | 'sunset';

export const THEMES: { id: ThemeId; label: string }[] = [
	{ id: 'ocean', label: 'Ocean' },
	{ id: 'violet', label: 'Violet' },
	{ id: 'emerald', label: 'Emerald' },
	{ id: 'sunset', label: 'Sunset' }
];

export type ChatMode = 'build' | 'chat' | 'plan';

export type ChatAttachment = {
	id: string;
	name: string;
	size: number;
	content: string;
	kind: 'text' | 'image';
	dataUrl?: string;
};

export type PlanStepReport = {
	capability: string;
	input: unknown;
	description?: string | null;
};

export type PlanReport = {
	goal: string;
	steps: PlanStepReport[];
	unresolved: string[];
	planner: string;
	fallback_reason?: string | null;
};

export type PlanState = 'pending' | 'approved' | 'rejected';

export type TokenUsage = {
	prompt_tokens: number;
	completion_tokens: number;
	total_tokens: number;
};

export type ChatMessage = {
	id: string;
	role: 'user' | 'assistant';
	content: string;
	ok?: boolean;
	report?: RunReport | null;
	plan?: PlanReport | null;
	planState?: PlanState;
	planSession?: string;
	usage?: TokenUsage | null;
	images?: string[];
};

export type SessionSummary = {
	id: string;
	title?: string | null;
	message_count: number;
	updated_at_ms: number;
};

export type FileEntry = {
	name: string;
	path: string;
	kind: 'dir' | 'file';
	size: number | null;
	modified_ms: number | null;
};

export type FileReadResult = {
	path: string;
	size: number;
	content: string;
	binary: boolean;
	truncated: boolean;
};

export type FilesTask = {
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

export type TerminalLine = { id: string; kind: 'cmd' | 'out' | 'err'; text: string };

export type ModelReport = { models?: string[]; default?: string };

export type ApprovalItem = {
	id: string;
	session: string;
	capability: string;
	input: unknown;
	requested_by?: string | null;
	created_at_ms: number;
	status: 'pending' | 'allowed' | 'denied';
	resolved_at_ms?: number | null;
	result_ok?: boolean | null;
	result_output?: string | null;
};

export type SubagentRecord = {
	id: string;
	session: string;
	parent_session: string;
	goal: string;
	status: 'completed' | 'failed';
	ok: boolean;
	summary: string;
	steps: number;
	created_at_ms: number;
	finished_at_ms: number;
	error?: string | null;
};

export type TeamMember = {
	subagent_id?: string;
	goal: string;
	ok: boolean;
	status: string;
	steps: number;
	summary: string;
};

export type RegistryEntry = {
	name: string;
	version: string;
	description: string;
	manifest_url?: string | null;
	sha256?: string | null;
	tags: string[];
	author?: string | null;
	downloads?: number | null;
	installed: boolean;
};

export type MarketplaceSearchResult = {
	registry_url: string;
	registry_name?: string | null;
	query?: string | null;
	tag?: string | null;
	registry_total: number;
	total: number;
	plugins: RegistryEntry[];
};

export type TeamScratchEntry = {
	author: string;
	text: string;
	created_at_ms: number;
};

export type TeamSynthesis = {
	reviewer: string;
	ok: boolean;
	verdict: string;
	summary: string;
	findings: string[];
	recommendations: string[];
	fallback_reason?: string | null;
	created_at_ms: number;
};

export type TeamRecord = {
	id: string;
	parent_session: string;
	goals: string[];
	members: TeamMember[];
	status: 'completed' | 'partial' | 'failed';
	ok: boolean;
	summary: string;
	parallel?: boolean;
	scratchpad?: TeamScratchEntry[];
	synthesis?: TeamSynthesis | null;
	created_at_ms: number;
	finished_at_ms: number;
};

export type WorktreeRecord = {
	name: string;
	branch: string;
	path: string;
	session: string;
	created_at_ms: number;
};

export type SkillInfo = {
	name: string;
	description: string;
	path: string;
	source: string;
	enabled: boolean;
	installed: boolean;
};

export type PluginInfo = {
	name: string;
	version: string;
	description: string;
	path: string;
	source: string;
	enabled: boolean;
	installed: boolean;
	commands: Record<string, string>;
};

export type McpServerInfo = {
	name: string;
	url: string;
	api_key_env?: string | null;
	enabled: boolean;
	added_at_ms: number;
	oauth?: {
		type: string;
		scope?: string | null;
		expires_at_ms?: number | null;
		expired: boolean;
		has_refresh_token: boolean;
		created_at_ms: number;
	};
};

export type ScheduleItem = {
	name: string;
	command: string;
	every_secs?: number | null;
	next_run_ms: number;
	created_at_ms: number;
	last_run_ms?: number | null;
	last_ok?: boolean | null;
	last_output?: string | null;
	runs: number;
	enabled: boolean;
};

export type ComposerAction =
	| 'attach-file'
	| 'new-chat'
	| 'plan'
	| 'refresh-models'
	| 'export'
	| 'clear'
	| 'status';

export type PanelEvent = SystemEvent;
export type PanelTask = Task;
export type PanelStatus = WorStatus;
