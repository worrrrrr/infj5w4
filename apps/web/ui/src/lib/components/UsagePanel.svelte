<script lang="ts">
	import { onMount } from 'svelte';
	import { errorText, executeCommand } from '#lib/api.ts';

	type UsageTotals = {
		requests: number;
		prompt_tokens: number;
		completion_tokens: number;
		total_tokens: number;
	};
	type UsageSession = UsageTotals & {
		session: string;
		title?: string | null;
		last_used_ms?: number | null;
		estimated_cost_usd: number;
	};
	type UsageModel = UsageTotals & {
		model: string;
		priced: boolean;
		prompt_usd_per_million: number;
		completion_usd_per_million: number;
		estimated_cost_usd: number;
	};
	type UsageDaily = UsageTotals & { date: string; estimated_cost_usd: number };
	type UsageSummary = UsageTotals & {
		scope?: string | null;
		estimated_cost_usd: number;
		average_tokens_per_request: number;
		currency: string;
		pricing_note: string;
		sessions: UsageSession[];
		models: UsageModel[];
		daily: UsageDaily[];
		generated_at_ms: number;
	};

	let { onrefresh }: { onrefresh?: () => Promise<void> | void } = $props();

	let summary = $state<UsageSummary | null>(null);
	let loading = $state(false);
	let error = $state<string | null>(null);

	async function loadUsage(): Promise<void> {
		loading = true;
		error = null;
		try {
			const response = await executeCommand('usage summary');
			if (!response.ok || !response.data || typeof response.data !== 'object') {
				error = response.output || 'โหลด usage summary ไม่สำเร็จ';
				summary = null;
				return;
			}
			summary = response.data as UsageSummary;
		} catch (err) {
			error = errorText(err);
		} finally {
			loading = false;
		}
	}

	function barPercent(tokens: number): number {
		const max = Math.max(1, ...(summary?.daily ?? []).map((day) => day.total_tokens));
		return Math.max(3, Math.round((tokens / max) * 100));
	}

	onMount(() => {
		void loadUsage();
	});
</script>

<div class="panel-card">
	<div class="panel-row">
		<div class="panel-label" style="margin-bottom: 0">Token usage &amp; cost analytics (usage summary)</div>
		<span style="flex: 1"></span>
		<button
			type="button"
			class="panel-btn"
			disabled={loading}
			aria-label="Refresh usage"
			onclick={() => void loadUsage()}
		>
			{loading ? '…' : 'Refresh'}
		</button>
	</div>
	<p class="muted small" style="margin: 6px 0 0">
		รวม token จาก metadata ของทุก session (requests / prompt / completion / total) และประเมินค่าใช้จ่ายจากราคา built-in (USD ต่อ 1M tokens)
	</p>
	{#if error}
		<p class="files-error small" role="alert">{error}</p>
	{/if}
</div>

{#if summary}
	<div
		class="usage-summary"
		aria-label="Usage summary"
		data-requests={summary.requests}
		data-total-tokens={summary.total_tokens}
		data-sessions={summary.sessions.length}
		data-models={summary.models.length}
	>
		<div class="usage-cards">
			<div class="usage-card">
				<span class="muted small">Requests</span>
				<strong class="usage-requests">{summary.requests}</strong>
			</div>
			<div class="usage-card">
				<span class="muted small">Prompt tokens</span>
				<strong>{summary.prompt_tokens}</strong>
			</div>
			<div class="usage-card">
				<span class="muted small">Completion tokens</span>
				<strong>{summary.completion_tokens}</strong>
			</div>
			<div class="usage-card">
				<span class="muted small">Total tokens</span>
				<strong class="usage-total">{summary.total_tokens}</strong>
				<span class="muted small">avg {summary.average_tokens_per_request.toFixed(1)} / req</span>
			</div>
			<div class="usage-card">
				<span class="muted small">Estimated cost ({summary.currency})</span>
				<strong class="usage-cost">${summary.estimated_cost_usd.toFixed(6)}</strong>
			</div>
		</div>

		<div class="panel-card">
			<div class="panel-label">Daily usage ({summary.daily.length})</div>
			{#if summary.daily.length === 0}
				<p class="muted small" style="margin: 8px 0 0">ยังไม่มี token usage ใน session</p>
			{:else}
				{#each summary.daily as day (day.date)}
					<div class="usage-daily-row">
						<span class="mono usage-date">{day.date}</span>
						<span>{day.requests} req</span>
						<span>{day.prompt_tokens}/{day.completion_tokens} = {day.total_tokens} tokens</span>
						<span class="mono">${day.estimated_cost_usd.toFixed(6)}</span>
						<div class="usage-bar" aria-hidden="true">
							<span style={`width: ${barPercent(day.total_tokens)}%`}></span>
						</div>
					</div>
				{/each}
			{/if}
		</div>

		<div class="panel-card">
			<div class="panel-label">Sessions ({summary.sessions.length})</div>
			{#if summary.sessions.length === 0}
				<p class="muted small" style="margin: 8px 0 0">ยังไม่มี session ที่มี usage</p>
			{:else}
				{#each summary.sessions as item (item.session)}
					<div class="usage-session-row">
						<span class="mono usage-session-name">{item.session}</span>
						<span>{item.requests} req</span>
						<span>{item.prompt_tokens}/{item.completion_tokens} = {item.total_tokens} tokens</span>
						<span class="mono">${item.estimated_cost_usd.toFixed(6)}</span>
					</div>
				{/each}
			{/if}
		</div>

		<div class="panel-card">
			<div class="panel-label">Models ({summary.models.length})</div>
			{#if summary.models.length === 0}
				<p class="muted small" style="margin: 8px 0 0">ยังไม่มี model usage</p>
			{:else}
				{#each summary.models as item (item.model)}
					<div class="usage-model-row">
						<span class="mono usage-model-name">{item.model}</span>
						<span>{item.requests} req</span>
						<span>{item.total_tokens} tokens</span>
						<span class="muted small">
							{item.priced
								? `$${item.prompt_usd_per_million}/$${item.completion_usd_per_million} per 1M`
								: 'unpriced'}
						</span>
						<span class="mono">${item.estimated_cost_usd.toFixed(6)}</span>
					</div>
				{/each}
			{/if}
		</div>

		<p class="muted small" style="margin: 8px 0 0">{summary.pricing_note}</p>
	</div>
{/if}
