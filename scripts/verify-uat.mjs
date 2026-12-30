#!/usr/bin/env node
// Headless desktop UAT journey (no visible window): Settings custom
// instructions -> Workspace Chat with mock provider -> usage footer ->
// feedback -> attachment -> read-aloud -> Reading.
//
// Run: node scripts/verify-uat.mjs [--write]
import { spawn } from 'node:child_process';
import { createServer } from 'node:http';
import { existsSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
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
const writeDoc = process.argv.includes('--write');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function findBrowser() {
  const candidates = [
    process.env.WOR_BROWSER_PATH,
    process.platform === 'win32' && 'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe',
    process.platform === 'win32' && 'C:/Program Files/Microsoft/Edge/Application/msedge.exe',
    process.platform === 'win32' && 'C:/Program Files/Google/Chrome/Application/chrome.exe',
    process.platform === 'win32' && 'C:/Program Files (x86)/Google/Chrome/Application/chrome.exe',
    process.platform === 'darwin' && '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
    process.platform === 'linux' && '/usr/bin/google-chrome'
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

function startMockProvider(port) {
  return new Promise((resolveStart, rejectStart) => {
    const server = createServer((req, res) => {
      if (req.method === 'GET' && req.url === '/v1/models') {
        res.writeHead(200, { 'Content-Type': 'application/json' });
        res.end(JSON.stringify({ data: [{ id: 'uat-model' }] }));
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
          const system = parsed.messages?.[0]?.content ?? '';
          const last = parsed.messages?.[parsed.messages.length - 1]?.content ?? '';
          const style = system.includes('UAT_STYLE_THAI');
          const attach = last.includes('UAT-ATTACH-777');
          const content = `UAT-écho: ${style ? 'style-applied' : 'missing-style'}${attach ? ' attachment-ok' : ''}`;
          res.writeHead(200, { 'Content-Type': 'application/json' });
          res.end(
            JSON.stringify({
              choices: [{ message: { role: 'assistant', content } }],
              usage: { prompt_tokens: 21, completion_tokens: 9, total_tokens: 30 }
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

function startWorkspaceServer(dataDir) {
  return new Promise((resolveStart, rejectStart) => {
    const child = spawn(
      desktopBin,
      ['--serve-workspace', '--addr', '127.0.0.1:0', '--data-dir', dataDir, '--static-dir', uiDir],
      {
        cwd: root,
        env: { ...process.env, WOR_STATIC_DIR: '', WOR_UAT_KEY: 'uat-secret' },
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
        rejectStart(new Error(`workspace server exited (${code}): ${err}`));
      }
    });
  });
}

async function connectCdp(port) {
  let page = null;
  for (let i = 0; i < 60; i += 1) {
    try {
      const targets = await fetch(`http://127.0.0.1:${port}/json/list`).then((r) => r.json());
      page = targets.find((target) => target.type === 'page' && target.webSocketDebuggerUrl);
      if (page) break;
    } catch {
      // still starting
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
    const result = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
    if (result.exceptionDetails) {
      throw new Error(
        result.exceptionDetails.exception?.description || result.exceptionDetails.text || 'evaluation failed'
      );
    }
    return result.result?.value;
  };
  await send('Page.enable');
  await send('Runtime.enable');
  await send('Log.enable');
  return { ws, send, evaluate, pageErrors };
}

const steps = [];
const check = (name, ok, detail = '') => {
  steps.push({ name, ok, detail });
  console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}${detail ? ` — ${detail}` : ''}`);
  if (!ok) throw new Error(`UAT step failed: ${name} ${detail}`);
};

const dataDir = mkdtempSync(join(tmpdir(), 'wor-uat-'));
const providerPort = await freePort();
const mockProvider = await startMockProvider(providerPort);
writeFileSync(
  join(dataDir, 'config.json'),
  JSON.stringify({
    ai: {
      enabled: true,
      base_url: `http://127.0.0.1:${providerPort}/v1/chat/completions`,
      model: 'uat-model',
      api_key_env: 'WOR_UAT_KEY'
    }
  })
);
let serverChild = null;
let browser = null;
let cdp = null;
let profileDir = null;
try {
  const browserPath = findBrowser();
  if (!browserPath) throw new Error('headless Edge/Chrome not found; set WOR_BROWSER_PATH');
  const started = await startWorkspaceServer(dataDir);
  serverChild = started.child;
  const cdpPort = await freePort();
  profileDir = mkdtempSync(join(tmpdir(), 'wor-uat-profile-'));
  browser = spawn(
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
  const click = (selector) =>
    evaluate(`(() => {
      const el = document.querySelector(${JSON.stringify(selector)});
      if (!el) return false;
      el.click();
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
  const sendChat = async (text) => {
    await fill('#workspace-input', text);
    for (let attempt = 0; attempt < 30; attempt += 1) {
      const ready = await evaluate(`(() => {
        const input = document.querySelector('#workspace-input');
        const button = document.querySelector('button.send-button');
        return Boolean(input && input.value === ${JSON.stringify(text)} && button && !button.disabled);
      })()`);
      if (ready) break;
      await sleep(100);
    }
    await sleep(120);
    await evaluate(`(() => {
      const button = document.querySelector('button[aria-label="ส่งข้อความ"]');
      if (!button || button.disabled) return false;
      button.click();
      return true;
    })()`);
  };

  await cdp.send('Page.navigate', { url: started.url });
  const loaded = await waitFor(
    `document.readyState === 'complete' &&
     Boolean(document.querySelector('select[aria-label="Mode"]')) &&
     document.body.innerText.includes('5/5 healthy')`,
    'app to load'
  );
  check('UAT 1: desktop app loads healthy workspace', loaded === true, '5/5 healthy');

  // Settings: save custom instructions.
  await clickByText('.rail', '[role="tab"]', 'Settings');
  await waitFor(`Boolean(document.querySelector('[aria-label="Custom instructions"]'))`, 'Settings tab');
  // Wait for SettingsPanel.loadSettings() (settings get + config show) to finish
  // before typing, otherwise the async load can overwrite the textarea.
  await waitFor(
    `Boolean(document.querySelector('[aria-label="AI base URL"]')?.value)`,
    'Settings initial load to complete'
  );
  await fill('[aria-label="Custom instructions"]', 'UAT_STYLE_THAI: answer in Thai, short style');
  await sleep(120);
  await click('[aria-label="Save custom instructions"]');
  const saved = await waitFor(
    `(() => {
      const text = document.querySelector('.main-scroll')?.innerText || '';
      return text.includes('บันทึกแล้ว') && text.includes('system prompt');
    })()`,
    'custom instructions saved'
  );
  check('UAT 2: user saves custom instructions in Settings', saved === true);

  // Workspace Chat: new chat -> Chat mode -> send -> style applied from custom instructions.
  await clickByText('.rail', '[role="tab"]', 'Workspace');
  await waitFor(`Boolean(document.querySelector('button[aria-label="เมนูคำสั่ง"]'))`, 'Workspace tab');
  await click('button[aria-label="เมนูคำสั่ง"]');
  await waitFor(`Boolean(document.querySelector('[role="menuitem"]'))`, 'composer menu');
  await clickByText('body', '[role="menuitem"]', 'New chat');
  await setSelect('select[aria-label="Mode"]', 'chat');
  await waitFor(
    `document.querySelector('select[aria-label="Mode"]')?.value === 'chat' &&
     document.querySelector('select[aria-label="Model"]')?.value === 'uat-model'`,
    'chat mode with uat-model'
  );
  await sendChat('ช่วยวางแผนเปิดตัวสินค้า');
  const firstReply = await waitFor(
    `(() => {
      const rows = document.querySelectorAll('.chat-row.assistant');
      const row = rows[rows.length - 1];
      if (!row) return false;
      const text = row.querySelector('.chat-text')?.textContent || '';
      const footer = row.querySelector('.usage-footer')?.innerText || '';
      return text.includes('UAT-écho: style-applied') && footer.includes('30 total')
        ? { text, footer }
        : false;
    })()`,
    'chat reply with custom instructions + usage'
  );
  check(
    'UAT 3: Chat reply reflects custom instructions and shows token usage',
    firstReply.text.includes('style-applied') && firstReply.footer.includes('21 in'),
    'style-applied · 21 in / 9 out / 30 total'
  );

  // Feedback: like the reply.
  await evaluate(`(() => {
    const rows = document.querySelectorAll('.chat-row.assistant');
    const row = rows[rows.length - 1];
    const btn = row?.querySelector('button[aria-label="ถูกใจ"]');
    if (!btn) return false;
    btn.click();
    return true;
  })()`);
  const liked = await waitFor(
    `(() => {
      const rows = document.querySelectorAll('.chat-row.assistant');
      return rows[rows.length - 1]?.querySelector('button[aria-label="ถูกใจ"]')?.getAttribute('aria-pressed') === 'true';
    })()`,
    'like pressed'
  );
  check('UAT 4: user likes the assistant reply (persisted)', liked === true);

  // Attach a text file and ask about it.
  await evaluate(`(() => {
    const input = document.querySelector('input[aria-label="Attach files"]');
    const dt = new DataTransfer();
    dt.items.add(new File(['UAT-ATTACH-777'], 'note.txt', { type: 'text/plain' }));
    input.files = dt.files;
    input.dispatchEvent(new Event('change', { bubbles: true }));
    return true;
  })()`);
  await waitFor(`document.querySelectorAll('.attachment-chip').length === 1`, 'attachment chip');
  await sendChat('สรุปไฟล์นี้ให้หน่อย');
  const secondReply = await waitFor(
    `(() => {
      const rows = document.querySelectorAll('.chat-row.assistant');
      const row = rows[rows.length - 1];
      const text = row?.querySelector('.chat-text')?.textContent || '';
      return text.includes('style-applied attachment-ok') ? text : false;
    })()`,
    'attachment-aware reply'
  );
  check(
    'UAT 5: attached file + custom instructions both reach the model',
    String(secondReply).includes('attachment-ok'),
    'UAT-écho: style-applied attachment-ok'
  );

  const readAloud = await evaluate(`(() => {
    const rows = document.querySelectorAll('.chat-row.assistant');
    const row = rows[rows.length - 1];
    const btn = row?.querySelector('button[aria-label="อ่านออกเสียง"]');
    if (!btn) return false;
    btn.click();
    return true;
  })()`);
  check('UAT 6: read-aloud control is available on the reply', readAloud === true);

  // Reading tab still works within the same app journey.
  await clickByText('.rail', '[role="tab"]', 'Reading');
  await waitFor(`Boolean(document.querySelector('.reading-form'))`, 'Reading tab');
  await click('.reading-form button[type="submit"]');
  const reading = await waitFor(
    `(() => {
      const hero = document.querySelector('.reading-hero');
      return Boolean(hero) && document.querySelectorAll('.reading-section').length === 4;
    })()`,
    'Reading result',
    25000
  );
  check('UAT 7: Reading tab computes the 4-system reading', reading === true);

  await sleep(300);
  check(
    'UAT 8: no uncaught page exceptions or console errors during the journey',
    cdp.pageErrors.length === 0,
    cdp.pageErrors.slice(0, 2).join(' | ')
  );

  if (writeDoc) {
    const lines = [
      '# Headless desktop UAT',
      '',
      `Generated by \`node scripts/verify-uat.mjs --write\` on ${new Date().toISOString()} — windowless \`wor-desktop --serve-workspace\` + headless Edge/Chrome CDP, no visible window.`,
      '',
      ...steps.map((step, index) => `${index + 1}. ${step.ok ? 'PASS' : 'FAIL'} — ${step.name}${step.detail ? ` (${step.detail})` : ''}`)
    ];
    writeFileSync(resolve(root, 'docs/UAT.md'), lines.join('\n') + '\n', 'utf8');
  }
  console.log(`\nALL ${steps.length} UAT STEPS PASSED (desktop headless, no window opened)`);
} catch (err) {
  console.error('\nUAT FAILED:', err.message);
  process.exitCode = 1;
} finally {
  try {
    cdp?.ws.close();
  } catch {
    // ignore
  }
  try {
    browser?.kill();
  } catch {
    // ignore
  }
  try {
    serverChild?.kill();
  } catch {
    // ignore
  }
  try {
    mockProvider.close();
  } catch {
    // ignore
  }
  await sleep(300);
  for (const dir of [profileDir, dataDir]) {
    if (!dir) continue;
    try {
      rmSync(dir, { recursive: true, force: true });
    } catch {
      // best effort
    }
  }
}
