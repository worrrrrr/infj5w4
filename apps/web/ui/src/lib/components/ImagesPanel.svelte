<script lang="ts">
	import { errorText, executeCommand, quoteArg } from '#lib/api.ts';
	import { formatBytes } from '#lib/format.ts';

	let { session = 'web' }: { session?: string } = $props();

	type ImageResult = {
		model: string;
		prompt: string;
		size: string;
		mime: string;
		bytes: number;
		data_url: string;
		revised_prompt?: string;
	};

	const SIZES = ['256x256', '512x512', '1024x1024', '1024x1792', '1792x1024'];

	let promptInput = $state('');
	let modelInput = $state('');
	let sizeInput = $state('1024x1024');
	let busy = $state(false);
	let error = $state<string | null>(null);
	let result = $state<ImageResult | null>(null);

	async function generate(): Promise<void> {
		const prompt = promptInput.trim();
		if (!prompt) {
			error = 'กรุณาใส่ prompt สำหรับสร้างรูป';
			return;
		}
		if (busy) return;
		busy = true;
		error = null;
		try {
			let line = `image generate ${quoteArg(prompt)} --session=${quoteArg(session)} --size=${quoteArg(sizeInput)}`;
			if (modelInput.trim()) line += ` --model=${quoteArg(modelInput.trim())}`;
			const response = await executeCommand(line);
			if (!response.ok || !response.data || typeof response.data !== 'object') {
				error = response.output || 'สร้างรูปไม่สำเร็จ';
				result = null;
				return;
			}
			result = response.data as ImageResult;
		} catch (err) {
			error = errorText(err);
			result = null;
		} finally {
			busy = false;
		}
	}
</script>

<div class="panel-card">
	<div class="panel-label">Image generation (image generate)</div>
	<div class="panel-row" style="margin-top: 6px">
		<input
			type="text"
			class="panel-input mono"
			bind:value={promptInput}
			placeholder="a tiny friendly robot, studio light"
			aria-label="Image prompt"
			onkeydown={(event) => {
				if (event.key === 'Enter') {
					event.preventDefault();
					void generate();
				}
			}}
		/>
	</div>
	<div class="panel-row" style="margin-top: 6px">
		<input
			type="text"
			class="panel-input mono"
			bind:value={modelInput}
			placeholder="model (optional)"
			aria-label="Image model"
		/>
		<select class="panel-input" aria-label="Image size" bind:value={sizeInput}>
			{#each SIZES as option (option)}
				<option value={option}>{option}</option>
			{/each}
		</select>
		<button
			type="button"
			class="panel-btn send-image"
			disabled={busy || !promptInput.trim()}
			aria-label="Generate image"
			onclick={() => void generate()}
		>
			{busy ? '…' : 'Generate'}
		</button>
	</div>
	<p class="muted small" style="margin: 6px 0 0">
		เรียก OpenAI-compatible <span class="mono">/images/generations</span> (b64_json หรือ URL) แล้วแสดงตัวอย่างรูป
	</p>
	{#if error}
		<p class="files-error small" role="alert">{error}</p>
	{/if}
</div>

{#if result}
	<div class="panel-card image-result">
		<img
			class="image-result-img"
			src={result.data_url}
			alt={result.prompt}
			aria-label="Generated image"
		/>
		<div class="image-result-meta browser-meta">
			<span class="badge badge-good">{result.mime}</span>
			<span class="badge">{result.size}</span>
			<span class="muted small mono">{result.model}</span>
			<span class="muted small">{formatBytes(result.bytes)}</span>
		</div>
		{#if result.revised_prompt}
			<p class="muted small" style="margin: 6px 0 0">{result.revised_prompt}</p>
		{/if}
	</div>
{/if}
