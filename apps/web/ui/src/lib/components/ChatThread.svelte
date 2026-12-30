<script lang="ts">
	import { onDestroy } from 'svelte';
	import { formatCompact, stateClass } from '#lib/api.ts';
	import type { ChatMessage } from '#lib/types.ts';

	let {
		loaded,
		messages,
		busy,
		copiedMessageId,
		feedback,
		oncopy,
		onregenerate,
		onuseprompt,
		onapprove,
		onreject,
		onfeedback
	}: {
		loaded: boolean;
		messages: ChatMessage[];
		busy: boolean;
		copiedMessageId: string | null;
		feedback: Record<number, string>;
		oncopy: (message: ChatMessage) => void;
		onregenerate: (messageId: string) => void;
		onuseprompt: (prompt: string) => void;
		onapprove: (message: ChatMessage) => void;
		onreject: (message: ChatMessage) => void;
		onfeedback: (index: number, value: 'up' | 'down') => void;
	} = $props();

	let speakingId = $state<string | null>(null);

	function readAloudSupported(): boolean {
		return typeof window !== 'undefined' && 'speechSynthesis' in window;
	}

	function toggleSpeak(message: ChatMessage): void {
		if (!readAloudSupported()) return;
		if (speakingId === message.id) {
			window.speechSynthesis.cancel();
			speakingId = null;
			return;
		}
		window.speechSynthesis.cancel();
		const utterance = new SpeechSynthesisUtterance(message.content);
		utterance.lang = /[\u0E00-\u0E7F]/.test(message.content) ? 'th-TH' : 'en-US';
		utterance.onend = () => {
			if (speakingId === message.id) speakingId = null;
		};
		utterance.onerror = () => {
			if (speakingId === message.id) speakingId = null;
		};
		speakingId = message.id;
		window.speechSynthesis.speak(utterance);
	}

	onDestroy(() => {
		if (readAloudSupported()) window.speechSynthesis.cancel();
	});
</script>

{#if !loaded}
	<div class="chat-loading">กำลังโหลดประวัติการสนทนา…</div>
{:else if messages.length === 0}
	<div class="empty-chat">
		<div class="empty-orb" aria-hidden="true">✦</div>
		<span class="empty-kicker">WOR Workspace</span>
		<h2>วันนี้อยากให้ช่วยอะไร?</h2>
		<p>ถามเป็นภาษาธรรมชาติได้เลย — คำนวณ วางแผน ตรวจสอบระบบ หรือเลือกดูดวงจากวันเกิด</p>
		<div class="prompt-chips">
			<button type="button" onclick={() => onuseprompt('calculate 6 * 7')}>คำนวณ 6 × 7</button>
			<button type="button" onclick={() => onuseprompt('what is the moon phase on 2024-04-08?')}>
				ดวงจันทร์ 8 เม.ย. 2024
			</button>
			<button type="button" onclick={() => onuseprompt('run echo hello from WOR')}>ทดสอบ shell</button>
		</div>
		<div class="hero-features" aria-label="Workspace highlights">
			<div class="hero-feature">
				<span class="hero-feature-icon" aria-hidden="true">✦</span>
				<div>
					<strong>Chat + Vision</strong>
					<small>Attachments, images, voice input</small>
				</div>
			</div>
			<div class="hero-feature">
				<span class="hero-feature-icon" aria-hidden="true">▤</span>
				<div>
					<strong>Workspace tools</strong>
					<small>Docs, Browser, Git, Terminal</small>
				</div>
			</div>
			<div class="hero-feature">
				<span class="hero-feature-icon" aria-hidden="true">◎</span>
				<div>
					<strong>Agents + Sync</strong>
					<small>Teams, MCP, live multi-window</small>
				</div>
			</div>
		</div>
	</div>
{:else}
	<div class="chat-messages">
		{#each messages as message, index (message.id)}
			<div class="chat-row {message.role}">
				{#if message.role === 'assistant'}
					<div class="avatar assistant" aria-hidden="true">W</div>
				{/if}
				<div class="bubble-wrap">
					<div class="chat-bubble {message.role} {message.ok === false ? 'failed' : ''}">
						<pre class="chat-text">{message.content}</pre>
						{#if message.images && message.images.length > 0}
							<div class="chat-images">
								{#each message.images as image, imageIndex (imageIndex)}
									<img src={image} alt={`attachment ${imageIndex + 1}`} />
								{/each}
							</div>
						{/if}
						{#if message.plan}
							<div class="chat-plan">
								<div class="chat-plan-meta">
									<span class="badge">plan: {message.plan.planner}</span>
									<span class="badge">{message.plan.steps.length} steps</span>
									{#if message.planState === 'approved'}
										<span class="badge badge-good">อนุมัติแล้ว</span>
									{:else if message.planState === 'rejected'}
										<span class="badge badge-bad">ปฏิเสธแล้ว</span>
									{:else}
										<span class="badge badge-warn">รอตรวจสอบ</span>
									{/if}
								</div>
								<div class="chat-steps">
									{#each message.plan.steps as step, index (index)}
										<div class="chat-step">
											<span class="chat-step-index">{index + 1}</span>
											<code>{step.capability}</code>
											<span class="muted small">{formatCompact(step.input)}</span>
										</div>
									{/each}
								</div>
								{#if message.plan.unresolved.length > 0}
									<div class="banner-info">ยังไม่เข้าใจ: {message.plan.unresolved.join('; ')}</div>
								{/if}
								{#if message.planState === 'pending'}
									<div class="plan-actions">
										<button
											type="button"
											class="plan-approve"
											disabled={busy}
											onclick={() => onapprove(message)}
										>
											อนุมัติ &amp; รัน
										</button>
										<button
											type="button"
											class="plan-reject"
											disabled={busy}
											onclick={() => onreject(message)}
										>
											ปฏิเสธ
										</button>
									</div>
								{/if}
							</div>
						{/if}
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
						{#if message.role === 'assistant' && message.usage}
							<div class="usage-footer" aria-label="Token usage">
								<span>tokens</span>
								<span>{message.usage.prompt_tokens} in</span>
								<span>{message.usage.completion_tokens} out</span>
								<span>{message.usage.total_tokens} total</span>
							</div>
						{/if}
					</div>
					<div class="chat-actions">
						{#if message.role === 'assistant'}
							<button type="button" title="คัดลอกคำตอบ" onclick={() => oncopy(message)}>
								<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
									<rect x="9" y="9" width="11" height="11" rx="2" />
									<path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1" />
								</svg>
								{copiedMessageId === message.id ? 'คัดลอกแล้ว' : 'คัดลอก'}
							</button>
							<button
								type="button"
								title="สร้างคำตอบใหม่"
								disabled={busy}
								onclick={() => onregenerate(message.id)}
							>
								<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
									<path d="M21 12a9 9 0 1 1-3-6.7" />
									<path d="M21 3v6h-6" />
								</svg>
								สร้างใหม่
							</button>
							<button
								type="button"
								class={{ active: feedback[index] === 'up' }}
								title="ชอบคำตอบนี้"
								aria-label="ถูกใจ"
								aria-pressed={feedback[index] === 'up'}
								onclick={() => onfeedback(index, 'up')}
							>
								👍 ถูกใจ
							</button>
							<button
								type="button"
								class={{ active: feedback[index] === 'down' }}
								title="ไม่ชอบคำตอบนี้"
								aria-label="ไม่ถูกใจ"
								aria-pressed={feedback[index] === 'down'}
								onclick={() => onfeedback(index, 'down')}
							>
								👎 ไม่ถูกใจ
							</button>
							{#if readAloudSupported()}
								<button
									type="button"
									class={{ active: speakingId === message.id }}
									title="อ่านออกเสียงคำตอบ"
									aria-label="อ่านออกเสียง"
									aria-pressed={speakingId === message.id}
									onclick={() => toggleSpeak(message)}
								>
									{speakingId === message.id ? '⏹ หยุดอ่าน' : '🔊 อ่านออกเสียง'}
								</button>
							{/if}
						{/if}
					</div>
				</div>
				{#if message.role === 'user'}
					<div class="avatar user" aria-hidden="true">You</div>
				{/if}
			</div>
		{/each}
		{#if busy}
			<div class="chat-row assistant">
				<div class="avatar assistant" aria-hidden="true">W</div>
				<div class="typing-bubble" aria-label="กำลังคิด">
					<span></span><span></span><span></span>
				</div>
			</div>
		{/if}
	</div>
{/if}
