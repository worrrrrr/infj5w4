#!/usr/bin/env node
// End-to-end checker for the WOR workspace: spawns a real wor-server process,
// a mock OpenAI-compatible provider, and asserts each feature step by step.
import { spawn, execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { createServer } from 'node:http';
import { mkdtempSync, mkdirSync, rmSync, existsSync, writeFileSync, readFileSync, readdirSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import net from 'node:net';

const root = resolve(import.meta.dirname, '..');
const serverBin = resolve(
  root,
  'target/debug',
  process.platform === 'win32' ? 'wor-server.exe' : 'wor-server'
);
const staticDir = resolve(root, 'apps/web/ui/build');

if (!existsSync(serverBin)) {
  console.error(`Missing ${serverBin}; run: cargo build -p wor-web --bin wor-server`);
  process.exit(2);
}

const freePort = () =>
  new Promise((resolvePort, reject) => {
    const s = net.createServer();
    s.once('error', reject);
    s.listen(0, '127.0.0.1', () => {
      const { port } = s.address();
      s.close(() => resolvePort(port));
    });
  });

const mockProvider = createServer((req, res) => {
  let body = '';
  req.on('data', (chunk) => (body += chunk));
  req.on('end', () => {
    if (req.method === 'GET' && req.url === '/auto') {
      const html =
        '<!doctype html><html><head><title>Automation Verify</title></head><body><h1 id="head">Headless automation</h1><input id="name" /><button id="go" onclick="document.getElementById(\'out\').textContent = \'hello \' + document.getElementById(\'name\').value">Go</button><div id="out">idle</div><script>window.__loaded = true;</script></body></html>';
      res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
      res.end(html);
      return;
    }
    if (req.method === 'GET' && req.url === '/generated.png') {
      res.writeHead(200, { 'Content-Type': 'image/png' });
      res.end(Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3, 4]));
      return;
    }
    if (req.method === 'GET' && req.url === '/update-artifact.bin') {
      const artifact = Buffer.from('WOR update artifact\n');
      res.writeHead(200, {
        'Content-Type': 'application/octet-stream',
        'Content-Length': artifact.length
      });
      res.end(artifact);
      return;
    }
    if (req.method === 'GET' && req.url === '/plugins/math-pack.json') {
      const manifest =
        '{"name":"math-pack","version":"1.0.0","description":"Marketplace math helper","commands":{"pack-eval":"run math.evaluate expression={args}"}}';
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(manifest);
      return;
    }
    if (req.method === 'GET' && req.url === '/plugins/bad-pack.json') {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(
        '{"name":"bad-pack","version":"1.0.0","description":"Tampered","commands":{"badeval":"run math.evaluate expression=1"}}'
      );
      return;
    }
    if (req.method === 'GET' && req.url === '/plugin-registry.json') {
      const manifest =
        '{"name":"math-pack","version":"1.0.0","description":"Marketplace math helper","commands":{"pack-eval":"run math.evaluate expression={args}"}}';
      const sha = createHash('sha256').update(manifest).digest('hex');
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(
        JSON.stringify({
          name: 'verify-registry',
          version: '1.0.0',
          plugins: [
            {
              name: 'math-pack',
              version: '1.0.0',
              description: 'Marketplace math helper',
              tags: ['math'],
              manifest_url: '/plugins/math-pack.json',
              sha256: sha
            },
            {
              name: 'bad-pack',
              version: '1.0.0',
              description: 'Tampered checksum',
              tags: ['demo'],
              manifest_url: '/plugins/bad-pack.json',
              sha256: '0'.repeat(64)
            }
          ]
        })
      );
      return;
    }
    if (req.method === 'GET' && req.url === '/release.json') {
      const artifact = Buffer.from('WOR update artifact\n');
      const sha = createHash('sha256').update(artifact).digest('hex');
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(
        JSON.stringify({
          version: '9.9.9',
          channel: 'stable',
          notes: 'verify update release',
          url: 'update-artifact.bin',
          sha256: sha,
          size: artifact.length
        })
      );
      return;
    }
    if (req.method === 'GET' && req.url === '/uptodate.json') {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ version: '0.0.9', channel: 'beta' }));
      return;
    }
    if (req.method === 'GET' && req.url === '/mismatch.json') {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(
        JSON.stringify({
          version: '9.9.9',
          url: 'update-artifact.bin',
          sha256: '0'.repeat(64)
        })
      );
      return;
    }
    if (req.method === 'GET' && req.url === '/page') {
      const html =
        '<!doctype html><html><head><title>WOR Verify Page</title><style>.x{color:red}</style></head><body><h1>Hello browser</h1><script>window.__evil = true</script><p>fetched by backend</p></body></html>';
      res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
      res.end(html);
      return;
    }
    if (req.method === 'GET' && req.url === '/.well-known/oauth-authorization-server') {
      const origin = `http://${req.headers.host}`;
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(
        JSON.stringify({
          issuer: origin,
          authorization_endpoint: `${origin}/authorize`,
          token_endpoint: `${origin}/token`,
          registration_endpoint: `${origin}/register`,
          scopes_supported: ['mcp:echo']
        })
      );
      return;
    }
    if (req.method === 'POST' && req.url === '/register') {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(
        JSON.stringify({ client_id: 'verify-oauth-client', client_secret: 'verify-oauth-secret' })
      );
      return;
    }
    if (req.method === 'POST' && req.url === '/token') {
      const form = new URLSearchParams(body);
      if (form.get('grant_type') === 'refresh_token') {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(
          JSON.stringify({
            access_token: 'verify-oauth-token-2',
            refresh_token: 'verify-oauth-refresh-2',
            token_type: 'Bearer',
            expires_in: 3600,
            scope: 'mcp:echo'
          })
        );
        return;
      }
      if (
        form.get('grant_type') !== 'authorization_code' ||
        form.get('code') !== 'verify-code-123' ||
        form.get('client_id') !== 'verify-oauth-client' ||
        form.get('client_secret') !== 'verify-oauth-secret' ||
        String(form.get('code_verifier') ?? '').length < 43
      ) {
        res.writeHead(400, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ error: 'invalid_grant' }));
        return;
      }
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(
        JSON.stringify({
          access_token: 'verify-oauth-token',
          refresh_token: 'verify-oauth-refresh-1',
          token_type: 'Bearer',
          expires_in: 3600,
          scope: 'mcp:echo'
        })
      );
      return;
    }
    if (req.method === 'POST' && (req.url === '/mcp' || req.url === '/mcp-oauth')) {
      if (
        req.url === '/mcp-oauth' &&
        !['Bearer verify-oauth-token', 'Bearer verify-oauth-token-2'].includes(
          req.headers.authorization
        )
      ) {
        res.writeHead(401, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ error: 'missing bearer token' }));
        return;
      }
      let rpc = {};
      try {
        rpc = JSON.parse(body);
      } catch {
        res.writeHead(400).end();
        return;
      }
      const send = (payload, status = 200, headers = {}) => {
        const text = payload === null ? '' : JSON.stringify(payload);
        res.writeHead(status, {
          'Content-Type': 'application/json',
          'Content-Length': Buffer.byteLength(text),
          ...headers
        });
        res.end(text);
      };
      if (rpc.method === 'initialize') {
        send(
          {
            jsonrpc: '2.0',
            id: rpc.id,
            result: {
              protocolVersion: '2025-03-26',
              capabilities: { tools: {} },
              serverInfo: { name: 'verify-mcp', version: '1.0' }
            }
          },
          200,
          { 'Mcp-Session-Id': 'verify-mcp-session' }
        );
      } else if (rpc.method === 'notifications/initialized') {
        send(null, 202);
      } else if (rpc.method === 'tools/list') {
        send({
          jsonrpc: '2.0',
          id: rpc.id,
          result: {
            tools: [
              { name: 'echo', description: 'Echo text', inputSchema: { type: 'object' } }
            ]
          }
        });
      } else if (rpc.method === 'tools/call') {
        const text = rpc.params?.arguments?.text ?? '';
        send({
          jsonrpc: '2.0',
          id: rpc.id,
          result: { content: [{ type: 'text', text: `mcp echo: ${text}` }] }
        });
      } else {
        send({ jsonrpc: '2.0', id: rpc.id ?? null, error: { code: -32601, message: 'method not found' } });
      }
      return;
    }
    if (req.headers.authorization !== 'Bearer verify-secret') {
      res.writeHead(401, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ error: { message: 'bad api key' } }));
      return;
    }
    if (req.method === 'GET' && req.url === '/v1/models') {
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(
        JSON.stringify({
          data: [{ id: 'verify-model' }, { id: 'verify-alt-model' }, { id: 'alpha-model' }]
        })
      );
      return;
    }
    if (req.method === 'POST' && req.url === '/v1/images/generations') {
      let parsed = {};
      try {
        parsed = JSON.parse(body);
      } catch {
        // ignored
      }
      const prompt = String(parsed.prompt ?? '');
      const sendJson = (status, payload) => {
        res.writeHead(status, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify(payload));
      };
      if (prompt.startsWith('fail')) {
        sendJson(400, { error: { message: 'content policy' } });
        return;
      }
      if (prompt.startsWith('url')) {
        sendJson(200, {
          data: [{ url: `http://${req.headers.host}/generated.png` }]
        });
        return;
      }
      const png = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3, 4]);
      sendJson(200, {
        data: [
          {
            b64_json: png.toString('base64'),
            revised_prompt: `${parsed.prompt} (revised)`
          }
        ]
      });
      return;
    }
    if (req.method === 'POST' && req.url === '/v1/audio/transcriptions') {
      const bodyText = String(body);
      if (bodyText.includes('filename="fail.wav"')) {
        res.writeHead(400, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ error: { message: 'unsupported audio' } }));
        return;
      }
      const modelMatch = bodyText.match(/name="model"\r?\n\r?\n([^\r\n]+)/);
      const langMatch = bodyText.match(/name="language"\r?\n\r?\n([^\r\n]+)/);
      if (!bodyText.includes('name="file"') || !modelMatch) {
        res.writeHead(400, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ error: { message: 'missing multipart fields' } }));
        return;
      }
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(
        JSON.stringify({
          text: `voice-verify: model=${modelMatch[1]} lang=${langMatch?.[1] ?? 'none'}`
        })
      );
      return;
    }
    if (req.method === 'POST' && req.url === '/v1/embeddings') {
      let parsed = {};
      try {
        parsed = JSON.parse(body);
      } catch {
        // ignored
      }
      if (parsed.model !== 'embed-verify' || !Array.isArray(parsed.input)) {
        res.writeHead(400, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ error: { message: 'bad embeddings request' } }));
        return;
      }
      const data = parsed.input.map((input, index) => {
        const text = String(input);
        let embedding;
        if (parsed.input.length === 1 && text === 'describe image') {
          embedding = [1, 0, 0];
        } else if (text.includes('describe image') || text.includes('two images')) {
          embedding = [0.9, 0.1, 0];
        } else {
          embedding = [0.2, 0.9, 0];
        }
        return { index, embedding };
      });
      res.writeHead(200, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ data, model: parsed.model }));
      return;
    }
    if (req.url !== '/v1/chat/completions') {
      res.writeHead(404).end();
      return;
    }
    const parsed = JSON.parse(body);
    if (parsed.model !== 'verify-model' && parsed.model !== 'verify-alt-model') {
      res.writeHead(400, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ error: { message: 'unexpected model' } }));
      return;
    }
    const lastMessage = parsed.messages?.[parsed.messages.length - 1];
    let last = '';
    const imageParts = [];
    if (Array.isArray(lastMessage?.content)) {
      for (const part of lastMessage.content) {
        if (part?.type === 'text') last += part.text ?? '';
        if (part?.type === 'image_url') imageParts.push(part.image_url?.url ?? '');
      }
    } else {
      last = lastMessage?.content ?? '';
    }
    if (
      imageParts.length > 0 &&
      imageParts.some((url) => !/^data:image\/[a-z0-9+.-]+;base64,/.test(String(url)))
    ) {
      res.writeHead(400, { 'Content-Type': 'application/json' });
      res.end(JSON.stringify({ error: { message: 'invalid image data url' } }));
      return;
    }
    const systemText = String(parsed.messages?.[0]?.content ?? '');
    let content = systemText.includes('team reviewer')
      ? 'reviewer-ok: all members reviewed'
      : imageParts.length > 0
        ? `mock-vision(${imageParts.length}): ${last}`
        : `mock-ai: ${last}`;
    if (parsed.model === 'verify-alt-model') {
      if (parsed.reasoning_effort !== 'high') {
        res.writeHead(400, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ error: { message: 'missing reasoning_effort' } }));
        return;
      }
      content = `mock-alt(high): ${last}`;
    }
    res.writeHead(200, { 'Content-Type': 'application/json' });
    res.end(
      JSON.stringify({
        choices: [
          {
            message: {
              role: 'assistant',
              content
            }
          }
        ],
        usage: { prompt_tokens: 12, completion_tokens: 5, total_tokens: 17 }
      })
    );
  });
});

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function main() {
  const providerPort = await freePort();
  await new Promise((r) => mockProvider.listen(providerPort, '127.0.0.1', r));
  const port = await freePort();
  const dataDir = mkdtempSync(join(tmpdir(), 'wor-verify-'));
  const base = `http://127.0.0.1:${port}`;
  const server = spawn(
    serverBin,
    ['--addr', `127.0.0.1:${port}`, '--data-dir', dataDir, '--static-dir', staticDir],
    {
      cwd: root,
      env: {
        ...process.env,
        WOR_AI_ENABLED: 'true',
        WOR_AI_BASE_URL: `http://127.0.0.1:${providerPort}/v1/chat/completions`,
        WOR_AI_MODEL: 'verify-model',
        WOR_AI_API_KEY_ENV: 'WOR_VERIFY_KEY',
        WOR_VERIFY_KEY: 'verify-secret'
      },
      stdio: ['ignore', 'pipe', 'pipe']
    }
  );
  let serverLog = '';
  server.stdout.on('data', (d) => (serverLog += d));
  server.stderr.on('data', (d) => (serverLog += d));

  const steps = [];
  const timings = [];
  let lastCommandMs = 0;
  const check = (name, ok, detail = '') => {
    steps.push({ name, ok, detail });
    timings.push({ name, ms: lastCommandMs });
    lastCommandMs = 0;
    console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}${detail ? ` - ${detail}` : ''}`);
    if (!ok) throw new Error(`step failed: ${name} ${detail}`);
  };
  const command = async (input) => {
    const started = performance.now();
    const response = await fetch(`${base}/api/commands`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ input })
    });
    const body = await response.json();
    lastCommandMs = Math.round(performance.now() - started);
    return { status: response.status, ...body };
  };

  // Minimal SSE reader over fetch streaming (used for collaboration checks).
  const openSse = async (path) => {
    const controller = new AbortController();
    const response = await fetch(`${base}${path}`, {
      signal: controller.signal,
      headers: { Accept: 'text/event-stream' }
    });
    const reader = response.body.getReader();
    const decoder = new TextDecoder();
    const events = [];
    let buffer = '';
    let closed = false;
    let cursor = 0;
    const pump = (async () => {
      try {
        while (!closed) {
          const { value, done } = await reader.read();
          if (done) break;
          buffer += decoder.decode(value, { stream: true });
          let index;
          while ((index = buffer.indexOf('\n\n')) >= 0) {
            const block = buffer.slice(0, index);
            buffer = buffer.slice(index + 2);
            let event = '';
            const dataLines = [];
            for (const line of block.split('\n')) {
              if (line.startsWith('event: ')) event = line.slice(7).trim();
              else if (line.startsWith('data: ')) dataLines.push(line.slice(6));
            }
            if (event && dataLines.length > 0) {
              try {
                events.push({ event, data: JSON.parse(dataLines.join('\n')) });
              } catch {
                // ignore malformed data blocks
              }
            }
          }
        }
      } catch {
        // aborted by close()
      }
    })();
    const waitFor = async (name, predicate = () => true, timeoutMs = 8000) => {
      const deadline = Date.now() + timeoutMs;
      while (Date.now() < deadline) {
        for (let index = cursor; index < events.length; index += 1) {
          const item = events[index];
          if (item.event === name && predicate(item.data)) {
            cursor = index + 1;
            return item.data;
          }
        }
        await sleep(25);
      }
      throw new Error(`timed out waiting for SSE event '${name}' (seen: ${events.map((e) => e.event).join(',')})`);
    };
    return {
      response,
      events,
      waitFor,
      close: () => {
        closed = true;
        controller.abort();
        void pump;
      }
    };
  };

  try {
    let ready = false;
    for (let i = 0; i < 60; i += 1) {
      try {
        const r = await fetch(`${base}/api/health`);
        if (r.ok) {
          ready = true;
          break;
        }
      } catch {
        // server still starting
      }
      await sleep(150);
    }
    check('server boots and /api/health responds', ready);

    const status = await (await fetch(`${base}/api/status`)).json();
    check(
      'status reports 5 healthy embedded backends',
      status.backends.healthy === 5 && status.backends.total === 5,
      JSON.stringify(status.backends)
    );
    check(
      'AI chat provider is configured and detected',
      status.ai.chat_configured === true && status.ai.model === 'verify-model',
      JSON.stringify(status.ai)
    );

    // Concurrent static/API requests: regression check for Windows non-blocking socket bug.
    const concurrent = await Promise.all(
      Array.from({ length: 24 }, (_, i) =>
        fetch(i % 2 ? `${base}/` : `${base}/api/status`).then((r) => r.status)
      )
    );
    check(
      '24 concurrent requests succeed (no 400/reset)',
      concurrent.every((s) => s === 200),
      concurrent.join(',')
    );

    const home = await (await fetch(`${base}/`)).text();
    check('static UI index.html is served', home.includes('<!doctype html>') && home.includes('_app/'));
    const assetPaths = [...home.matchAll(/(?:href|src)="(\/_app\/[^"]+)"/g)].map((m) => m[1]);
    const assetStatuses = await Promise.all(assetPaths.map((p) => fetch(`${base}${p}`).then((r) => r.status)));
    check('all initial UI assets load', assetStatuses.length > 0 && assetStatuses.every((s) => s === 200), assetPaths.length + ' assets');

    const caps = await (await fetch(`${base}/api/capabilities`)).json();
    const astro = caps.filter((c) => c.capability.startsWith('astro.')).map((c) => c.capability);
    check(
      'capabilities include detailed reading',
      ['astro.reading', 'astro.bazi', 'astro.vedic', 'astro.western', 'astro.humandesign'].every((c) => astro.includes(c)),
      astro.join(', ')
    );

    const reading = await command(
      'run astro.reading {"date":"1992-08-08","time":"16:49","city":"ยะลา","gender":"male"}'
    );
    check(
      'astro.reading computes Yala chart from date+time+city',
      reading.ok &&
        reading.data.output.utc === '1992-08-08T09:49:00Z' &&
        reading.data.output.location.city === 'Yala, Thailand' &&
        reading.data.output.sections.length === 4,
      `${reading.data?.output?.utc} ${reading.data?.output?.location?.city}`
    );

    const math = await command('run math.evaluate expression=6*7');
    check('rule path: math.evaluate returns 42', math.ok && math.output === '42', math.output);

    // Plan review workflow: plan -> approve/reject.
    const planned = await command('plan calculate 2+2 --session=verify-review');
    check(
      'plan creates a pending plan without executing it',
      planned.ok &&
        planned.data?.steps?.length === 1 &&
        planned.data?.steps?.[0]?.capability === 'math.evaluate' &&
        planned.output.includes('Plan (rules planner, 1 step)'),
      planned.output
    );
    const approved = await command('approve --session=verify-review');
    check(
      'approve executes the reviewed plan',
      approved.ok &&
        approved.data?.ok === true &&
        approved.data?.plan?.goal === 'calculate 2+2' &&
        approved.output.includes('succeeded: 4'),
      approved.output
    );
    const consumed = await command('approve --session=verify-review');
    check(
      'approve consumes the pending plan',
      !consumed.ok && /no pending plan/.test(consumed.output),
      consumed.output
    );
    const replanned = await command('plan calculate 3*3 --session=verify-review');
    check('plan can be created again for the same session', replanned.ok, replanned.output);
    const rejected = await command('reject --session=verify-review');
    check(
      'reject discards the pending plan',
      rejected.ok && rejected.data?.rejected === true,
      rejected.output
    );
    const afterReject = await command('approve --session=verify-review');
    check(
      'rejected plan cannot be approved',
      !afterReject.ok && /no pending plan/.test(afterReject.output),
      afterReject.output
    );

    // Session permission presets: Read Only / Workspace Write / Full access.
    const permDefault = await command('permission show --session=verify-perm');
    check(
      'permission show defaults to workspace_write',
      permDefault.ok && permDefault.data?.preset === 'workspace_write' && permDefault.data?.is_default === true,
      permDefault.output
    );
    const permList = await command('permission list');
    check(
      'permission list exposes the three presets',
      permList.ok && permList.data?.presets?.length === 3,
      JSON.stringify(permList.data?.presets?.map((preset) => preset.name))
    );
    const permRead = await command('permission set read-only --session=verify-perm');
    check(
      'permission set accepts aliases and stores read_only',
      permRead.ok && permRead.data?.preset === 'read_only',
      permRead.output
    );
    const permShellBlocked = await command(
      'run shell.exec command="echo nope" --session=verify-perm'
    );
    check(
      'read_only blocks shell.exec tool execution',
      !permShellBlocked.ok && /blocked by read_only permission preset/.test(permShellBlocked.output),
      permShellBlocked.output
    );
    const permWriteBlocked = await command(
      'run files.write {"path":"nope.txt","content":"x"} --session=verify-perm'
    );
    check(
      'read_only blocks files.write tool execution',
      !permWriteBlocked.ok && /blocked by read_only permission preset/.test(permWriteBlocked.output),
      permWriteBlocked.output
    );
    const permMathAllowed = await command(
      'run math.evaluate expression=2+2 --session=verify-perm'
    );
    check(
      'read_only still allows math.evaluate',
      permMathAllowed.ok && permMathAllowed.output === '4',
      permMathAllowed.output
    );
    const permNoConfirm = await command('permission set full_access --session=verify-perm');
    check(
      'full_access requires explicit --confirm acknowledgement',
      !permNoConfirm.ok && /--confirm/.test(permNoConfirm.output),
      permNoConfirm.output
    );
    const permConfirmed = await command(
      'permission set full_access --session=verify-perm --confirm'
    );
    check(
      'full_access succeeds with --confirm',
      permConfirmed.ok && permConfirmed.data?.preset === 'full_access',
      permConfirmed.output
    );
    const permReset = await command('permission reset --session=verify-perm');
    check(
      'permission reset restores workspace_write',
      permReset.ok && permReset.data?.removed === true && permReset.data?.preset === 'workspace_write',
      permReset.output
    );
    const permShellAllowed = await command(
      'run shell.exec command="echo permission-ok" --session=verify-perm'
    );
    check(
      'workspace_write allows embedded shell.exec',
      permShellAllowed.ok && JSON.stringify(permShellAllowed.data?.output).includes('permission-ok'),
      permShellAllowed.output.slice(0, 80)
    );

    // Tool-level approvals: Ask mode holds mutating tools until allow/deny.
    const apprDefault = await command('approvals mode --session=verify-appr');
    check(
      'approvals mode defaults to auto',
      apprDefault.ok && apprDefault.data?.mode === 'auto',
      apprDefault.output
    );
    const apprAsk = await command('approvals mode ask --session=verify-appr');
    check(
      'approvals mode switches session to ask',
      apprAsk.ok && apprAsk.data?.mode === 'ask',
      apprAsk.output
    );
    const apprMath = await command('run math.evaluate expression=2+2 --session=verify-appr');
    check(
      'ask mode does not gate non-mutating math.evaluate',
      apprMath.ok && apprMath.output === '4',
      apprMath.output
    );
    const apprPending = await command(
      'run shell.exec command="echo approved-check" --session=verify-appr'
    );
    check(
      'ask mode holds shell.exec as a pending approval request',
      !apprPending.ok &&
        /approval required/.test(apprPending.output) &&
        apprPending.data?.approval?.status === 'pending' &&
        apprPending.data?.approval?.capability === 'shell.exec' &&
        String(apprPending.data?.approval?.id).startsWith('apr-'),
      apprPending.output
    );
    const apprId = apprPending.data?.approval?.id;
    const apprList = await command('approvals list --session=verify-appr');
    check(
      'approvals list shows the pending request',
      apprList.ok &&
        apprList.data?.some((item) => item.id === apprId && item.status === 'pending'),
      apprList.output
    );
    const apprAllowed = await command(`approvals allow ${apprId}`);
    check(
      'approvals allow executes the held tool and records output',
      apprAllowed.ok &&
        apprAllowed.output.includes('approved-check') &&
        apprAllowed.data?.approval?.status === 'allowed' &&
        apprAllowed.data?.approval?.result_ok === true,
      apprAllowed.output.slice(0, 120)
    );
    const apprDenyInput = JSON.stringify({
      path: 'approval-denied.txt',
      content: 'should not be written',
      root: dataDir
    });
    const apprDenyPending = await command(
      `run files.write ${apprDenyInput} --session=verify-appr`
    );
    check(
      'ask mode holds files.write as a pending approval request',
      !apprDenyPending.ok &&
        apprDenyPending.data?.approval?.capability === 'files.write' &&
        apprDenyPending.data?.approval?.status === 'pending',
      apprDenyPending.output
    );
    const apprDenyId = apprDenyPending.data?.approval?.id;
    const apprDenied = await command(`approvals deny ${apprDenyId}`);
    check(
      'approvals deny marks the request denied',
      apprDenied.ok && apprDenied.data?.approval?.status === 'denied',
      apprDenied.output
    );
    const apprDeniedAllow = await command(`approvals allow ${apprDenyId}`);
    check(
      'denied approvals cannot be allowed later',
      !apprDeniedAllow.ok && /already denied/.test(apprDeniedAllow.output),
      apprDeniedAllow.output
    );
    check(
      'denied files.write never touched the workspace',
      existsSync(join(dataDir, 'approval-denied.txt')) === false,
      'file absent'
    );
    const apprAuto = await command('approvals mode auto --session=verify-appr');
    check(
      'approvals mode returns to auto',
      apprAuto.ok && apprAuto.data?.mode === 'auto',
      apprAuto.output
    );

    // Git worktrees: per-session isolated checkouts managed in the data dir.
    const wtName = `verify-wt-${Date.now().toString(36).slice(-5)}`;
    const wtCreate = await command(`worktree create ${wtName} --session=verify-wt`);
    const wtPath = wtCreate.data?.path;
    check(
      'worktree create adds a git worktree on a new branch',
      wtCreate.ok &&
        wtCreate.data?.name === wtName &&
        wtCreate.data?.branch === `wor/${wtName}` &&
        wtCreate.data?.session === 'verify-wt' &&
        typeof wtPath === 'string' &&
        existsSync(wtPath),
      `${wtCreate.data?.branch} ${wtPath}`
    );
    const wtList = await command('worktree list');
    check(
      'worktree list reports managed records and git worktree paths',
      wtList.ok &&
        wtList.data?.records?.some((item) => item.name === wtName) &&
        wtList.data?.git_worktrees?.some((entry) => String(entry).replace(/\\/g, '/').includes(wtName)),
      `records=${wtList.data?.records?.length} git=${wtList.data?.git_worktrees?.length}`
    );
    const wtDuplicate = await command(`worktree create ${wtName} --session=verify-wt`);
    check(
      'worktree create rejects duplicate names',
      !wtDuplicate.ok && /already exists/.test(wtDuplicate.output),
      wtDuplicate.output
    );
    const wtInvalid = await command('worktree create ../bad --session=verify-wt');
    check(
      'worktree create rejects invalid names',
      !wtInvalid.ok && /invalid worktree name/.test(wtInvalid.output),
      wtInvalid.output
    );
    const wtRemove = await command(`worktree remove ${wtName}`);
    check(
      'worktree remove deletes the checkout and record',
      wtRemove.ok && wtRemove.data?.name === wtName && !existsSync(wtPath),
      wtRemove.output
    );
    const wtFinal = await command('worktree list');
    check(
      'worktree list no longer includes the removed worktree',
      wtFinal.ok &&
        !wtFinal.data?.records?.some((item) => item.name === wtName) &&
        !wtFinal.data?.git_worktrees?.some((entry) => String(entry).replace(/\\/g, '/').includes(wtName)),
      `records=${wtFinal.data?.records?.length}`
    );

    // Automations / schedules: persisted commands triggered by the core ticker.
    const schedulesEmpty = await command('schedule list');
    check(
      'schedule list starts empty',
      schedulesEmpty.ok && Array.isArray(schedulesEmpty.data) && schedulesEmpty.data.length === 0,
      schedulesEmpty.output
    );
    const scheduleBad = await command(
      'schedule add bad {"command":"schedule list","every_secs":5}'
    );
    check(
      'schedule rejects recursive schedule commands',
      !scheduleBad.ok && /recursion/.test(scheduleBad.output),
      scheduleBad.output
    );
    const scheduleOnce = await command(
      'schedule add verify-once {"command":"run math.evaluate expression=6*7","in_secs":1}'
    );
    check(
      'schedule add stores a one-shot automation',
      scheduleOnce.ok &&
        scheduleOnce.data?.name === 'verify-once' &&
        scheduleOnce.data?.enabled === true &&
        scheduleOnce.data?.runs === 0,
      scheduleOnce.output
    );
    let ticked = null;
    for (let i = 0; i < 40; i += 1) {
      const listed = await command('schedule list');
      ticked = listed.data?.find((item) => item.name === 'verify-once');
      if (ticked && ticked.runs >= 1 && ticked.last_ok !== null && ticked.last_ok !== undefined) break;
      await sleep(200);
    }
    check(
      'schedule ticker runs the one-shot command and records output',
      ticked?.runs === 1 &&
        ticked?.last_ok === true &&
        ticked?.last_output === '42' &&
        ticked?.enabled === false,
      JSON.stringify(ticked)
    );
    const scheduleRepeat = await command(
      'schedule add verify-repeat {"command":"run math.evaluate expression=2+2","every_secs":60}'
    );
    check('schedule add stores a recurring automation', scheduleRepeat.ok, scheduleRepeat.output);
    const scheduleRun = await command('schedule run verify-repeat');
    check(
      'schedule run executes a schedule immediately',
      scheduleRun.ok &&
        scheduleRun.output === '4' &&
        scheduleRun.data?.schedule?.runs === 1 &&
        scheduleRun.data?.schedule?.last_output === '4',
      scheduleRun.output
    );
    const scheduleRemoved = await command('schedule remove verify-repeat');
    check(
      'schedule remove deletes an automation',
      scheduleRemoved.ok && scheduleRemoved.data?.removed === true,
      scheduleRemoved.output
    );
    const scheduleFinal = await command('schedule list');
    check(
      'schedule list shows only the remaining one-shot automation',
      scheduleFinal.ok &&
        scheduleFinal.data?.length === 1 &&
        scheduleFinal.data?.[0]?.name === 'verify-once',
      JSON.stringify(scheduleFinal.data?.map((item) => item.name))
    );

    // Subagents: isolated child sessions with persisted records and inherited permissions.
    const subSpawn = await command('subagent spawn calculate 6 * 7 --session=verify-parent');
    check(
      'subagent spawn runs a goal in an isolated child session',
      subSpawn.ok &&
        subSpawn.data?.status === 'completed' &&
        subSpawn.data?.ok === true &&
        String(subSpawn.data?.session).startsWith('sub-') &&
        subSpawn.data?.parent_session === 'verify-parent' &&
        String(subSpawn.data?.summary).includes('succeeded: 42'),
      `${subSpawn.data?.id} ${subSpawn.data?.status} ${subSpawn.data?.session}`
    );
    const subChild = subSpawn.data?.session;
    const subList = await command('subagent list');
    check(
      'subagent list includes the completed run',
      subList.ok &&
        subList.data?.some((item) => item.id === subChild && item.goal === 'calculate 6 * 7'),
      subList.output
    );
    const subShow = await command(`subagent show ${subChild}`);
    check(
      'subagent show returns persisted details',
      subShow.ok &&
        subShow.data?.goal === 'calculate 6 * 7' &&
        subShow.data?.steps === 1 &&
        subShow.data?.session === subChild,
      subShow.output.split('\n')[0]
    );
    await command('permission set read_only --session=verify-parent-ro');
    const subBlocked = await command(
      'subagent spawn run echo nope --session=verify-parent-ro'
    );
    check(
      'subagent inherits the parent session permission preset',
      !subBlocked.ok &&
        subBlocked.data?.status === 'failed' &&
        String(subBlocked.data?.summary).includes('blocked by read_only permission preset'),
      String(subBlocked.data?.summary || '').slice(0, 120)
    );
    const subMissing = await command('subagent show sub-missing');
    check(
      'subagent show reports missing ids',
      !subMissing.ok && /not found/.test(subMissing.output),
      subMissing.output
    );

    // Agent teams: multiple subagents from one parent, aggregated results.
    const teamSpawn = await command(
      'team spawn calculate 2+2 ;; calculate 3*3 --session=verify-team'
    );
    const teamMembers = teamSpawn.data?.members ?? [];
    check(
      'team spawn runs members and aggregates completed results',
      teamSpawn.ok &&
        teamSpawn.data?.status === 'completed' &&
        teamSpawn.data?.ok === true &&
        teamMembers.length === 2 &&
        teamMembers.every((member) => member.ok === true) &&
        teamMembers[0].summary.includes('succeeded: 4') &&
        teamMembers[1].summary.includes('succeeded: 9') &&
        Boolean(teamMembers[0].subagent_id) &&
        teamMembers[0].subagent_id !== teamMembers[1].subagent_id,
      `${teamSpawn.data?.id} ${teamSpawn.data?.status} members=${teamMembers.length}`
    );
    const teamId = teamSpawn.data?.id;
    const teamList = await command('team list');
    check(
      'team list includes the team with its members',
      teamList.ok &&
        teamList.data?.some((item) => item.id === teamId && item.members?.length === 2),
      teamList.output
    );
    const teamShow = await command(`team show ${teamId}`);
    check(
      'team show returns aggregated members',
      teamShow.ok &&
        teamShow.data?.members?.length === 2 &&
        String(teamShow.data?.summary).includes('2/2 members succeeded'),
      teamShow.output.split('\n')[0]
    );
    const teamPartial = await command(
      'team spawn calculate 5+5 ;; blah nonsense --session=verify-team'
    );
    check(
      'team with one failing member reports partial and keeps good results',
      !teamPartial.ok &&
        teamPartial.data?.status === 'partial' &&
        teamPartial.data?.members?.[0]?.ok === true &&
        teamPartial.data?.members?.[1]?.ok === false,
      `${teamPartial.data?.id} ${teamPartial.data?.status}`
    );
    const teamMissing = await command('team show team-missing');
    check(
      'team show reports missing ids',
      !teamMissing.ok && /not found/.test(teamMissing.output),
      teamMissing.output
    );

    const chat = await command('chat สวัสดี --session=verify-chat');
    check(
      'real AI path: chat calls OpenAI-compatible provider and returns token usage',
      chat.ok &&
        chat.output === 'mock-ai: สวัสดี' &&
        chat.data.model === 'verify-model' &&
        chat.data.usage?.prompt_tokens === 12 &&
        chat.data.usage?.completion_tokens === 5 &&
        chat.data.usage?.total_tokens === 17,
      `${chat.output} usage=${JSON.stringify(chat.data?.usage)}`
    );
    // Vision: image attachments become image_url content parts on the final
    // user message (file path and data URLs, single and multiple images).
    const pixelPath = join(dataDir, 'pixel.png');
    writeFileSync(pixelPath, Buffer.from([0x89, 0x50, 0x4e, 0x47, 1, 2, 3]));
    const visionFile = await command(
      `chat describe image --session=verify-vision --image=${pixelPath.replace(/\\/g, '/')}`
    );
    check(
      'chat --image encodes a local image file as a vision content part',
      visionFile.ok &&
        visionFile.output === 'mock-vision(1): describe image' &&
        visionFile.data?.images === 1 &&
        visionFile.data?.usage?.total_tokens === 17,
      `${visionFile.output} images=${visionFile.data?.images}`
    );
    const visionMulti = await command(
      'chat two images --session=verify-vision --images=data:image/png;base64,AAAA|data:image/jpeg;base64,BBBB'
    );
    check(
      'chat --images sends multiple image data URLs as content parts',
      visionMulti.ok &&
        visionMulti.output === 'mock-vision(2): two images' &&
        visionMulti.data?.images === 2,
      `${visionMulti.output} images=${visionMulti.data?.images}`
    );
    const visionBadType = await command('chat bad --session=verify-vision --image=README.md');
    check(
      'chat --image rejects unsupported file types',
      !visionBadType.ok && /unsupported image type/.test(visionBadType.output),
      visionBadType.output
    );
    const visionBadData = await command(
      'chat bad --session=verify-vision --image=data:image/png;base64,'
    );
    check(
      'chat --image rejects malformed data URLs',
      !visionBadData.ok && /invalid image data URL/.test(visionBadData.output),
      visionBadData.output
    );

    // Image generation: OpenAI-compatible /images/generations (b64_json + URL),
    // saving to disk, validation, and provider errors.
    const imageOut = join(dataDir, 'generated.png').replace(/\\/g, '/');
    const imageGen = await command(
      `image generate a tiny verify robot --size=512x512 --output=${imageOut}`
    );
    check(
      'image generate calls /images/generations and saves decoded PNG bytes',
      imageGen.ok &&
        imageGen.data?.mime === 'image/png' &&
        imageGen.data?.bytes === 12 &&
        imageGen.data?.model === 'verify-model' &&
        imageGen.data?.size === '512x512' &&
        imageGen.data?.revised_prompt === 'a tiny verify robot (revised)' &&
        String(imageGen.data?.data_url).startsWith('data:image/png;base64,') &&
        imageGen.data?.saved_path === imageOut &&
        imageGen.output.startsWith('saved image:') &&
        existsSync(imageOut) &&
        readFileSync(imageOut).length === 12 &&
        imageGen.data?.raw === undefined,
      imageGen.output
    );
    const imageUrl = await command('image generate url robot --model=verify-img-model');
    check(
      'image generate downloads a URL response and honors --model/--size defaults',
      imageUrl.ok &&
        imageUrl.data?.bytes === 12 &&
        imageUrl.data?.model === 'verify-img-model' &&
        imageUrl.data?.size === '1024x1024' &&
        String(imageUrl.data?.data_url).startsWith('data:image/png;base64,'),
      imageUrl.output
    );
    const imagePolicy = await command('image generate fail robot');
    check(
      'image generate surfaces provider HTTP errors',
      !imagePolicy.ok && /HTTP 400/.test(imagePolicy.output) && /content policy/.test(imagePolicy.output),
      imagePolicy.output.slice(0, 120)
    );
    const imageBadSize = await command('image generate robot --size=huge');
    const imageUsage = await command('image');
    check(
      'image generate validates size and command usage before calling the provider',
      !imageBadSize.ok &&
        /invalid image size/.test(imageBadSize.output) &&
        !imageUsage.ok &&
        /usage: image generate/.test(imageUsage.output),
      `${imageBadSize.output.slice(0, 60)} | ${imageUsage.output.slice(0, 60)}`
    );

    // Voice transcription: multipart upload to /audio/transcriptions.
    const wavBytes = Buffer.from([
      0x52, 0x49, 0x46, 0x46, 0, 0, 0, 0, 0x57, 0x41, 0x56, 0x45
    ]);
    const wavPath = join(dataDir, 'voice.wav').replace(/\\/g, '/');
    writeFileSync(wavPath, wavBytes);
    const failWavPath = join(dataDir, 'fail.wav').replace(/\\/g, '/');
    writeFileSync(failWavPath, wavBytes);
    const voiceWav = await command(`voice transcribe ${wavPath} --language=th`);
    check(
      'voice transcribe uploads a wav file as multipart and returns the transcript',
      voiceWav.ok &&
        voiceWav.output === 'voice-verify: model=verify-model lang=th' &&
        voiceWav.data?.text === 'voice-verify: model=verify-model lang=th' &&
        voiceWav.data?.model === 'verify-model' &&
        voiceWav.data?.language === 'th' &&
        voiceWav.data?.mime === 'audio/wav' &&
        voiceWav.data?.filename === 'voice.wav' &&
        voiceWav.data?.bytes === wavBytes.length &&
        String(voiceWav.data?.endpoint).endsWith('/v1/audio/transcriptions'),
      voiceWav.output
    );
    const voiceDataUrl = await command(
      'voice transcribe data:audio/mpeg;base64,//uQZA== --model=voice-model'
    );
    check(
      'voice transcribe accepts data URLs and --model overrides',
      voiceDataUrl.ok &&
        voiceDataUrl.output === 'voice-verify: model=voice-model lang=none' &&
        voiceDataUrl.data?.model === 'voice-model' &&
        voiceDataUrl.data?.mime === 'audio/mpeg' &&
        voiceDataUrl.data?.filename === 'audio.mp3' &&
        voiceDataUrl.data?.bytes === 4 &&
        voiceDataUrl.data?.language === undefined,
      voiceDataUrl.output
    );
    const voiceUnsupported = await command('voice transcribe README.md');
    const voiceMissing = await command('voice transcribe no-such-audio.wav');
    const voiceBadUrl = await command('voice transcribe data:audio/wav;base64,');
    const voiceProviderError = await command(`voice transcribe ${failWavPath}`);
    const voiceUsage = await command('voice');
    check(
      'voice transcribe validates audio inputs, usage and surfaces provider errors',
      !voiceUnsupported.ok &&
        /unsupported audio type/.test(voiceUnsupported.output) &&
        !voiceMissing.ok &&
        /cannot read audio file/.test(voiceMissing.output) &&
        !voiceBadUrl.ok &&
        /invalid audio data URL/.test(voiceBadUrl.output) &&
        !voiceProviderError.ok &&
        /HTTP 400/.test(voiceProviderError.output) &&
        /unsupported audio/.test(voiceProviderError.output) &&
        !voiceUsage.ok &&
        /usage: voice transcribe/.test(voiceUsage.output),
      voiceProviderError.output.slice(0, 100)
    );

    // Update check / verified download against mock release manifests.
    const updateArtifact = Buffer.from('WOR update artifact\n');
    const updateArtifactSha = createHash('sha256').update(updateArtifact).digest('hex');
    const providerBase = `http://127.0.0.1:${providerPort}`;
    const updateMissing = await command('update check');
    const updateBadScheme = await command('update check --manifest=file:///etc/passwd');
    check(
      'update check requires an http(s) manifest URL',
      !updateMissing.ok &&
        /no update manifest URL configured/.test(updateMissing.output) &&
        !updateBadScheme.ok &&
        /must start with http/.test(updateBadScheme.output),
      updateMissing.output.slice(0, 90)
    );
    const updateAvailable = await command(
      `update check --manifest=${providerBase}/release.json`
    );
    check(
      'update check reports a newer version from the release manifest',
      updateAvailable.ok &&
        updateAvailable.data?.latest === '9.9.9' &&
        updateAvailable.data?.current === '0.1.0' &&
        updateAvailable.data?.update_available === true &&
        updateAvailable.data?.up_to_date === false &&
        updateAvailable.data?.channel === 'stable' &&
        updateAvailable.data?.notes === 'verify update release' &&
        updateAvailable.data?.url === 'update-artifact.bin' &&
        updateAvailable.output.startsWith('update available: 9.9.9'),
      updateAvailable.output
    );
    const updateCurrent = await command(
      `update check --manifest=${providerBase}/uptodate.json`
    );
    check(
      'update check reports up to date when the manifest is older than the running version',
      updateCurrent.ok &&
        updateCurrent.data?.update_available === false &&
        updateCurrent.data?.up_to_date === true &&
        updateCurrent.data?.channel === 'beta' &&
        updateCurrent.output.startsWith('up to date:'),
      updateCurrent.output
    );
    const updateOut = join(dataDir, 'downloaded-update.bin').replace(/\\/g, '/');
    const updateDownloaded = await command(
      `update download --manifest=${providerBase}/release.json --output=${updateOut}`
    );
    check(
      'update download saves the artifact and verifies its sha256',
      updateDownloaded.ok &&
        updateDownloaded.data?.verified === true &&
        updateDownloaded.data?.bytes === updateArtifact.length &&
        updateDownloaded.data?.sha256 === updateArtifactSha &&
        updateDownloaded.data?.version === '9.9.9' &&
        updateDownloaded.output.includes('sha256 verified') &&
        existsSync(updateOut) &&
        readFileSync(updateOut).toString() === 'WOR update artifact\n',
      updateDownloaded.output
    );
    const updateMismatchOut = join(dataDir, 'mismatch-update.bin');
    const updateMismatch = await command(
      `update download --manifest=${providerBase}/mismatch.json --output=${updateMismatchOut.replace(/\\/g, '/')}`
    );
    check(
      'update download rejects sha256 mismatches and removes the partial file',
      !updateMismatch.ok &&
        /sha256 mismatch/.test(updateMismatch.output) &&
        !existsSync(updateMismatchOut),
      updateMismatch.output.slice(0, 100)
    );

    const models = await command('models');
    check(
      'models command fetches provider catalog',
      models.ok &&
        models.data?.default === 'verify-model' &&
        JSON.stringify(models.data?.models) ===
          JSON.stringify(['alpha-model', 'verify-alt-model', 'verify-model']),
      JSON.stringify(models.data?.models)
    );
    const chatOverride = await command(
      'chat use override --session=verify-chat --model=verify-alt-model --effort=high'
    );
    check(
      'chat --model and --effort override provider request',
      chatOverride.ok &&
        chatOverride.output === 'mock-alt(high): use override' &&
        chatOverride.data?.model === 'verify-alt-model' &&
        chatOverride.data?.reasoning_effort === 'high',
      `${chatOverride.output} model=${chatOverride.data?.model} effort=${chatOverride.data?.reasoning_effort}`
    );
    const history = await command('memory show verify-chat');
    check(
      'chat messages are persisted in session memory',
      history.ok &&
        history.data.messages.length === 4 &&
        history.data.messages[0].content === 'สวัสดี' &&
        history.data.messages[2].content === 'use override',
      `${history.data?.messages?.length} messages`
    );

    const renamed = await command('memory rename verify-chat My Chat');
    check('memory rename works', renamed.ok && renamed.data.title === 'My Chat', renamed.output);
    const forked = await command('memory fork verify-chat verify-fork');
    check('memory fork copies messages', forked.ok && forked.data.messages === 4, forked.output);
    const forkShow = await command('memory show verify-fork');
    check('forked session is readable', forkShow.ok && forkShow.data.messages.length === 4);

    const shell = await command('run shell.exec command="echo verify-shell-ok"');
    check(
      'shell.exec backend runs commands',
      shell.ok && JSON.stringify(shell.data.output).includes('verify-shell-ok'),
      shell.output.slice(0, 80)
    );

    const cleared = await command('memory clear verify-fork');
    check('memory clear works', cleared.ok && cleared.data.cleared === true, cleared.output);

    // Message feedback: thumbs persisted per session message and validated.
    const fbSet = await command('feedback set verify-chat 1 up --note="helpful answer"');
    check(
      'feedback set records thumbs up with a note',
      fbSet.ok &&
        fbSet.data?.value === 'up' &&
        fbSet.data?.index === 1 &&
        fbSet.data?.note === 'helpful answer',
      fbSet.output
    );
    const fbReplace = await command('feedback set verify-chat 1 down');
    check(
      'feedback set replaces an existing rating',
      fbReplace.ok && fbReplace.data?.value === 'down',
      fbReplace.output
    );
    const fbList = await command('feedback list --session=verify-chat');
    check(
      'feedback list returns the session rating',
      fbList.ok &&
        fbList.data?.length === 1 &&
        fbList.data?.[0]?.index === 1 &&
        fbList.data?.[0]?.value === 'down',
      fbList.output
    );
    const fbBadIndex = await command('feedback set verify-chat 99 up');
    check(
      'feedback rejects out-of-range message indexes',
      !fbBadIndex.ok && /out of range/.test(fbBadIndex.output),
      fbBadIndex.output
    );
    const fbBadValue = await command('feedback set verify-chat 0 sideways');
    check(
      'feedback rejects invalid values',
      !fbBadValue.ok && /expected up or down/.test(fbBadValue.output),
      fbBadValue.output
    );
    const fbClear = await command('feedback clear verify-chat 1');
    check(
      'feedback clear removes the rating',
      fbClear.ok && fbClear.data?.removed === true,
      fbClear.output
    );
    const fbEmpty = await command('feedback list --session=verify-chat');
    check(
      'feedback list is empty after clear',
      fbEmpty.ok && fbEmpty.data?.length === 0,
      fbEmpty.output
    );
    const fbEvents = await command('events --limit=60');
    check(
      'feedback_recorded events are emitted',
      fbEvents.ok && fbEvents.output.includes('feedback_recorded'),
      'event present'
    );

    // Session export / import: JSON round-trip, UI export format, validation.
    const exported = await command('session export verify-chat');
    check(
      'session export returns full JSON with messages and title',
      exported.ok &&
        exported.data?.id === 'verify-chat' &&
        exported.data?.title === 'My Chat' &&
        exported.data?.messages?.length === 4 &&
        exported.output.includes('"messages"'),
      `id=${exported.data?.id} title=${exported.data?.title} messages=${exported.data?.messages?.length}`
    );
    const exportedMd = await command('session export verify-chat --format=markdown');
    const exportedHtml = await command('session export verify-chat --format=html');
    const exportedMdContent = exportedMd.data?.content ?? '';
    const exportedHtmlContent = exportedHtml.data?.content ?? '';
    check(
      'session export --format=markdown|html renders transcript with metadata and escaped HTML',
      exportedMd.ok &&
        exportedMd.data?.format === 'markdown' &&
        exportedMd.data?.session === 'verify-chat' &&
        exportedMd.data?.messages === 4 &&
        exportedMd.data?.bytes === Buffer.byteLength(exportedMdContent, 'utf8') &&
        exportedMd.output === exportedMdContent &&
        exportedMdContent.startsWith('# WOR session: verify-chat') &&
        exportedMdContent.includes('**Title:** My Chat') &&
        exportedMdContent.includes('## User · ') &&
        exportedMdContent.includes('## Assistant · ') &&
        exportedHtml.ok &&
        exportedHtml.data?.format === 'html' &&
        exportedHtml.data?.bytes === Buffer.byteLength(exportedHtmlContent, 'utf8') &&
        exportedHtmlContent.startsWith('<!doctype html>') &&
        exportedHtmlContent.includes('<article class="user">') &&
        exportedHtmlContent.includes('<article class="assistant">') &&
        !exportedHtmlContent.includes('<script>'),
      `md=${exportedMdContent.length} chars html=${exportedHtmlContent.length} bytes`
    );
    const exportedBadFormat = await command('session export verify-chat --format=pdf');
    check(
      'session export rejects unsupported formats',
      !exportedBadFormat.ok &&
        /unsupported export format 'pdf'/.test(exportedBadFormat.output),
      exportedBadFormat.output.slice(0, 90)
    );

    // Semantic session search: local embeddings + remote /embeddings provider.
    const semanticLocal = await command('session search "describe image" --provider=local');
    const localHits = semanticLocal.data?.results ?? [];
    check(
      'session search ranks sessions by local embedding similarity',
      semanticLocal.ok &&
        semanticLocal.data?.provider === 'local' &&
        (semanticLocal.data?.candidates ?? 0) > 0 &&
        localHits.length > 0 &&
        localHits[0]?.session === 'verify-vision' &&
        localHits[0]?.score > 0.2 &&
        localHits[0]?.matched_by === 'local' &&
        String(localHits[0]?.snippet).includes('image') &&
        String(localHits[0]?.role).length > 0 &&
        semanticLocal.output.startsWith("semantic search 'describe image' (local provider") &&
        semanticLocal.output.includes('verify-vision'),
      `top=${localHits[0]?.session} score=${localHits[0]?.score} candidates=${semanticLocal.data?.candidates}`
    );
    const semanticLimited = await command('session search image --limit=1');
    const semanticEmpty = await command('session search zzzzzzzz');
    const semanticNoQuery = await command('session search');
    const semanticBadProvider = await command(
      'session search image --provider=magic'
    );
    const semanticMissingModel = await command(
      'session search image --provider=remote'
    );
    check(
      'session search honors --limit, returns empty for unknown terms and validates provider/model',
      semanticLimited.ok &&
        semanticLimited.data?.limit === 1 &&
        semanticLimited.data?.results?.length === 1 &&
        semanticEmpty.ok &&
        semanticEmpty.data?.results?.length === 0 &&
        semanticEmpty.output.includes('no matching sessions') &&
        !semanticNoQuery.ok &&
        /missing argument/.test(semanticNoQuery.output) &&
        !semanticBadProvider.ok &&
        /unsupported embeddings provider 'magic'/.test(semanticBadProvider.output) &&
        !semanticMissingModel.ok &&
        /remote embeddings require --model/.test(semanticMissingModel.output),
      `limit=${semanticLimited.data?.results?.length} empty=${semanticEmpty.data?.results?.length}`
    );
    const semanticRemote = await command(
      'session search "describe image" --provider=remote --model=embed-verify --limit=3'
    );
    const remoteHits = semanticRemote.data?.results ?? [];
    check(
      'session search --provider=remote embeds query+messages via /embeddings and ranks by cosine',
      semanticRemote.ok &&
        semanticRemote.data?.provider === 'remote' &&
        semanticRemote.data?.model === 'embed-verify' &&
        remoteHits.length > 0 &&
        remoteHits[0]?.session === 'verify-vision' &&
        remoteHits[0]?.matched_by === 'remote' &&
        remoteHits[0]?.score > 0.9 &&
        semanticRemote.output.includes('remote provider · model embed-verify'),
      `top=${remoteHits[0]?.session} score=${remoteHits[0]?.score}`
    );

    const exportedCompact = JSON.stringify(exported.data);
    const imported = await command(
      `session import ${exportedCompact} --session=verify-imported`
    );
    check(
      'session import creates a target session from exported JSON',
      imported.ok &&
        imported.data?.session === 'verify-imported' &&
        imported.data?.imported === 4,
      imported.output
    );
    const importedShow = await command('memory show verify-imported');
    check(
      'imported session keeps message contents and title',
      importedShow.ok &&
        importedShow.data?.messages?.length === 4 &&
        importedShow.data?.messages[0]?.content === 'สวัสดี' &&
        importedShow.data?.title === 'My Chat',
      importedShow.output.split('\n')[0]
    );
    const uiImportJson = JSON.stringify({
      session: 'verify-ui-import',
      exported_at: new Date().toISOString(),
      messages: [
        { id: 'u1', role: 'user', content: 'from ui export' },
        { id: 'a1', role: 'assistant', content: 'ui answer', ok: true }
      ]
    });
    const uiImport = await command(`session import ${uiImportJson}`);
    check(
      'session import accepts the UI export format',
      uiImport.ok &&
        uiImport.data?.session === 'verify-ui-import' &&
        uiImport.data?.imported === 2,
      uiImport.output
    );
    const uiDuplicate = await command(`session import ${uiImportJson}`);
    check(
      'session import rejects existing sessions without --replace',
      !uiDuplicate.ok && /already exists/.test(uiDuplicate.output),
      uiDuplicate.output
    );
    const uiReplaceJson = JSON.stringify({
      session: 'verify-ui-import',
      messages: [{ role: 'user', content: 'replaced only' }]
    });
    const uiReplaced = await command(`session import ${uiReplaceJson} --replace`);
    const uiReplacedShow = await command('memory show verify-ui-import');
    check(
      'session import --replace overwrites the target session',
      uiReplaced.ok &&
        uiReplaced.data?.imported === 1 &&
        uiReplacedShow.data?.messages?.length === 1 &&
        uiReplacedShow.data?.messages[0]?.content === 'replaced only',
      uiReplaced.output
    );
    const badImportJson = await command('session import notjson');
    check(
      'session import rejects invalid JSON',
      !badImportJson.ok && /not valid JSON/.test(badImportJson.output),
      badImportJson.output
    );
    const badImportRole = await command(
      'session import {"session":"badrole","messages":[{"role":"robot","content":"x"}]}'
    );
    check(
      'session import rejects unknown roles before writing',
      !badImportRole.ok && /unknown role/.test(badImportRole.output),
      badImportRole.output
    );
    const badImportId = await command(
      'session import {"session":"bad/id","messages":[{"role":"user","content":"x"}]}'
    );
    check(
      'session import rejects invalid session ids',
      !badImportId.ok && /invalid session id/.test(badImportId.output),
      badImportId.output
    );

    // Settings: custom instructions + keyboard shortcuts persisted via settings command.
    const settingsGet = await command('settings get');
    check(
      'settings get returns defaults and keyboard shortcuts',
      settingsGet.ok &&
        settingsGet.data?.custom_instructions === '' &&
        settingsGet.data?.shortcuts?.length >= 4 &&
        settingsGet.data?.shortcuts?.some((item) => String(item.keys).includes('Ctrl/Cmd+K')),
      settingsGet.output
    );
    const shortcutsList = await command('settings shortcuts');
    check(
      'settings shortcuts lists command palette and composer shortcuts',
      shortcutsList.ok &&
        shortcutsList.data?.shortcuts?.some((item) =>
          String(item.action).includes('Send workspace message')
        ),
      shortcutsList.output.split('\n').slice(0, 2).join(' | ')
    );
    const settingsSave = await command(
      'settings set custom_instructions Always answer briefly in Thai'
    );
    check(
      'settings set saves custom instructions',
      settingsSave.ok &&
        settingsSave.data?.custom_instructions === 'Always answer briefly in Thai' &&
        settingsSave.data?.length === 29,
      settingsSave.output
    );
    const settingsReadBack = await command('settings get');
    check(
      'settings get reflects the saved custom instructions',
      settingsReadBack.ok &&
        settingsReadBack.data?.custom_instructions === 'Always answer briefly in Thai',
      settingsReadBack.output.split('\n')[0]
    );
    const settingsEvents = await command('events --limit=30');
    check(
      'settings_updated events are emitted',
      settingsEvents.ok && settingsEvents.output.includes('settings_updated'),
      'event present'
    );
    const settingsUnknown = await command('settings set unknown_key value');
    check(
      'settings set rejects unknown keys',
      !settingsUnknown.ok && /unknown setting/.test(settingsUnknown.output),
      settingsUnknown.output
    );
    const settingsClear = await command('settings set custom_instructions --clear');
    check(
      'settings set --clear empties custom instructions',
      settingsClear.ok && settingsClear.data?.custom_instructions === '',
      settingsClear.output
    );
    const uiAccentSet = await command('settings set ui_accent #FF8800');
    const uiDensitySet = await command('settings set ui_density compact');
    const uiPrefsGet = await command('settings get');
    const uiBadAccent = await command('settings set ui_accent red');
    const uiBadDensity = await command('settings set ui_density huge');
    check(
      'settings ui_accent/ui_density normalize, persist and validate',
      uiAccentSet.ok &&
        uiAccentSet.data?.key === 'ui_accent' &&
        uiAccentSet.data?.ui_accent === '#ff8800' &&
        uiAccentSet.data?.cleared === false &&
        uiDensitySet.ok &&
        uiDensitySet.data?.ui_density === 'compact' &&
        uiPrefsGet.ok &&
        uiPrefsGet.data?.ui_accent === '#ff8800' &&
        uiPrefsGet.data?.ui_density === 'compact' &&
        uiPrefsGet.output.includes('ui_accent: #ff8800') &&
        uiPrefsGet.output.includes('ui_density: compact') &&
        !uiBadAccent.ok &&
        /invalid accent color/.test(uiBadAccent.output) &&
        !uiBadDensity.ok &&
        /invalid density 'huge'/.test(uiBadDensity.output),
      uiPrefsGet.output.split('\n').slice(-2).join(' | ')
    );
    const uiAccentClear = await command('settings set ui_accent --clear');
    const uiDensityReset = await command('settings set ui_density default');
    const uiPrefsAfter = await command('settings get');
    check(
      'settings ui preferences support --clear/default reset',
      uiAccentClear.ok &&
        uiAccentClear.data?.ui_accent === '' &&
        uiAccentClear.data?.cleared === true &&
        uiDensityReset.ok &&
        uiDensityReset.data?.ui_density === 'comfortable' &&
        uiPrefsAfter.ok &&
        uiPrefsAfter.data?.ui_accent === '' &&
        uiPrefsAfter.data?.ui_density === 'comfortable',
      uiPrefsAfter.output.split('\n').slice(-2).join(' | ')
    );

    // Files backend: real list/read/write confined to a workspace root.
    const workspaceWrite = await command(
      `run files.write ${JSON.stringify(JSON.stringify({ root: dataDir, path: 'notes/verify.txt', content: 'hello files' }))}`
    );
    check(
      'files.write creates a file in the workspace',
      workspaceWrite.ok &&
        workspaceWrite.data?.output?.created === true &&
        workspaceWrite.data?.output?.path === 'notes/verify.txt',
      JSON.stringify(workspaceWrite.data?.output)
    );
    const workspaceRead = await command(
      `run files.read ${JSON.stringify(JSON.stringify({ root: dataDir, path: 'notes/verify.txt' }))}`
    );
    check(
      'files.read returns the written content',
      workspaceRead.ok && workspaceRead.data?.output?.content === 'hello files' && workspaceRead.data?.output?.size === 11,
      JSON.stringify(workspaceRead.data?.output)
    );
    const workspaceList = await command(
      `run files.list ${JSON.stringify(JSON.stringify({ root: dataDir }))}`
    );
    check(
      'files.list shows the notes directory',
      workspaceList.ok &&
        workspaceList.data?.output?.entries?.some((e) => e.name === 'notes' && e.kind === 'dir'),
      JSON.stringify(workspaceList.data?.output?.entries)
    );
    const workspaceEscape = await command(
      `run files.read ${JSON.stringify(JSON.stringify({ root: dataDir, path: '../outside.txt' }))}`
    );
    check(
      'files.read rejects path traversal',
      !workspaceEscape.ok && /inside the workspace/.test(workspaceEscape.output),
      workspaceEscape.output
    );

    // Document preview: PDF + Office text extraction inside the workspace.
    const pdfPreview = await command(
      'run document.preview {"path":"docs/fixtures/sample.pdf"}'
    );
    check(
      'document.preview extracts text from a PDF fixture',
      pdfPreview.ok &&
        pdfPreview.data?.output?.kind === 'pdf' &&
        String(pdfPreview.data?.output?.text).includes('WOR PDF Preview') &&
        pdfPreview.data?.output?.truncated === false,
      `${pdfPreview.data?.output?.kind} chars=${pdfPreview.data?.output?.chars}`
    );
    const docxPreview = await command(
      'run document.preview {"path":"docs/fixtures/sample.docx"}'
    );
    check(
      'document.preview extracts text from a DOCX fixture',
      docxPreview.ok &&
        docxPreview.data?.output?.kind === 'docx' &&
        String(docxPreview.data?.output?.text).includes('WOR DOCX Preview') &&
        String(docxPreview.data?.output?.text).includes('Second paragraph'),
      `${docxPreview.data?.output?.kind} chars=${docxPreview.data?.output?.chars}`
    );
    const docUnsupported = await command('run document.preview {"path":"README.md"}');
    check(
      'document.preview rejects unsupported document types',
      !docUnsupported.ok && /unsupported document type/.test(docUnsupported.output),
      docUnsupported.output.slice(0, 120)
    );
    const docEscape = await command('run document.preview {"path":"../escape.pdf"}');
    check(
      'document.preview rejects path traversal',
      !docEscape.ok && /must stay inside the workspace/.test(docEscape.output),
      docEscape.output.slice(0, 120)
    );
    const docMissing = await command(
      'run document.preview {"path":"docs/fixtures/missing.pdf"}'
    );
    check(
      'document.preview reports missing files',
      !docMissing.ok && /cannot access/.test(docMissing.output),
      docMissing.output.slice(0, 100)
    );

    // Browser backend: bounded HTTP fetch with title/text extraction.
    const browserPage = await command(
      `run browser.fetch {"url":"http://127.0.0.1:${providerPort}/page"}`
    );
    check(
      'browser.fetch returns status, title and readable text (scripts/styles stripped)',
      browserPage.ok &&
        browserPage.data?.output?.status === 200 &&
        browserPage.data?.output?.title === 'WOR Verify Page' &&
        browserPage.data?.output?.text.includes('Hello browser') &&
        browserPage.data?.output?.text.includes('fetched by backend') &&
        !browserPage.data?.output?.text.includes('__evil') &&
        browserPage.data?.output?.truncated === false,
      `${browserPage.data?.output?.status} ${browserPage.data?.output?.title}`
    );
    const browserTruncated = await command(
      `run browser.fetch {"url":"http://127.0.0.1:${providerPort}/page","max_bytes":40}`
    );
    check(
      'browser.fetch honors max_bytes truncation',
      browserTruncated.ok &&
        browserTruncated.data?.output?.truncated === true &&
        browserTruncated.data?.output?.bytes === 40 &&
        browserTruncated.data?.output?.content.length === 40,
      `bytes=${browserTruncated.data?.output?.bytes} truncated=${browserTruncated.data?.output?.truncated}`
    );
    const browserBad = await command('run browser.fetch {"url":"file:///etc/passwd"}');
    check(
      'browser.fetch rejects non-http(s) schemes',
      !browserBad.ok && /must start with http:\/\/ or https:\/\//.test(browserBad.output),
      browserBad.output.slice(0, 120)
    );

    // Browser automation: real headless Edge/Chrome over CDP (eval/fill/click).
    const automatePayload = {
      url: `http://127.0.0.1:${providerPort}/auto`,
      actions: [
        { type: 'eval', expression: 'window.__loaded === true' },
        { type: 'fill', selector: '#name', value: 'WOR' },
        { type: 'click', selector: '#go' },
        { type: 'eval', expression: "document.querySelector('#out').textContent" }
      ]
    };
    const automated = await command(`run browser.automate ${JSON.stringify(automatePayload)}`);
    check(
      'browser.automate navigates, evaluates JS, fills an input, clicks a button and returns action results',
      automated.ok &&
        automated.data?.output?.title === 'Automation Verify' &&
        automated.data?.output?.action_count === 4 &&
        automated.data?.output?.actions?.[0]?.value === true &&
        automated.data?.output?.actions?.[3]?.value === 'hello WOR' &&
        String(automated.data?.output?.text).includes('hello WOR'),
      `actions=${automated.data?.output?.action_count} out=${automated.data?.output?.actions?.[3]?.value ?? automated.output.slice(0, 120)}`
    );
    const automateJsError = await command(
      `run browser.automate ${JSON.stringify({
        url: `http://127.0.0.1:${providerPort}/auto`,
        actions: [{ type: 'eval', expression: "throw new Error('boom-verify')" }]
      })}`
    );
    check(
      'browser.automate surfaces JavaScript exceptions from the page',
      !automateJsError.ok && /boom-verify/.test(automateJsError.output),
      automateJsError.output.slice(0, 120)
    );
    const automateBadAction = await command(
      `run browser.automate ${JSON.stringify({
        url: `http://127.0.0.1:${providerPort}/auto`,
        actions: [{ type: 'fly' }]
      })}`
    );
    check(
      'browser.automate validates action types before launching a browser',
      !automateBadAction.ok && /unsupported action type/.test(automateBadAction.output),
      automateBadAction.output.slice(0, 120)
    );
    await command('permission set read_only --session=verify-automate-ro');
    const automateBlocked = await command(
      `run browser.automate ${JSON.stringify({ url: `http://127.0.0.1:${providerPort}/auto`, actions: [{ type: 'title' }] })} --session=verify-automate-ro`
    );
    await command('permission reset --session=verify-automate-ro');
    check(
      'read_only permission blocks browser.automate',
      !automateBlocked.ok && /blocked by read_only/.test(automateBlocked.output),
      automateBlocked.output.slice(0, 120)
    );

    // Advanced team orchestration: parallel members, shared scratchpad and
    // reviewer/synthesis pass (AI reviewer through the mock provider).
    const advTeam = await command(
      'team spawn calculate 6*7 ;; calculate 8*9 --session=verify-team-adv --parallel --review --scratchpad="shared verify notes"'
    );
    const advMembers = advTeam.data?.members ?? [];
    const advScratch = advTeam.data?.scratchpad ?? [];
    check(
      'team --parallel --review runs members in parallel with shared scratchpad and reviewer synthesis',
      advTeam.ok &&
        advTeam.data?.status === 'completed' &&
        advTeam.data?.parallel === true &&
        advMembers.length === 2 &&
        advMembers[0]?.goal === 'calculate 6*7' &&
        advMembers[0]?.summary?.includes('succeeded: 42') &&
        advMembers[1]?.goal === 'calculate 8*9' &&
        advMembers[1]?.summary?.includes('succeeded: 72') &&
        advScratch.length === 3 &&
        advScratch[0]?.author === 'lead' &&
        advScratch[0]?.text === 'shared verify notes' &&
        advScratch.filter((entry) => String(entry.author).startsWith('sub-')).length === 2 &&
        advTeam.data?.synthesis?.reviewer === 'verify-model' &&
        advTeam.data?.synthesis?.summary === 'reviewer-ok: all members reviewed' &&
        advTeam.data?.synthesis?.verdict === 'completed' &&
        advTeam.output.includes('Synthesis (verify-model): reviewer-ok: all members reviewed'),
      `${advTeam.data?.status} parallel=${advTeam.data?.parallel} scratch=${advScratch.length} reviewer=${advTeam.data?.synthesis?.reviewer}`
    );
    const advTeamId = advTeam.data?.id ?? '';
    const advNote = await command(
      `team scratchpad ${advTeamId} follow up note`
    );
    const advNotes = await command(`team scratchpad ${advTeamId}`);
    check(
      'team scratchpad appends and lists shared notes for a persisted team',
      advNote.ok &&
        advNote.data?.scratchpad?.length === 4 &&
        advNote.data?.scratchpad?.[3]?.author === 'user' &&
        advNote.data?.scratchpad?.[3]?.text === 'follow up note' &&
        advNotes.ok &&
        advNotes.data?.length === 4,
      `${advNotes.output}`
    );

    // Git source control: status/diff/stage/unstage/commit in a temp repo.
    const gitRepo = join(dataDir, 'verify-git-repo');
    mkdirSync(gitRepo, { recursive: true });
    const runGit = (args) =>
      execFileSync('git', args, { cwd: gitRepo, encoding: 'utf8' }).trim();
    const gitRepoArg = gitRepo.replace(/\\/g, '/');
    runGit(['init', '-q']);
    runGit(['config', 'user.email', 'verify@example.test']);
    runGit(['config', 'user.name', 'WOR Verify']);
    runGit(['config', 'commit.gpgsign', 'false']);
    writeFileSync(join(gitRepo, 'note.txt'), 'one\n');
    const gitStatus = await command(`git status --repo=${gitRepoArg}`);
    check(
      'git status reports branch, dirty state and untracked entries',
      gitStatus.ok &&
        gitStatus.data?.clean === false &&
        String(gitStatus.data?.branch).length > 0 &&
        gitStatus.data?.entries?.[0]?.path === 'note.txt' &&
        gitStatus.data?.entries?.[0]?.status === 'untracked' &&
        gitStatus.data?.entries?.[0]?.staged === false,
      `${gitStatus.data?.branch} ${gitStatus.data?.entries?.[0]?.status}`
    );
    const gitStaged = await command(`git stage note.txt --repo=${gitRepoArg}`);
    const gitStagedDiff = await command(`git diff --staged --repo=${gitRepoArg}`);
    check(
      'git stage marks the file staged and git diff --staged returns the patch',
      gitStaged.ok &&
        gitStaged.data?.entries?.[0]?.staged === true &&
        gitStaged.data?.entries?.[0]?.status === 'added' &&
        gitStagedDiff.ok &&
        gitStagedDiff.data?.staged === true &&
        String(gitStagedDiff.data?.diff).includes('+one') &&
        (gitStagedDiff.data?.lines ?? 0) >= 4,
      `staged=${gitStaged.data?.entries?.[0]?.staged} diffLines=${gitStagedDiff.data?.lines}`
    );
    const gitFirst = await command(`git commit initial verify commit --repo=${gitRepoArg}`);
    const gitClean = await command(`git status --repo=${gitRepoArg}`);
    check(
      'git commit creates a commit and the working tree becomes clean',
      gitFirst.ok &&
        gitFirst.data?.message === 'initial verify commit' &&
        String(gitFirst.data?.hash).length >= 7 &&
        String(gitFirst.data?.short_hash).length >= 4 &&
        gitClean.ok &&
        gitClean.data?.clean === true &&
        gitClean.data?.entries?.length === 0,
      `${gitFirst.data?.short_hash} clean=${gitClean.data?.clean}`
    );
    writeFileSync(join(gitRepo, 'note.txt'), 'two\n');
    const gitWorktreeDiff = await command(`git diff note.txt --repo=${gitRepoArg}`);
    const gitNoStage = await command(`git commit second --repo=${gitRepoArg}`);
    check(
      'git diff shows working-tree edits and commit refuses when nothing is staged',
      gitWorktreeDiff.ok &&
        gitWorktreeDiff.data?.path === 'note.txt' &&
        String(gitWorktreeDiff.data?.diff).includes('-one') &&
        String(gitWorktreeDiff.data?.diff).includes('+two') &&
        !gitNoStage.ok &&
        /nothing staged to commit/.test(gitNoStage.output),
      gitNoStage.output.slice(0, 80)
    );
    await command(`git stage note.txt --repo=${gitRepoArg}`);
    const gitUnstaged = await command(`git unstage note.txt --repo=${gitRepoArg}`);
    const gitRestaged = await command(`git stage note.txt --repo=${gitRepoArg}`);
    const gitSecond = await command(`git commit second verify commit --repo=${gitRepoArg}`);
    const gitFinal = await command(`git status --repo=${gitRepoArg}`);
    check(
      'git unstage/stage round-trips and the second commit advances HEAD',
      gitUnstaged.ok &&
        gitUnstaged.data?.entries?.[0]?.staged === false &&
        gitRestaged.ok &&
        gitSecond.ok &&
        gitSecond.data?.hash !== gitFirst.data?.hash &&
        gitFinal.data?.clean === true,
      `${gitFirst.data?.short_hash} -> ${gitSecond.data?.short_hash}`
    );
    // Git history, branch listing and branch switching.
    const gitBaseBranch = runGit(['rev-parse', '--abbrev-ref', 'HEAD']);
    runGit(['branch', 'feature-verify', String(gitFirst.data.hash)]);
    const gitLog = await command(`git log --repo=${gitRepoArg}`);
    const gitLogOne = await command(`git log --limit=1 --repo=${gitRepoArg}`);
    check(
      'git log lists commits newest first with hash, author, date, refs and subject',
      gitLog.ok &&
        Array.isArray(gitLog.data) &&
        gitLog.data.length === 2 &&
        gitLog.data[0]?.subject === 'second verify commit' &&
        gitLog.data[1]?.subject === 'initial verify commit' &&
        String(gitLog.data[0]?.hash).length === 40 &&
        String(gitLog.data[0]?.short_hash).length >= 4 &&
        gitLog.data[0]?.author === 'WOR Verify' &&
        gitLog.data[0]?.timestamp_ms > 0 &&
        String(gitLog.data[0]?.date).includes('T') &&
        Array.isArray(gitLog.data[0]?.refs) &&
        gitLogOne.ok &&
        gitLogOne.data?.length === 1 &&
        gitLogOne.data[0]?.subject === 'second verify commit' &&
        gitLog.output.includes('COMMIT') &&
        gitLog.output.includes('second verify commit'),
      `commits=${gitLog.data?.length} latest=${gitLog.data?.[0]?.short_hash} ${gitLog.data?.[0]?.subject}`
    );
    const gitBranches = await command(`git branches --repo=${gitRepoArg}`);
    const gitCheckoutFeature = await command(
      `git checkout feature-verify --repo=${gitRepoArg}`
    );
    const gitFeatureLog = await command(`git log --repo=${gitRepoArg}`);
    const gitFeatureBranches = await command(`git branches --repo=${gitRepoArg}`);
    const gitCheckoutBack = await command(
      `git checkout ${gitBaseBranch} --repo=${gitRepoArg}`
    );
    check(
      'git branches shows current/branch list and git checkout switches branches with fresh status and history',
      gitBranches.ok &&
        gitBranches.data?.current === gitBaseBranch &&
        gitBranches.data?.branches?.length === 2 &&
        gitBranches.data?.branches?.some(
          (item) => item.name === 'feature-verify' && item.current === false
        ) &&
        gitBranches.data?.branches?.some(
          (item) => item.name === gitBaseBranch && item.current === true
        ) &&
        gitBranches.output.includes(`* ${gitBaseBranch}`) &&
        gitBranches.output.includes('  feature-verify') &&
        gitCheckoutFeature.ok &&
        gitCheckoutFeature.data?.branch === 'feature-verify' &&
        gitCheckoutFeature.data?.previous === gitBaseBranch &&
        gitCheckoutFeature.data?.status?.branch === 'feature-verify' &&
        gitCheckoutFeature.data?.status?.clean === true &&
        gitFeatureLog.ok &&
        gitFeatureLog.data?.length === 1 &&
        gitFeatureLog.data[0]?.subject === 'initial verify commit' &&
        gitFeatureBranches.data?.current === 'feature-verify' &&
        gitCheckoutBack.ok &&
        gitCheckoutBack.data?.status?.branch === gitBaseBranch,
      `${gitBaseBranch} -> feature-verify (${gitFeatureLog.data?.length} commit) -> ${gitCheckoutBack.data?.status?.branch} debug=${JSON.stringify({
        branchesOk: gitBranches.ok,
        current: gitBranches.data?.current,
        names: gitBranches.data?.branches?.map((item) => [item.name, item.current]),
        outputStart: gitBranches.output.slice(0, 30),
        featureOk: gitCheckoutFeature.ok,
        feature: gitCheckoutFeature.data?.branch,
        previous: gitCheckoutFeature.data?.previous,
        statusBranch: gitCheckoutFeature.data?.status?.branch,
        clean: gitCheckoutFeature.data?.status?.clean,
        featureLogOk: gitFeatureLog.ok,
        featureLogLen: gitFeatureLog.data?.length,
        featureLogSubject: gitFeatureLog.data?.[0]?.subject,
        featureCurrent: gitFeatureBranches.data?.current,
        backOk: gitCheckoutBack.ok,
        backBranch: gitCheckoutBack.data?.status?.branch
      })}`
    );
    const gitBadBranch = await command(
      `git checkout bad..branch --repo=${gitRepoArg}`
    );
    const gitMissingBranch = await command(
      `git checkout no-such-branch --repo=${gitRepoArg}`
    );
    const gitAfterBad = await command(`git branches --repo=${gitRepoArg}`);
    const emptyGitRepo = join(dataDir, 'verify-empty-git');
    mkdirSync(emptyGitRepo, { recursive: true });
    const emptyGitArg = emptyGitRepo.replace(/\\/g, '/');
    execFileSync('git', ['init', '-q'], { cwd: emptyGitRepo, encoding: 'utf8' });
    const emptyLog = await command(`git log --repo=${emptyGitArg}`);
    const emptyBranches = await command(`git branches --repo=${emptyGitArg}`);
    check(
      'git checkout rejects invalid/missing branches and empty repositories report empty log/branches',
      !gitBadBranch.ok &&
        /invalid branch name/.test(gitBadBranch.output) &&
        !gitMissingBranch.ok &&
        gitAfterBad.ok &&
        gitAfterBad.data?.current === gitBaseBranch &&
        emptyLog.ok &&
        emptyLog.data?.length === 0 &&
        emptyLog.output === 'no commits' &&
        emptyBranches.ok &&
        emptyBranches.data?.branches?.length === 0 &&
        emptyBranches.data?.current === '',
      `bad=${gitBadBranch.output.slice(0, 60)} empty=${emptyLog.output}`
    );

    const gitTraversal = await command(`git stage ../escape.txt --repo=${gitRepoArg}`);
    const gitBadRepoDir = join(dataDir, 'verify-not-a-repo');
    mkdirSync(gitBadRepoDir, { recursive: true });
    const gitBadRepo = await command(
      `git status --repo=${gitBadRepoDir.replace(/\\/g, '/')}`
    );
    const gitBadAction = await command(`git fly --repo=${gitRepoArg}`);
    check(
      'git rejects path traversal, non-repository paths and unknown actions',
      !gitTraversal.ok &&
        /invalid path/.test(gitTraversal.output) &&
        !gitBadRepo.ok &&
        /not a git repository/.test(gitBadRepo.output) &&
        !gitBadAction.ok &&
        /unknown git action/.test(gitBadAction.output),
      gitTraversal.output.slice(0, 60)
    );

    // Skills manager: discover SKILL.md bundles, toggle, install/remove.
    const skillsList = await command('skills list');
    check(
      'skills list discovers workspace .agents skill ui-sdk',
      skillsList.ok &&
        skillsList.data?.some(
          (item) =>
            item.name === 'ui-sdk' &&
            item.source === 'agents' &&
            item.enabled === true &&
            String(item.description).includes('ui-sdk')
        ),
      skillsList.output.split('\n').slice(0, 3).join(' | ')
    );
    const skillShow = await command('skills show ui-sdk');
    check(
      'skills show returns the SKILL.md content',
      skillShow.ok && String(skillShow.data?.content).includes('# Build with ui-sdk'),
      'SKILL.md content returned'
    );
    const skillDisabled = await command('skills disable ui-sdk');
    check(
      'skills disable stores enabled=false',
      skillDisabled.ok && skillDisabled.data?.enabled === false,
      skillDisabled.output
    );
    const skillRelist = await command('skills list');
    check(
      'skills list reflects the disabled state',
      skillRelist.ok && skillRelist.data?.some((item) => item.name === 'ui-sdk' && item.enabled === false),
      skillRelist.output.split('\n')[1] || ''
    );
    const skillEnabled = await command('skills enable ui-sdk');
    check(
      'skills enable turns the skill back on',
      skillEnabled.ok && skillEnabled.data?.enabled === true,
      skillEnabled.output
    );
    const skillInstall = await command('skills install .agents/skills/ui-sdk --name=verify-skill');
    check(
      'skills install copies a source bundle into the data dir under a new name',
      skillInstall.ok &&
        skillInstall.data?.name === 'verify-skill' &&
        skillInstall.data?.source === 'data' &&
        skillInstall.data?.installed === true,
      skillInstall.output
    );
    const skillsAfterInstall = await command('skills list');
    check(
      'skills list shows both discovered and installed skills',
      skillsAfterInstall.ok &&
        skillsAfterInstall.data?.some((item) => item.name === 'verify-skill' && item.source === 'data') &&
        skillsAfterInstall.data?.some((item) => item.name === 'ui-sdk'),
      `count=${skillsAfterInstall.data?.length}`
    );
    const skillRemove = await command('skills remove verify-skill');
    check(
      'skills remove deletes the installed skill',
      skillRemove.ok && skillRemove.data?.removed === true,
      skillRemove.output
    );

    // Plugins manager: manifests add command aliases to the shared language.
    const pluginList = await command('plugin list');
    check(
      'plugin list starts empty in a fresh data dir',
      pluginList.ok && Array.isArray(pluginList.data) && pluginList.data.length === 0,
      pluginList.output
    );
    const pluginInstall = await command(
      'plugin install verifyplug {"description":"verify plugin","commands":{"verifycalc":"run math.evaluate expression=7*7","verifyargs":"run math.evaluate expression={args}"}}'
    );
    check(
      'plugin install stores a manifest with command aliases',
      pluginInstall.ok &&
        pluginInstall.data?.name === 'verifyplug' &&
        pluginInstall.data?.version === '0.1.0' &&
        pluginInstall.data?.commands?.verifycalc === 'run math.evaluate expression=7*7',
      pluginInstall.output
    );
    const pluginRun = await command('verifycalc');
    check(
      'installed plugin command alias executes via the command language',
      pluginRun.ok && pluginRun.output === '49',
      pluginRun.output
    );
    const pluginArgs = await command('verifyargs 8*8');
    check(
      'plugin command template expands {args}',
      pluginArgs.ok && pluginArgs.output === '64',
      pluginArgs.output
    );
    const pluginDisabled = await command('plugin disable verifyplug');
    check(
      'plugin disable stops alias resolution',
      pluginDisabled.ok && pluginDisabled.data?.enabled === false,
      pluginDisabled.output
    );
    const pluginBlocked = await command('verifycalc');
    check(
      'disabled plugin alias is no longer a command',
      !pluginBlocked.ok && /unknown command/.test(pluginBlocked.output),
      pluginBlocked.output
    );
    const pluginEnabled = await command('plugin enable verifyplug');
    check(
      'plugin enable restores alias resolution',
      pluginEnabled.ok && (await command('verifycalc')).output === '49',
      pluginEnabled.output
    );
    const pluginBad = await command(
      'plugin install badplug {"commands":{"px":"plugin list"}}'
    );
    check(
      'plugin manifest cannot map a command to the plugin manager',
      !pluginBad.ok && /must not invoke the 'plugin' command/.test(pluginBad.output),
      pluginBad.output
    );
    const pluginRemove = await command('plugin remove verifyplug');
    const pluginAfterRemove = await command('verifycalc');
    check(
      'plugin remove deletes the manifest and alias',
      pluginRemove.ok && pluginRemove.data?.removed === true && !pluginAfterRemove.ok,
      pluginRemove.output
    );

    // Plugin marketplace: search a remote registry, install with sha256
    // verification, execute the installed alias and reject a tampered manifest.
    const pluginRegistryUrl = `http://127.0.0.1:${providerPort}/plugin-registry.json`;
    const marketSearch = await command(`plugin search math --registry=${pluginRegistryUrl}`);
    check(
      'plugin search filters a remote registry by query and reports installed state',
      marketSearch.ok &&
        marketSearch.data?.registry_name === 'verify-registry' &&
        marketSearch.data?.registry_total === 2 &&
        marketSearch.data?.total === 1 &&
        marketSearch.data?.plugins?.[0]?.name === 'math-pack' &&
        marketSearch.data?.plugins?.[0]?.installed === false &&
        marketSearch.output.includes('math-pack v1.0.0') &&
        marketSearch.output.includes('[math]'),
      marketSearch.output.split('\n').slice(0, 2).join(' | ')
    );
    const marketInstall = await command(
      `plugin install math-pack --registry=${pluginRegistryUrl}`
    );
    const marketAlias = await command('pack-eval 6*7');
    const marketSearchAfter = await command(`plugin search math-pack --registry=${pluginRegistryUrl}`);
    check(
      'plugin install --registry verifies sha256, installs the manifest and runs its alias',
      marketInstall.ok &&
        marketInstall.data?.plugin?.name === 'math-pack' &&
        marketInstall.data?.plugin?.source === 'data' &&
        /^[0-9a-f]{64}$/.test(String(marketInstall.data?.sha256_verified)) &&
        String(marketInstall.data?.manifest_url).endsWith('/plugins/math-pack.json') &&
        marketInstall.output.includes('sha256 verified') &&
        marketAlias.ok &&
        marketAlias.output === '42' &&
        marketSearchAfter.ok &&
        marketSearchAfter.data?.plugins?.[0]?.installed === true,
      `${marketInstall.output.slice(0, 80)} alias=${marketAlias.output}`
    );
    const marketBad = await command(
      `plugin install bad-pack --registry=${pluginRegistryUrl}`
    );
    const marketList = await command('plugin list');
    check(
      'plugin install --registry rejects a sha256 mismatch and leaves the plugin uninstalled',
      !marketBad.ok &&
        /sha256 mismatch/.test(marketBad.output) &&
        !marketList.output.includes('bad-pack') &&
        !(await command('badeval')).ok,
      marketBad.output.slice(0, 110)
    );

    // MCP servers / connectors: add/list/test/tools/call/disable/remove.
    const mcpUrl = `http://127.0.0.1:${providerPort}/mcp`;
    const mcpEmpty = await command('mcp list');
    check(
      'mcp list starts empty',
      mcpEmpty.ok && Array.isArray(mcpEmpty.data) && mcpEmpty.data.length === 0,
      mcpEmpty.output
    );
    const mcpAdded = await command(`mcp add verify-mcp ${mcpUrl}`);
    check(
      'mcp add stores an HTTP MCP server',
      mcpAdded.ok &&
        mcpAdded.data?.name === 'verify-mcp' &&
        mcpAdded.data?.url === mcpUrl &&
        mcpAdded.data?.enabled === true,
      mcpAdded.output
    );
    const mcpDuplicate = await command(`mcp add verify-mcp ${mcpUrl}`);
    check(
      'mcp add rejects duplicate names',
      !mcpDuplicate.ok && /already exists/.test(mcpDuplicate.output),
      mcpDuplicate.output
    );
    const mcpBadUrl = await command('mcp add badmcp ftp://example.test/mcp');
    check(
      'mcp add rejects non-http(s) urls',
      !mcpBadUrl.ok && /must start with http/.test(mcpBadUrl.output),
      mcpBadUrl.output
    );
    const mcpTest = await command('mcp test verify-mcp');
    check(
      'mcp test performs initialize + tools/list and reports tools',
      mcpTest.ok &&
        mcpTest.data?.ok === true &&
        mcpTest.data?.count === 1 &&
        mcpTest.data?.tools?.[0]?.name === 'echo' &&
        mcpTest.output.includes('echo'),
      mcpTest.output
    );
    const mcpTools = await command('mcp tools verify-mcp');
    check(
      'mcp tools lists tool names and descriptions',
      mcpTools.ok &&
        mcpTools.data?.tools?.[0]?.name === 'echo' &&
        mcpTools.data?.tools?.[0]?.description === 'Echo text',
      mcpTools.output
    );
    const mcpCall = await command('mcp call verify-mcp echo {"text":"hello mcp"}');
    check(
      'mcp call invokes a remote tool and returns its text content',
      mcpCall.ok &&
        mcpCall.output === 'mcp echo: hello mcp' &&
        mcpCall.data?.result?.content?.[0]?.text === 'mcp echo: hello mcp',
      mcpCall.output
    );
    const mcpDisabled = await command('mcp disable verify-mcp');
    const mcpBlocked = await command('mcp test verify-mcp');
    check(
      'disabled MCP servers refuse network calls',
      mcpDisabled.ok &&
        mcpDisabled.data?.enabled === false &&
        !mcpBlocked.ok &&
        /disabled/.test(mcpBlocked.output),
      mcpBlocked.output
    );
    const mcpEnabled = await command('mcp enable verify-mcp');
    check(
      'mcp enable restores the server',
      mcpEnabled.ok && mcpEnabled.data?.enabled === true,
      mcpEnabled.output
    );
    const mcpRemoved = await command('mcp remove verify-mcp');
    const mcpAfter = await command('mcp list');
    check(
      'mcp remove deletes the server configuration',
      mcpRemoved.ok &&
        mcpRemoved.data?.removed === true &&
        mcpAfter.ok &&
        mcpAfter.data?.length === 0,
      mcpRemoved.output
    );

    // MCP OAuth: discovery + dynamic client registration + PKCE login,
    // redirect URL completion, bearer token use on a protected endpoint,
    // account summary, and logout.
    const oauthMcpUrl = `http://127.0.0.1:${providerPort}/mcp-oauth`;
    const oauthAdded = await command(`mcp add verify-oauth ${oauthMcpUrl}`);
    const oauthDenied = await command('mcp test verify-oauth');
    check(
      'protected MCP endpoint rejects calls before OAuth login',
      oauthAdded.ok && !oauthDenied.ok && /HTTP 401/.test(oauthDenied.output),
      oauthDenied.output.slice(0, 120)
    );
    const oauthLogin = await command('mcp login verify-oauth');
    const oauthAuthUrl = oauthLogin.data?.authorization_url ?? '';
    check(
      'mcp login discovers endpoints, registers a client and returns a PKCE authorization URL',
      oauthLogin.ok &&
        oauthAuthUrl.startsWith(`http://127.0.0.1:${providerPort}/authorize?`) &&
        oauthAuthUrl.includes('client_id=verify-oauth-client') &&
        oauthAuthUrl.includes('code_challenge_method=S256') &&
        oauthAuthUrl.includes('scope=mcp%3Aecho') &&
        !oauthAuthUrl.includes('verify-oauth-secret') &&
        Boolean(oauthLogin.data?.state) &&
        !oauthLogin.output.includes('verify-oauth-token'),
      oauthAuthUrl.slice(0, 140)
    );
    const oauthWrongState = await command(
      'mcp complete verify-oauth verify-code-123 --state=wrong-state'
    );
    check(
      'mcp complete rejects a mismatched OAuth state',
      !oauthWrongState.ok && /state mismatch/.test(oauthWrongState.output),
      oauthWrongState.output
    );
    const oauthLogin2 = await command('mcp login verify-oauth');
    const oauthRedirect = `http://127.0.0.1:8787/oauth/callback?code=verify-code-123&state=${oauthLogin2.data?.state ?? ''}`;
    const oauthComplete = await command(`mcp complete verify-oauth ${oauthRedirect}`);
    check(
      'mcp complete exchanges the code from a redirect URL and stores the OAuth account',
      oauthLogin2.ok &&
        oauthComplete.ok &&
        oauthComplete.data?.account?.type === 'oauth' &&
        oauthComplete.data?.account?.scope === 'mcp:echo' &&
        oauthComplete.data?.account?.has_refresh_token === true &&
        oauthComplete.data?.account?.expired === false &&
        !JSON.stringify(oauthComplete.data).includes('verify-oauth-token'),
      oauthComplete.output
    );
    const oauthList = await command('mcp list');
    const oauthServer = oauthList.data?.find?.((item) => item.name === 'verify-oauth');
    const oauthTest = await command('mcp test verify-oauth');
    const oauthCall = await command('mcp call verify-oauth echo {"text":"authed"}');
    check(
      'OAuth bearer token authorizes mcp test and mcp call; list exposes the account summary',
      oauthList.ok &&
        oauthServer?.oauth?.type === 'oauth' &&
        oauthServer?.oauth?.scope === 'mcp:echo' &&
        oauthTest.ok &&
        oauthTest.data?.oauth?.expired === false &&
        oauthTest.data?.count === 1 &&
        oauthCall.ok &&
        oauthCall.output === 'mcp echo: authed',
      oauthCall.output
    );
    const oauthLogout = await command('mcp logout verify-oauth');
    const oauthAfterLogout = await command('mcp test verify-oauth');
    const oauthRemoved = await command('mcp remove verify-oauth');
    check(
      'mcp logout removes the OAuth account so the protected endpoint rejects again',
      oauthLogout.ok &&
        !oauthAfterLogout.ok &&
        /HTTP 401/.test(oauthAfterLogout.output) &&
        oauthRemoved.ok,
      oauthAfterLogout.output.slice(0, 100)
    );

    // Token usage & cost analytics aggregated from message metadata.
    const usageSummary = await command('usage summary');
    const usageSessions = usageSummary.data?.sessions ?? [];
    const usageModels = usageSummary.data?.models ?? [];
    const usageDaily = usageSummary.data?.daily ?? [];
    const usageRequests = usageSummary.data?.requests ?? 0;
    check(
      'usage summary aggregates mock chat usage across sessions, models and daily buckets',
      usageSummary.ok &&
        usageRequests >= 3 &&
        usageSummary.data?.prompt_tokens === usageRequests * 12 &&
        usageSummary.data?.completion_tokens === usageRequests * 5 &&
        usageSummary.data?.total_tokens === usageRequests * 17 &&
        usageSessions.reduce((sum, item) => sum + item.requests, 0) === usageRequests &&
        usageSessions.reduce((sum, item) => sum + item.total_tokens, 0) === usageSummary.data?.total_tokens &&
        usageModels.reduce((sum, item) => sum + item.total_tokens, 0) === usageSummary.data?.total_tokens &&
        usageModels.some((item) => item.model === 'verify-model' && typeof item.priced === 'boolean') &&
        usageDaily.reduce((sum, item) => sum + item.total_tokens, 0) === usageSummary.data?.total_tokens &&
        usageDaily.every((item) => /^\d{4}-\d{2}-\d{2}$/.test(item.date)) &&
        typeof usageSummary.data?.estimated_cost_usd === 'number' &&
        usageSummary.output.startsWith(`usage summary: ${usageRequests} request(s)`),
      `requests=${usageRequests} total=${usageSummary.data?.total_tokens} sessions=${usageSessions.length} models=${usageModels.length}`
    );
    const usageVision = await command('usage summary --session=verify-vision');
    check(
      'usage summary --session scopes totals to one session',
      usageVision.ok &&
        usageVision.data?.scope === 'verify-vision' &&
        usageVision.data?.requests === 2 &&
        usageVision.data?.prompt_tokens === 24 &&
        usageVision.data?.completion_tokens === 10 &&
        usageVision.data?.total_tokens === 34 &&
        usageVision.data?.sessions?.length === 1 &&
        usageVision.data?.sessions?.[0]?.session === 'verify-vision' &&
        usageVision.data?.models?.length === 1 &&
        usageVision.data?.models?.[0]?.model === 'verify-model' &&
        usageVision.output.startsWith('usage summary (session verify-vision): 2 request(s)'),
      `requests=${usageVision.data?.requests} total=${usageVision.data?.total_tokens}`
    );
    const usageMissing = await command('usage summary --session=nope');
    const usageUnknown = await command('usage fly');
    const usageDefault = await command('usage');
    check(
      'usage rejects unknown sessions/actions and defaults to summary',
      !usageMissing.ok &&
        /session 'nope' not found/.test(usageMissing.output) &&
        !usageUnknown.ok &&
        /unknown usage action/.test(usageUnknown.output) &&
        usageDefault.ok &&
        usageDefault.data?.requests === usageRequests,
      usageMissing.output.slice(0, 80)
    );

    // Prompt template library / custom slash commands.
    const promptEmpty = await command('prompt list');
    const promptSetReview = await command(
      'prompt set review "Review this diff for bugs:\\n{args}" --title="Code review" --description="Bug-focused review" --tags="code,review"'
    );
    const promptList = await command('prompt list');
    const promptShow = await command('prompt show review');
    check(
      'prompt set stores a template with title/description/tags and prompt list/show expose it',
      promptEmpty.ok &&
        promptEmpty.data?.length === 0 &&
        promptSetReview.ok &&
        promptSetReview.data?.name === 'review' &&
        promptSetReview.data?.title === 'Code review' &&
        promptSetReview.data?.description === 'Bug-focused review' &&
        promptSetReview.data?.tags?.join(',') === 'code,review' &&
        promptSetReview.data?.body === 'Review this diff for bugs:\n{args}' &&
        promptList.ok &&
        promptList.data?.length === 1 &&
        promptList.output.includes('review') &&
        promptList.output.includes('Code review') &&
        promptShow.ok &&
        promptShow.data?.body === 'Review this diff for bugs:\n{args}',
      promptSetReview.output
    );
    const promptRender = await command('prompt render review "changed line"');
    const promptRenderFlag = await command('prompt render review --args="flagged args"');
    const promptSetExplain = await command('prompt set explain "Explain this code" --tags=code');
    const promptExplain = await command('prompt render explain "fn main() {}"');
    const promptExplainNoArgs = await command('prompt render explain');
    check(
      'prompt render expands {args} and appends arguments when a template has no placeholder',
      promptRender.ok &&
        promptRender.output === 'Review this diff for bugs:\nchanged line' &&
        promptRender.data?.args === 'changed line' &&
        promptRenderFlag.ok &&
        promptRenderFlag.output === 'Review this diff for bugs:\nflagged args' &&
        promptSetExplain.ok &&
        promptExplain.ok &&
        promptExplain.output === 'Explain this code\n\nfn main() {}' &&
        promptExplainNoArgs.ok &&
        promptExplainNoArgs.output === 'Explain this code',
      promptRender.output.split('\n').join(' | ')
    );
    const promptUpdated = await command('prompt set review "Line review:\\n{{args}}"');
    const promptMissing = await command('prompt render missing arg');
    const promptBadName = await command('prompt set Bad\\ Name hello');
    const promptRemoved = await command('prompt remove explain');
    const promptAfterRemove = await command('prompt render explain');
    check(
      'prompt set preserves metadata on update and validation/remove paths work',
      promptUpdated.ok &&
        promptUpdated.data?.title === 'Code review' &&
        promptUpdated.data?.tags?.join(',') === 'code,review' &&
        promptUpdated.data?.body === 'Line review:\n{{args}}' &&
        !promptMissing.ok &&
        /prompt template 'missing' not found/.test(promptMissing.output) &&
        !promptBadName.ok &&
        /invalid prompt template name/.test(promptBadName.output) &&
        promptRemoved.ok &&
        !promptAfterRemove.ok,
      promptUpdated.output
    );
    const promptUpdatedRender = await command('prompt render review "double braces"');
    check(
      'prompt render supports {{args}} placeholders after an update',
      promptUpdatedRender.ok && promptUpdatedRender.output === 'Line review:\ndouble braces',
      promptUpdatedRender.output.split('\n').join(' | ')
    );

    // Real-time collaboration: SSE presence, shared draft and command fan-out.
    const collabRoom = 'room-verify';
    const sseA = await openSse(
      `/api/collaboration/stream?client=verify-win-a&session=${collabRoom}`
    );
    const helloA = await sseA.waitFor('hello');
    const presenceOne = await sseA.waitFor('presence', (data) => data.count === 1);
    const sseB = await openSse(
      `/api/collaboration/stream?client=verify-win-b&session=${collabRoom}`
    );
    const helloB = await sseB.waitFor('hello', (data) => data.count === 2);
    const presenceTwo = await sseA.waitFor('presence', (data) => data.count === 2);
    const presenceResponse = await fetch(
      `${base}/api/collaboration/presence?session=${collabRoom}`
    );
    const presenceSnapshot = await presenceResponse.json();
    check(
      'collaboration SSE streams hello/presence and /api/collaboration/presence lists connected windows',
      sseA.response.ok &&
        String(sseA.response.headers.get('content-type')).includes('text/event-stream') &&
        helloA.client === 'verify-win-a' &&
        helloA.session === collabRoom &&
        presenceOne.count === 1 &&
        helloB.count === 2 &&
        presenceTwo.clients.some((client) => client.client === 'verify-win-b') &&
        presenceResponse.status === 200 &&
        presenceSnapshot.count === 2 &&
        presenceSnapshot.clients.length === 2,
      `clients=${presenceSnapshot.count} hello=${helloA.client}/${helloB.client}`
    );
    const draftResponse = await fetch(`${base}/api/collaboration/draft`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({
        client: 'verify-win-a',
        session: collabRoom,
        text: 'shared draft text'
      })
    });
    const draftResult = await draftResponse.json();
    const draftA = await sseA.waitFor('draft', (data) => data.text === 'shared draft text');
    const draftB = await sseB.waitFor('draft', (data) => data.text === 'shared draft text');
    const chatCommand = await command(`chat cross-window verify --session=${collabRoom}`);
    const commandA = await sseA.waitFor(
      'command',
      (data) => data.command === 'chat' && data.session === collabRoom && data.ok === true
    );
    const commandB = await sseB.waitFor(
      'command',
      (data) => data.command === 'chat' && data.session === collabRoom && data.ok === true
    );
    check(
      'collaboration broadcasts shared drafts and command events with session to every window',
      draftResponse.status === 200 &&
        draftResult.ok === true &&
        draftResult.chars === 17 &&
        draftA.client === 'verify-win-a' &&
        draftB.session === collabRoom &&
        chatCommand.ok === true &&
        commandA.command === 'chat' &&
        commandB.session === collabRoom,
      `draft=${draftResult.chars} command=${commandA.command} session=${commandA.session}`
    );
    sseB.close();
    await command('status');
    const presenceAfter = await sseA.waitFor(
      'presence',
      (data) => data.count === 1 && data.clients[0]?.client === 'verify-win-a'
    );
    const presenceAfterResponse = await fetch(`${base}/api/collaboration/presence`);
    const presenceAfterSnapshot = await presenceAfterResponse.json();
    sseA.close();
    check(
      'closing one window removes it from collaboration presence for the remaining window',
      presenceAfter.count === 1 &&
        presenceAfter.clients[0].client === 'verify-win-a' &&
        presenceAfterSnapshot.count === 1,
      `remaining=${presenceAfter.clients[0]?.client}`
    );

    // Desktop packaging: portable bundle with release manifest + checksums.
    const packageOut = join(dataDir, 'dist');
    const binaryName = process.platform === 'win32' ? 'wor-desktop.exe' : 'wor-desktop';
    let packageLog = '';
    let packageError = '';
    try {
      packageLog = execFileSync(
        process.execPath,
        [
          'scripts/package-desktop.mjs',
          '--profile=debug',
          '--skip-build',
          `--out=${packageOut}`
        ],
        { cwd: root, encoding: 'utf8' }
      );
    } catch (err) {
      packageError = String(err.stderr || err.message || err);
    }
    const packageBundleLine = packageLog
      .split(/\r?\n/)
      .find((line) => line.startsWith('PACKAGE bundle='));
    const packageBundle = packageBundleLine
      ? packageBundleLine.slice('PACKAGE bundle='.length)
      : '';
    let packageOk = false;
    let packageDetail = packageError.slice(0, 120);
    if (packageBundle && existsSync(join(packageBundle, 'release.json'))) {
      try {
        const release = JSON.parse(readFileSync(join(packageBundle, 'release.json'), 'utf8'));
        const updateManifest = JSON.parse(readFileSync(join(packageOut, 'update.json'), 'utf8'));
        const sums = readFileSync(join(packageBundle, 'SHA256SUMS.txt'), 'utf8');
        const binaryFile = join(packageBundle, binaryName);
        const binaryEntry = release.files?.find((file) => file.path === binaryName);
        const actualBinarySha = existsSync(binaryFile)
          ? createHash('sha256').update(readFileSync(binaryFile)).digest('hex')
          : '';
        const zipName = readdirSync(packageOut).find((name) => name.endsWith('.zip'));
        const zipFile = zipName ? join(packageOut, zipName) : '';
        const actualZipSha = zipFile
          ? createHash('sha256').update(readFileSync(zipFile)).digest('hex')
          : '';
        packageDetail = `version=${release.version} files=${release.files?.length} bytes=${release.total_bytes} zip=${zipName || 'none'} zipShaOk=${actualZipSha === updateManifest.sha256}`;
        packageOk =
          packageLog.includes('PACKAGE update_manifest=') &&
          packageLog.includes('PACKAGE zip=') &&
          existsSync(binaryFile) &&
          existsSync(join(packageBundle, 'ui', 'index.html')) &&
          existsSync(join(packageBundle, 'release.json')) &&
          existsSync(join(packageBundle, 'SHA256SUMS.txt')) &&
          release.version === '0.1.0' &&
          Array.isArray(release.files) &&
          release.files.length >= 4 &&
          release.files.every((file) => /^[0-9a-f]{64}$/.test(file.sha256)) &&
          binaryEntry?.sha256 === actualBinarySha &&
          sums.includes(`${actualBinarySha}  ${binaryName}`) &&
          updateManifest.version === '0.1.0' &&
          updateManifest.channel === 'stable' &&
          Boolean(zipName) &&
          updateManifest.url === zipName &&
          updateManifest.sha256 === actualZipSha &&
          updateManifest.size === readFileSync(zipFile).length;
      } catch (err) {
        packageDetail = `parse error: ${err.message}`;
      }
    }
    check(
      'package-desktop.mjs builds a portable bundle with release.json, update.json and SHA256SUMS',
      packageOk,
      packageDetail
    );

    const totalMs = timings.reduce((sum, item) => sum + item.ms, 0);
    const slowest = [...timings]
      .filter((item) => item.ms > 0)
      .sort((a, b) => b.ms - a.ms)
      .slice(0, 3)
      .map((item) => `${item.name} ${item.ms}ms`)
      .join(', ');
    console.log(`TIMING total=${totalMs}ms slowest: ${slowest}`);
    console.log(`\nALL ${steps.length} CHECKS PASSED`);
  } catch (err) {
    console.error('\nVERIFY FAILED:', err.message);
    if (serverLog.trim()) console.error('--- server log ---\n' + serverLog);
    process.exitCode = 1;
  } finally {
    server.kill();
    mockProvider.close();
    await sleep(200);
    try {
      rmSync(dataDir, { recursive: true, force: true });
    } catch {
      // best effort cleanup
    }
  }
}

main();
