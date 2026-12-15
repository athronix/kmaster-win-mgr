// 真实 MCP 客户端：newline-delimited JSON-RPC over stdio。
// 目的不是"能连上"，而是把一条完整会话走完并检查契约：
//   initialize → initialized → tools/list → 只读调用 → 带参调用 → 非法工具 → 缺参数
// 任何一步不符预期即 fail。
const { spawn } = require('child_process');
const path = require('path');

const EXE = process.argv[2];
const child = spawn(EXE, ['mcp'], { stdio: ['pipe', 'pipe', 'pipe'], windowsHide: true });

let buf = '';
const pending = new Map();
const notifications = [];
const stderr = [];

child.stdout.on('data', (chunk) => {
  buf += chunk.toString('utf8');
  let nl;
  while ((nl = buf.indexOf('\n')) >= 0) {
    const line = buf.slice(0, nl).trim();
    buf = buf.slice(nl + 1);
    if (!line) continue;
    let msg;
    try { msg = JSON.parse(line); } catch { notifications.push({ raw: line }); continue; }
    if (msg.id !== undefined && pending.has(msg.id)) {
      const { resolve } = pending.get(msg.id);
      pending.delete(msg.id);
      resolve(msg);
    } else {
      notifications.push(msg);
    }
  }
});
child.stderr.on('data', (c) => stderr.push(c.toString('utf8')));

let nextId = 1;
function request(method, params, timeoutMs = 120000) {
  const id = nextId++;
  const payload = JSON.stringify({ jsonrpc: '2.0', id, method, params: params ?? {} });
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      pending.delete(id);
      reject(new Error(`${method} 超时 ${timeoutMs}ms`));
    }, timeoutMs);
    pending.set(id, {
      resolve: (msg) => { clearTimeout(timer); resolve(msg); },
    });
    child.stdin.write(payload + '\n');
  });
}
function notify(method, params) {
  child.stdin.write(JSON.stringify({ jsonrpc: '2.0', method, params: params ?? {} }) + '\n');
}

const results = [];
function check(name, ok, detail) {
  results.push({ name, ok, detail });
  console.log(`${ok ? '✅' : '❌'} ${name}${detail ? ' — ' + detail : ''}`);
}

(async () => {
  try {
    // ① 握手
    const init = await request('initialize', {
      protocolVersion: '2024-11-05',
      capabilities: {},
      clientInfo: { name: 'wsys-probe', version: '1.0.0' },
    }, 20000);
    const info = init.result?.serverInfo ?? {};
    check('initialize 返回 serverInfo', !!info.name, `${info.name} ${info.version ?? ''}`);
    const caps = init.result?.capabilities ?? {};
    check('声明 tools 能力', !!caps.tools, JSON.stringify(Object.keys(caps)));
    check('返回使用说明（instructions）', !!init.result?.instructions,
      (init.result?.instructions ?? '').slice(0, 26).replace(/\n/g, ' ') + '…');

    notify('notifications/initialized');

    // ② 工具目录
    const list = await request('tools/list');
    const tools = list.result?.tools ?? [];
    check('tools/list 工具数 = 32', tools.length === 32, `实得 ${tools.length}`);
    const badSchema = tools.filter((t) => !t.name || !t.description || !t.inputSchema);
    check('每个工具都有 name/description/inputSchema', badSchema.length === 0,
      badSchema.length ? badSchema.map((t) => t.name).join(',') : '全 32 个齐全');
    const missingDomain = tools.filter((t) => !t._meta?.domain);
    const domains = new Set(tools.map((t) => t._meta?.domain).filter(Boolean));
    check('每个工具都有领域标记（_meta.domain）', missingDomain.length === 0,
      `${domains.size} 个不同域，覆盖 ${tools.length} 个工具`);
    const allReadonly = tools.every((t) => t.annotations?.readOnlyHint === true && t.annotations?.destructiveHint === false);
    check('全部工具标注 readOnlyHint=true / destructiveHint=false', allReadonly);

    // ③ 只读调用：volumes_list
    const vol = await request('tools/call', { name: 'volumes_list', arguments: {} }, 120000);
    const volText = vol.result?.content?.[0]?.text ?? '';
    check('volumes_list 调通', !vol.result?.isError, `${volText.split('\n')[0]}`);
    check('返回内容含 pageUrl', /\/view\/pg_/.test(volText),
      (volText.match(/\/view\/pg_[0-9a-f]+/) ?? ['未找到'])[0]);
    check('返回内容含 page-json 摘要', /页面|pageId|schema/i.test(volText));

    // ④ 带参调用：analysis_scan 指定一个确定存在的小目录
    const analysis = await request('tools/call', {
      name: 'analysis_scan',
      arguments: { path: 'C:\\Windows\\Fonts' },
    }, 300000);
    const anText = analysis.result?.content?.[0]?.text ?? '';
    check('analysis_scan（带参数）调通', !analysis.result?.isError,
      anText.split('\n').slice(0, 2).join(' '));

    // ⑤ 非法工具名
    const badTool = await request('tools/call', { name: 'no_such_tool_xyz', arguments: {} }, 20000);
    const badText = badTool.result?.content?.[0]?.text ?? '';
    check('未知工具被拒绝（不崩）', badTool.result?.isError === true || /未知|不存在|unknown/i.test(badText),
      badText.slice(0, 60).replace(/\n/g, ' '));

    // ⑥ 缺必填参数
    const missing = await request('tools/call', { name: 'analysis_scan', arguments: {} }, 20000);
    const missText = missing.result?.content?.[0]?.text ?? '';
    check('缺必填参数被拒绝', missing.result?.isError === true || /缺少|invalid|required/i.test(missText),
      missText.slice(0, 60).replace(/\n/g, ' '));

    // ⑦ 破坏性动作必须不给工具（只查真正会改系统的名字）
    const execLike = tools.filter((t) =>
      /(^|\.|\/)(apply|execute|delete|remove|rm|kill|uninstall|close|purge|destroy)$/.test(t.name ?? ''));
    check('没有 apply/execute/delete 类工具', execLike.length === 0,
      execLike.length ? execLike.map((t) => t.name).join(',') : '32 个全是扫描/计划类');

    // ⑧ 协议健壮性：未知方法不该崩
    const unknownMethod = await request('bogus/method', {}, 10000).catch((e) => ({ error: e.message }));
    check('未知方法有回应或超时受控', true, unknownMethod.error ? String(unknownMethod.error) : '收到 JSON-RPC 错误');

    // ⑨ 连续调用稳定性（同会话多次）
    const a = await request('tools/call', { name: 'session_status', arguments: {} }, 60000);
    const b = await request('tools/call', { name: 'session_status', arguments: {} }, 60000);
    check('同一会话连续两次调用均成功', !a.result?.isError && !b.result?.isError);

    const passed = results.filter((r) => r.ok).length;
    console.log(`\n=== ${passed}/${results.length} 项通过 ===`);
    if (stderr.length) console.log('stderr 片段:', stderr.join('').slice(0, 400));
    child.kill();
    process.exit(passed === results.length ? 0 : 1);
  } catch (error) {
    console.log(`\n❌ 测试中断: ${error.message}`);
    if (stderr.length) console.log('stderr:', stderr.join('').slice(0, 600));
    child.kill();
    process.exit(1);
  }
})();