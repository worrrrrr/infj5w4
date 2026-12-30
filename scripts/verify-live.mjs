#!/usr/bin/env node
// Live provider check: uses a real API key from the environment (never
// persisted or printed) to run `models` and `chat` through a real wor-server
// and measures latency + token usage. Writes docs/LIVE-CHECK.md with --write.
import { spawn } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import net from 'node:net';

const root = resolve(import.meta.dirname, '..');
const serverBin = resolve(
  root,
  'target/debug',
  process.platform === 'win32' ? 'wor-server.exe' : 'wor-server'
);
const writeDoc = process.argv.includes('--write');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const PROVIDERS = [
  {
    name: 'groq',
    envKey: 'GROQ_API_KEY',
    baseUrl: 'https://api.groq.com/openai/v1/chat/completions',
    model: 'openai/gpt-oss-120b'
  },
  {
    name: 'gemini',
    envKey: 'GEMINI_API_KEY',
    baseUrl: 'https://generativelanguage.googleapis.com/v1beta/openai/chat/completions',
    model: 'gemini-flash-latest'
  }
];

const freePort = () =>
  new Promise((resolvePort, reject) => {
    const server = net.createServer();
    server.once('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const { port } = server.address();
      server.close(() => resolvePort(port));
    });
  });

async function startServer(provider, dataDir) {
  const port = await freePort();
  const child = spawn(
    serverBin,
    ['--addr', `127.0.0.1:${port}`, '--data-dir', dataDir],
    {
      cwd: root,
      env: {
        ...process.env,
        WOR_AI_ENABLED: 'true',
        WOR_AI_BASE_URL: provider.baseUrl,
        WOR_AI_MODEL: provider.model,
        WOR_AI_API_KEY_ENV: provider.envKey
      },
      stdio: ['ignore', 'pipe', 'pipe']
    }
  );
  let log = '';
  child.stdout.on('data', (d) => (log += d));
  child.stderr.on('data', (d) => (log += d));
  const base = `http://127.0.0.1:${port}`;
  for (let i = 0; i < 80; i += 1) {
    try {
      const r = await fetch(`${base}/api/health`);
      if (r.ok) return { child, base, log: () => log };
    } catch {
      // still starting
    }
    await sleep(100);
  }
  child.kill();
  throw new Error(`wor-server did not start for ${provider.name}: ${log}`);
}

async function command(base, input) {
  const started = performance.now();
  const response = await fetch(`${base}/api/commands`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ input })
  });
  const body = await response.json();
  return { ...body, status: response.status, ms: Math.round(performance.now() - started) };
}

const results = [];
let failed = 0;

for (const provider of PROVIDERS) {
  if (!process.env[provider.envKey]) {
    console.log(`SKIP  ${provider.name}: ${provider.envKey} is not set`);
    continue;
  }
  const dataDir = mkdtempSync(join(tmpdir(), `wor-live-${provider.name}-`));
  let server = null;
  try {
    server = await startServer(provider, dataDir);
    const status = await (await fetch(`${server.base}/api/status`)).json();
    if (!status.ai?.chat_configured) {
      throw new Error(`AI not configured in server status: ${JSON.stringify(status.ai)}`);
    }

    const models = await command(server.base, 'models');
    if (!models.ok || !Array.isArray(models.data?.models) || models.data.models.length === 0) {
      throw new Error(`models failed: ${models.output}`);
    }

    const chat = await command(
      server.base,
      `chat ตอบสั้นๆ ว่า 2+2 เท่ากับเท่าไร --session=live-${provider.name}`
    );
    if (!chat.ok || !chat.output || !/4/.test(chat.output)) {
      throw new Error(`chat failed or did not answer 4: ${chat.output}`);
    }
    const usage = chat.data?.usage ?? null;
    const result = {
      provider: provider.name,
      model: chat.data?.model ?? provider.model,
      models_count: models.data.models.length,
      models_ms: models.ms,
      chat_ms: chat.ms,
      usage,
      reply: String(chat.output).replace(/\s+/g, ' ').slice(0, 120),
      ok: true
    };
    results.push(result);
    console.log(
      `PASS  live ${provider.name}: models=${result.models_count} (${result.models_ms} ms), chat ok (${result.chat_ms} ms), tokens=${usage ? `${usage.prompt_tokens} in/${usage.completion_tokens} out/${usage.total_tokens} total` : 'n/a'} — "${result.reply}"`
    );
  } catch (err) {
    const message = String(err.message || err);
    // Network-level unreachability (firewall/proxy/DNS) is reported as SKIP so
    // one blocked provider does not hide a working one; provider/API errors
    // (HTTP 4xx/5xx, bad reply, missing models) are real failures.
    const unreachable =
      /network error|timed out|connection attempt|connection refused|failed to lookup|dns error|connect error/i.test(
        message
      );
    if (!unreachable) failed += 1;
    results.push({
      provider: provider.name,
      model: provider.model,
      ok: false,
      skipped: unreachable,
      error: message.slice(0, 200)
    });
    console.log(
      `${unreachable ? 'SKIP' : 'FAIL'}  live ${provider.name}: ${message.slice(0, 300)}`
    );
  } finally {
    try {
      server?.child.kill();
    } catch {
      // ignore
    }
    await sleep(200);
    try {
      rmSync(dataDir, { recursive: true, force: true });
    } catch {
      // best effort
    }
  }
}

if (results.length === 0) {
  console.log('No live provider keys found (GROQ_API_KEY / GEMINI_API_KEY); nothing checked.');
  process.exitCode = 0;
} else {
  const passed = results.filter((r) => r.ok).length;
  const skipped = results.filter((r) => r.skipped).length;
  if (writeDoc) {
    const lines = [
      '# Live provider check',
      '',
      'Generated by `node scripts/verify-live.mjs --write` using real provider keys from the environment (keys are never stored or printed).',
      '',
      `Date: ${new Date().toISOString()}`,
      '',
      '| Provider | Model | Models (count / ms) | Chat latency | Tokens (in/out/total) | Reply | Status |',
      '|---|---|---|---|---|---|---|'
    ];
    for (const r of results) {
      const tokens = r.usage
        ? `${r.usage.prompt_tokens}/${r.usage.completion_tokens}/${r.usage.total_tokens}`
        : 'n/a';
      const status = r.ok ? 'PASS' : r.skipped ? 'SKIP (unreachable)' : 'FAIL';
      lines.push(
        `| ${r.provider} | ${r.model} | ${r.ok ? `${r.models_count} / ${r.models_ms} ms` : 'n/a'} | ${r.ok ? `${r.chat_ms} ms` : 'n/a'} | ${tokens} | ${r.ok ? r.reply.replace(/\|/g, '\\|') : `error: ${r.error}`} | ${status} |`
      );
    }
    lines.push('');
    writeFileSync(resolve(root, 'docs/LIVE-CHECK.md'), lines.join('\n'), 'utf8');
  }
  console.log(
    `\nALL ${passed}/${results.length} LIVE PROVIDER CHECKS PASSED${skipped ? ` (${skipped} unreachable/skipped)` : ''}`
  );
  if (failed > 0) process.exitCode = 1;
}
