// 逐个调用 32 个 wsys MCP 工具，记录每个返回的交互页。
// 依赖链用 HTTP /api/page/{id} 拉结构化 JSON（page_get 返回的是自然语言文本，不适合解析字段）。
const { spawn } = require('child_process');
const http = require('http');
const fs = require('fs');
const path = require('path');

const EXE = process.argv[2];
const OUT = process.argv[3] || 'wsys-sweep-result.json';
const SERVER_JSON = process.env.LOCALAPPDATA + '\\win-systemmgr-mcp\\server.json';

const child = spawn(EXE, ['mcp'], { stdio: ['pipe', 'pipe', 'pipe'], windowsHide: true });
let buf = '';
const pending = new Map();
const stderr = [];
child.stdout.on('data', (chunk) => {
  buf += chunk.toString('utf8');
  let nl;
  while ((nl = buf.indexOf('\n')) >= 0) {
    const line = buf.slice(0, nl).trim();
    buf = buf.slice(nl + 1);
    if (!line) continue;
    let msg;
    try { msg = JSON.parse(line); } catch { continue; }
    if (msg.id !== undefined && pending.has(msg.id)) {
      const { resolve } = pending.get(msg.id);
      pending.delete(msg.id);
      resolve(msg);
    }
  }
});
child.stderr.on('data', (c) => stderr.push(c.toString('utf8')));

let nextId = 1;
function request(method, params, timeoutMs = 300000) {
  const id = nextId++;
  const payload = JSON.stringify({ jsonrpc: '2.0', id, method, params: params ?? {} });
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => { pending.delete(id); reject(new Error(`${method} 超时`)); }, timeoutMs);
    pending.set(id, { resolve: (m) => { clearTimeout(timer); resolve(m); } });
    child.stdin.write(payload + '\n');
  });
}
const callTool = (name, args, timeoutMs) => request('tools/call', { name, arguments: args ?? {} }, timeoutMs ?? 300000);
const textOf = (msg) => msg?.result?.content?.[0]?.text ?? '';
const pageUrlOf = (text) => { const m = text.match(/\/view\/(pg_[0-9a-f]+)/i); return m ? m[1] : null; };
const isErr = (msg) => msg?.result?.isError === true;

// ── HTTP 页面 API ──
function readServerJson() {
  try { return JSON.parse(fs.readFileSync(SERVER_JSON, 'utf8')); } catch { return null; }
}
function httpGet(apiPath) {
  const s = readServerJson();
  if (!s) return Promise.resolve(null);
  return new Promise((resolve) => {
    const req = http.request({ host: '127.0.0.1', port: s.port, path: apiPath, headers: { 'X-WSYS-Token': s.token } }, (res) => {
      let d = '';
      res.on('data', (c) => (d += c));
      res.on('end', () => { try { resolve(JSON.parse(d)); } catch { resolve(null); } });
    });
    req.on('error', () => resolve(null));
    req.end();
  });
}
const getPage = (pid) => httpGet('/api/page/' + pid);

// ── 记录 ──
const results = [];
function record(name, msg, note) {
  const text = textOf(msg);
  const pid = pageUrlOf(text);
  const err = isErr(msg);
  results.push({ name, ok: !err, pageId: pid, note: note ?? '', text: text.slice(0, 160).replace(/\s+/g, ' ') });
  console.log(`${err ? '❌' : '✅'} ${name.padEnd(24)}${pid ? '/view/' + pid : '(无页面)'}${err ? '  ERR: ' + text.slice(0, 80) : ''}${note ? '  [' + note + ']' : ''}`);
  return { pid, text };
}
function fail(name, reason) { record(name, { result: { isError: true, content: [{ text: reason }] } }); }

// 从页面 JSON 提取扫描 id（容错多种键名）
function scanIdOf(page) {
  const session = page?.session ?? {};
  const extra = session.extra ?? {};
  // 先按已知键名，再按 *ScanId 后缀遍历（覆盖 privacyScanId/settingsScanId/startupScanId 等）
  const known = ['scanId', 'privacyScanId', 'settingsScanId', 'startupScanId', 'appsScanId', 'analysisScanId', 'cleanupScanId', 'duplicatesScanId', 'largeFilesScanId'];
  for (const k of known) { if (session[k] != null) return session[k]; if (extra[k] != null) return extra[k]; }
  for (const [k, v] of Object.entries({ ...session, ...extra })) {
    if (/scanid$/i.test(k) && v != null) return v;
  }
  return null;
}

(async () => {
  try {
    await request('initialize', { protocolVersion: '2024-11-05', capabilities: {}, clientInfo: { name: 'wsys-sweep', version: '1' } }, 20000);
    request('notifications/initialized');

    // 等页面服务就绪（server.json 出现）
    for (let i = 0; i < 60; i++) { if (readServerJson()) break; await new Promise(r => setTimeout(r, 200)); }

    // ── 组 A：无参工具 ──
    const A = [
      'volumes_list', 'volumes_system', 'cleanup_scan', 'explorer_scan', 'leftovers_scan',
      'duplicates_scan', 'maintenance_scan', 'maintenance_status', 'settings_scan',
      'startup_scan', 'apps_scan', 'large_files_scan', 'conformance_run',
      'history_list', 'session_status', 'page_list', 'privacy_scan', 'apps_uninstall_scan',
    ];
    for (const t of A) {
      try { record(t, await callTool(t, {}, t === 'maintenance_scan' ? 300000 : 180000)); }
      catch (e) { fail(t, e.message); }
    }

    // ── apps_inspect：需要 applicationId，从 apps_scan 页拿 ──
    {
      const pid = results.find(r => r.name === 'apps_scan')?.pageId;
      if (pid) {
        const page = await getPage(pid);
        const appId = (page?.sections || []).flatMap(s => s.items || []).map(it => it.meta?.applicationId).find(Boolean);
        if (appId) record('apps_inspect', await callTool('apps_inspect', { applicationId: appId }, 120000), 'appId=' + appId);
        else fail('apps_inspect', 'apps_scan 页无 applicationId');
      } else fail('apps_inspect', '无 apps_scan 页面');
    }

    // ── analysis 链 ──
    {
      try {
        const r = await callTool('analysis_scan', { path: 'C:\\Windows' }, 300000);
        const { pid } = record('analysis_scan', r);
        if (pid) {
          const page = await getPage(pid);
          const dir = (page?.sections || []).flatMap(s => s.items || []).find(it => it.path);
          const sid = scanIdOf(page);
          if (dir?.path) record('analysis_children', await callTool('analysis_children', { path: dir.path }, 120000), 'path=' + dir.path);
          else fail('analysis_children', '分析页无目录 path');
          if (sid) record('analysis_remainder', await callTool('analysis_remainder', { scanId: sid, parentPath: dir?.path || 'C:\\Windows' }, 120000), 'scanId=' + sid);
          else fail('analysis_remainder', '分析页无 scanId');
        }
      } catch (e) { fail('analysis_scan', e.message); }
    }

    // ── privacy 链 ──
    {
      const pid = results.find(r => r.name === 'privacy_scan')?.pageId;
      if (pid) {
        const page = await getPage(pid);
        const sid = scanIdOf(page);
        const tokItem = (page?.sections || []).flatMap(s => s.items || []).find(it => it.meta?.token);
        const toks = (page?.sections || []).flatMap(s => s.items || []).map(it => it.meta?.token).filter(Boolean).slice(0, 3);
        if (sid && tokItem?.meta?.token) record('privacy_details', await callTool('privacy_details', { scanId: sid, token: tokItem.meta.token, limit: 3 }, 120000), 'scanId+token');
        else fail('privacy_details', '隐私页无 scanId/token');
        if (toks.length) record('privacy_plan', await callTool('privacy_plan', { scanId: sid, tokens: toks }, 120000), 'scanId+tokens=' + toks.length);
        else fail('privacy_plan', '隐私页无 token');
      } else { fail('privacy_details', '无隐私页'); fail('privacy_plan', '无隐私页'); }
    }

    // ── apps 卸载链 ──
    {
      const pid = results.find(r => r.name === 'apps_uninstall_scan')?.pageId;
      if (!pid) { fail('apps_uninstall_scan', '未运行'); fail('apps_uninstall_plan', '无卸载页'); }
      else {
        const page = await getPage(pid);
        const ids = (page?.sections || []).flatMap(s => s.items || []).map(it => it.meta?.applicationId).filter(Boolean).slice(0, 2);
        if (ids.length) record('apps_uninstall_plan', await callTool('apps_uninstall_plan', { applicationIds: ids }, 180000), 'apps=' + ids.length);
        else fail('apps_uninstall_plan', '卸载页无 applicationId');
      }
    }

    // ── duplicates / large_files 链 ──
    for (const [scan, target, extra] of [['duplicates_scan', 'duplicates_page', {}], ['large_files_scan', 'large_files_filter', { minimumBytes: 104857600 }]]) {
      const pid = results.find(r => r.name === scan)?.pageId;
      if (!pid) { fail(target, '无 ' + scan + ' 页'); continue; }
      const page = await getPage(pid);
      const sid = scanIdOf(page);
      if (sid) record(target, await callTool(target, { scanId: sid, ...extra }, 120000), 'scanId=' + sid);
      else fail(target, scan + ' 页无 scanId');
    }

    // ── settings / startup 链 ──
    for (const [scan, target, key] of [['settings_scan', 'settings_plan', 'settingIds'], ['startup_scan', 'startup_plan', 'itemIds']]) {
      const pid = results.find(r => r.name === scan)?.pageId;
      if (!pid) { fail(target, '无 ' + scan + ' 页'); continue; }
      const page = await getPage(pid);
      // startup 条目的真实 itemId 在 meta.itemId（条目 id 是 item:xxx）；settings 用条目 id
      const ids = (page?.sections || []).flatMap(s => s.items || [])
        .map(it => scan === 'startup_scan' ? it.meta?.itemId : it.id).filter(Boolean).slice(0, 3);
      const sid = scanIdOf(page);
      if (ids.length) {
        const ex = target === 'startup_plan' ? { desiredState: 'disabled' } : {};
        record(target, await callTool(target, { scanId: sid, [key]: ids, ...ex }, 120000), 'scanId+ids=' + ids.length);
      }
      else fail(target, scan + ' 页无条目');
    }

    // ── export / page_get / page_close ──
    const anyPid = results.find(r => r.pageId)?.pageId;
    if (anyPid) {
      record('export_plan', await callTool('export_plan', { pageId: anyPid, format: 'csv' }, 120000), 'pageId=' + anyPid);
      record('page_get', await callTool('page_get', { pageId: anyPid }, 60000), 'pageId=' + anyPid);
      record('page_close', await callTool('page_close', { pageId: anyPid }, 60000), 'pageId=' + anyPid);
    }

    const ok = results.filter(r => r.ok).length;
    console.log(`\n=== ${ok}/${results.length} 成功 ===`);
    fs.writeFileSync(OUT, JSON.stringify({ total: results.length, ok, results }, null, 2));
    console.log('明细已写入 ' + OUT);
    child.kill();
    process.exit(ok === results.length ? 0 : 1);
  } catch (error) {
    console.log('❌ 中断: ' + error.message);
    if (stderr.length) console.log('stderr:', stderr.join('').slice(0, 300));
    child.kill();
    process.exit(1);
  }
})();
