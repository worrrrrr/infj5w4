#!/usr/bin/env node
// Headless verification of the WOR desktop shell. Never opens a visible
// window: CLI checks run `wor-desktop --check*`, then `--serve-workspace`
// starts the exact same embedded API + static server used by the WebView
// window and a headless Chromium/Edge (CDP) drives real DOM interactions
// against the built workspace UI (chat, plan review, automations, files,
// reading).
import { spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { createServer, get as httpGet } from 'node:http';
import {
  mkdtempSync,
  rmSync,
  existsSync,
  mkdirSync,
  writeFileSync
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import net from 'node:net';

const root = resolve(import.meta.dirname, '..');
const desktopBin = resolve(
  root,
  'target/debug',
  process.platform === 'win32' ? 'wor-desktop.exe' : 'wor-desktop'
);
const uiDir = resolve(root, 'apps/web/ui/build');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function findBrowser() {
  const candidates = [
    process.env.WOR_BROWSER_PATH,
    process.platform === 'win32' && 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe',
    process.platform === 'win32' && 'C:/Program Files/Microsoft/Edge/Application/msedge.exe',
    process.platform === 'win32' && 'C:/Program Files/Google/Chrome/Application/chrome.exe',
    process.platform === 'win32' && 'C:/Program Files (x86)/Google/Chrome/Application/chrome.exe',
    process.platform === 'darwin' && '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
    process.platform === 'linux' && '/usr/bin/google-chrome',
    process.platform === 'linux' && '/usr/bin/chromium'
  ].filter(Boolean);
  return candidates.find((candidate) => existsSync(candidate)) ?? null;
}

const freePort = () =>
  new Promise((resolvePort, reject) => {
    const server = net.createServer();
    server.once('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const { port } = server.address();
      server.close(() => resolvePort(port));
    });
  });

if (!existsSync(desktopBin)) {
  console.error(`Missing ${desktopBin}; run: cargo build -p wor-desktop`);
  process.exit(2);
}
if (!existsSync(join(uiDir, 'index.html'))) {
  console.error(`Missing ${uiDir}/index.html; run: npm run build in apps/web/ui`);
  process.exit(2);
}

const steps = [];
const check = (name, ok, detail = '') => {
  steps.push({ name, ok });
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}${detail ? ` — ${detail}` : ''}`);
  if (!ok) throw new Error(`step failed: ${name}`);
};

const run = (args) => {
  const result = spawnSync(desktopBin, args, {
    cwd: root,
    encoding: 'utf8',
    env: { ...process.env, WOR_STATIC_DIR: '', WOR_CONFIG: '', WOR_DATA_DIR: '' }
  });
  return {
    status: result.status,
    stdout: (result.stdout || '').trim(),
    stderr: (result.stderr || '').trim()
  };
};

/** Open a peer SSE collaboration stream (simulates a second window). */
function openPeerSse(url) {
  return new Promise((resolvePeer, rejectPeer) => {
    const req = httpGet(url, (res) => {
      const headersOk =
        res.statusCode === 200 &&
        String(res.headers['content-type'] || '').includes('text/event-stream');
      if (!headersOk) {
        let errorBody = '';
        res.setEncoding('utf8');
        res.on('data', (chunk) => (errorBody += chunk));
        res.on('end', () =>
          resolvePeer({ req, res, events: [], headersOk: false, body: errorBody.slice(0, 200) })
        );
        return;
      }
      res.setEncoding('utf8');
      const events = [];
      let buffer = '';
      res.on('data', (chunk) => {
        buffer += chunk;
        let index;
        while ((index = buffer.indexOf('\n\n')) >= 0) {
          const block = buffer.slice(0, index);
          buffer = buffer.slice(index + 2);
          let event = '';
          let data = '';
          for (const line of block.split('\n')) {
            if (line.startsWith('event: ')) event = line.slice(7).trim();
            else if (line.startsWith('data: ')) data += line.slice(6);
          }
          if (event && data) {
            try {
              events.push({ event, data: JSON.parse(data) });
            } catch {
              // ignore malformed blocks
            }
          }
        }
      });
      resolvePeer({ req, res, events, headersOk });
    });
    req.on('error', (err) => {
      if (err.code !== 'ECONNRESET') rejectPeer(err);
    });
  });
}

/** Mock OpenAI-compatible provider for the AI chat / usage footer UI checks. */
function startMockProvider(port) {
  return new Promise((resolveStart, rejectStart) => {
    const server = createServer((req, res) => {
      if (req.method === 'GET' && req.url === '/.well-known/oauth-authorization-server') {
        const origin = `http://${req.headers.host}`;
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(
          JSON.stringify({
            issuer: origin,
            authorization_endpoint: `${origin}/authorize`,
            token_endpoint: `${origin}/token`,
            registration_endpoint: `${origin}/register`,
            scopes_supported: ['mcp:tools']
          })
        );
        return;
      }
      if (req.method === 'POST' && req.url === '/register') {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ client_id: 'ui-oauth-client' }));
        return;
      }
      if (req.method === 'POST' && req.url === '/token') {
        let body = '';
        req.on('data', (chunk) => (body += chunk));
        req.on('end', () => {
          const form = new URLSearchParams(body);
          if (
            form.get('grant_type') === 'authorization_code' &&
            form.get('code') === 'ui-code-456' &&
            form.get('client_id') === 'ui-oauth-client' &&
            String(form.get('code_verifier') ?? '').length >= 43
          ) {
            res.writeHead(200, { 'Content-Type': 'application/json' });
            res.end(
              JSON.stringify({
                access_token: 'ui-oauth-access',
                refresh_token: 'ui-oauth-refresh',
                token_type: 'Bearer',
                expires_in: 3600,
                scope: 'mcp:tools'
              })
            );
            return;
          }
          res.writeHead(400, { 'Content-Type': 'application/json' });
          res.end(JSON.stringify({ error: 'invalid_grant' }));
        });
        return;
      }
      if (req.method === 'POST' && req.url === '/mcp') {
        let body = '';
        req.on('data', (chunk) => (body += chunk));
        req.on('end', () => {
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
                  serverInfo: { name: 'ui-mcp', version: '1.0' }
                }
              },
              200,
              { 'Mcp-Session-Id': 'ui-mcp-session' }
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
            send({ jsonrpc: '2.0', id: rpc.id ?? null, error: { code: -32601, message: 'not found' } });
          }
        });
        return;
      }
      if (req.method === 'GET' && req.url === '/plugins/ui-math-pack.json') {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(
          '{"name":"ui-math-pack","version":"1.0.0","description":"UI marketplace math","commands":{"uimath":"run math.evaluate expression=6*7"}}'
        );
        return;
      }
      if (req.method === 'GET' && req.url === '/plugin-registry.json') {
        const manifest =
          '{"name":"ui-math-pack","version":"1.0.0","description":"UI marketplace math","commands":{"uimath":"run math.evaluate expression=6*7"}}';
        const sha = createHash('sha256').update(manifest).digest('hex');
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(
          JSON.stringify({
            name: 'UI Registry',
            version: '1.0.0',
            plugins: [
              {
                name: 'ui-math-pack',
                version: '1.0.0',
                description: 'UI marketplace math',
                tags: ['math'],
                manifest_url: '/plugins/ui-math-pack.json',
                sha256: sha
              },
              {
                name: 'ui-other-pack',
                version: '0.1.0',
                description: 'Other plugin',
                tags: ['other'],
                manifest_url: '/plugins/ui-math-pack.json',
                sha256: sha
              }
            ]
          })
        );
        return;
      }
      if (req.method === 'GET' && req.url === '/release.json') {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(
          JSON.stringify({
            version: '9.9.9',
            channel: 'stable',
            notes: 'UI update available',
            url: 'update-artifact.bin'
          })
        );
        return;
      }
      if (req.method === 'GET' && req.url === '/auto') {
        const html =
          '<!doctype html><html><head><title>Automation UI</title></head><body><h1 id="head">Automation UI page</h1><input id="name" /><button id="go" onclick="document.getElementById(\'out\').textContent = \'hello \' + document.getElementById(\'name\').value">Go</button><div id="out">idle</div><script>window.__loaded = true;</script></body></html>';
        res.writeHead(200, { 'Content-Type': 'text/html; charset=utf-8' });
        res.end(html);
        return;
      }
      if (req.method === 'GET' && req.url === '/v1/models') {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ data: [{ id: 'ui-verify-model' }] }));
        return;
      }
      if (req.method === 'POST' && req.url === '/v1/images/generations') {
        let body = '';
        req.on('data', (chunk) => (body += chunk));
        req.on('end', () => {
          let parsed = {};
          try {
            parsed = JSON.parse(body);
          } catch {
            // ignored
          }
          const png = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3, 4]);
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(
            JSON.stringify({
              data: [
                {
                  b64_json: png.toString('base64'),
                  revised_prompt: `${parsed.prompt ?? ''} (revised)`
                }
              ]
            })
          );
        });
        return;
      }
      if (req.method === 'POST' && req.url === '/v1/chat/completions') {
        let body = '';
        req.on('data', (chunk) => (body += chunk));
        req.on('end', () => {
          let parsed = {};
          try {
            parsed = JSON.parse(body);
          } catch {
            // ignored
          }
          const lastMessage = parsed.messages?.[parsed.messages.length - 1];
          let last = '';
          let imageCount = 0;
          if (Array.isArray(lastMessage?.content)) {
            for (const part of lastMessage.content) {
              if (part?.type === 'text') last += part.text ?? '';
              if (part?.type === 'image_url') imageCount += 1;
            }
          } else {
            last = lastMessage?.content ?? '';
          }
          const imageSuffix = imageCount > 0 ? ` [${imageCount} image]` : '';
          const systemText =
            typeof parsed.messages?.[0]?.content === 'string' ? parsed.messages[0].content : '';
          const content = systemText.includes('team reviewer')
            ? 'reviewer-ok: UI team reviewed'
            : `mock-ui-reply: ${last}${imageSuffix}`;
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(
            JSON.stringify({
              choices: [{ message: { role: 'assistant', content } }],
              usage: { prompt_tokens: 12, completion_tokens: 5, total_tokens: 17 }
            })
          );
        });
        return;
      }
      res.writeHead(404).end();
    });
    server.once('error', rejectStart);
    server.listen(port, '127.0.0.1', () => resolveStart(server));
  });
}

/** Start `wor-desktop --serve-workspace` and resolve its printed URL. */
function startWorkspaceServer(dataDir) {
  return new Promise((resolveStart, rejectStart) => {
    const child = spawn(
      desktopBin,
      ['--serve-workspace', '--addr', '127.0.0.1:0', '--data-dir', dataDir, '--static-dir', uiDir],
      {
        cwd: root,
        env: {
          ...process.env,
          WOR_STATIC_DIR: '',
          WOR_UI_VERIFY_KEY: 'ui-verify-secret'
        },
        stdio: ['ignore', 'pipe', 'pipe']
      }
    );
    let out = '';
    let err = '';
    let settled = false;
    const timer = setTimeout(() => {
      if (!settled) {
        settled = true;
        rejectStart(new Error(`workspace server did not print URL: ${out} ${err}`));
      }
    }, 10000);
    child.stdout.on('data', (chunk) => {
      out += chunk.toString();
      const match = out.match(/listening on (http:\/\/\S+)/);
      if (match && !settled) {
        settled = true;
        clearTimeout(timer);
        resolveStart({ child, url: match[1] });
      }
    });
    child.stderr.on('data', (chunk) => (err += chunk.toString()));
    child.on('exit', (code) => {
      if (!settled) {
        settled = true;
        clearTimeout(timer);
        rejectStart(new Error(`workspace server exited early (${code}): ${err}`));
      }
    });
  });
}

/** Minimal Chrome DevTools Protocol client over Node's built-in WebSocket. */
async function connectCdp(port) {
  let page = null;
  for (let i = 0; i < 60; i += 1) {
    try {
      const targets = await fetch(`http://127.0.0.1:${port}/json/list`).then((r) => r.json());
      page = targets.find((target) => target.type === 'page' && target.webSocketDebuggerUrl);
      if (page) break;
    } catch {
      // browser still starting
    }
    await sleep(150);
  }
  if (!page) throw new Error('headless browser did not expose a CDP page target');
  const ws = new WebSocket(page.webSocketDebuggerUrl);
  await new Promise((resolveOpen, rejectOpen) => {
    ws.addEventListener('open', resolveOpen, { once: true });
    ws.addEventListener('error', () => rejectOpen(new Error('CDP websocket failed')), { once: true });
  });
  let nextId = 0;
  const pending = new Map();
  const pageErrors = [];
  ws.addEventListener('message', (event) => {
    const message = JSON.parse(typeof event.data === 'string' ? event.data : String(event.data));
    if (message.id && pending.has(message.id)) {
      const { resolveCall, rejectCall } = pending.get(message.id);
      pending.delete(message.id);
      if (message.error) rejectCall(new Error(JSON.stringify(message.error)));
      else resolveCall(message.result);
      return;
    }
    if (message.method === 'Runtime.exceptionThrown') {
      const details = message.params?.exceptionDetails;
      pageErrors.push(details?.exception?.description || details?.text || 'exception');
    }
    if (message.method === 'Log.entryAdded' && message.params?.entry?.level === 'error') {
      const entry = message.params.entry;
      const text = `${entry.text || ''} ${entry.url || ''}`.trim();
      if (!/favicon/i.test(text)) pageErrors.push(text);
    }
  });
  const send = (method, params = {}) =>
    new Promise((resolveCall, rejectCall) => {
      const id = ++nextId;
      pending.set(id, { resolveCall, rejectCall });
      ws.send(JSON.stringify({ id, method, params }));
    });
  const evaluate = async (expression) => {
    const result = await send('Runtime.evaluate', {
      expression,
      awaitPromise: true,
      returnByValue: true
    });
    if (result.exceptionDetails) {
      throw new Error(
        result.exceptionDetails.exception?.description ||
          result.exceptionDetails.text ||
          'evaluation failed'
      );
    }
    return result.result?.value;
  };
  await send('Page.enable');
  await send('Runtime.enable');
  await send('Log.enable');
  return { ws, send, evaluate, pageErrors };
}

async function runUiTests(desktopUrl, mcpUrl) {
  const browserPath = findBrowser();
  if (!browserPath) {
    console.log('SKIP  headless browser UI checks (no Edge/Chrome found; set WOR_BROWSER_PATH)');
    return false;
  }
  const cdpPort = await freePort();
  const profileDir = mkdtempSync(join(tmpdir(), 'wor-desktop-profile-'));
  const browser = spawn(
    browserPath,
    [
      '--headless=new',
      `--remote-debugging-port=${cdpPort}`,
      `--user-data-dir=${profileDir}`,
      '--no-first-run',
      '--no-default-browser-check',
      '--disable-gpu',
      '--disable-extensions',
      '--window-size=1440,900',
      'about:blank'
    ],
    { stdio: 'ignore' }
  );
  let cdp = null;
  try {
    cdp = await connectCdp(cdpPort);
    const { evaluate } = cdp;
    const waitFor = async (expression, label, timeout = 20000) => {
      const deadline = Date.now() + timeout;
      let last = '';
      while (Date.now() < deadline) {
        try {
          const value = await evaluate(expression);
          if (value) return value;
          last = JSON.stringify(value);
        } catch (err) {
          last = String(err.message).slice(0, 200);
        }
        await sleep(200);
      }
      throw new Error(`timeout waiting for ${label} (last=${last})`);
    };
    const fill = (selector, value) =>
      evaluate(`(() => {
        const el = document.querySelector(${JSON.stringify(selector)});
        if (!el) return false;
        const proto = el instanceof HTMLTextAreaElement ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
        const set = Object.getOwnPropertyDescriptor(proto, 'value').set;
        set.call(el, ${JSON.stringify(value)});
        el.dispatchEvent(new Event('input', { bubbles: true }));
        el.dispatchEvent(new Event('change', { bubbles: true }));
        return true;
      })()`);
    const setSelect = (selector, value) =>
      evaluate(`(() => {
        const el = document.querySelector(${JSON.stringify(selector)});
        if (!el) return false;
        const set = Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, 'value').set;
        set.call(el, ${JSON.stringify(value)});
        el.dispatchEvent(new Event('change', { bubbles: true }));
        return true;
      })()`);
    const clickByText = (scope, selector, text) =>
      evaluate(`(() => {
        const root = document.querySelector(${JSON.stringify(scope)}) || document;
        const el = Array.from(root.querySelectorAll(${JSON.stringify(selector)})).find((node) =>
          (node.textContent || '').trim().includes(${JSON.stringify(text)})
        );
        if (!el) return false;
        el.click();
        return true;
      })()`);
    const click = (selector) =>
      evaluate(`(() => {
        const el = document.querySelector(${JSON.stringify(selector)});
        if (!el) return false;
        el.click();
        return true;
      })()`);
    const sendChat = async (text) => {
      await fill('#workspace-input', text);
      await sleep(120);
      await evaluate(`(() => {
        const button = document.querySelector('button[aria-label="ส่งข้อความ"]');
        if (!button || button.disabled) return false;
        button.click();
        return true;
      })()`);
    };

    await cdp.send('Page.navigate', { url: desktopUrl });
    const loaded = await waitFor(
      `document.readyState === 'complete' &&
       Boolean(document.querySelector('select[aria-label="Mode"]')) &&
       document.body.innerText.includes('5/5 healthy')`,
      'workspace UI to load from the desktop server'
    );
    check(
      'headless UI: workspace loads from the desktop-embedded server',
      loaded === true,
      `${desktopUrl} title="${await evaluate('document.title')}"`
    );

    // 1. Build mode chat executes a real task through the embedded API.
    await setSelect('select[aria-label="Mode"]', 'build');
    await sendChat('calculate 6*7');
    const built = await waitFor(
      `document.querySelector('.chat-messages')?.innerText.includes('succeeded: 42')`,
      'Build mode math result'
    );
    check('headless UI: Build mode chat executes a tool (succeeded: 42)', built === true);

    // 2. Plan review card -> approve -> executes.
    await click('button[aria-label="เมนูคำสั่ง"]');
    await waitFor(`Boolean(document.querySelector('[role="menuitem"]'))`, 'composer menu');
    await clickByText('body', '[role="menuitem"]', 'New chat');
    await setSelect('select[aria-label="Mode"]', 'plan');
    await sendChat('calculate 2+2');
    await waitFor(
      `Boolean(document.querySelector('.plan-approve')) &&
       document.querySelector('.chat-plan')?.innerText.includes('รอตรวจสอบ')`,
      'plan review card'
    );
    await click('.plan-approve');
    const planApproved = await waitFor(
      `(() => {
        const text = document.querySelector('.chat-messages')?.innerText || '';
        const meta = Array.from(document.querySelectorAll('.chat-plan-meta')).map((e) => e.innerText).join('|');
        return text.includes('succeeded: 4') && meta.includes('อนุมัติแล้ว');
      })()`,
      'approved plan execution'
    );
    check('headless UI: Plan mode review card approves and executes (succeeded: 4)', planApproved === true);

    // 2a2. Chat mode with mock provider: token usage footer, feedback, read aloud.
    await click('button[aria-label="เมนูคำสั่ง"]');
    await waitFor(`Boolean(document.querySelector('[role="menuitem"]'))`, 'composer menu');
    await clickByText('body', '[role="menuitem"]', 'New chat');
    await setSelect('select[aria-label="Mode"]', 'chat');
    await waitFor(
      `document.querySelector('select[aria-label="Mode"]')?.value === 'chat' &&
       document.querySelector('select[aria-label="Model"]')?.value === 'ui-verify-model'`,
      'chat mode with loaded model'
    );
    await sendChat('hello usage');
    const usageFooter = await waitFor(
      `(() => {
        const rows = document.querySelectorAll('.chat-row.assistant');
        const row = rows[rows.length - 1];
        if (!row) return false;
        const text = row.querySelector('.chat-text')?.textContent || '';
        const footer = row.querySelector('.usage-footer')?.innerText || '';
        if (!text.includes('mock-ui-reply') || !footer.includes('17 total')) return false;
        return { text: text.slice(0, 40), footer };
      })()`,
      'assistant reply with usage footer'
    );
    check(
      'headless UI: Chat mode reply shows token usage footer (12 in / 5 out / 17 total)',
      usageFooter &&
        usageFooter.footer.includes('12 in') &&
        usageFooter.footer.includes('5 out') &&
        usageFooter.footer.includes('17 total'),
      String(usageFooter?.footer || '').replace(/\n/g, ' ')
    );
    await evaluate(
      `(() => {
        const rows = document.querySelectorAll('.chat-row.assistant');
        const row = rows[rows.length - 1];
        const btn = row?.querySelector('button[aria-label="ถูกใจ"]');
        if (!btn) return false;
        btn.click();
        return true;
      })()`
    );
    await waitFor(
      `(() => {
        const rows = document.querySelectorAll('.chat-row.assistant');
        const row = rows[rows.length - 1];
        return row?.querySelector('button[aria-label="ถูกใจ"]')?.getAttribute('aria-pressed') === 'true';
      })()`,
      'like feedback'
    );
    await evaluate(
      `(() => {
        const rows = document.querySelectorAll('.chat-row.assistant');
        const row = rows[rows.length - 1];
        const btn = row?.querySelector('button[aria-label="ไม่ถูกใจ"]');
        if (!btn) return false;
        btn.click();
        return true;
      })()`
    );
    const feedbackState = await waitFor(
      `(() => {
        const rows = document.querySelectorAll('.chat-row.assistant');
        const row = rows[rows.length - 1];
        if (!row) return false;
        const like = row.querySelector('button[aria-label="ถูกใจ"]')?.getAttribute('aria-pressed');
        const dislike = row.querySelector('button[aria-label="ไม่ถูกใจ"]')?.getAttribute('aria-pressed');
        return like === 'false' && dislike === 'true' ? { like, dislike } : false;
      })()`,
      'dislike replaces like'
    );
    check(
      'headless UI: message feedback toggles like then dislike (persisted via feedback command)',
      feedbackState?.dislike === 'true',
      'like=false dislike=true'
    );
    const readAloud = await evaluate(
      `(() => {
        const rows = document.querySelectorAll('.chat-row.assistant');
        const row = rows[rows.length - 1];
        const btn = row?.querySelector('button[aria-label="อ่านออกเสียง"]');
        if (!btn) return false;
        btn.click();
        return true;
      })()`
    );
    check('headless UI: read-aloud control is present and clickable', readAloud === true);

    // 2a2. Voice input: Web Speech API dictation fills the composer.
    await evaluate(`(() => {
      const makeResult = (text) => {
        const items = [{ transcript: text }];
        items.isFinal = true;
        return items;
      };
      class MockSpeechRecognition {
        constructor() {
          this.lang = '';
          this.continuous = false;
          this.interimResults = false;
          this.maxAlternatives = 1;
          this.onresult = null;
          this.onerror = null;
          this.onend = null;
        }
        start() {
          window.__voiceLang = this.lang;
          window.__voiceStarted = (window.__voiceStarted || 0) + 1;
          const self = this;
          setTimeout(() => {
            self.onresult?.({ results: [makeResult('hello voice WOR')] });
            self.onend?.();
          }, 80);
        }
        stop() {
          this.onend?.();
        }
        abort() {
          this.onend?.();
        }
      }
      window.SpeechRecognition = MockSpeechRecognition;
      window.webkitSpeechRecognition = undefined;
      return true;
    })()`);
    await evaluate(`(() => {
      const button = document.querySelector('button[aria-label="Voice input"]');
      if (!button || button.disabled) return false;
      button.click();
      return true;
    })()`);
    const voiceUi = await waitFor(
      `(() => {
        const input = document.querySelector('#workspace-input');
        const value = input?.value || '';
        return value.includes('hello voice WOR') && window.__voiceLang === 'th-TH'
          ? { value, lang: window.__voiceLang, started: window.__voiceStarted || 0 }
          : false;
      })()`,
      'voice dictation fills composer',
      15000
    );
    check(
      'headless UI: Voice input button dictates speech into the composer (Web Speech API)',
      Boolean(voiceUi && voiceUi.lang === 'th-TH' && voiceUi.started >= 1),
      `lang=${voiceUi?.lang} text=${voiceUi?.value}`
    );
    await fill('#workspace-input', '');
    await sleep(100);

    // 2a2b. Real-time collaboration: presence across two windows and live
    // session sync when a peer executes a command for the same session.
    await waitFor(
      `(() => {
        const chip = document.querySelector('.presence-chip');
        return Boolean(chip && chip.getAttribute('data-clients') === '1');
      })()`,
      'single-window collaboration presence',
      15000
    );
    const collabSession = await evaluate(
      `(() => {
        const text = document.querySelector('.composer-head')?.innerText || '';
        const match = text.match(/session:\\s*(\\S+)/);
        return match ? match[1] : 'web';
      })()`
    );
    const collabBase = desktopUrl.replace(/\/+$/, '');
    const peer = await openPeerSse(
      `${collabBase}/api/collaboration/stream?client=peer-ui&session=${encodeURIComponent(collabSession)}`
    );
    if (!peer.headersOk) {
      throw new Error(
        `peer collaboration stream did not open as text/event-stream (status=${peer.res.statusCode} ct=${peer.res.headers['content-type']} body=${peer.body})`
      );
    }
    const presenceTwoUi = await waitFor(
      `(() => {
        const chip = document.querySelector('.presence-chip');
        return chip && chip.getAttribute('data-clients') === '2' && chip.innerText.includes('2 windows')
          ? { count: chip.getAttribute('data-clients'), title: chip.getAttribute('title') || '' }
          : false;
      })()`,
      'two-window collaboration presence',
      15000
    );
    check(
      'headless UI: collaboration presence updates when a second window connects (1 -> 2)',
      Boolean(presenceTwoUi && String(presenceTwoUi.title).includes('peer-ui')),
      String(presenceTwoUi?.title || '').slice(0, 80)
    );
    const remoteCommandResponse = await fetch(`${collabBase}/api/commands`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ input: `chat cross-window sync hello --session=${collabSession}` })
    });
    const remoteCommand = await remoteCommandResponse.json();
    const syncedUi = await waitFor(
      `(() => {
        const text = document.querySelector('.chat-messages')?.innerText || '';
        return text.includes('cross-window sync hello') &&
          text.includes('mock-ui-reply: cross-window sync hello')
          ? true
          : false;
      })()`,
      'remote command synced into the shared session',
      15000
    );
    check(
      'headless UI: a command executed by another window syncs into the shared session in real time',
      remoteCommand.ok === true && syncedUi === true,
      `session=${collabSession}`
    );
    peer.req.destroy();
    await fetch(`${collabBase}/api/commands`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ input: 'status' })
    });
    const presenceOneAgain = await waitFor(
      `(() => {
        const chip = document.querySelector('.presence-chip');
        return chip && chip.getAttribute('data-clients') === '1' && chip.innerText.includes('1 window')
          ? true
          : false;
      })()`,
      'presence back to one window',
      15000
    );
    check(
      'headless UI: closing the peer window drops it from collaboration presence (2 -> 1)',
      presenceOneAgain === true,
      '1 window'
    );

    // 2a3. Image attachment / vision: attach a PNG, send it in Chat mode.
    await evaluate(`(() => {
      const input = document.querySelector('input[aria-label="Attach files"]');
      const dt = new DataTransfer();
      dt.items.add(
        new File([new Uint8Array([137, 80, 78, 71, 1, 2, 3])], 'pixel.png', { type: 'image/png' })
      );
      input.files = dt.files;
      input.dispatchEvent(new Event('change', { bubbles: true }));
      return true;
    })()`);
    const imageChip = await waitFor(
      `(() => {
        const chip = document.querySelector('.attachment-chip');
        if (!chip || !chip.innerText.includes('pixel.png')) return false;
        const img = chip.querySelector('img.attachment-thumb');
        return img && String(img.getAttribute('src')).startsWith('data:image/png;base64,')
          ? { text: chip.innerText }
          : false;
      })()`,
      'image attachment thumbnail chip'
    );
    check(
      'headless UI: image attachment shows a thumbnail chip in the composer',
      Boolean(imageChip && imageChip.text.includes('pixel.png')),
      'pixel.png (data:image/png;base64,...)'
    );
    await sendChat('describe this pixel');
    const visionReply = await waitFor(
      `(() => {
        const rows = document.querySelectorAll('.chat-row.assistant');
        const row = rows[rows.length - 1];
        if (!row) return false;
        const text = row.querySelector('.chat-text')?.textContent || '';
        const footer = row.querySelector('.usage-footer')?.innerText || '';
        return text.includes('mock-ui-reply: describe this pixel [1 image]') && footer.includes('17 total')
          ? { text }
          : false;
      })()`,
      'vision reply with image content part',
      15000
    );
    check(
      'headless UI: image attachment is sent to the model as a vision content part',
      Boolean(visionReply && visionReply.text.includes('[1 image]')),
      'mock-ui-reply: describe this pixel [1 image]'
    );

    // 2b. Permission presets: Full access needs confirmation; Read Only blocks tools.
    await evaluate(`(() => {
      const el = document.querySelector('select[aria-label="Permission"]');
      if (!el) return false;
      const set = Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, 'value').set;
      set.call(el, 'full_access');
      el.dispatchEvent(new Event('change', { bubbles: true }));
      return true;
    })()`);
    await waitFor(`Boolean(document.querySelector('.permission-confirm'))`, 'full access confirmation');
    const permState = await evaluate(
      `({ value: document.querySelector('select[aria-label="Permission"]')?.value, text: document.querySelector('.permission-confirm')?.innerText || '' })`
    );
    await clickByText('.permission-confirm', 'button', 'ยกเลิก');
    await waitFor(`!document.querySelector('.permission-confirm')`, 'full access confirmation dismissal');
    check(
      'headless UI: Full access requires risk confirmation before enabling',
      permState.value === 'workspace_write' && /Full access/.test(permState.text),
      `select stays '${permState.value}' until confirmed`
    );

    await setSelect('select[aria-label="Permission"]', 'read_only');
    await waitFor(
      `document.querySelector('select[aria-label="Permission"]')?.value === 'read_only'`,
      'permission switch to read_only'
    );
    await clickByText('.context-panel', '[role="tab"]', 'Terminal');
    await waitFor(`Boolean(document.querySelector('[aria-label="Terminal command"]'))`, 'Terminal tab');
    await fill('[aria-label="Terminal command"]', 'echo blocked-by-permission');
    await sleep(150);
    await clickByText('.terminal-form', 'button', 'Run');
    let blocked = false;
    try {
      blocked = await waitFor(
        `document.querySelector('.terminal-output')?.innerText.includes('blocked by read_only permission preset')`,
        'read-only terminal block',
        8000
      );
    } catch (err) {
      const debug = await evaluate(`({
        permission: document.querySelector('select[aria-label="Permission"]')?.value,
        head: document.querySelector('.composer-head')?.innerText,
        terminal: document.querySelector('.terminal-output')?.innerText,
        input: document.querySelector('[aria-label="Terminal command"]')?.value,
        runDisabled: Array.from(document.querySelectorAll('.terminal-form button')).map((b) => b.disabled),
        chatError: document.querySelector('.banner-error')?.innerText
      })`);
      throw new Error(`${err.message} debug=${JSON.stringify(debug)}`);
    }
    check('headless UI: Read Only blocks Terminal shell.exec with a clear error', blocked === true);

    await setSelect('select[aria-label="Permission"]', 'workspace_write');
    await waitFor(
      `document.querySelector('select[aria-label="Permission"]')?.value === 'workspace_write'`,
      'permission switch back to workspace_write'
    );
    await fill('[aria-label="Terminal command"]', 'echo allowed-permission');
    await sleep(150);
    await clickByText('.terminal-form', 'button', 'Run');
    const allowed = await waitFor(
      `document.querySelector('.terminal-output')?.innerText.includes('allowed-permission')`,
      'workspace_write terminal allowed'
    );
    check('headless UI: Workspace Write allows Terminal shell.exec again', allowed === true);

    // 2c. Tool-level approvals: Ask mode holds shell.exec; Approvals tab allows it.
    await clickByText('.context-panel', '[role="tab"]', 'Approvals');
    await waitFor(`Boolean(document.querySelector('.approval-modes'))`, 'Approvals tab');
    await clickByText('.approval-modes', 'button', 'Ask before tools');
    await waitFor(
      `Array.from(document.querySelectorAll('.approval-modes button')).some((b) => b.textContent.includes('Ask') && b.getAttribute('aria-pressed') === 'true')`,
      'approval mode ask'
    );
    await clickByText('.context-panel', '[role="tab"]', 'Terminal');
    await waitFor(`Boolean(document.querySelector('[aria-label="Terminal command"]'))`, 'Terminal tab');
    await fill('[aria-label="Terminal command"]', 'echo approval-ui');
    await sleep(150);
    await clickByText('.terminal-form', 'button', 'Run');
    const held = await waitFor(
      `document.querySelector('.terminal-output')?.innerText.includes('approval required')`,
      'terminal approval required'
    );
    check('headless UI: Ask mode holds Terminal shell.exec for approval', held === true);
    await clickByText('.context-panel', '[role="tab"]', 'Approvals');
    await waitFor(`Boolean(document.querySelector('.approval-item.pending .approval-allow'))`, 'pending approval card');
    const pendingInfo = await evaluate(
      `document.querySelector('.approval-item.pending')?.innerText || ''`
    );
    await waitFor(
      `(() => {
        const button = document.querySelector('.approval-item.pending .approval-allow');
        return Boolean(button && !button.disabled);
      })()`,
      'pending approval allow button enabled',
      15000
    );
    await click('.approval-item.pending .approval-allow');
    const approvedUi = await waitFor(
      `(() => {
        const history = document.querySelector('[aria-label="Recent approvals"]')?.innerText || '';
        const pending = document.querySelectorAll('.approval-item.pending').length;
        return history.includes('allowed') && history.includes('approval-ui') && pending === 0;
      })()`,
      'approval allow result'
    );
    check(
      'headless UI: Approvals tab allows the held tool and shows its output',
      approvedUi === true && pendingInfo.includes('shell.exec') && pendingInfo.includes('approval-ui'),
      pendingInfo.split('\n')[0] || ''
    );

    // 2d. Subagents tab: run a goal in a child session and inspect the record.
    await clickByText('.context-panel', '[role="tab"]', 'Subagents');
    await waitFor(`Boolean(document.querySelector('[aria-label="Subagent goal"]'))`, 'Subagents tab');
    await fill('[aria-label="Subagent goal"]', 'calculate 4 * 4');
    await sleep(120);
    await click('[aria-label="Run subagent"]');
    const subagentInfo = await waitFor(
      `(() => {
        const item = Array.from(document.querySelectorAll('.subagent-item')).find((node) =>
          node.innerText.includes('calculate 4 * 4')
        );
        if (!item) return false;
        const text = item.innerText;
        return text.includes('completed') && text.includes('succeeded: 16') ? text.slice(0, 160) : false;
      })()`,
      'subagent completed result',
      15000
    );
    check(
      'headless UI: Subagents tab runs a goal in a child session (succeeded: 16)',
      typeof subagentInfo === 'string' && subagentInfo.includes('completed'),
      String(subagentInfo || '').split('\n')[0]
    );

    // 2e. Agent team: two goals in one team run, aggregated summary,
    // parallel members, shared scratchpad and reviewer synthesis.
    await fill('[aria-label="Team goals"]', 'calculate 2 + 2\ncalculate 3 * 3');
    await fill('[aria-label="Team scratchpad"]', 'ui shared note');
    await sleep(120);
    await click('[aria-label="Run team"]');
    const teamInfo = await waitFor(
      `(() => {
        const item = document.querySelector('.team-item');
        if (!item) return false;
        const text = item.innerText;
        return text.includes('completed') && text.includes('succeeded: 4') && text.includes('succeeded: 9')
          ? text.slice(0, 180)
          : false;
      })()`,
      'team aggregated result',
      15000
    );
    check(
      'headless UI: agent team runs members and aggregates results (4 + 9)',
      typeof teamInfo === 'string' && teamInfo.includes('2/2 members succeeded'),
      String(teamInfo || '').split('\n')[0]
    );
    const advTeamUi = await waitFor(
      `(() => {
        const item = document.querySelector('.team-item');
        if (!item) return false;
        const meta = item.querySelector('.subagent-meta')?.innerText || '';
        const synth = item.querySelector('.team-synthesis')?.innerText || '';
        const scratch = item.querySelector('.team-scratchpad')?.innerText || '';
        return meta.includes('parallel') &&
          meta.includes('reviewed') &&
          synth.includes('reviewer-ok: UI team reviewed') &&
          scratch.includes('ui shared note') &&
          scratch.includes('calculate 3 * 3 ->')
          ? { meta, synth: synth.replace(/\\s+/g, ' ').slice(0, 80), scratch: scratch.slice(0, 140) }
          : false;
      })()`,
      'advanced team synthesis and scratchpad in UI',
      15000
    );
    check(
      'headless UI: agent team runs in parallel with shared scratchpad and reviewer synthesis',
      Boolean(advTeamUi && advTeamUi.synth.includes('reviewer-ok')),
      String(advTeamUi?.synth || '')
    );

    // 2f. Worktrees tab: create a git worktree for the session, then remove it.
    const uiWorktree = `ui-wt-${Date.now().toString(36).slice(-4)}`;
    await clickByText('.context-panel', '[role="tab"]', 'Worktrees');
    await waitFor(`Boolean(document.querySelector('[aria-label="Worktree name"]'))`, 'Worktrees tab');
    await fill('[aria-label="Worktree name"]', uiWorktree);
    await sleep(120);
    await click('[aria-label="Create worktree"]');
    const worktreeCreated = await waitFor(
      `(() => {
        const item = Array.from(document.querySelectorAll('.worktree-item')).find((node) =>
          node.innerText.includes(${JSON.stringify(uiWorktree)})
        );
        if (!item) return false;
        const text = item.innerText;
        return text.includes('wor/${uiWorktree}') ? text.slice(0, 160) : false;
      })()`,
      'worktree created in UI',
      15000
    );
    check(
      'headless UI: Worktrees tab creates a git worktree on branch wor/<name>',
      typeof worktreeCreated === 'string' && worktreeCreated.includes(`wor/${uiWorktree}`),
      String(worktreeCreated || '').split('\n')[0]
    );
    await waitFor(
      `(() => {
        const item = Array.from(document.querySelectorAll('.worktree-item')).find((node) =>
          node.innerText.includes(${JSON.stringify(uiWorktree)})
        );
        const button = item && item.querySelector('button.panel-btn.danger');
        return Boolean(button && !button.disabled);
      })()`,
      'worktree remove button enabled',
      15000
    );
    await evaluate(`(() => {
      const item = Array.from(document.querySelectorAll('.worktree-item')).find((node) =>
        node.innerText.includes(${JSON.stringify(uiWorktree)})
      );
      const button = item && item.querySelector('button.panel-btn.danger');
      if (!button) return false;
      button.click();
      return true;
    })()`);
    const worktreeRemoved = await waitFor(
      `!Array.from(document.querySelectorAll('.worktree-item')).some((node) => node.innerText.includes(${JSON.stringify(uiWorktree)}))`,
      'worktree removed in UI'
    );
    check('headless UI: Worktrees tab removes the worktree', worktreeRemoved === true);

    // 2g. Plugins & skills manager: discovered skill toggle, plugin install + alias execution.
    await clickByText('.context-panel', '[role="tab"]', 'Plugins');
    await waitFor(`Boolean(document.querySelector('.skill-item'))`, 'Plugins tab skills list', 15000);
    const skillListed = await waitFor(
      `(() => {
        const item = Array.from(document.querySelectorAll('.skill-item')).find((node) =>
          node.innerText.includes('ui-sdk')
        );
        return item ? item.innerText : false;
      })()`,
      'ui-sdk skill discovered'
    );
    await evaluate(`(() => {
      const item = Array.from(document.querySelectorAll('.skill-item')).find((node) =>
        node.innerText.includes('ui-sdk')
      );
      const button = item?.querySelector('button.skill-toggle');
      if (!button) return false;
      button.click();
      return true;
    })()`);
    const skillToggled = await waitFor(
      `(() => {
        const item = Array.from(document.querySelectorAll('.skill-item')).find((node) =>
          node.innerText.includes('ui-sdk')
        );
        return item && item.innerText.includes('disabled') ? true : false;
      })()`,
      'skill disabled'
    );
    await evaluate(`(() => {
      const item = Array.from(document.querySelectorAll('.skill-item')).find((node) =>
        node.innerText.includes('ui-sdk')
      );
      const button = item?.querySelector('button.skill-toggle');
      if (!button) return false;
      button.click();
      return true;
    })()`);
    await waitFor(
      `(() => {
        const item = Array.from(document.querySelectorAll('.skill-item')).find((node) =>
          node.innerText.includes('ui-sdk')
        );
        return item && item.innerText.includes('enabled') ? true : false;
      })()`,
      'skill re-enabled'
    );
    check(
      'headless UI: Plugins tab lists discovered skill ui-sdk and toggles enabled state',
      skillToggled === true && String(skillListed).includes('ui-sdk'),
      'workspace .agents/skills/ui-sdk enabled <-> disabled'
    );
    await fill('[aria-label="Plugin name"]', 'uiplugui');
    await fill(
      '[aria-label="Plugin manifest"]',
      '{"description":"UI plugin","commands":{"quickmath":"run math.evaluate expression=6*7"}}'
    );
    await sleep(120);
    await click('[aria-label="Install plugin"]');
    const pluginListed = await waitFor(
      `(() => {
        const item = Array.from(document.querySelectorAll('.plugin-item')).find((node) =>
          node.innerText.includes('uiplugui')
        );
        return item && item.innerText.includes('quickmath') ? item.innerText.slice(0, 160) : false;
      })()`,
      'plugin installed in UI',
      15000
    );
    check(
      'headless UI: Plugins tab installs a manifest and lists its command aliases',
      typeof pluginListed === 'string' && pluginListed.includes('quickmath'),
      String(pluginListed || '').split('\n')[0]
    );
    // Marketplace: search the mock registry and install a verified plugin.
    await fill('[aria-label="Plugin registry URL"]', `${new URL(mcpUrl).origin}/plugin-registry.json`);
    await fill('[aria-label="Plugin search query"]', 'math');
    await sleep(100);
    await click('[aria-label="Search plugins"]');
    const marketListed = await waitFor(
      `(() => {
        const item = Array.from(document.querySelectorAll('.marketplace-item')).find((node) =>
          node.innerText.includes('ui-math-pack')
        );
        const meta = document.querySelector('.market-meta')?.innerText || '';
        return item && item.innerText.includes('v1.0.0') && meta.includes('UI Registry') && meta.includes('1/2')
          ? { item: item.innerText.slice(0, 120), meta }
          : false;
      })()`,
      'marketplace search results',
      15000
    );
    await click('[aria-label="Install marketplace plugin ui-math-pack"]');
    const marketInstalled = await waitFor(
      `(() => {
        const item = Array.from(document.querySelectorAll('.plugin-item')).find((node) =>
          node.innerText.includes('ui-math-pack')
        );
        const notice = document.querySelector('.market-notice')?.innerText || '';
        const result = Array.from(document.querySelectorAll('.marketplace-item')).find((node) =>
          node.innerText.includes('ui-math-pack')
        );
        return item &&
          item.innerText.includes('uimath') &&
          notice.includes('sha256 verified') &&
          result &&
          result.innerText.includes('installed')
          ? { item: item.innerText.slice(0, 100), notice: notice.slice(0, 80) }
          : false;
      })()`,
      'marketplace plugin installed',
      15000
    );
    check(
      'headless UI: Plugins tab searches a registry and installs a verified marketplace plugin',
      Boolean(marketListed && marketInstalled),
      String(marketInstalled?.notice || '')
    );
    // Run the plugin-defined command alias from the Command tab.
    await clickByText('.rail', '[role="tab"]', 'Command');
    await waitFor(`Boolean(document.querySelector('[aria-label="Command"]'))`, 'Command tab');
    await fill('[aria-label="Command"]', 'quickmath');
    await sleep(120);
    await evaluate(`(() => {
      const buttons = Array.from(document.querySelectorAll('.main-scroll button'));
      const exact = buttons.filter((button) => button.textContent.trim() === 'Run');
      const target = exact.find((button) => button.offsetParent !== null) || exact[0];
      if (!target) return false;
      target.click();
      return true;
    })()`);
    const aliasResult = await waitFor(
      `(() => {
        const text = document.querySelector('.main-scroll')?.innerText || '';
        return text.includes('quickmath') && text.includes('42') ? true : false;
      })()`,
      'plugin command alias result',
      15000
    );
    check(
      'headless UI: plugin command alias runs in the Command tab (quickmath -> 42)',
      aliasResult === true
    );

    // 2h. MCP tab: add an HTTP MCP server, test its tools, remove it.
    await clickByText('.context-panel', '[role="tab"]', 'MCP');
    await waitFor(`Boolean(document.querySelector('[aria-label="MCP name"]'))`, 'MCP tab');
    await fill('[aria-label="MCP name"]', 'uimcp');
    await fill('[aria-label="MCP URL"]', mcpUrl);
    await sleep(120);
    await click('[aria-label="Add MCP server"]');
    const mcpListed = await waitFor(
      `(() => {
        const item = Array.from(document.querySelectorAll('.mcp-item')).find((node) =>
          node.innerText.includes('uimcp')
        );
        return item ? item.innerText.slice(0, 160) : false;
      })()`,
      'MCP server added in UI',
      15000
    );
    await evaluate(`(() => {
      const item = Array.from(document.querySelectorAll('.mcp-item')).find((node) =>
        node.innerText.includes('uimcp')
      );
      const button = item?.querySelector('button.mcp-test');
      if (!button) return false;
      button.click();
      return true;
    })()`);
    const mcpTested = await waitFor(
      `(() => {
        const item = Array.from(document.querySelectorAll('.mcp-item')).find((node) =>
          node.innerText.includes('uimcp')
        );
        const result = item?.querySelector('.mcp-result')?.innerText || '';
        return result.includes('echo') && result.includes('1 tool') ? result : false;
      })()`,
      'MCP test result in UI',
      15000
    );
    check(
      'headless UI: MCP tab adds a server and tests its remote tools (echo)',
      typeof mcpListed === 'string' && String(mcpTested).includes('echo'),
      String(mcpTested || '').slice(0, 110)
    );
    // 2h2. MCP OAuth login flow: start login, paste redirect URL, complete, logout.
    await evaluate(`(() => {
      const item = Array.from(document.querySelectorAll('.mcp-item')).find((node) =>
        node.innerText.includes('uimcp')
      );
      const button = item?.querySelector('button.mcp-login');
      if (!button) return false;
      button.click();
      return true;
    })()`);
    const mcpAuthUrl = await waitFor(
      `(() => {
        const item = Array.from(document.querySelectorAll('.mcp-item')).find((node) =>
          node.innerText.includes('uimcp')
        );
        const flow = item?.querySelector('.mcp-oauth-flow')?.innerText || '';
        const match = flow.match(/https?:\\/\\/\\S+/);
        return match && match[0].includes('code_challenge_method=S256') ? match[0] : false;
      })()`,
      'MCP OAuth authorization URL in UI',
      15000
    );
    check(
      'headless UI: MCP tab starts OAuth login and shows the PKCE authorization URL',
      String(mcpAuthUrl).includes('client_id=ui-oauth-client') &&
        String(mcpAuthUrl).includes('code_challenge_method=S256') &&
        String(mcpAuthUrl).includes('scope=mcp%3Atools'),
      String(mcpAuthUrl).slice(0, 120)
    );
    const mcpState = new URL(String(mcpAuthUrl)).searchParams.get('state') || '';
    await fill(
      '[aria-label="OAuth code uimcp"]',
      `http://127.0.0.1:8787/oauth/callback?code=ui-code-456&state=${mcpState}`
    );
    await sleep(100);
    await click('[aria-label="Complete OAuth uimcp"]');
    const mcpOAuthAccount = await waitFor(
      `(() => {
        const item = Array.from(document.querySelectorAll('.mcp-item')).find((node) =>
          node.innerText.includes('uimcp')
        );
        const badge = item?.querySelector('.mcp-oauth-account')?.innerText || '';
        return badge.includes('OAuth account') && badge.includes('mcp:tools') ? badge : false;
      })()`,
      'MCP OAuth account badge in UI',
      15000
    );
    check(
      'headless UI: MCP tab completes OAuth login and shows the account scope',
      String(mcpOAuthAccount).includes('OAuth account') &&
        String(mcpOAuthAccount).includes('mcp:tools'),
      String(mcpOAuthAccount).trim()
    );
    await evaluate(`(() => {
      const item = Array.from(document.querySelectorAll('.mcp-item')).find((node) =>
        node.innerText.includes('uimcp')
      );
      const button = item?.querySelector('button.mcp-logout');
      if (!button) return false;
      button.click();
      return true;
    })()`);
    const mcpLoggedOut = await waitFor(
      `(() => {
        const item = Array.from(document.querySelectorAll('.mcp-item')).find((node) =>
          node.innerText.includes('uimcp')
        );
        return item && !item.querySelector('.mcp-oauth-account');
      })()`,
      'MCP OAuth logout in UI',
      15000
    );
    check('headless UI: MCP tab logs out of the OAuth account', mcpLoggedOut === true);
    await evaluate(`(() => {
      const item = Array.from(document.querySelectorAll('.mcp-item')).find((node) =>
        node.innerText.includes('uimcp')
      );
      const button = item && Array.from(item.querySelectorAll('button')).find((node) => node.textContent.trim() === 'Remove');
      if (!button) return false;
      button.click();
      return true;
    })()`);
    const mcpRemoved = await waitFor(
      `!Array.from(document.querySelectorAll('.mcp-item')).some((node) => node.innerText.includes('uimcp'))`,
      'MCP server removed in UI'
    );
    check('headless UI: MCP tab removes the server', mcpRemoved === true);

    // 3. Automations tab: add a 1s recurring schedule, wait for ticker output, remove it.
    await clickByText('.context-panel', '[role="tab"]', 'Automations');
    await waitFor(`Boolean(document.querySelector('[aria-label="Automation name"]'))`, 'Automations tab');
    await fill('[aria-label="Automation name"]', 'e2e-check');
    await fill('[aria-label="Automation command"]', 'run math.evaluate expression=6*7');
    await fill('[aria-label="Seconds"]', '1');
    await sleep(100);
    await clickByText('body', 'button', 'Add');
    await waitFor(
      `Array.from(document.querySelectorAll('.schedule-item')).some((item) => item.innerText.includes('e2e-check'))`,
      'schedule item to be added'
    );
    let scheduled = false;
    try {
      scheduled = await waitFor(
        `(() => {
          const item = Array.from(document.querySelectorAll('.schedule-item')).find((node) => node.innerText.includes('e2e-check'));
          if (!item) return false;
          return item.innerText.includes('42') && Boolean(item.querySelector('.badge-good'));
        })()`,
        'automation ticker to run the schedule and show output 42',
        15000
      );
    } catch (err) {
      const debug = await evaluate(
        `({ items: Array.from(document.querySelectorAll('.schedule-item')).map((i) => i.innerText), errors: Array.from(document.querySelectorAll('.files-error')).map((e) => e.innerText) })`
      );
      throw new Error(`${err.message} debug=${JSON.stringify(debug)}`);
    }
    check('headless UI: Automations tab adds, ticks (output 42) and shows ok', scheduled === true);
    await evaluate(`(() => {
      const item = Array.from(document.querySelectorAll('.schedule-item')).find((node) => node.innerText.includes('e2e-check'));
      const button = item && Array.from(item.querySelectorAll('button')).find((node) => node.textContent.trim() === 'Remove');
      if (!button) return false;
      button.click();
      return true;
    })()`);
    const removed = await waitFor(
      `!Array.from(document.querySelectorAll('.schedule-item')).some((item) => item.innerText.includes('e2e-check'))`,
      'automation removal'
    );
    check('headless UI: Automations tab removes the schedule', removed === true);

    // 4. Files tab lists the workspace and opens a real file.
    await clickByText('.context-panel', '[role="tab"]', 'Files');
    await waitFor(`document.querySelectorAll('.file-item').length > 0`, 'Files list');
    const fileNames = await evaluate(
      `Array.from(document.querySelectorAll('.file-item .file-name')).map((e) => e.textContent)`
    );
    check(
      'headless UI: Files tab lists workspace entries',
      Array.isArray(fileNames) && fileNames.some((name) => ['README.md', 'crates', 'docs'].includes(name)),
      fileNames.slice(0, 6).join(', ')
    );
    await clickByText('body', '.file-item', 'README.md');
    const editor = await waitFor(
      `(() => { const editor = document.querySelector('.file-editor'); return editor && editor.value.length > 20 ? editor.value.slice(0, 60) : false; })()`,
      'README.md preview'
    );
    check('headless UI: Files tab opens README.md in the editor', String(editor).includes('# WOR'), String(editor).replace(/\n/g, ' '));

    // 4b. Docs tab renders a Markdown preview of README.md.
    await clickByText('.context-panel', '[role="tab"]', 'Docs');
    await waitFor(`Boolean(document.querySelector('[aria-label="Document path"]'))`, 'Docs tab');
    const docPreview = await waitFor(
      `(() => {
        const rendered = document.querySelector('.doc-rendered');
        const title = rendered?.querySelector('h1')?.textContent || '';
        return rendered && title === 'WOR' && rendered.innerText.includes('modular, local-first') ? true : false;
      })()`,
      'README Markdown preview',
      15000
    );
    check('headless UI: Docs tab renders Markdown preview of README.md', docPreview === true);

    // 4b2. Docs tab: PDF and DOCX document preview via document.preview.
    const clickPanelOpen = () =>
      evaluate(`(() => {
        const buttons = Array.from(document.querySelectorAll('.context-panel button'));
        const target = buttons.find(
          (button) => button.textContent.trim() === 'Open' && button.offsetParent !== null
        );
        if (!target) return false;
        target.click();
        return true;
      })()`);
    await fill('[aria-label="Document path"]', 'docs/fixtures/sample.pdf');
    await sleep(120);
    await clickPanelOpen();
    const pdfPreviewUi = await waitFor(
      `(() => {
        const source = document.querySelector('.doc-source')?.innerText || '';
        const head = document.querySelector('.doc-head')?.innerText || '';
        return source.includes('WOR PDF Preview') && head.toLowerCase().includes('pdf') ? source.slice(0, 80) : false;
      })()`,
      'PDF preview in Docs tab',
      15000
    );
    check(
      'headless UI: Docs tab extracts and previews a PDF document',
      String(pdfPreviewUi).includes('WOR PDF Preview'),
      String(pdfPreviewUi || '').split('\n')[0]
    );
    await fill('[aria-label="Document path"]', 'docs/fixtures/sample.docx');
    await sleep(120);
    await clickPanelOpen();
    const docxPreviewUi = await waitFor(
      `(() => {
        const source = document.querySelector('.doc-source')?.innerText || '';
        const head = document.querySelector('.doc-head')?.innerText || '';
        return source.includes('WOR DOCX Preview') && head.toLowerCase().includes('docx')
          ? source.slice(0, 100)
          : false;
      })()`,
      'DOCX preview in Docs tab',
      15000
    );
    check(
      'headless UI: Docs tab extracts and previews a DOCX document',
      String(docxPreviewUi).includes('WOR DOCX Preview'),
      String(docxPreviewUi || '').split('\n')[0]
    );

    // 4c. Browser tab fetches the workspace page via browser.fetch.
    await clickByText('.context-panel', '[role="tab"]', 'Browser');
    await waitFor(`Boolean(document.querySelector('[aria-label="Browser URL"]'))`, 'Browser tab');
    await fill('[aria-label="Browser URL"]', desktopUrl);
    await sleep(150);
    await clickByText('.context-panel', 'button', 'Go');
    let browserInfo = null;
    try {
      browserInfo = await waitFor(
        `(() => {
          const result = document.querySelector('.browser-result');
          if (!result) return false;
          const title = result.querySelector('.browser-title')?.textContent || '';
          const meta = result.querySelector('.browser-meta')?.innerText || '';
          return title.includes('WOR') && meta.includes('200') ? { title, meta } : false;
        })()`,
        'Browser tab fetch result',
        15000
      );
    } catch (err) {
      const debug = await evaluate(`({
        urlInput: document.querySelector('[aria-label="Browser URL"]')?.value,
        panelText: document.querySelector('.context-panel')?.innerText.slice(-500),
        error: document.querySelector('.files-error')?.innerText,
        chatError: document.querySelector('.banner-error')?.innerText
      })`);
      throw new Error(`${err.message} debug=${JSON.stringify(debug)}`);
    }
    check(
      'headless UI: Browser tab fetches a URL via browser.fetch and shows title/status',
      browserInfo && browserInfo.title.includes('WOR') && browserInfo.meta.includes('200'),
      String(browserInfo?.title || '').slice(0, 60)
    );

    // 4c2. Browser automation: evaluate JS on a real headless browser page,
    // then run fill + click + eval steps from the automation JSON textarea.
    const autoUrl = `${new URL(mcpUrl).origin}/auto`;
    await fill('[aria-label="Browser URL"]', autoUrl);
    await fill('[aria-label="Automation JS"]', "document.title + ' / ' + window.__loaded");
    await sleep(100);
    await click('[aria-label="Run JS"]');
    const jsResultUi = await waitFor(
      `(() => {
        const card = document.querySelector('.automation-result');
        if (!card) return false;
        const title = card.querySelector('.browser-title')?.textContent || '';
        const values = Array.from(card.querySelectorAll('.automation-step .automation-value')).map((node) => node.textContent || '');
        return title.includes('Automation UI') && values.some((value) => value.includes('Automation UI / true'))
          ? { title, values }
          : false;
      })()`,
      'Run JS automation result',
      30000
    );
    check(
      'headless UI: Browser tab runs JavaScript on a real headless browser page',
      Boolean(jsResultUi && jsResultUi.title.includes('Automation UI')),
      String(jsResultUi?.values?.[0] || '').slice(0, 60)
    );
    const autoSteps = JSON.stringify([
      { type: 'fill', selector: '#name', value: 'WOR' },
      { type: 'click', selector: '#go' },
      { type: 'eval', expression: "document.querySelector('#out').textContent" }
    ]);
    await fill('[aria-label="Automation steps"]', autoSteps);
    await sleep(100);
    await click('[aria-label="Run automation"]');
    const stepsResultUi = await waitFor(
      `(() => {
        const card = document.querySelector('.automation-result');
        if (!card) return false;
        const meta = card.querySelector('.browser-meta')?.innerText || '';
        const values = Array.from(card.querySelectorAll('.automation-step .automation-value')).map((node) => node.textContent || '');
        return meta.includes('3 action(s)') && values.some((value) => value.includes('hello WOR'))
          ? { meta, values }
          : false;
      })()`,
      'multi-step automation result',
      30000
    );
    check(
      'headless UI: Browser tab runs fill + click + eval automation steps in a headless browser',
      Boolean(stepsResultUi && stepsResultUi.values.some((value) => value.includes('hello WOR'))),
      String(stepsResultUi?.values?.join(' | ') || '').slice(0, 80)
    );

    // 4c3. Images tab: generate an image through /images/generations and show the preview.
    await clickByText('.context-panel', '[role="tab"]', 'Images');
    await waitFor(`Boolean(document.querySelector('[aria-label="Image prompt"]'))`, 'Images tab');
    await fill('[aria-label="Image prompt"]', 'a tiny UI robot');
    await fill('[aria-label="Image model"]', 'ui-image-model');
    await setSelect('[aria-label="Image size"]', '512x512');
    await sleep(100);
    await click('[aria-label="Generate image"]');
    const imageResultUi = await waitFor(
      `(() => {
        const card = document.querySelector('.image-result');
        if (!card) return false;
        const img = card.querySelector('img.image-result-img');
        const src = img?.getAttribute('src') || '';
        const meta = card.querySelector('.image-result-meta')?.innerText || '';
        return src.startsWith('data:image/png;base64,') &&
          meta.includes('ui-image-model') &&
          meta.includes('512x512') &&
          meta.includes('image/png')
          ? { src: src.slice(0, 32), meta }
          : false;
      })()`,
      'image generation preview',
      15000
    );
    check(
      'headless UI: Images tab generates an image and previews the data URL with model/size metadata',
      Boolean(imageResultUi && String(imageResultUi.src).startsWith('data:image/png;base64,')),
      String(imageResultUi?.meta || '').replace(/\\s+/g, ' ').slice(0, 90)
    );

    // 4c4. Git tab: status, diff, stage and commit against an isolated temp repo.
    const uiGitRepo = mkdtempSync(join(tmpdir(), 'wor-ui-git-'));
    const runUiGit = (args) => {
      const result = spawnSync('git', args, { cwd: uiGitRepo, encoding: 'utf8' });
      if (result.status !== 0) {
        throw new Error(`git ${args.join(' ')} failed: ${result.stderr}`);
      }
      return String(result.stdout || '').trim();
    };
    runUiGit(['init', '-q']);
    runUiGit(['config', 'user.email', 'ui@example.test']);
    runUiGit(['config', 'user.name', 'WOR UI']);
    runUiGit(['config', 'commit.gpgsign', 'false']);
    writeFileSync(join(uiGitRepo, 'note.txt'), 'base\n');
    runUiGit(['add', 'note.txt']);
    runUiGit(['commit', '-m', 'initial ui commit']);
    const uiBaseBranch = runUiGit(['rev-parse', '--abbrev-ref', 'HEAD']);
    runUiGit(['branch', 'feature-ui']);
    writeFileSync(join(uiGitRepo, 'note.txt'), 'hello git ui\n');
    await clickByText('.context-panel', '[role="tab"]', 'Git');
    await waitFor(`Boolean(document.querySelector('[aria-label="Git repo"]'))`, 'Git tab');
    await fill('[aria-label="Git repo"]', uiGitRepo.replace(/\\/g, '/'));
    await waitFor(
      `(() => {
        const button = document.querySelector('[aria-label="Refresh git status"]');
        return Boolean(button && !button.disabled);
      })()`,
      'Git refresh button enabled',
      15000
    );
    await click('[aria-label="Refresh git status"]');
    let gitStatusUi = null;
    try {
      gitStatusUi = await waitFor(
        `(() => {
          const card = document.querySelector('.git-status');
          if (!card) return false;
          const branch = card.querySelector('.git-branch')?.textContent || '';
          const entry = card.querySelector('.git-entry');
          const path = entry?.querySelector('.git-entry-path')?.textContent || '';
          return branch.trim().length > 0 && path.includes('note.txt') ? { branch, path } : false;
        })()`,
        'Git status in UI',
        15000
      );
    } catch (err) {
      const debug = await evaluate(`({
        repo: document.querySelector('[aria-label="Git repo"]')?.value,
        panel: document.querySelector('.context-panel')?.innerText.slice(-700),
        errors: Array.from(document.querySelectorAll('.files-error')).map((e) => e.innerText)
      })`);
      throw new Error(`${err.message} debug=${JSON.stringify(debug)}`);
    }
    await evaluate(`(() => {
      const button = document.querySelector('.git-entry .git-open-diff');
      if (!button) return false;
      button.click();
      return true;
    })()`);
    const gitDiffUi = await waitFor(
      `(() => {
        const text = document.querySelector('.git-diff-card .git-diff')?.textContent || '';
        return text.includes('-base') && text.includes('+hello git ui')
          ? { head: text.split('\\n')[0].slice(0, 70), added: true }
          : false;
      })()`,
      'Git diff in UI',
      15000
    );
    check(
      'headless UI: Git tab shows branch, changed file and unified diff',
      Boolean(gitStatusUi) && Boolean(gitDiffUi && gitDiffUi.added),
      String(gitDiffUi?.head || '')
    );
    await click('[aria-label="Stage note.txt"]');
    await waitFor(
      `Boolean(document.querySelector('[aria-label="Unstage note.txt"]')) && Boolean(document.querySelector('.git-entry.staged'))`,
      'Git stage state in UI',
      15000
    );
    await fill('[aria-label="Commit message"]', 'ui commit from panel');
    await sleep(100);
    await click('[aria-label="Git commit"]');
    const gitCommitUi = await waitFor(
      `(() => {
        const notice = document.querySelector('.git-notice')?.textContent || '';
        const card = document.querySelector('.git-status');
        const clean = (card?.innerText || '').includes('clean') && !card?.querySelector('.git-entry');
        return notice.includes('committed') && clean ? notice : false;
      })()`,
      'Git commit result in UI',
      15000
    );
    check(
      'headless UI: Git tab stages a file and commits it, leaving a clean tree',
      Boolean(gitCommitUi) && String(gitCommitUi).includes('ui commit from panel'),
      String(gitCommitUi || '').slice(0, 80)
    );
    const uiGitLog = runUiGit(['log', '--format=%s']);
    if (!uiGitLog.includes('ui commit from panel')) {
      throw new Error(`UI commit missing from git log: ${uiGitLog}`);
    }
    const gitHistoryUi = await waitFor(
      `(() => {
        const rows = Array.from(document.querySelectorAll('.git-history-card .git-commit-row'));
        const first = rows[0]?.innerText || '';
        const select = document.querySelector('select[aria-label="Git branch"]');
        const options = select ? Array.from(select.options).map((option) => option.value) : [];
        return rows.length >= 2 &&
          first.includes('ui commit from panel') &&
          select &&
          select.value === ${JSON.stringify(uiBaseBranch)} &&
          options.includes('feature-ui')
          ? { count: rows.length, first: first.replace(/\\s+/g, ' ').slice(0, 90), branch: select.value }
          : false;
      })()`,
      'git history and branch selector in UI',
      15000
    );
    check(
      'headless UI: Git tab shows commit history with hash/subject and a branch selector',
      Boolean(gitHistoryUi && gitHistoryUi.count >= 2),
      String(gitHistoryUi?.first || '').slice(0, 80)
    );
    await setSelect('select[aria-label="Git branch"]', 'feature-ui');
    await sleep(100);
    await waitFor(
      `(() => {
        const button = document.querySelector('[aria-label="Checkout branch"]');
        return Boolean(button && !button.disabled);
      })()`,
      'checkout branch button enabled',
      15000
    );
    await click('[aria-label="Checkout branch"]');
    const gitCheckoutUi = await waitFor(
      `(() => {
        const select = document.querySelector('select[aria-label="Git branch"]');
        const badge = document.querySelector('.git-status .git-branch')?.textContent || '';
        const notice = document.querySelector('.git-notice')?.textContent || '';
        const rows = Array.from(document.querySelectorAll('.git-history-card .git-commit-row'));
        const first = rows[0]?.innerText || '';
        return select &&
          select.value === 'feature-ui' &&
          badge.trim() === 'feature-ui' &&
          notice.includes('feature-ui') &&
          rows.length === 1 &&
          first.includes('initial ui commit')
          ? { notice: notice.slice(0, 90), rows: rows.length }
          : false;
      })()`,
      'git branch checkout in UI',
      15000
    );
    check(
      'headless UI: Git tab checks out another branch and reloads status and history',
      Boolean(gitCheckoutUi && gitCheckoutUi.rows === 1),
      String(gitCheckoutUi?.notice || '')
    );
    if (runUiGit(['rev-parse', '--abbrev-ref', 'HEAD']) !== 'feature-ui') {
      throw new Error('UI checkout did not switch HEAD to feature-ui');
    }
    rmSync(uiGitRepo, { recursive: true, force: true });

    // 4d. Sessions tab: import a session JSON file and load its messages.
    const importSessionId = `ui-import-${Date.now().toString(36).slice(-4)}`;
    const importPayload = JSON.stringify({
      session: importSessionId,
      exported_at: new Date().toISOString(),
      messages: [
        { id: 'u1', role: 'user', content: 'imported question' },
        { id: 'a1', role: 'assistant', content: 'imported answer', ok: true }
      ]
    });
    await clickByText('.context-panel', '[role="tab"]', 'Sessions');
    await waitFor(`Boolean(document.querySelector('[aria-label="Import session file"]'))`, 'Sessions tab');
    await evaluate(`(() => {
      const input = document.querySelector('[aria-label="Import session file"]');
      const dt = new DataTransfer();
      dt.items.add(new File([${JSON.stringify(importPayload)}], 'session.json', { type: 'application/json' }));
      input.files = dt.files;
      input.dispatchEvent(new Event('change', { bubbles: true }));
      return true;
    })()`);
    await waitFor(
      `document.querySelector('[aria-label="Workspace session"]')?.value === ${JSON.stringify(importSessionId)}`,
      'imported session selected',
      15000
    );
    await click('[aria-label="Export session markdown"]');
    const markdownExportUi = await waitFor(
      `(() => {
        const notice = document.querySelector('.session-export-notice')?.innerText || '';
        return notice.includes('exported markdown') &&
          notice.includes('chars') &&
          notice.includes(${JSON.stringify(importSessionId)})
          ? notice.slice(0, 110)
          : false;
      })()`,
      'markdown export notice in Sessions tab',
      15000
    );
    check(
      'headless UI: Sessions tab exports the current session as Markdown',
      Boolean(markdownExportUi && String(markdownExportUi).includes('exported markdown')),
      String(markdownExportUi || '')
    );
    await fill('[aria-label="Semantic session search"]', 'imported question');
    await sleep(100);
    await click('[aria-label="Run semantic search"]');
    const semanticUi = await waitFor(
      `(() => {
        const results = Array.from(document.querySelectorAll('.semantic-result'));
        const target = results.find(
          (node) => node.getAttribute('data-session') === ${JSON.stringify(importSessionId)}
        );
        const meta = document.querySelector('.semantic-search-card .subagent-meta')?.innerText || '';
        const panelText = document.querySelector('.semantic-search-card')?.innerText || '';
        return target && meta.includes('local') && panelText.includes('Open')
          ? {
              session: target.getAttribute('data-session'),
              score: target.getAttribute('data-score'),
              meta: meta.slice(0, 80),
              count: results.length
            }
          : false;
      })()`,
      'semantic session search results',
      15000
    );
    check(
      'headless UI: Sessions tab runs semantic session search and lists ranked hits',
      Boolean(semanticUi && semanticUi.session === importSessionId),
      `hit=${semanticUi?.session} score=${semanticUi?.score} ${semanticUi?.meta || ''}`
    );
    await clickByText('.rail', '[role="tab"]', 'Workspace');
    const importedChat = await waitFor(
      `(() => {
        const text = document.querySelector('.chat-messages')?.innerText || '';
        return text.includes('imported question') && text.includes('imported answer');
      })()`,
      'imported messages visible in Workspace',
      15000
    );
    check(
      'headless UI: Sessions tab imports a JSON session file and loads its messages',
      importedChat === true,
      importSessionId
    );

    // 4e. Settings page: custom instructions save, real AI config values, shortcuts.
    await clickByText('.rail', '[role="tab"]', 'Settings');
    await waitFor(`Boolean(document.querySelector('[aria-label="Custom instructions"]'))`, 'Settings tab');
    const settingsConfig = await waitFor(
      `(() => {
        const model = document.querySelector('[aria-label="AI model"]')?.value || '';
        const base = document.querySelector('[aria-label="AI base URL"]')?.value || '';
        return model === 'ui-verify-model' && base.includes('/v1/chat/completions') ? { model, base } : false;
      })()`,
      'Settings loaded AI config from config show',
      15000
    );
    check(
      'headless UI: Settings page shows AI config loaded from the real config',
      settingsConfig?.model === 'ui-verify-model',
      `model=${settingsConfig?.model}`
    );
    await fill('[aria-label="Custom instructions"]', 'Always answer in Thai (UI settings test)');
    await sleep(120);
    await click('[aria-label="Save custom instructions"]');
    const settingsSaved = await waitFor(
      `(() => {
        const text = document.querySelector('.main-scroll')?.innerText || '';
        return text.includes('บันทึกแล้ว') && text.includes('system prompt') ? true : false;
      })()`,
      'custom instructions saved notice',
      15000
    );
    const shortcutInfo = await evaluate(
      `({ rows: document.querySelectorAll('.shortcut-row').length, text: document.querySelector('.shortcut-list')?.innerText || '' })`
    );
    check(
      'headless UI: Settings page saves custom instructions and lists keyboard shortcuts',
      settingsSaved === true &&
        shortcutInfo.rows >= 4 &&
        shortcutInfo.text.includes('Ctrl/Cmd+K'),
      `rows=${shortcutInfo.rows}`
    );
    const releaseUrl = `${new URL(mcpUrl).origin}/release.json`;
    await fill('[aria-label="Update manifest URL"]', releaseUrl);
    await sleep(100);
    await click('[aria-label="Check for updates"]');
    const updateUi = await waitFor(
      `(() => {
        const result = document.querySelector('.update-result');
        const text = result?.innerText || '';
        return text.includes('update available') && text.includes('9.9.9') && text.includes('stable')
          ? text.replace(/\\s+/g, ' ').slice(0, 120)
          : false;
      })()`,
      'update check result in Settings',
      15000
    );
    check(
      'headless UI: Settings page checks a release manifest and shows update availability',
      Boolean(updateUi) && String(updateUi).includes('9.9.9'),
      String(updateUi || '').slice(0, 90)
    );

    // 4f. Prompt templates / slash commands: create a template in Settings,
    // then expand `/summarize item one` in the Workspace chat composer.
    await fill('[aria-label="Prompt name"]', 'summarize');
    await fill('[aria-label="Prompt title"]', 'Summarize 3 bullets');
    await fill('[aria-label="Prompt body"]', 'Summarize this in 3 bullets:\n{args}');
    await sleep(120);
    await click('[aria-label="Save prompt template"]');
    const promptTemplateUi = await waitFor(
      `(() => {
        const item = Array.from(document.querySelectorAll('.prompt-template-item')).find((node) =>
          node.innerText.includes('/summarize')
        );
        const notice = document.querySelector('.prompt-notice')?.innerText || '';
        return item && item.innerText.includes('Summarize 3 bullets') && notice.includes('saved prompt template')
          ? { item: item.innerText.slice(0, 120), notice: notice.slice(0, 80) }
          : false;
      })()`,
      'prompt template saved in Settings',
      15000
    );
    check(
      'headless UI: Settings page creates and lists a prompt template',
      Boolean(promptTemplateUi && String(promptTemplateUi.item).includes('/summarize')),
      String(promptTemplateUi?.notice || '')
    );
    await clickByText('.rail', '[role="tab"]', 'Workspace');
    await waitFor(`Boolean(document.querySelector('#workspace-input'))`, 'Workspace tab for slash command');
    await setSelect('select[aria-label="Mode"]', 'chat');
    await waitFor(
      `document.querySelector('select[aria-label="Mode"]')?.value === 'chat' &&
       document.querySelector('select[aria-label="Model"]')?.value === 'ui-verify-model'`,
      'chat mode with ui-verify-model for slash command',
      15000
    );
    await sendChat('/summarize item one');
    const slashReplyUi = await waitFor(
      `(() => {
        const rows = document.querySelectorAll('.chat-row.assistant');
        const row = rows[rows.length - 1];
        if (!row) return false;
        const text = row.querySelector('.chat-text')?.textContent || '';
        return text.includes('mock-ui-reply:') &&
          text.includes('Summarize this in 3 bullets:') &&
          text.includes('item one')
          ? text.slice(0, 160)
          : false;
      })()`,
      'slash command expanded into chat reply',
      15000
    );
    check(
      'headless UI: Workspace composer expands /summarize into the prompt template before sending',
      Boolean(slashReplyUi && String(slashReplyUi).includes('item one')),
      String(slashReplyUi || '').replace(/\s+/g, ' ').slice(0, 100)
    );

    // 5. Reading tab computes the combined 4-system reading.
    await clickByText('.rail', '[role="tab"]', 'Reading');
    await waitFor(`Boolean(document.querySelector('.reading-form'))`, 'Reading tab');
    await click('.reading-form button[type="submit"]');
    const reading = await waitFor(
      `(() => {
        const hero = document.querySelector('.reading-hero');
        const sections = document.querySelectorAll('.reading-section').length;
        return Boolean(hero) && sections === 4;
      })()`,
      'Reading result with 4 sections',
      25000
    );
    const readingHeadline = await evaluate(
      `document.querySelector('.reading-hero h2')?.textContent || ''`
    );
    check(
      'headless UI: Reading tab computes BaZi/Vedic/Western/Human Design (4 sections)',
      reading === true,
      String(readingHeadline)
    );

    // 6. Usage tab: token usage & cost analytics dashboard.
    await clickByText('.rail', '[role="tab"]', 'Usage');
    const usageUi = await waitFor(
      `(() => {
        const el = document.querySelector('.usage-summary');
        if (!el) return false;
        const requests = Number(el.getAttribute('data-requests'));
        const total = Number(el.getAttribute('data-total-tokens'));
        const sessions = Number(el.getAttribute('data-sessions'));
        const models = Number(el.getAttribute('data-models'));
        const sessionRows = document.querySelectorAll('.usage-session-row').length;
        const modelRows = document.querySelectorAll('.usage-model-row').length;
        const dailyRows = document.querySelectorAll('.usage-daily-row').length;
        const hasUiModel = Array.from(document.querySelectorAll('.usage-model-name')).some(
          (node) => node.textContent === 'ui-verify-model'
        );
        const cost = document.querySelector('.usage-cost')?.textContent || '';
        return requests > 0 &&
          total >= 17 &&
          sessions >= 1 &&
          models >= 1 &&
          sessionRows >= 1 &&
          modelRows >= 1 &&
          dailyRows >= 1 &&
          hasUiModel &&
          cost.startsWith('$')
          ? { requests, total, sessions, models, cost }
          : false;
      })()`,
      'usage dashboard summary',
      15000
    );
    check(
      'headless UI: Usage tab aggregates token usage, models, daily usage and estimated cost',
      Boolean(usageUi && usageUi.total > 0 && usageUi.cost.startsWith('$')),
      `requests=${usageUi?.requests} total=${usageUi?.total} sessions=${usageUi?.sessions} cost=${usageUi?.cost}`
    );

    // 7. Appearance: custom accent color + compact density, persisted to
    // backend settings and restored across a full page reload.
    await clickByText('.context-panel', '[role="tab"]', 'Context');
    await waitFor(
      `Boolean(document.querySelector('[aria-label="Custom accent color"]'))`,
      'Context panel appearance controls',
      15000
    );
    await fill('[aria-label="Custom accent color"]', '#ff8800');
    await sleep(100);
    await click('[aria-label="Apply accent color"]');
    const accentUi = await waitFor(
      `(() => {
        const root = document.documentElement;
        const accent = getComputedStyle(root).getPropertyValue('--accent').trim().toLowerCase();
        return root.dataset.customAccent === '#ff8800' &&
          accent === '#ff8800' &&
          localStorage.getItem('wor.customAccent') === '#ff8800'
          ? { accent, notice: document.querySelector('.appearance-notice')?.innerText || '' }
          : false;
      })()`,
      'custom accent color applied',
      15000
    );
    await waitFor(
      `document.querySelector('.appearance-notice')?.innerText.includes('accent #ff8800') === true`,
      'accent saved notice',
      15000
    );
    await click('[aria-label="Density compact"]');
    const densityUi = await waitFor(
      `(() => {
        const root = document.documentElement;
        const compact = document.querySelector('[aria-label="Density compact"]');
        return root.dataset.density === 'compact' &&
          localStorage.getItem('wor.density') === 'compact' &&
          compact?.getAttribute('aria-pressed') === 'true'
          ? { density: root.dataset.density, pressed: compact?.getAttribute('aria-pressed') }
          : false;
      })()`,
      'compact density applied',
      15000
    );
    check(
      'headless UI: Appearance controls apply custom accent color and compact density',
      Boolean(accentUi && densityUi && accentUi.accent === '#ff8800'),
      `accent=${accentUi?.accent} density=${densityUi?.density}`
    );
    await waitFor(
      `document.querySelector('.appearance-notice')?.innerText.includes('density compact') === true`,
      'density saved notice',
      15000
    );
    const savedPrefs = await fetch(`${collabBase}/api/commands`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ input: 'settings get' })
    }).then((response) => response.json());
    if (
      savedPrefs?.data?.ui_accent !== '#ff8800' ||
      savedPrefs?.data?.ui_density !== 'compact'
    ) {
      throw new Error(`backend settings missing UI prefs: ${JSON.stringify(savedPrefs)}`);
    }
    await cdp.send('Page.reload', {});
    try {
      await waitFor(
        `document.readyState === 'complete' &&
         Boolean(document.querySelector('select[aria-label="Mode"]')) &&
         document.body.innerText.includes('5/5 healthy') &&
         document.documentElement.dataset.customAccent === '#ff8800' &&
         document.documentElement.dataset.density === 'compact' &&
         getComputedStyle(document.documentElement).getPropertyValue('--accent').trim().toLowerCase() === '#ff8800'`,
        'theme and density restored after reload',
        20000
      );
    } catch (err) {
      const debug = await evaluate(`({
        ready: document.readyState,
        mode: Boolean(document.querySelector('select[aria-label="Mode"]')),
        healthy: document.body.innerText.includes('5/5 healthy'),
        accent: document.documentElement.dataset.customAccent,
        density: document.documentElement.dataset.density,
        cssAccent: getComputedStyle(document.documentElement).getPropertyValue('--accent'),
        storedAccent: localStorage.getItem('wor.customAccent'),
        storedDensity: localStorage.getItem('wor.density')
      })`);
      throw new Error(`${err.message} debug=${JSON.stringify(debug)}`);
    }
    check(
      'headless UI: custom accent and density persist across reload and backend settings',
      true,
      'accent=#ff8800 density=compact settings get matches'
    );

    await sleep(300);
    const errors = cdp.pageErrors.slice();
    check('headless UI: no uncaught page exceptions or console errors', errors.length === 0, errors.slice(0, 2).join(' | '));
    return true;
  } finally {
    try {
      cdp?.ws.close();
    } catch {
      // ignore
    }
    try {
      browser.kill();
    } catch {
      // ignore
    }
    await sleep(300);
    try {
      rmSync(profileDir, { recursive: true, force: true });
    } catch {
      // best effort cleanup (browser may still be exiting)
    }
  }
}

const dataDir = mkdtempSync(join(tmpdir(), 'wor-desktop-verify-'));
let serverChild = null;
const providers = [];
try {
  const ws = run(['--check-workspace', '--json', '--data-dir', dataDir, '--static-dir', uiDir]);
  let parsed = null;
  try {
    parsed = JSON.parse(ws.stdout);
  } catch {
    // reported below
  }
  check('desktop --check-workspace exits 0 without opening a window', ws.status === 0, ws.stderr.slice(0, 200));
  check(
    'desktop workspace report validates built UI + embedded API',
    Boolean(parsed?.ok) &&
      String(parsed?.workspace).includes('desktop workspace ready') &&
      String(parsed?.workspace).includes('5 backends') &&
      String(parsed?.workspace).includes(uiDir),
    parsed?.workspace
  );

  const core = run(['--check', '--json', '--data-dir', dataDir]);
  let coreJson = null;
  try {
    coreJson = JSON.parse(core.stdout);
  } catch {
    // reported below
  }
  check('desktop --check still validates core + agent headlessly', core.status === 0 && coreJson?.ok === true, coreJson?.summary);

  // Explicit static dir with a minimal UI is served without the repo build.
  const fakeUi = join(dataDir, 'fake-ui');
  mkdirSync(fakeUi, { recursive: true });
  writeFileSync(
    join(fakeUi, 'index.html'),
    '<!doctype html><html><head><script src="/_app/entry.js"></script></head><body></body></html>'
  );
  const custom = run(['--check-workspace', '--data-dir', dataDir, '--static-dir', fakeUi]);
  check(
    'desktop --static-dir serves a custom built UI directory',
    custom.status === 0 && custom.stdout.includes(fakeUi) && custom.stdout.includes('desktop workspace ready'),
    custom.stdout
  );

  // Configure an OpenAI-compatible mock provider so the UI can exercise real
  // Chat mode, token usage footer and message feedback.
  const providerPort = await freePort();
  const mockProvider = await startMockProvider(providerPort);
  providers.push(mockProvider);
  // Async spawn: the mock provider lives in this process, so a blocking
  // spawnSync would stall its event loop while the CLI fetches the manifest.
  const updateCli = await new Promise((resolveRun) => {
    const child = spawn(
      desktopBin,
      [
        '--update-check',
        '--manifest',
        `http://127.0.0.1:${providerPort}/release.json`,
        '--data-dir',
        join(dataDir, 'update-check-data')
      ],
      {
        cwd: root,
        env: { ...process.env, WOR_STATIC_DIR: '', WOR_CONFIG: '', WOR_DATA_DIR: '' }
      }
    );
    let stdout = '';
    let stderr = '';
    const timer = setTimeout(() => child.kill(), 15000);
    child.stdout.on('data', (chunk) => (stdout += chunk));
    child.stderr.on('data', (chunk) => (stderr += chunk));
    child.on('close', (status) => {
      clearTimeout(timer);
      resolveRun({ status, stdout: stdout.trim(), stderr: stderr.trim() });
    });
  });
  check(
    'desktop --update-check checks the release manifest without a window',
    updateCli.status === 0 && /update available: 9\.9\.9/.test(updateCli.stdout),
    String(updateCli.stdout || updateCli.stderr || '').trim().slice(0, 110)
  );
  writeFileSync(
    join(dataDir, 'config.json'),
    JSON.stringify({
      ai: {
        enabled: true,
        base_url: `http://127.0.0.1:${providerPort}/v1/chat/completions`,
        model: 'ui-verify-model',
        api_key_env: 'WOR_UI_VERIFY_KEY'
      }
    })
  );

  // Headless UI end-to-end against the same server used by the WebView shell.
  const started = await startWorkspaceServer(dataDir);
  serverChild = started.child;
  const uiRan = await runUiTests(started.url, `http://127.0.0.1:${providerPort}/mcp`);
  console.log(
    uiRan
      ? `\nALL ${steps.length} DESKTOP HEADLESS CHECKS PASSED (no window opened)`
      : `\nALL ${steps.length} DESKTOP SHELL CHECKS PASSED (UI browser checks skipped)`
  );
} catch (err) {
  console.error('\nDESKTOP VERIFY FAILED:', err.message);
  process.exitCode = 1;
} finally {
  try {
    serverChild?.kill();
  } catch {
    // ignore
  }
  for (const provider of providers) {
    try {
      provider.close();
    } catch {
      // ignore
    }
  }
  await sleep(300);
  try {
    rmSync(dataDir, { recursive: true, force: true });
  } catch {
    // best effort cleanup
  }
}
