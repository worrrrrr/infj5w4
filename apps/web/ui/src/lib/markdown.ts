/** Tiny safe Markdown renderer for the Documents preview panel. */

export function escapeHtml(text: string): string {
	return text
		.replace(/&/g, '&amp;')
		.replace(/</g, '&lt;')
		.replace(/>/g, '&gt;')
		.replace(/"/g, '&quot;')
		.replace(/'/g, '&#39;');
}

function renderInline(text: string): string {
	let out = escapeHtml(text);
	out = out.replace(/`([^`]+)`/g, '<code>$1</code>');
	out = out.replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>');
	out = out.replace(/\[([^\]]+)\]\((https?:\/\/[^\s)]+)\)/g, '<a href="$2" target="_blank" rel="noreferrer noopener">$1</a>');
	return out;
}

export function renderMarkdown(markdown: string): string {
	const lines = markdown.replace(/\r\n?/g, '\n').split('\n');
	const html: string[] = [];
	let index = 0;
	while (index < lines.length) {
		const line = lines[index];
		if (/^\s*```/.test(line)) {
			const lang = line.trim().slice(3).trim();
			const code: string[] = [];
			index += 1;
			while (index < lines.length && !/^\s*```/.test(lines[index])) {
				code.push(lines[index]);
				index += 1;
			}
			index += 1;
			html.push(
				`<pre class="md-code"><code${lang ? ` data-lang="${escapeHtml(lang)}"` : ''}>${escapeHtml(code.join('\n'))}</code></pre>`
			);
			continue;
		}
		const heading = line.match(/^(#{1,6})\s+(.*)$/);
		if (heading) {
			const level = heading[1].length;
			html.push(`<h${level}>${renderInline(heading[2].trim())}</h${level}>`);
			index += 1;
			continue;
		}
		if (/^\s*(-{3,}|\*{3,})\s*$/.test(line)) {
			html.push('<hr />');
			index += 1;
			continue;
		}
		if (/^\s*[-*]\s+/.test(line)) {
			const items: string[] = [];
			while (index < lines.length && /^\s*[-*]\s+/.test(lines[index])) {
				items.push(`<li>${renderInline(lines[index].replace(/^\s*[-*]\s+/, ''))}</li>`);
				index += 1;
			}
			html.push(`<ul>${items.join('')}</ul>`);
			continue;
		}
		if (/^\s*\d+\.\s+/.test(line)) {
			const items: string[] = [];
			while (index < lines.length && /^\s*\d+\.\s+/.test(lines[index])) {
				items.push(`<li>${renderInline(lines[index].replace(/^\s*\d+\.\s+/, ''))}</li>`);
				index += 1;
			}
			html.push(`<ol>${items.join('')}</ol>`);
			continue;
		}
		if (/^\s*>\s?/.test(line)) {
			const quote: string[] = [];
			while (index < lines.length && /^\s*>\s?/.test(lines[index])) {
				quote.push(renderInline(lines[index].replace(/^\s*>\s?/, '')));
				index += 1;
			}
			html.push(`<blockquote>${quote.join('<br />')}</blockquote>`);
			continue;
		}
		if (line.trim() === '') {
			index += 1;
			continue;
		}
		// Table rows: render as a simple preformatted block when detected.
		if (/^\s*\|.*\|\s*$/.test(line)) {
			const rows: string[] = [];
			while (index < lines.length && /^\s*\|.*\|\s*$/.test(lines[index])) {
				const trimmed = lines[index].trim();
				index += 1;
				if (/^\|[\s:|-]+\|$/.test(trimmed)) continue;
				const cells = trimmed
					.slice(1, -1)
					.split('|')
					.map((cell) => renderInline(cell.trim()));
				rows.push(`<div class="md-row">${cells.map((cell) => `<span>${cell}</span>`).join('')}</div>`);
			}
			html.push(`<div class="md-table">${rows.join('')}</div>`);
			continue;
		}
		const paragraph: string[] = [];
		while (
			index < lines.length &&
			lines[index].trim() !== '' &&
			!/^(#{1,6})\s+/.test(lines[index]) &&
			!/^\s*```/.test(lines[index]) &&
			!/^\s*[-*]\s+/.test(lines[index]) &&
			!/^\s*\d+\.\s+/.test(lines[index]) &&
			!/^\s*>\s?/.test(lines[index]) &&
			!/^\s*\|.*\|\s*$/.test(lines[index])
		) {
			paragraph.push(renderInline(lines[index].trim()));
			index += 1;
		}
		html.push(`<p>${paragraph.join(' ')}</p>`);
	}
	return html.join('\n');
}
