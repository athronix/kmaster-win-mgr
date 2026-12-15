// 调一个 wsys MCP 工具，拿到结果页 URL 后主动在默认浏览器打开。
// 说明：MCP 工具本身不弹窗（设计上只返回 URL），这里由 agent 侧主动唤起浏览器。
const { spawn } = require('child_process');
const fs = require('fs');

const exe = process.argv[2];
const tool = process.argv[3];
const argsJson = process.argv[4] || '{}';
const serverJson = process.env.LOCALAPPDATA + '\\win-systemmgr-mcp\\server.json';

const c = spawn(exe, ['mcp'], { stdio: ['pipe', 'pipe', 'pipe'], windowsHide: true });
let buf = '';
const pend = new Map();
c.stdout.on('data', (d) => {
  buf += d;
  let i;
  while ((i = buf.indexOf('\n')) >= 0) {
    const l = buf.slice(0, i).trim();
    buf = buf.slice(i + 1);
    if (!l) continue;
    let m;
    try { m = JSON.parse(l); } catch { continue; }
    if (m.id != null && pend.has(m.id)) { pend.get(m.id)(m); pend.delete(m.id); }
  }
});
let nid = 1;
function req(method, params, t) {
  const id = nid++;
  return new Promise((res, rej) => {
    const to = setTimeout(() => rej(new Error('timeout')), t || 120000);
    pend.set(id, (x) => { clearTimeout(to); res(x); });
    c.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n');
  });
}
const serverInfo = () => { try { return JSON.parse(fs.readFileSync(serverJson, 'utf8')); } catch { return null; } };

(async () => {
  await req('initialize', { protocolVersion: '2024-11-05', capabilities: {}, clientInfo: { name: 'open', version: '1' } }, 15000);
  c.stdin.write(JSON.stringify({ jsonrpc: '2.0', method: 'notifications/initialized' }) + '\n');
  // 等页面服务自拉起
  for (let i = 0; i < 80; i++) { if (serverInfo()) break; await new Promise(r => setTimeout(r, 200)); }

  const r = await req('tools/call', { name: tool, arguments: JSON.parse(argsJson) }, 300000);
  const text = r.result?.content?.[0]?.text || '';
  if (r.result?.isError) { console.log('❌ 工具失败:', text.slice(0, 120)); c.kill(); process.exit(1); }
  const pid = (text.match(/\/view\/(pg_[0-9a-f]+)/) || [])[1];
  if (!pid) { console.log('❌ 返回无页面 URL'); c.kill(); process.exit(1); }

  const s = serverInfo();
  const url = `http://127.0.0.1:${s.port}/view/${pid}?token=${s.token}`;
  console.log('✅ 结果页:', url);

  // 用默认浏览器打开（cmd start，隐藏控制台）
  try {
    spawn('cmd', ['/c', 'start', '', url], { windowsHide: true, detached: true });
    console.log('🌐 已在默认浏览器打开，请查看弹出窗口');
  } catch (e) {
    console.log('⚠️ 自动打开失败，请手动复制上面的 URL：', e.message);
  }
  setTimeout(() => { c.kill(); process.exit(0); }, 3000);
})().catch((e) => { console.log('❌', e.message); c.kill(); process.exit(1); });
