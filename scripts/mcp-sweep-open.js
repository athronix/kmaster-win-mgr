// 逐个调用 32 个 wsys 工具并为每个结果页打开浏览器标签。
//
// 关键：全部通过**常驻服务**的 HTTP API 调用（POST /api/tool），
// 页面因此建在常驻服务进程里 —— 浏览器标签可以长期存活供用户审批。
// 早先直接用 MCP stdio 通道会为每次 sweep 新建进程，页面随进程消失（404）。
const { spawn } = require('child_process');
const fs = require('fs');
const http = require('http');

const serverJson = process.env.LOCALAPPDATA + '\\win-systemmgr-mcp\\server.json';
const info = JSON.parse(fs.readFileSync(serverJson, 'utf8'));
const BASE = `http://127.0.0.1:${info.port}`;

function api(method, p, body) {
  return new Promise((resolve, reject) => {
    const data = body ? JSON.stringify(body) : null;
    const req = http.request({
      host: '127.0.0.1', port: info.port, path: p, method,
      headers: {
        'X-WSYS-Token': info.token,
        ...(data ? { 'Content-Type': 'application/json', 'Content-Length': Buffer.byteLength(data) } : {}),
      },
    }, (res) => {
      let d = '';
      res.on('data', (c) => (d += c));
      res.on('end', () => {
        try { resolve({ status: res.statusCode, json: JSON.parse(d) }); }
        catch { resolve({ status: res.statusCode, json: null, raw: d }); }
      });
    });
    req.on('error', reject);
    if (data) req.write(data);
    req.end();
  });
}
const getPage = async (id) => (await api('GET', '/api/page/' + id)).json;
const openUrl = (u) => spawn('cmd', ['/c', 'start', '', u], { windowsHide: true, detached: true, stdio: 'ignore' }).unref();

function scanIdOf(page) {
  const s = page?.session ?? {}; const e = s.extra ?? {};
  for (const k of ['scanId', 'privacyScanId', 'settingsScanId', 'startupScanId', 'appsScanId', 'analysisScanId']) {
    if (s[k] != null) return s[k];
    if (e[k] != null) return e[k];
  }
  for (const [k, v] of Object.entries({ ...s, ...e })) if (/scanid$/i.test(k) && v != null) return v;
  return null;
}

const done = [];
async function run(name, args, note) {
  const t0 = Date.now();
  try {
    const r = await api('POST', '/api/tool', { name, args: args || {} });
    const ms = Date.now() - t0;
    if (r.status !== 200 || !r.json?.pageId) {
      const msg = r.json?.error?.message || r.raw || `HTTP ${r.status}`;
      console.log(`❌ ${name.padEnd(24)} ${String(msg).slice(0, 70)}`);
      done.push({ name, ok: false, error: msg });
      return null;
    }
    const pid = r.json.pageId;
    const url = `${BASE}/view/${pid}?token=${info.token}`;
    openUrl(url);
    console.log(`✅ ${name.padEnd(24)} ${(ms / 1000).toFixed(1)}s  /view/${pid}${note ? '  [' + note + ']' : ''}`);
    done.push({ name, ok: true, pageId: pid, url, ms });
    await new Promise((r) => setTimeout(r, 350));
    return { pid };
  } catch (e) {
    console.log(`❌ ${name.padEnd(24)} ${e.message}`);
    done.push({ name, ok: false, error: e.message });
    return null;
  }
}

(async () => {
  console.log(`常驻服务 ${BASE}\n`);

  // 阶段 1：无参工具
  for (const t of ['volumes_list', 'volumes_system', 'cleanup_scan', 'explorer_scan', 'leftovers_scan',
    'duplicates_scan', 'maintenance_scan', 'maintenance_status', 'settings_scan', 'startup_scan',
    'apps_scan', 'large_files_scan', 'conformance_run', 'history_list', 'session_status', 'page_list',
    'privacy_scan', 'apps_uninstall_scan']) {
    await run(t, {});
  }

  const getPid = (n) => done.find((d) => d.name === n)?.pageId;

  // apps_inspect
  if (getPid('apps_scan')) {
    const pg = await getPage(getPid('apps_scan'));
    const id = (pg?.sections || []).flatMap((s) => s.items || []).map((i) => i.meta?.applicationId).find(Boolean);
    if (id) await run('apps_inspect', { applicationId: id }, 'appId');
  }

  // analysis 链
  const an = await run('analysis_scan', { path: 'C:\\Windows' });
  if (an?.pid) {
    const pg = await getPage(an.pid);
    const dir = (pg?.sections || []).flatMap((s) => s.items || []).find((i) => i.path);
    const sid = scanIdOf(pg);
    if (dir?.path) await run('analysis_children', { path: dir.path }, 'path');
    if (sid) await run('analysis_remainder', { scanId: sid, parentPath: dir?.path || 'C:\\Windows' }, 'scanId');
  }

  // privacy 链
  if (getPid('privacy_scan')) {
    const pg = await getPage(getPid('privacy_scan'));
    const sid = scanIdOf(pg);
    const tok = (pg?.sections || []).flatMap((s) => s.items || []).find((i) => i.meta?.token)?.meta?.token;
    const toks = (pg?.sections || []).flatMap((s) => s.items || []).map((i) => i.meta?.token).filter(Boolean).slice(0, 3);
    if (sid && tok) await run('privacy_details', { scanId: sid, token: tok, limit: 3 }, 'token');
    if (sid && toks.length) await run('privacy_plan', { scanId: sid, tokens: toks }, 'tokens');
  }

  // apps 卸载计划
  if (getPid('apps_uninstall_scan')) {
    const pg = await getPage(getPid('apps_uninstall_scan'));
    const ids = (pg?.sections || []).flatMap((s) => s.items || []).map((i) => i.meta?.applicationId).filter(Boolean).slice(0, 2);
    if (ids.length) await run('apps_uninstall_plan', { applicationIds: ids }, 'apps=' + ids.length);
  }

  // duplicates / large_files
  for (const [src, tgt, extra] of [['duplicates_scan', 'duplicates_page', {}], ['large_files_scan', 'large_files_filter', { minimumBytes: 104857600 }]]) {
    if (!getPid(src)) continue;
    const pg = await getPage(getPid(src));
    const sid = scanIdOf(pg);
    if (sid) await run(tgt, { scanId: sid, ...extra }, 'scanId');
  }

  // settings / startup
  for (const [src, tgt, key] of [['settings_scan', 'settings_plan', 'settingIds'], ['startup_scan', 'startup_plan', 'itemIds']]) {
    if (!getPid(src)) continue;
    const pg = await getPage(getPid(src));
    const ids = (pg?.sections || []).flatMap((s) => s.items || [])
      .map((i) => (src === 'startup_scan' ? i.meta?.itemId : i.id)).filter(Boolean).slice(0, 3);
    const sid = scanIdOf(pg);
    if (ids.length) {
      const ex = tgt === 'startup_plan' ? { desiredState: 'disabled' } : {};
      await run(tgt, { scanId: sid, [key]: ids, ...ex }, 'ids=' + ids.length);
    }
  }

  // export / page_get / page_close（page_close 放最后，会关闭页面）
  const any = done.find((d) => d.pageId)?.pageId;
  if (any) {
    await run('export_plan', { pageId: any, format: 'csv' }, 'pageId');
    await run('page_get', { pageId: any }, 'pageId');
    await run('page_close', { pageId: any }, 'pageId');
  }

  const ok = done.filter((d) => d.ok).length;
  console.log(`\n=== ${ok}/${done.length} 通过 ===`);
  console.log(`页面全部建在常驻服务里，标签可长期审批：${BASE}`);
  fs.writeFileSync('wsys-open-result.json', JSON.stringify(done, null, 2));
  process.exit(ok === done.length ? 0 : 1);
})().catch((e) => { console.log('❌ 中断:', e.message); process.exit(1); });
