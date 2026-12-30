<script lang="ts">
	import { errorText } from '#lib/api.ts';
	import { formatBytes } from '#lib/format.ts';
	import type { ChatAttachment, ChatMode, ComposerAction } from '#lib/types.ts';
	import { Button } from '@ui-sdk/svelte/button';

	let {
		value = $bindable(''),
		mode = $bindable<ChatMode>('build'),
		model = $bindable('rules'),
		effort = $bindable('auto'),
		attachments = $bindable<ChatAttachment[]>([]),
		permission,
		modelOptions,
		modelsBusy,
		modelsError,
		session,
		busy,
		placeholder,
		onsubmit,
		onnewchat,
		onrefreshmodels,
		onexport,
		onclear,
		onstatus,
		onpermission,
		onerror
	}: {
		value?: string;
		mode?: ChatMode;
		model?: string;
		effort?: string;
		attachments?: ChatAttachment[];
		permission: string;
		modelOptions: string[];
		modelsBusy: boolean;
		modelsError: string | null;
		session: string;
		busy: boolean;
		placeholder: string;
		onsubmit: () => void;
		onnewchat: () => void;
		onrefreshmodels: () => void;
		onexport: () => void;
		onclear: () => void;
		onstatus: () => void;
		onpermission: (preset: string, confirm: boolean) => Promise<boolean>;
		onerror: (message: string | null) => void;
	} = $props();

	let menuOpen = $state(false);
	let pendingFullAccess = $state(false);
	let fileInputEl: HTMLInputElement | undefined = $state();
	let planReturnMode = $state<'build' | 'chat'>('chat');

	type SpeechResultItem = { isFinal?: boolean; 0?: { transcript?: string } };
	type SpeechEventLike = { results: ArrayLike<SpeechResultItem>; error?: string };
	type SpeechRecognitionLike = {
		lang: string;
		continuous: boolean;
		interimResults: boolean;
		maxAlternatives: number;
		onresult: ((event: SpeechEventLike) => void) | null;
		onerror: ((event: SpeechEventLike) => void) | null;
		onend: (() => void) | null;
		start: () => void;
		stop: () => void;
		abort: () => void;
	};
	type SpeechCtor = new () => SpeechRecognitionLike;

	let listening = $state(false);
	let recognition: SpeechRecognitionLike | null = null;
	let voiceBase = '';

	function speechCtor(): SpeechCtor | null {
		const scope = window as unknown as {
			SpeechRecognition?: SpeechCtor;
			webkitSpeechRecognition?: SpeechCtor;
		};
		return scope.SpeechRecognition ?? scope.webkitSpeechRecognition ?? null;
	}

	function toggleVoice(): void {
		if (listening) {
			recognition?.stop();
			return;
		}
		const Ctor = speechCtor();
		if (!Ctor) {
			onerror('เบราว์เซอร์นี้ไม่รองรับ speech recognition (ต้องใช้ Web Speech API)');
			return;
		}
		onerror(null);
		voiceBase = value.trim() ? `${value.replace(/\s+$/, '')} ` : '';
		try {
			const rec = new Ctor();
			recognition = rec;
			rec.lang = 'th-TH';
			rec.continuous = false;
			rec.interimResults = true;
			rec.maxAlternatives = 1;
			rec.onresult = (event) => {
				let finalText = '';
				let interimText = '';
				for (let i = 0; i < event.results.length; i += 1) {
					const item = event.results[i];
					const transcript = item?.[0]?.transcript ?? '';
					if (item?.isFinal) finalText += transcript;
					else interimText += transcript;
				}
				value = `${voiceBase}${finalText || interimText}`.trimStart();
			};
			rec.onerror = (event) => {
				listening = false;
				recognition = null;
				onerror(`voice input error: ${event?.error ?? 'unknown'}`);
			};
			rec.onend = () => {
				listening = false;
				recognition = null;
			};
			listening = true;
			rec.start();
		} catch (err) {
			listening = false;
			recognition = null;
			onerror(errorText(err));
		}
	}

	async function onPermissionChange(event: Event): Promise<void> {
		const select = event.currentTarget as HTMLSelectElement;
		const value = select.value;
		if (value === 'full_access') {
			// Require explicit risk acknowledgement before enabling Full access.
			pendingFullAccess = true;
			select.value = permission;
			return;
		}
		pendingFullAccess = false;
		const ok = await onpermission(value, false);
		if (!ok) select.value = permission;
	}

	async function confirmFullAccess(): Promise<void> {
		pendingFullAccess = false;
		const ok = await onpermission('full_access', true);
		if (!ok) {
			const select = document.querySelector('select[aria-label="Permission"]') as HTMLSelectElement | null;
			if (select) select.value = permission;
		}
	}

	function submit(): void {
		if (busy || !value.trim()) return;
		onsubmit();
	}

	function onKeydown(event: KeyboardEvent): void {
		if (event.key === 'Enter' && !event.shiftKey) {
			event.preventDefault();
			submit();
		}
	}

	function togglePlanMode(): void {
		if (mode === 'plan') {
			mode = planReturnMode;
		} else {
			planReturnMode = mode === 'build' ? 'build' : 'chat';
			mode = 'plan';
		}
	}

	function runAction(action: ComposerAction): void {
		menuOpen = false;
		if (action === 'attach-file') fileInputEl?.click();
		else if (action === 'new-chat') onnewchat();
		else if (action === 'plan') togglePlanMode();
		else if (action === 'refresh-models') onrefreshmodels();
		else if (action === 'export') onexport();
		else if (action === 'clear') onclear();
		else if (action === 'status') onstatus();
	}

	function removeAttachment(id: string): void {
		attachments = attachments.filter((item) => item.id !== id);
	}

	function readAsDataUrl(file: File): Promise<string> {
		return new Promise((resolve, reject) => {
			const reader = new FileReader();
			reader.onload = () => resolve(String(reader.result ?? ''));
			reader.onerror = () => reject(reader.error ?? new Error('failed to read image'));
			reader.readAsDataURL(file);
		});
	}

	async function onAttachFiles(event: Event): Promise<void> {
		const input = event.currentTarget as HTMLInputElement;
		const files = Array.from(input.files ?? []);
		input.value = '';
		onerror(null);
		for (const file of files) {
			const isImage =
				file.type.startsWith('image/') ||
				/\.(png|jpe?g|webp|gif)$/i.test(file.name);
			if (isImage) {
				if (file.size > 3 * 1024 * 1024) {
					onerror(`รูป ${file.name} ใหญ่เกิน 3 MB`);
					continue;
				}
				try {
					const dataUrl = await readAsDataUrl(file);
					if (!dataUrl.startsWith('data:image/')) {
						onerror(`ไม่รองรับชนิดไฟล์ ${file.name}`);
						continue;
					}
					attachments = [
						...attachments,
						{
							id: `${Date.now()}-${file.name}`,
							name: file.name,
							size: file.size,
							content: '',
							kind: 'image',
							dataUrl
						}
					];
				} catch (err) {
					onerror(errorText(err));
				}
				continue;
			}
			if (file.size > 256 * 1024) {
				onerror(`ไฟล์ ${file.name} ใหญ่เกิน 256 KB`);
				continue;
			}
			try {
				const bytes = new Uint8Array(await file.arrayBuffer());
				if (bytes.subarray(0, 8192).includes(0)) {
					onerror(`ไฟล์ ${file.name} เป็นไบนารี ไม่รองรับการแนบเป็นข้อความ`);
					continue;
				}
				const content = new TextDecoder().decode(bytes);
				attachments = [
					...attachments,
					{
						id: `${Date.now()}-${file.name}`,
						name: file.name,
						size: file.size,
						content,
						kind: 'text'
					}
				];
			} catch (err) {
				onerror(errorText(err));
			}
		}
	}

	function onWindowPointerDown(event: PointerEvent): void {
		if (!menuOpen) return;
		const target = event.target as HTMLElement | null;
		if (!target?.closest('.composer-menu-wrap')) menuOpen = false;
	}

	function onWindowKeydown(event: KeyboardEvent): void {
		if (event.key === 'Escape' && menuOpen) menuOpen = false;
	}
</script>

<svelte:window onpointerdown={onWindowPointerDown} onkeydown={onWindowKeydown} />

<form
	class="composer-card"
	onsubmit={(event) => {
		event.preventDefault();
		submit();
	}}
>
	<div class="composer-head">
		<label for="workspace-input" class="composer-label">Workspace</label>
		<div class="composer-head-right">
			{#if mode === 'plan'}
				<span class="mode-chip">Plan mode · ยังไม่ลงมือ</span>
			{/if}
			<span class="muted small">session: {session}</span>
		</div>
	</div>
	{#if attachments.length > 0}
		<div class="composer-attachments" aria-label="Attachments">
			{#each attachments as attachment (attachment.id)}
				<span class="attachment-chip">
					{#if attachment.kind === 'image' && attachment.dataUrl}
						<img class="attachment-thumb" src={attachment.dataUrl} alt={attachment.name} />
					{/if}
					<span class="attachment-name mono">{attachment.name}</span>
					<span class="muted">{formatBytes(attachment.size)}</span>
					<button
						type="button"
						class="attachment-remove"
						aria-label={`Remove ${attachment.name}`}
						onclick={() => removeAttachment(attachment.id)}
					>
						×
					</button>
				</span>
			{/each}
		</div>
	{/if}
	<textarea
		id="workspace-input"
		class="composer-input"
		rows="1"
		bind:value
		onkeydown={onKeydown}
		{placeholder}
	></textarea>
	<input bind:this={fileInputEl} type="file" multiple hidden aria-label="Attach files" onchange={onAttachFiles} />
	<div class="composer-toolbar">
		<div class="composer-tools">
			<div class="composer-menu-wrap">
				<button
					type="button"
					class="tool-icon"
					title="เมนูคำสั่ง (แนบไฟล์, Plan mode, สร้างแชทใหม่)"
					aria-label="เมนูคำสั่ง"
					aria-haspopup="menu"
					aria-expanded={menuOpen}
					onclick={() => (menuOpen = !menuOpen)}
				>
					+
				</button>
				{#if menuOpen}
					<div class="composer-menu" role="menu" aria-label="Composer menu">
						<div class="composer-menu-section">
							<div class="composer-menu-label">Add</div>
							<button type="button" role="menuitem" onclick={() => runAction('attach-file')}>
								<span class="composer-menu-glyph">📎</span>
								<span class="composer-menu-text">
									<span class="composer-menu-title">File / Image</span>
									<span class="composer-menu-desc">แนบไฟล์ข้อความ (≤ 256 KB) หรือรูปภาพ PNG/JPG/WebP/GIF (≤ 3 MB) สำหรับโหมด Chat</span>
								</span>
							</button>
							<button type="button" role="menuitem" onclick={() => runAction('plan')}>
								<span class="composer-menu-glyph">▤</span>
								<span class="composer-menu-text">
									<span class="composer-menu-title">
										{mode === 'plan' ? 'Plan mode · เปิดอยู่ (ปิด)' : 'Plan mode'}
									</span>
									<span class="composer-menu-desc">วางแผนก่อน ไม่ execute tools จนกว่าจะอนุมัติ</span>
								</span>
							</button>
							<button type="button" role="menuitem" onclick={() => runAction('new-chat')}>
								<span class="composer-menu-glyph">＋</span>
								<span class="composer-menu-text">
									<span class="composer-menu-title">New chat</span>
									<span class="composer-menu-desc">เริ่ม session ใหม่</span>
								</span>
							</button>
						</div>
						<div class="composer-menu-section">
							<div class="composer-menu-label">Commands</div>
							<button type="button" role="menuitem" onclick={() => runAction('refresh-models')}>
								<span class="composer-menu-glyph">⟳</span>
								<span class="composer-menu-text">
									<span class="composer-menu-title">
										{modelsBusy ? 'Models · กำลังโหลด…' : 'Models'}
									</span>
									<span class="composer-menu-desc">
										{modelsError
											? modelsError
											: `โหลดรายการโมเดลจาก provider (${modelOptions.length})`}
									</span>
								</span>
							</button>
							<button type="button" role="menuitem" onclick={() => runAction('export')}>
								<span class="composer-menu-glyph">⇩</span>
								<span class="composer-menu-text">
									<span class="composer-menu-title">Export</span>
									<span class="composer-menu-desc">ดาวน์โหลด session เป็น JSON</span>
								</span>
							</button>
							<button type="button" role="menuitem" onclick={() => runAction('clear')}>
								<span class="composer-menu-glyph">⌫</span>
								<span class="composer-menu-text">
									<span class="composer-menu-title">Clear</span>
									<span class="composer-menu-desc">ล้างประวัติของ session นี้</span>
								</span>
							</button>
							<button type="button" role="menuitem" onclick={() => runAction('status')}>
								<span class="composer-menu-glyph">›</span>
								<span class="composer-menu-text">
									<span class="composer-menu-title">Status</span>
									<span class="composer-menu-desc">รันคำสั่ง status ในหน้า Command</span>
								</span>
							</button>
						</div>
					</div>
				{/if}
			</div>
			<label class="tool-select">
				<span>Mode</span>
				<select bind:value={mode} aria-label="Mode">
					<option value="build">Build</option>
					<option value="chat">Chat</option>
					<option value="plan">Plan</option>
				</select>
			</label>
			<label class="tool-select" title="Permission preset ของ session นี้ (คุมว่า tools ไหนรันได้)">
				<span>Permission</span>
				<select
					value={permission}
					onchange={onPermissionChange}
					aria-label="Permission"
				>
					<option value="read_only">Read Only</option>
					<option value="workspace_write">Workspace Write</option>
					<option value="full_access">Full access</option>
				</select>
			</label>
			<label class="tool-select" title={mode === 'chat' ? 'โมเดลของโหมด Chat' : 'Model ใช้กับโหมด Chat'}>
				<span>Model</span>
				<select
					bind:value={model}
					aria-label="Model"
					disabled={mode !== 'chat'}
					title={mode !== 'chat' ? 'Model ใช้กับโหมด Chat (Build/Plan ใช้ rules planner)' : ''}
				>
					{#if modelOptions.length === 0}
						<option value="rules">WOR Rules (ยังไม่ตั้งค่า AI)</option>
					{:else}
						{#each modelOptions as option (option)}
							<option value={option}>{option}</option>
						{/each}
					{/if}
				</select>
			</label>
			{#if mode === 'chat' && model !== 'rules'}
				<label class="tool-select">
					<span>Effort</span>
					<select bind:value={effort} aria-label="Effort">
						<option value="auto">Auto</option>
						<option value="low">Low</option>
						<option value="medium">Medium</option>
						<option value="high">High</option>
					</select>
				</label>
			{/if}
		</div>
		<button
			type="button"
			class="voice-button {listening ? 'listening' : ''}"
			aria-label="Voice input"
			aria-pressed={listening}
			title={listening ? 'หยุดรับเสียง (speech-to-text)' : 'พิมพ์ด้วยเสียง (Web Speech API · th-TH)'}
			onclick={toggleVoice}
		>
			<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
				<rect x="9" y="2" width="6" height="12" rx="3" />
				<path d="M5 10a7 7 0 0 0 14 0" />
				<line x1="12" y1="17" x2="12" y2="22" />
				<line x1="8" y1="22" x2="16" y2="22" />
			</svg>
		</button>
		<Button
			type="submit"
			class="send-button"
			disabled={busy || !value.trim()}
			aria-label="ส่งข้อความ"
		>
			<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
				<path d="M22 2L11 13" />
				<path d="M22 2l-7 20-4-9-9-4z" />
			</svg>
		</Button>
	</div>
	{#if pendingFullAccess}
		<div class="permission-confirm" role="alert">
			<span>
				<strong>Full access</strong> อนุญาตทุก capability รวม external/process/remote backends —
				ต้องยืนยันก่อนเปิดใช้
			</span>
			<button type="button" class="permission-confirm-btn" onclick={confirmFullAccess}>
				ยืนยัน Full access
			</button>
			<button type="button" class="panel-btn" onclick={() => (pendingFullAccess = false)}>ยกเลิก</button>
		</div>
	{/if}
</form>
