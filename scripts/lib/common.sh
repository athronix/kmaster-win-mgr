#!/usr/bin/env bash
# [TEMPLATE] 本文件是部署套件脚本模板，蓝本经 wecom-bot 项目 8 组合×8 动作全矩阵实战验证。
# [TEMPLATE] 公共库（日志/env_get含trim/健康等待/端口反查/进程工具）。
# [TEMPLATE] 定制点（wsys 项目）：健康路径 /api/health；版本从 Cargo.toml 读取；
# [TEMPLATE] Windows taskkill 双斜杠、rm_dir_retry 保留（跨项目通用坑）。
# 公共函数库：日志、校验、.env 读取。供 scripts/ 下所有 bash 脚本 source。
# 用法：source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib/common.sh"

set -euo pipefail

# ---------- 颜色（非 TTY 自动关闭） ----------
if [[ -t 1 ]]; then
  C_RED=$'\033[31m'; C_GRN=$'\033[32m'; C_YEL=$'\033[33m'; C_BLU=$'\033[34m'; C_RST=$'\033[0m'
else
  C_RED=""; C_GRN=""; C_YEL=""; C_BLU=""; C_RST=""
fi

log_info()  { printf '%s[INFO]%s  %s\n'  "$C_BLU" "$C_RST" "$*" >&2; }
log_ok()    { printf '%s[OK]%s    %s\n'   "$C_GRN" "$C_RST" "$*" >&2; }
log_warn()  { printf '%s[WARN]%s  %s\n'  "$C_YEL" "$C_RST" "$*" >&2; }
log_err()   { printf '%s[ERROR]%s %s\n'  "$C_RED" "$C_RST" "$*" >&2; }
die()       { log_err "$*"; exit 1; }

# ---------- 依赖检查 ----------
require_cmd() {
  local c
  for c in "$@"; do
    command -v "$c" >/dev/null 2>&1 || die "缺少依赖命令: $c"
  done
}

# 命令存在则返回 0
has_cmd() { command -v "$1" >/dev/null 2>&1; }

# ---------- 路径规范化与临时目录（跨平台）----------
# 历史坑：Git Bash 下 `mktemp -d` 可能返回混合路径 `C:\...\Temp/tmp.XXXX`，
# 而 tar 会把形如 `C:...` 的参数当成 rsh 远程主机（"Cannot connect to C: resolve failed"），
# 解压静默失败后脚本继续往下跑，最终报一个完全不相关的错（找不到 requirements.txt）。
to_posix_path() {
  local p="$1"
  if has_cmd cygpath; then p="$(cygpath -u "$p" 2>/dev/null || printf '%s' "$p")"; fi
  printf '%s' "$p"
}

make_tmpdir() {
  local d
  d="$(mktemp -d 2>/dev/null || true)"
  [[ -n "$d" ]] || d="${TMPDIR:-/tmp}/wecom-bot.$$"
  d="$(to_posix_path "$d")"
  mkdir -p "$d" || die "无法创建临时目录: $d"
  printf '%s' "$d"
}

# ---------- 安全加载 .env ----------
# 历史坑（Windows/Linux 同害）：
#   1) 直接 `source .env` 会把 .env 中的键覆盖脚本内部同名变量。
#      例如 .env 里 LOG_FILE=（空）会把脚本的 LOG_FILE 冲成空串，
#      导致 nohup 重定向目标为空 → 服务根本没起来却报"启动成功"。
#   2) source 会执行文件内容：LLM_SYSTEM_PROMPT 等含反引号/$() 的值会被当成命令执行。
# 因此改为：用 python 解析出 export 语句再 eval，并给脚本内部变量统一 WB_ 前缀。
# 用法：eval "$(env_export_statements "$DIR/.env" "$(pick_python "$DIR")")"
env_export_statements() {
  local f="${1:-.env}" py="${2:-python3}"
  [[ -f "$f" ]] || return 0
  "$py" - "$f" <<'PY'
import shlex, sys
out = []
with open(sys.argv[1], encoding="utf-8", errors="replace") as fh:
    for raw in fh:
        s = raw.strip()
        if not s or s.startswith("#") or "=" not in s:
            continue
        k, v = s.split("=", 1)
        k = k.strip()
        if not k.replace("_", "").isalnum():
            continue          # 非法的环境变量名，跳过
        v = v.strip()
        if len(v) >= 2 and v[0] == v[-1] and v[0] in "\"'":
            v = v[1:-1]
        out.append("export %s=%s" % (k, shlex.quote(v)))
print("\n".join(out))
PY
}

# ---------- 虚拟环境解释器路径（跨平台）----------
# POSIX 布局: .venv/bin/python ；Windows 布局: .venv/Scripts/python.exe
# 历史坑：脚本里硬编码 .venv/bin/python 会导致 Windows(Git Bash/WSL 挂载) 下
# 每次都判定"venv 不存在"→ 反复重建 venv → 随后 VENV_PY 路径不存在直接失败。
venv_python() {
  local d="${1:-$PWD}"
  if [[ -x "$d/.venv/bin/python" ]]; then         printf '%s' "$d/.venv/bin/python";         return 0; fi
  if [[ -x "$d/.venv/Scripts/python.exe" ]]; then printf '%s' "$d/.venv/Scripts/python.exe"; return 0; fi
  return 1
}

# 虚拟环境是否已就绪
venv_ready() { venv_python "${1:-$PWD}" >/dev/null 2>&1; }

# ---------- 选择 Python 解释器 ----------
# 优先项目虚拟环境（依赖装在这里，系统 python 往往缺少 build/pytest），
# 再退回 python3 / python。Windows 虚拟环境为 .venv/Scripts/python.exe。
pick_python() {
  local d="${1:-$PWD}" p
  if p="$(venv_python "$d")"; then printf '%s' "$p"; return 0; fi
  if has_cmd python3; then         printf '%s' "$(command -v python3)"; return 0; fi
  if has_cmd python; then          printf '%s' "$(command -v python)"; return 0; fi
  die "未找到 python，请先安装 Python 3.10+"
}

# ---------- 版本读取 ----------
# 从 Cargo.toml 读取 [workspace.package].version
read_version() {
  local cargo_toml="${1:-Cargo.toml}"
  [[ -f "$cargo_toml" ]] || die "未找到 $cargo_toml"
  local v
  v="$(sed -n 's/^[[:space:]]*version[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$cargo_toml" | head -n1)"
  [[ -n "$v" ]] || die "无法从 $cargo_toml 解析 version"
  printf '%s' "$v"
}

# ---------- 端口校验（与 config.py 约束一致：1-65535）----------
validate_port() {
  local p="$1"
  [[ "$p" =~ ^[0-9]+$ ]] || die "WSYS_PORT 必须是数字，当前: $p"
  (( p >= 1 && p <= 65535 )) || die "WSYS_PORT 必须在 1-65535 之间，当前: $p"
}

# 校验 nginx 反代路径前缀 NGINX_ROOT_PATH：
#   留空合法（不经反代）；非空必须以 / 开头、分段仅 [A-Za-z0-9_-]、段间单 /、
#   无末尾 /、无 //、总长 <= 100。示例合法: /wecom-bot/api ; 非法: /api/ //a /a b
validate_nginx_root_path() {
  local v="$1"
  [[ -z "$v" ]] && return 0
  [[ "$v" == /* ]]                 || die "NGINX_ROOT_PATH 必须以 / 开头，当前: $v"
  [[ "$v" != */ ]]                 || die "NGINX_ROOT_PATH 不得以 / 结尾（nginx 拼接易错），当前: $v"
  [[ "$v" != *//* ]]               || die "NGINX_ROOT_PATH 不得含连续 //，当前: $v"
  [[ ${#v} -le 100 ]]              || die "NGINX_ROOT_PATH 过长（>100），当前: $v"
  [[ "$v" =~ ^/[A-Za-z0-9_-]+(/[A-Za-z0-9_-]+)*$ ]] \
    || die "NGINX_ROOT_PATH 分段只允许字母/数字/_/-（如 /wecom-bot/api），当前: $v"
}

# ---------- .env 读取 ----------
# 优先级：.env > 环境变量 > 默认值
# 安全读取单个键，不 echo 密钥内容到日志的调用方需自行处理
env_get() {
  local file="$1" key="$2" default="${3:-}"
  # 1. 先查 .env
  if [[ -f "$file" ]]; then
    local line
    line="$(grep -E "^[[:space:]]*${key}[[:space:]]*=" "$file" | tail -n1 || true)"
    if [[ -n "$line" ]]; then
      local val="${line#*=}"
      val="${val%$'\r'}"
      val="${val#"${val%%[![:space:]]*}"}"
      val="${val%"${val##*[![:space:]]}"}"
      val="${val#\"}"; val="${val%\"}"
      val="${val#\'}"; val="${val%\'}"
      if [[ -n "${val// /}" ]]; then printf '%s' "$val"; return 0; fi
    fi
  fi
  # 2. 再查环境变量
  local envval="${!key:-}"
  if [[ -n "${envval// /}" ]]; then printf '%s' "$envval"; return 0; fi
  # 3. 都没有，用默认值
  printf '%s' "$default"
}

# ---------- 健康探测 ----------
# 任意完整 URL 的等待探测（用于 --via 反代端到端验证）
wait_health_url() {
  local url="$1" max="${2:-30}" i body
  for ((i=0; i<max; i++)); do
    # 域名走本机代理(如 TUN/系统代理)可能被劫持失败；直连探测一律 noproxy
    body="$(curl -fsS --noproxy '*' --max-time 5 "$url" 2>/dev/null || true)"
    if [[ -n "$body" ]] && grep -q '"ok"[[:space:]]*:[[:space:]]*true' <<<"$body"; then
      printf '%s' "$body"
      return 0
    fi
    sleep 1
  done
  return 1
}

# $1=端口  $2=最大等待秒数(默认30)  $3=路径(默认/api/health)
wait_health() {
  local port="$1" max="${2:-30}" path="${3:-/api/health}"
  local i body
  for ((i=0; i<max; i++)); do
    body="$(curl -fsS --noproxy '*' --max-time 2 "http://127.0.0.1:${port}${path}" 2>/dev/null || true)"
    if [[ -n "$body" ]] && grep -q '"ok"[[:space:]]*:[[:space:]]*true' <<<"$body"; then
      printf '%s' "$body"
      return 0
    fi
    sleep 1
  done
  return 1
}

# ---------- 进程存活探测 ----------
# 历史坑：Git Bash 下 `nohup ... &` 的 $! 记录的是 bash 模拟 PID，
# 与真实 Windows 进程 PID 往往不一致，导致仅凭 PID 文件判断会误报 "inactive"，
# start 时还会重复拉起第二个实例 → 企微长连接被争抢互踢。
# 因此以「端口上 /api/health 正常响应」为服务存活的权威判据，PID 文件只作辅助。
probe_alive() {   # $1=端口；0 = 服务在跑
  curl -fsS --noproxy '*' --max-time 2 "http://127.0.0.1:${1}/api/health" >/dev/null 2>&1
}

# 通过监听端口反查进程 PID。
# 三套工具列格式各不相同，不能用固定列号：
#   ss -ltnp      → ... users:(("python",pid=1234,fd=3))
#   lsof -ti      → 直接给 PID
#   netstat -ano  → Windows: Proto Local Foreign LISTENING PID ；Linux: ... PID/Program
port_pid() {
  local p="$1" pid=""
  if has_cmd ss; then
    pid="$(ss -ltnp 2>/dev/null | grep -E "[:.]${p}[[:space:]]" | grep -oE 'pid=[0-9]+' | head -1 | cut -d= -f2)"
  fi
  if [[ -z "$pid" ]] && has_cmd lsof; then
    pid="$(lsof -ti tcp:"${p}" -sTCP:LISTEN 2>/dev/null | head -1)"
  fi
  if [[ -z "$pid" ]] && has_cmd netstat; then
    pid="$(netstat -ano 2>/dev/null | grep -E "[:.]${p}[[:space:]]" | grep -i listen | awk '{print $NF}' | grep -oE '[0-9]+' | head -1)"
  fi
  [[ -n "$pid" ]] && { printf '%s' "$pid"; return 0; }
  return 1
}

# ---------- 跨平台终止进程 ----------
# Git Bash 的 kill(TERM) 对 Windows 原生进程（python.exe）常常无效 ——
# 表现：kill 返回 0，进程却依然存活，stop 之后 status 仍报 active。
# 因此 Windows 下优先用 taskkill /F，失败再回退 kill -9。
is_windows() { [[ "$(uname -s 2>/dev/null)" =~ (MINGW|MSYS|CYGWIN|Windows_NT) ]]; }

kill_pid() {          # $1=pid  $2=1 表示强杀
  local pid="$1" force="${2:-0}"
  [[ -n "$pid" ]] || return 1
  if is_windows && has_cmd taskkill; then
    taskkill //PID "$pid" //F >/dev/null 2>&1 && return 0
  fi
  if (( force )); then kill -9 "$pid" 2>/dev/null && return 0; else kill "$pid" 2>/dev/null && return 0; fi
  return 1
}

# Windows 下 Cygwin 的 kill -0 看不见部分原生进程（实测 python.exe 会报
# "No such process"），因此补一层 tasklist 兜底，否则会误判"进程已死"而跳过终止。
pid_alive() {
  local pid="${1:-}"
  [[ -n "$pid" ]] || return 1
  kill -0 "$pid" 2>/dev/null && return 0
  if is_windows && has_cmd tasklist; then
    tasklist //FI "PID eq ${pid}" 2>/dev/null | grep -q "${pid}" && return 0
  fi
  return 1
}

# ---------- 确认提示 ----------
confirm() {
  local msg="$1" ans
  read -r -p "${C_YEL}${msg}${C_RST} [y/N] " ans
  [[ "$ans" == "y" || "$ans" == "Y" ]]
}

# ---------- 时间戳 ----------
now() { date '+%Y-%m-%d %H:%M:%S'; }

# ---------- Git 代理自适应 ----------
# git 全局常配 NekoBox 之类本地代理（如 127.0.0.1:2080）。
# 该代理未运行时 git push 会长时间卡住并最终失败。
# 本函数检测代理端口可达性：可达则沿用配置，不可达则本次绕过（直连/走环境变量）。
# 结果写入全局数组 GIT_PROXY_ARGS，调用方用 git "${GIT_PROXY_ARGS[@]}" push ...
GIT_PROXY_ARGS=()
git_proxy_args() {
  GIT_PROXY_ARGS=()
  local proxy
  proxy="$(git config --get http.proxy 2>/dev/null || true)"
  [[ -n "$proxy" ]] || return 0   # 未配代理 → 跟随环境变量

  local hostport="${proxy#*://}"; hostport="${hostport%/}"
  local host="${hostport%%:*}" port="${hostport##*:}"
  [[ -n "$port" && "$port" != "$hostport" ]] || return 0

  if (exec 3<>"/dev/tcp/${host}/${port}") 2>/dev/null; then
    return 0                       # 代理可达，沿用配置
  fi
  log_warn "git 代理 ${proxy} 不可达（NekoBox/代理未运行？），本次改为直连推送"
  GIT_PROXY_ARGS=(-c http.proxy= -c https.proxy=)
}

# ---------- SSH 传输（调用方需先设置 HOST / SSH_USER / SSH_PORT / SSH_KEY）----------
# 历史坑：deploy-remote.sh 与 deploy-docker.sh 都用到，抽到公共库避免两处定义漂移。
# BatchMode=yes 确保无密钥/无终端时立即失败（不卡口令）；StrictHostKeyChecking=accept-new
# 首次连接自动信任指纹（避免交互），但后续若指纹变更仍会报错。
ssh_exec() {
  local key_args=()
  [[ -n "${SSH_KEY:-}" ]] && key_args=(-i "$SSH_KEY")
  ssh -o BatchMode=yes -o StrictHostKeyChecking=accept-new \
      -o ConnectTimeout=10 -p "${SSH_PORT:-22}" "${key_args[@]}" \
      -o ServerAliveInterval=20 -o ServerAliveCountMax=30 \
      "${SSH_USER}@${HOST}" "$@"
}

scp_to() {
  local key_args=()
  [[ -n "${SSH_KEY:-}" ]] && key_args=(-i "$SSH_KEY")
  scp -o BatchMode=yes -o StrictHostKeyChecking=accept-new \
      -o ConnectTimeout=10 -P "${SSH_PORT:-22}" "${key_args[@]}" \
      "$1" "${SSH_USER}@${HOST}:$2"
}

