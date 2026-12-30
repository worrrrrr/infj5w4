import { quoteArg } from './api';
import type { ChatAttachment, ChatMode } from './types';

export function formatBytes(size: number | null | undefined): string {
	if (size === null || size === undefined) return '';
	if (size < 1024) return `${size} B`;
	if (size < 1024 * 1024) return `${(size / 1024).toFixed(1)} KB`;
	return `${(size / (1024 * 1024)).toFixed(1)} MB`;
}

/** Parent directory of a POSIX-style workspace-relative path. */
export function parentPath(path: string): string {
	const parts = path.split('/').filter(Boolean);
	parts.pop();
	return parts.join('/');
}

/** Model ids shown in the composer: provider catalog + configured/selected fallbacks. */
export function buildModelOptions(catalog: string[], configured: string | null | undefined, selected: string): string[] {
	const options = [...catalog];
	if (configured && !options.includes(configured)) options.unshift(configured);
	if (selected && selected !== 'rules' && !options.includes(selected)) options.push(selected);
	return options;
}

export function composerPlaceholder(mode: ChatMode, model: string): string {
	if (mode === 'plan') return 'อธิบายงานเพื่อสร้างแผนก่อนลงมือ… (Plan mode)';
	if (mode === 'chat') {
		return model === 'rules'
			? 'โหมด Chat ต้องตั้งค่า AI ก่อน — เลือก Model หรือตั้งค่า ai.base_url / ai.model'
			: `คุยกับ ${model}…`;
	}
	return 'Ask WOR anything… เช่น calculate 6 * 7 หรือ moon phase on 2024-04-08';
}

/** Build the WOR command line for a workspace chat submission. */
export function buildChatCommand(
	mode: ChatMode,
	goal: string,
	session: string,
	model: string,
	effort: string
): string {
	const command = mode === 'plan' ? 'plan' : mode === 'chat' ? 'chat' : 'ask';
	let line = `${command} ${quoteArg(goal)} --session=${quoteArg(session)}`;
	if (command === 'chat') {
		if (model && model !== 'rules') line += ` --model=${quoteArg(model)}`;
		if (effort && effort !== 'auto') line += ` --effort=${quoteArg(effort)}`;
	}
	return line;
}

/** Image data URLs from attachments (for vision content parts). */
export function imageAttachmentUrls(attachments: ChatAttachment[]): string[] {
	return attachments
		.filter((item) => item.kind === 'image' && item.dataUrl)
		.map((item) => item.dataUrl as string);
}

/** Expand attached text files into the prompt sent to WOR, plus the text shown in the bubble. */
export function buildAttachedMessage(
	goal: string,
	attachments: ChatAttachment[]
): { goal: string; display: string } {
	if (attachments.length === 0) return { goal, display: goal };
	const names = attachments
		.map((item) => `${item.kind === 'image' ? '🖼' : '📎'} ${item.name}`)
		.join('  ');
	const textAttachments = attachments.filter((item) => item.kind !== 'image');
	const goalWithFiles =
		textAttachments.length === 0
			? goal
			: `${goal}\n\n${textAttachments
					.map((item) => `[Attached file: ${item.name}]\n${item.content}`)
					.join('\n\n')}`;
	return { goal: goalWithFiles, display: `${goal}\n${names}` };
}
