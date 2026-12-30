// Typed client for the WOR HTTP/JSON API.
//
// Every screen of the web UI goes through this module: it contains no
// execution logic, only transport and types mirroring the core's JSON.

export interface TaskError {
	code: string;
	message: string;
}

export interface BackendDescriptor {
	id: string;
	name: string;
	version: string;
	kind: string;
	description: string;
	capabilities: string[];
}

export interface BackendStats {
	tasks_total: number;
	tasks_succeeded: number;
	tasks_failed: number;
	last_used_ms: number | null;
}

export interface BackendInfo {
	descriptor: BackendDescriptor;
	state: string;
	status_message: string;
	last_checked_ms: number | null;
	stats: BackendStats;
	last_error: TaskError | null;
}

export interface BackendHealth {
	backend_id: string;
	name: string;
	kind: string;
	state: string;
	message: string;
	checked_at_ms: number | null;
}

export interface SystemHealth {
	overall: string;
	backends: BackendHealth[];
	checked_at_ms: number;
}

export interface CapabilityInfo {
	capability: string;
	backends: string[];
	preferred?: string | null;
}

export interface Task {
	id: string;
	capability: string;
	input: unknown;
	timeout_ms: number | null;
	status: string;
	backend_id: string | null;
	output: unknown;
	error: TaskError | null;
	created_at_ms: number;
	started_at_ms: number | null;
	finished_at_ms: number | null;
	requested_by: string | null;
}

export interface SystemEvent {
	id: string;
	timestamp_ms: number;
	kind: string;
	source: string;
	data: unknown;
}

export interface CommandResponse {
	ok: boolean;
	output: string;
	data: unknown;
}

export interface Principal {
	name: string;
	role: string;
	source: string;
}

export interface WorStatus {
	name: string;
	version: string;
	state: string;
	mode: string;
	initialized: boolean;
	started_at_ms: number;
	uptime_ms: number;
	data_dir: string;
	config_path: string;
	scheduler: { workers: number; task_timeout_ms: number };
	ai: {
		enabled: boolean;
		command_configured: boolean;
		chat_configured?: boolean;
		model?: string | null;
		fallback_to_rules: boolean;
	};
	backends: { total: number; healthy: number; degraded: number; unhealthy: number; unknown: number };
	capabilities: number;
	tasks: { total: number };
	memory: { sessions: number; messages: number };
	principal: Principal;
	startup_warnings: string[];
}

export interface PlanStep {
	capability: string;
	input: unknown;
	description?: string | null;
}

export interface Plan {
	goal: string;
	steps: PlanStep[];
	unresolved: string[];
	planner: string;
	fallback_reason?: string | null;
}

export interface StepResult {
	step: PlanStep;
	task_id?: string | null;
	status?: string | null;
	output?: unknown;
	error?: string | null;
	ok: boolean;
}

export interface RunReport {
	goal: string;
	session: string;
	plan: Plan;
	steps: StepResult[];
	summary: string;
	ok: boolean;
}

export interface ReadingSection {
	system: string;
	title: string;
	summary: string;
	details: string[];
}

export interface ReadingResult {
	system: string;
	utc: string;
	location: { latitude: number; longitude: number; city?: string; assumed?: boolean };
	overview: string;
	sections: ReadingSection[];
	charts: Record<string, unknown>;
}

export class ApiError extends Error {
	status: number;
	code: string;
	constructor(status: number, code: string, message: string) {
		super(message);
		this.name = 'ApiError';
		this.status = status;
		this.code = code;
	}
}

const TOKEN_KEY = 'wor.token';
let authToken = '';

export function setToken(token: string): void {
	authToken = token.trim();
	if (typeof localStorage !== 'undefined') {
		if (authToken) localStorage.setItem(TOKEN_KEY, authToken);
		else localStorage.removeItem(TOKEN_KEY);
	}
}

export function loadToken(): string {
	if (typeof localStorage !== 'undefined') {
		authToken = (localStorage.getItem(TOKEN_KEY) ?? '').trim();
	}
	return authToken;
}

export function getToken(): string {
	return authToken;
}

async function request<T>(path: string, init: RequestInit = {}): Promise<T> {
	const headers = new Headers(init.headers);
	headers.set('Accept', 'application/json');
	if (init.body !== undefined) headers.set('Content-Type', 'application/json');
	if (authToken) headers.set('Authorization', `Bearer ${authToken}`);
	// Lets the server attribute command broadcasts to this window so the
	// origin window does not reload over its own local plan/chat state.
	if (typeof window !== 'undefined') {
		try {
			const writer = window.sessionStorage.getItem('wor.collab.client');
			if (writer) headers.set('X-Wor-Client', writer);
		} catch {
			// sessionStorage may be unavailable in private browsing.
		}
	}
	let response: Response | undefined;
	let lastError: unknown;
	for (let attempt = 0; attempt < 2; attempt += 1) {
		try {
			response = await fetch(path, { ...init, headers });
			break;
		} catch (err) {
			lastError = err;
			if (attempt === 0) {
				await new Promise((resolve) => setTimeout(resolve, 120));
			}
		}
	}
	if (!response) {
		throw new ApiError(0, 'network_error', `Cannot reach the WOR server: ${String(lastError)}`);
	}
	const text = await response.text();
	let body: unknown = null;
	if (text.length > 0) {
		try {
			body = JSON.parse(text);
		} catch {
			body = null;
		}
	}
	if (!response.ok) {
		const errorBody = (body as { error?: { code?: string; message?: string } } | null)?.error;
		throw new ApiError(
			response.status,
			errorBody?.code ?? 'http_error',
			errorBody?.message ?? (text || `HTTP ${response.status} ${response.statusText}`)
		);
	}
	return body as T;
}

function post<T>(path: string, body?: unknown): Promise<T> {
	return request<T>(path, { method: 'POST', body: body === undefined ? undefined : JSON.stringify(body) });
}

export const getStatus = (): Promise<WorStatus> => request<WorStatus>('/api/status');
export const getHealth = (refresh = false): Promise<SystemHealth> =>
	request<SystemHealth>(`/api/health${refresh ? '?refresh=1' : ''}`);
export const getBackends = (): Promise<BackendInfo[]> => request<BackendInfo[]>('/api/backends');
export const getCapabilities = (): Promise<CapabilityInfo[]> =>
	request<CapabilityInfo[]>('/api/capabilities');
export const getTasks = (limit = 50): Promise<Task[]> => request<Task[]>(`/api/tasks?limit=${limit}`);
export const getTask = (id: string): Promise<Task> =>
	request<Task>(`/api/tasks/${encodeURIComponent(id)}`);
export const getEvents = (limit = 100): Promise<SystemEvent[]> =>
	request<SystemEvent[]>(`/api/events?limit=${limit}`);
export const executeCommand = (input: string): Promise<CommandResponse> =>
	post<CommandResponse>('/api/commands', { input });

export interface SubmitOptions {
	timeoutMs?: number;
	wait?: boolean;
}

export function submitTask(
	capability: string,
	input: Record<string, unknown>,
	options: SubmitOptions = {}
): Promise<Task> {
	const body: Record<string, unknown> = { capability, input };
	if (options.timeoutMs !== undefined) body.timeout_ms = options.timeoutMs;
	return post<Task>(`/api/tasks${options.wait ? '?wait=true' : ''}`, body);
}

export function waitTask(id: string, timeoutMs?: number): Promise<Task> {
	const query = timeoutMs !== undefined ? `?timeout_ms=${Math.max(1, Math.floor(timeoutMs))}` : '';
	return post<Task>(`/api/tasks/${encodeURIComponent(id)}/wait${query}`, {});
}

export function cancelTask(id: string): Promise<Task> {
	return post<Task>(`/api/tasks/${encodeURIComponent(id)}/cancel`, {});
}

export function errorText(err: unknown): string {
	if (err instanceof ApiError) {
		if (err.status === 401) return `Authentication required or token invalid: ${err.message}`;
		if (err.status === 403) return `Forbidden: ${err.message}`;
		return err.message;
	}
	if (err instanceof Error) return err.message;
	return String(err);
}

export function formatTimestamp(ms: number | null | undefined): string {
	if (ms === null || ms === undefined) return '—';
	const date = new Date(ms);
	if (Number.isNaN(date.getTime())) return '—';
	return date.toLocaleString();
}

export function formatTime(ms: number | null | undefined): string {
	if (ms === null || ms === undefined) return '—';
	const date = new Date(ms);
	if (Number.isNaN(date.getTime())) return '—';
	return date.toLocaleTimeString();
}

export function formatJson(value: unknown): string {
	if (value === undefined) return '';
	if (typeof value === 'string') return value;
	try {
		return JSON.stringify(value, null, 2);
	} catch {
		return String(value);
	}
}

export function formatCompact(value: unknown): string {
	if (value === undefined || value === null) return '';
	if (typeof value === 'string') return value;
	try {
		return JSON.stringify(value);
	} catch {
		return String(value);
	}
}

/** Quote a free-text argument so the shared command parser yields it verbatim. */
export function quoteArg(value: string): string {
	return (
		'"' +
		value
			.replace(/\\/g, '\\\\')
			.replace(/"/g, '\\"')
			.replace(/\r/g, '\\r')
			.replace(/\n/g, '\\n')
			.replace(/\t/g, '\\t') +
		'"'
	);
}

export function stateClass(state: string | null | undefined): string {
	switch ((state ?? '').toLowerCase()) {
		case 'healthy':
		case 'succeeded':
		case 'running':
		case 'initialized':
			return 'badge badge-good';
		case 'degraded':
		case 'queued':
		case 'unknown':
		case 'starting':
		case 'timed_out':
			return 'badge badge-warn';
		case 'unhealthy':
		case 'failed':
		case 'cancelled':
			return 'badge badge-bad';
		default:
			return 'badge';
	}
}
