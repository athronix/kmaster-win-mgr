#!/usr/bin/env bash
# [TEMPLATE] 本文件是部署套件脚本模板，蓝本经 wecom-bot 项目 8 组合×8 动作全矩阵实战验证。
# [TEMPLATE] 服务管理三实现（systemd|nohup|compose）一接口。
# [TEMPLATE] 定制点（wsys）：SERVICE_NAME 缺省 wsys；启动命令行 wsys serve；
# [TEMPLATE] nohup 判活的端口反查保持『端口健康为权威』原则不动。
# 使用：复制去 .tpl 后缀 → 逐定制点替换 → bash -n → 按 references/dev-and-test-flow.md 走验证。
# 统一服务管理：start | stop | restart | status | logs | enable
# 支持三种服务管理方式（SERVICE_MANAGER）：
#   systemd  - 生成 unit 并用 systemctl 管理（生产推荐；无 root 时退回 user 级）
#   nohup    - 后台进程 + PID 文件（容器/无 systemd 环境）
#   compose  - docker compose（需 Docker daemon）
#
# 用法:
#   scripts/ops/service.sh start   --dir /opt/wecom-bot --service-manager systemd
#   scripts/ops/service.sh status  --dir /opt/wecom-bot
#   scripts/ops/service.sh logs    --dir /opt/wecom-bot --follow
#
# 环境变量（也可从 <dir>/.env 读取）:
#   SERVICE_MANAGER   默认 systemd
#   WSYS_PORT         默认 8080
#   SERVICE_NAME      默认 wecom-bot
#
# 注意：脚本内部变量统一加 WB_ 前缀，避免与 .env 中的同名键（如 LOG_FILE）互相覆盖。
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
# shellcheck source=../lib/common.sh
source "$PROJECT_ROOT/scripts/lib/common.sh"

ACTION="${1:-}"
[[ -n "$ACTION" ]] || { sed -n '2,24p' "$0"; exit 1; }
shift

DIR="$PROJECT_ROOT"
SERVICE_MANAGER="${SERVICE_MANAGER:-systemd}"
SERVICE_NAME="${SERVICE_NAME:-wsys}"
FOLLOW=0

while [[ $# -gt 0 ]]; do
  case "$1" in
    --dir)              DIR="${2:?--dir 需要路径}"; shift 2 ;;
    --service-manager)  SERVICE_MANAGER="${2:?需要值}"; shift 2 ;;
    --service-name)     SERVICE_NAME="${2:?需要名称}"; shift 2 ;;
    --follow|-f)        FOLLOW=1; shift ;;
    -h|--help)          sed -n '2,24p' "$0"; exit 0 ;;
    *)                  die "未知参数: $1" ;;
  esac
done

[[ -d "$DIR" ]] || die "部署目录不存在: $DIR"
cd "$DIR"

# wsys 二进制路径（优先部署目录下的 wsys.exe，其次 PATH 中的 wsys）
WB_BIN="$(env_get "$DIR/.env" WSYS_BIN "$DIR/wsys.exe")"
[[ -f "$WB_BIN" ]] || WB_BIN="$(command -v wsys.exe 2>/dev/null || command -v wsys 2>/dev/null || true)"
[[ -n "$WB_BIN" ]] || die "未找到 wsys 二进制。请确认产物包含 wsys.exe 或已加入 PATH"

# 读取 .env 中的端口（存在则用之）
WB_PORT="$(env_get "$DIR/.env" WSYS_PORT "7711")"
validate_port "$WB_PORT"

WB_RUN_DIR="$DIR/.run"
WB_PID_FILE="$WB_RUN_DIR/${SERVICE_NAME}.pid"
WB_LOG_FILE="$WB_RUN_DIR/${SERVICE_NAME}.log"
WB_UNIT_FILE="/etc/systemd/system/${SERVICE_NAME}.service"
WB_USER_UNIT_DIR="${HOME}/.config/systemd/user"
WB_USER_UNIT_FILE="${WB_USER_UNIT_DIR}/${SERVICE_NAME}.service"

# ---------- systemd ----------
systemd_is_user_scope() {
  # 非 root：能无密码 sudo 就走系统级（更贴近生产、可脱离会话存活），否则回退 user 级
  if [[ $EUID -ne 0 ]]; then
    if sudo -n true >/dev/null 2>&1; then return 1; fi
    return 0
  fi
  ! systemctl status >/dev/null 2>&1
}

systemd_unit_path() {
  if systemd_is_user_scope; then printf '%s' "$WB_USER_UNIT_FILE"; else printf '%s' "$WB_UNIT_FILE"; fi
}

systemd_ctl() {
  if systemd_is_user_scope; then
    systemctl --user "$@"
  elif [[ $EUID -ne 0 ]]; then
    sudo systemctl "$@"
  else
    systemctl "$@"
  fi
}

render_unit() {
  local target="$1"
  local unit_body
  unit_body="$(cat <<EOF
[Unit]
Description=wsys System Manager (${SERVICE_NAME})
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=${SERVICE_USER:-$(id -un)}
WorkingDirectory=${DIR}
EnvironmentFile=${DIR}/.env
ExecStart=${WB_BIN} serve
Restart=always
RestartSec=5
StandardOutput=append:${WB_LOG_FILE}
StandardError=append:${WB_LOG_FILE}

[Install]
WantedBy=multi-user.target
EOF
)"
  if systemd_is_user_scope || [[ $EUID -eq 0 ]]; then
    mkdir -p "$(dirname "$target")"
    printf '%s\n' "$unit_body" > "$target"
  else
    sudo mkdir -p "$(dirname "$target")"
    printf '%s\n' "$unit_body" | sudo tee "$target" >/dev/null
  fi
}

do_start_systemd() {
  has_cmd systemctl || die "未找到 systemctl；请改用 --service-manager nohup"
  local unit; unit="$(systemd_unit_path)"
  mkdir -p "$WB_RUN_DIR" 2>/dev/null || sudo mkdir -p "$WB_RUN_DIR"
  render_unit "$unit"
  systemd_ctl daemon-reload
  systemd_ctl enable "${SERVICE_NAME}" >/dev/null 2>&1 || true
  systemd_ctl restart "${SERVICE_NAME}"
  log_ok "已通过 systemd 启动（unit: $unit）"
}

do_stop_systemd() {
  has_cmd systemctl || return 0
  systemd_ctl stop "${SERVICE_NAME}" 2>/dev/null || true
  log_ok "已停止 systemd 服务"
}

do_status_systemd() {
  has_cmd systemctl || { log_warn "无 systemctl"; return 1; }
  systemd_ctl is-active "${SERVICE_NAME}" 2>/dev/null || true
}

do_logs_systemd() {
  if has_cmd journalctl && [[ $EUID -eq 0 ]]; then
    journalctl -u "${SERVICE_NAME}" -n 100 $( (( FOLLOW )) && echo -f )
  else
    tail $( (( FOLLOW )) && echo -f ) -n 100 "$WB_LOG_FILE" 2>/dev/null || log_warn "无日志文件"
  fi
}

# ---------- nohup ----------
do_start_nohup() {
  mkdir -p "$WB_RUN_DIR"
  if [[ -f "$WB_PID_FILE" ]] && pid_alive "$(cat "$WB_PID_FILE")"; then
    log_warn "服务已在运行 (PID $(cat "$WB_PID_FILE"))，先停止再启动"
    do_stop_nohup
  fi
  # 端口探测兜底：PID 文件可能失效（Git Bash 下 $! 与真实 PID 不一致），
  # 但端口仍在监听时必须先停，否则会拉起第二个实例争抢企微长连接。
  if probe_alive "$WB_PORT"; then
    log_warn "端口 $WB_PORT 上已有服务在响应（PID 文件未记录），先停止…"
    do_stop_nohup
    sleep 1
    probe_alive "$WB_PORT" && die "端口 $WB_PORT 仍被占用，拒绝重复启动（企微长连接单机器人仅允许一个连接）"
  fi
  # wsys serve 是单进程模式，.env 中的 WSYS_* 变量由服务自身读取
  # 不 eval source .env（避免 shell 元字符注入），直接启动
  nohup "$WB_BIN" serve >>"$WB_LOG_FILE" 2>&1 &
  echo $! > "$WB_PID_FILE"
  log_ok "已通过 nohup 启动 (PID $(cat "$WB_PID_FILE"))，日志: $WB_LOG_FILE"
}

do_stop_nohup() {
  # pid/p2/tp 必须在函数作用域声明（而非块内），否则 set -u 在端口未监听、块被跳过时
  # 会因引用未声明变量而直接中止脚本（曾在卸载 / 全新部署时触发 "p2: unbound variable"）。
  local pid="" p2="" tp=""
  [[ -f "$WB_PID_FILE" ]] && pid="$(cat "$WB_PID_FILE")"
  # PID 文件缺失/失效时，用端口反查真实监听进程
  if { [[ -z "$pid" ]] || ! pid_alive "$pid"; } && port_pid "$WB_PORT" >/dev/null; then
    pid="$(port_pid "$WB_PORT")"
    log_warn "PID 文件失效，已按端口 $WB_PORT 反查到进程 $pid"
  fi
  [[ -n "$pid" ]] && kill_pid "$pid" || true
  # 收尾判据用端口而非 PID（Windows 下 kill -0 不可靠）
  for _ in $(seq 1 10); do probe_alive "$WB_PORT" || break; sleep 1; done

  # 第一层：按端口反查 PID 强杀（PID 文件在 Git Bash 下可能与真实 PID 不一致）
  if probe_alive "$WB_PORT"; then
    p2="$(port_pid "$WB_PORT" || true)"
    [[ -n "$p2" ]] && kill_pid "$p2" 1 || true
    sleep 1
  fi
  rm -f "$WB_PID_FILE"
  # 兜底：清理同命令残留进程
  # - 类 Unix 优先 pkill；Windows/Git Bash 下 pkill 通常不存在
  has_cmd pkill && pkill -f "wsys serve" 2>/dev/null || true
  # - Windows/Git Bash：msys 的 kill 对原生 wsys.exe 往往无效，改用 taskkill 强杀
  if has_cmd taskkill; then
    # 注意 Git Bash 会把单斜杠 /F /PID 当作路径转换成 F:/ 导致 taskkill 参数失效，
    # 必须用双斜杠 //F //PID（与 common.sh 的 kill_pid 保持一致），才能真实强杀原生 python.exe。
    [[ -n "$pid" ]] && taskkill //PID "$pid" //F >/dev/null 2>&1 || true
    [[ -n "$p2" ]] && taskkill //PID "$p2" //F >/dev/null 2>&1 || true
    # 仍存活则按端口反查真实 Windows PID 强杀（netstat -ano）
    if probe_alive "$WB_PORT"; then
      tp="$(netstat -ano 2>/dev/null | grep -E "[:.]${WB_PORT} " | grep LISTEN | awk '{print $5}' | head -1)"
      [[ -n "$tp" ]] && taskkill //PID "$tp" //F >/dev/null 2>&1 || true
    fi
    # Windows 句柄释放有延迟（进程把部署目录当作 CWD 时，rm 会报 Device or resource busy），
    # 给一点缓冲，让卸载时的 rm -rf 能真正删掉目录。
    sleep 1
  fi
  if probe_alive "$WB_PORT"; then
    log_err "停止失败：端口 $WB_PORT 仍在监听（PID $(port_pid "$WB_PORT" 2>/dev/null || echo 未知)），请手动终止"
    return 1
  fi
  log_ok "已停止 nohup 进程"
}

do_status_nohup() {
  local alive=0
  if [[ -f "$WB_PID_FILE" ]] && pid_alive "$(cat "$WB_PID_FILE")"; then
    echo "active"; alive=1; return 0
  fi
  # PID 文件不可信时以端口探测为准
  if probe_alive "$WB_PORT"; then
    echo "active (PID 文件失效，以端口 $WB_PORT 探测为准)"; alive=1; return 0
  fi
  echo "inactive"; return 1
}

# 输出带 token 的访问 URL（读取 server.json 中的 token）
print_token_url() {
  local server_json="${LOCALAPPDATA:-$HOME/AppData/Roaming}/win-systemmgr-mcp/server.json"
  [[ -f "$server_json" ]] || { log_warn "未找到 server.json（$server_json），无法生成访问 URL"; return 0; }
  local port token bind scheme
  port="$(grep -oP '"port"\s*:\s*\K[0-9]+' "$server_json" | head -1)"
  token="$(grep -oP '"token"\s*:\s*"\K[^"]+' "$server_json" | head -1)"
  bind="$(grep -oP '"bindAddr"\s*:\s*"\K[^"]+' "$server_json" | head -1)"
  [[ -n "$bind" ]] || bind="127.0.0.1"
  scheme="http"
  grep -q '"https"\s*:\s*true' "$server_json" && scheme="https"
  if [[ -n "$port" && -n "$token" ]]; then
    log_ok "访问 URL: $scheme://$bind:$port/?token=$token"
  else
    log_warn "server.json 缺少 port/token，无法生成访问 URL"
  fi
}

do_logs_nohup() {
  [[ -f "$WB_LOG_FILE" ]] || { log_warn "无日志文件: $WB_LOG_FILE"; return 1; }
  tail $( (( FOLLOW )) && echo -f ) -n 100 "$WB_LOG_FILE"
}

# ---------- compose ----------
compose_cmd() {
  if docker compose version >/dev/null 2>&1; then echo "docker compose"
  elif has_cmd docker-compose; then echo "docker-compose"
  else die "未找到 docker compose"; fi
}

do_start_compose() {
  local c; c="$(compose_cmd)"
  ( cd "$DIR" && $c up -d --build )
  log_ok "已通过 docker compose 启动"
}
do_stop_compose() {
  local c; c="$(compose_cmd)"
  ( cd "$DIR" && $c down ) || true
  log_ok "已停止 compose 服务"
}
do_status_compose() {
  local c; c="$(compose_cmd)"
  ( cd "$DIR" && $c ps --format '{{.Service}} {{.Status}}' ) 2>/dev/null || echo "inactive"
}
do_logs_compose() {
  local c; c="$(compose_cmd)"
  ( cd "$DIR" && $c logs $( (( FOLLOW )) && echo -f ) --tail 100 )
}

# ---------- 分派 ----------
# 无 systemctl 时，systemd 自动降级为 nohup（与部署脚本一致）。否则在「无 systemd 的本地/
# 容器环境」里 do_stop_systemd 会因 has_cmd systemctl 不成立而直接 return 0，stop 变成 no-op，
# python 进程不会被终止、目录仍被其 CWD 占用，uninstall 的 rm 就会报 Device or resource busy。
if [[ "$SERVICE_MANAGER" == systemd ]] && ! has_cmd systemctl; then
  SERVICE_MANAGER=nohup
  log_warn "本机无 systemctl，SERVICE_MANAGER 从 systemd 自动降级为 nohup"
fi
case "$SERVICE_MANAGER" in
  systemd) START=do_start_systemd; STOP=do_stop_systemd; STATUS=do_status_systemd; LOGS=do_logs_systemd ;;
  nohup)   START=do_start_nohup;   STOP=do_stop_nohup;   STATUS=do_status_nohup;   LOGS=do_logs_nohup ;;
  compose) START=do_start_compose; STOP=do_stop_compose; STATUS=do_status_compose; LOGS=do_logs_compose ;;
  *) die "不支持的 SERVICE_MANAGER: $SERVICE_MANAGER（可选 systemd|nohup|compose）" ;;
esac

case "$ACTION" in
  start)
    # 硬约束：企微长连接单机器人只允许一个连接，启动前必须先停旧实例
    $STOP || true
    $START
    ;;
  stop)    $STOP ;;
  restart) $STOP || true; $START ;;
  status)
    log_info "服务: $SERVICE_NAME | 管理方式: $SERVICE_MANAGER | 端口: $WB_PORT"
    st="$($STATUS || true)"
    echo "状态: ${st:-unknown}"
    # 注意：不能用 *active* 子串匹配 —— "inactive" 也含 active，会误判成在运行
    if [[ "$st" == active* || "$st" == *"Up"* ]]; then
      body="$(curl -fsS --noproxy '*' --max-time 3 "http://127.0.0.1:${WB_PORT}/api/health" 2>/dev/null || true)"
      [[ -n "$body" ]] && echo "健康检查: $body" || log_warn "服务在运行但 /api/health 无响应"
      # 输出带 token 的访问 URL
      print_token_url
    fi
    ;;
  logs)    $LOGS ;;
  enable)
    case "$SERVICE_MANAGER" in
      systemd) systemd_ctl enable "${SERVICE_NAME}" ;;
      *)       log_warn "$SERVICE_MANAGER 无需 enable（compose 用 restart: unless-stopped；nohup 需自配看门狗）" ;;
    esac
    ;;
  *) die "未知动作: $ACTION（可选 start|stop|restart|status|logs|enable）" ;;
esac

