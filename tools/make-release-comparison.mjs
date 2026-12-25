#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-only
// 浏览器仅用于离线宣传素材，不进入应用包。
import {spawn, spawnSync} from 'node:child_process';
import {mkdir, readFile, writeFile, mkdtemp, rm, copyFile} from 'node:fs/promises';
import {resolve, join} from 'node:path';
import {tmpdir} from 'node:os';
import {pathToFileURL} from 'node:url';
import {once} from 'node:events';

const args = process.argv.slice(2);
const options = {};
for (let index = 0; index < args.length; index += 2) {
  if (!['--mermaid-js', '--browser', '--output'].includes(args[index]) || !args[index + 1]) {
    throw new Error('Usage: tools/make-release-comparison.mjs --mermaid-js FILE [--browser FILE] [--output DIR]');
  }
  options[args[index]] = args[index + 1];
}
if (!options['--mermaid-js']) throw new Error('--mermaid-js is required (use an existing local Mermaid bundle)');
const output = resolve(options['--output'] ?? 'target/promo');
await mkdir(output, {recursive: true});
const markdown = await readFile('fixtures/demo-vault/Learning/Learning map.md', 'utf8');
const source = markdown.match(/```mermaid\n([\s\S]*?)```/)[1];
const mermaid = await readFile(options['--mermaid-js'], 'utf8');

const themes = [
  {name: 'light', mermaidTheme: 'default', card: '#ffffff', native: '#f9fafc', border: '#d9dde2', labelBar: '#f6f8fa', labelText: '#24292f'},
  {name: 'dark', mermaidTheme: 'dark', card: '#16191e', native: '#16191e', border: '#2c2f35', labelBar: '#1b1f26', labelText: '#c9d1d9'},
];

const native = {};
for (const theme of themes) {
  const svgPath = join(output, `hortus-700-${theme.name}.svg`);
  const rendered = spawnSync(resolve('target/release/hortus'), ['mermaid', 'render',
    'fixtures/demo-vault/Learning/Learning map.md', '--width', '700', '--theme', theme.name,
    '--out', svgPath, '--metrics', join(output, `hortus-700-${theme.name}.json`)], {encoding: 'utf8'});
  if (rendered.error) throw rendered.error;
  if (rendered.status !== 0) throw new Error(rendered.stderr || 'Build target/release/hortus before generating the comparison');
  const svg = await readFile(svgPath, 'utf8');
  native[theme.name] = {
    svg: svg.replace(/<rect x="0\.000" y="0\.000"[^>]*\/>\s*/, '').replace(/<rect x="1\.000" y="1\.000"[^>]*\/>\s*/, ''),
    height: Number(svg.match(/<svg[^>]*height="([\d.]+)"/)[1]),
  };
}
const nativeHeight = Math.max(...themes.map(theme => native[theme.name].height));
const nativeImageHeight = Math.floor(nativeHeight);

const profile = await mkdtemp(join(tmpdir(), 'hortus-promo-browser-'));
const browser = spawn(options['--browser'] ?? '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome', [
  '--headless=new', '--remote-debugging-port=0', `--user-data-dir=${profile}`,
  '--no-first-run', '--no-default-browser-check', '--disable-background-networking',
  '--disable-component-update', '--disable-default-apps', '--disable-sync',
], {stdio: ['ignore', 'ignore', 'pipe']});
let socket;
let sequence = 0;
const pending = new Map();
try {
  const endpoint = await new Promise((accept, reject) => {
    let log = '';
    const timeout = setTimeout(() => reject(new Error('Browser endpoint timed out')), 15000);
    browser.stderr.on('data', chunk => {
      log += chunk.toString();
      const match = log.match(/DevTools listening on (ws:\/\/[^\s]+)/);
      if (match) {clearTimeout(timeout); accept(match[1]);}
    });
    browser.once('error', reject);
    browser.once('exit', code => reject(new Error(`Browser exited: ${code}`)));
  });
  socket = new WebSocket(endpoint);
  await once(socket, 'open');
  socket.addEventListener('message', event => {
    const data = JSON.parse(event.data);
    if (!data.id) return;
    const callback = pending.get(data.id);
    pending.delete(data.id);
    if (data.error) callback.reject(new Error(JSON.stringify(data.error)));
    else callback.accept(data.result);
  });
  const send = (method, params = {}, sessionId) => new Promise((accept, reject) => {
    const id = ++sequence;
    pending.set(id, {accept, reject});
    socket.send(JSON.stringify({id, method, params, ...(sessionId ? {sessionId} : {})}));
  });
  const evaluate = async (sessionId, expression) => {
    const result = await send('Runtime.evaluate', {expression, awaitPromise: true, returnByValue: true}, sessionId);
    if (result.exceptionDetails) throw new Error(JSON.stringify(result.exceptionDetails));
    return result.result.value;
  };
  const results = {};
  for (const theme of themes) {
    const {targetId} = await send('Target.createTarget', {url: 'about:blank'});
    const {sessionId} = await send('Target.attachToTarget', {targetId, flatten: true});
    await send('Page.enable', {}, sessionId);
    await send('Emulation.setDefaultBackgroundColorOverride', {color: {r: 0, g: 0, b: 0, a: 0}}, sessionId);
    await send('Emulation.setDeviceMetricsOverride', {width: 700, height: 1100, deviceScaleFactor: 2, mobile: false}, sessionId);
    const frameId = (await send('Page.getFrameTree', {}, sessionId)).frameTree.frame.id;
    await send('Page.setDocumentContent', {frameId, html: `<html><body style="margin:0;background:${theme.card}"><main style="width:700px" id="diagram"></main></body></html>`}, sessionId);
    await evaluate(sessionId, mermaid);
    await evaluate(sessionId, `(async () => {mermaid.initialize({startOnLoad:false, securityLevel:'strict', theme:${JSON.stringify(theme.mermaidTheme)}}); const result=await mermaid.render('learning-map', ${JSON.stringify(source)}); document.getElementById('diagram').innerHTML=result.svg; await document.fonts.ready; return true;})()`);
    const baseline = await evaluate(sessionId, `(() => {const svg=document.querySelector('svg'); return {svg:svg.outerHTML, viewBox:svg.getAttribute('viewBox'), bounds:{width:svg.getBoundingClientRect().width,height:svg.getBoundingClientRect().height}, nodes:svg.querySelectorAll('.node').length};})()`);
    await writeFile(join(output, `mermaid-default-${theme.name}.svg`), baseline.svg);
    await writeFile(join(output, `mermaid-default-${theme.name}.json`), JSON.stringify({...baseline, svg: undefined}, null, 2) + '\n');
    const capture = async (name, width, height) => {
      const {data} = await send('Page.captureScreenshot', {format: 'png', clip: {x: 0, y: 0, width, height, scale: 1}, captureBeyondViewport: true, omitBackground: true}, sessionId);
      await writeFile(join(output, name), Buffer.from(data, 'base64'));
    };
    await capture(`mermaid-default-700-${theme.name}.png`, 700, Math.ceil(baseline.bounds.height));
    const imageData = value => 'data:image/svg+xml;base64,' + Buffer.from(value).toString('base64');
    const comparison = `<!doctype html><html><head><meta charset="utf-8"><style>
      *{box-sizing:border-box}
      body{margin:0;background:transparent;font-family:-apple-system,BlinkMacSystemFont,Arial,sans-serif}
      main{display:grid;grid-template-columns:700px 700px;gap:24px;width:1424px;align-items:stretch}
      section{display:flex;flex-direction:column;min-width:0;overflow:hidden;border:2px solid ${theme.border};border-radius:14px;background:${theme.card}}
      header{height:38px;line-height:38px;padding:0 20px;background:${theme.labelBar};border-bottom:1px solid ${theme.border};color:${theme.labelText};font-size:14px;font-weight:600;white-space:nowrap}
      .diagram{flex:1;min-width:0;background:${theme.card}}
      .diagram.native{background:${theme.native}}
      .diagram img{display:block;width:100%;height:auto}
      .diagram.native img{height:${nativeImageHeight}px}
    </style></head><body><main>
      <section><header>Mermaid default</header><div class="diagram"><img src="${imageData(baseline.svg)}"></div></section>
      <section><header>Hortus</header><div class="diagram native"><img src="${imageData(native[theme.name].svg)}"></div></section>
    </main></body></html>`;
    const html = join(output, `comparison-${theme.name}.html`);
    await writeFile(html, comparison);
    await send('Page.navigate', {url: pathToFileURL(html).href}, sessionId);
    for (let attempt = 0; attempt < 100; attempt++) {
      if (await evaluate(sessionId, `document.readyState === 'complete' && document.images.length === 2 && [...document.images].every(i => i.complete && i.naturalWidth > 0)`)) break;
      await new Promise(accept => setTimeout(accept, 50));
      if (attempt === 99) throw new Error('Comparison images failed to load');
    }
    await send('Emulation.setDeviceMetricsOverride', {width: 1424, height: Math.ceil(nativeHeight) + 100, deviceScaleFactor: 2, mobile: false}, sessionId);
    const height = await evaluate(sessionId, `Math.ceil(document.querySelector('main').getBoundingClientRect().height)`);
    await capture(`mermaid-comparison-${theme.name}.png`, 1424, height);
    results[theme.name] = {baselineNodes: baseline.nodes, baselineViewBox: baseline.viewBox, comparisonHeight: height};
    await send('Target.closeTarget', {targetId});
  }
  await mkdir('docs/images', {recursive: true});
  for (const theme of themes) {
    await copyFile(join(output, `mermaid-comparison-${theme.name}.png`), join('docs/images', `mermaid-comparison-${theme.name}.png`));
  }
  console.log(JSON.stringify({output, nativeHeight, ...results}));
  await send('Browser.close');
} finally {
  socket?.close();
  if (browser.exitCode === null && browser.signalCode === null) {
    const stopped = once(browser, 'exit');
    browser.kill('SIGTERM');
    await stopped;
  }
  await rm(profile, {recursive: true, force: true});
}
