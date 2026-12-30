<script lang="ts">
	import { tick } from 'svelte';
	import { errorText, executeCommand, quoteArg } from '#lib/api.ts';
	import type { TerminalLine } from '#lib/types.ts';

	let {
		onrefresh,
		session = 'default'
	}: { onrefresh?: () => Promise<void> | void; session?: string } = $props();

	let terminalInput = $state('');
	let terminalBusy = $state(false);
	let terminalLines = $state<TerminalLine[]>([
		{ id: 'welcome', kind: 'out', text: 'WOR Terminal — พิมพ์คำสั่งแล้วกด Enter (เช่น echo hello)' }
	]);
	let terminalHistory = $state<string[]>([]);
	let terminalHistoryPos = $state(-1);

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
				`run shell.exec ${quoteArg(JSON.stringify({ command }))} --session=${quoteArg(session)}`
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
			await onrefresh?.();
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
</script>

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
		<button type="submit" class="panel-btn" disabled={terminalBusy || !terminalInput.trim()}>Run</button>
	</form>
</div>
