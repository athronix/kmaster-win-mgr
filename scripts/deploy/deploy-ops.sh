#!/usr/bin/env bash
# [TEMPLATE] 本文件是部署套件脚本模板，蓝本经 wecom-bot 项目 8 组合×8 动作全矩阵实战验证。
# [TEMPLATE] 运维 6 动作四象限分派。
# [TEMPLATE] 定制点：health 端点 /api/health 与成功判定文本；service.sh 路径；logs tail 行数；compose 命令探测。
# 统一运维入口：start | stop | restart | status | logs | health
# 与 deploy.sh 共用同一组维度与默认值（.env 的 DEPLOY_MODE / DEPLOY_HOST / DEPLOY_DIR /
# SERVICE_MODE / DEPLOY_FROM，命令行 --deploy-* 可覆盖），跨四个象限分派：
#
#   host   × localhost：调用安装目录内 scripts/ops/service.sh（systemd/nohup/compose，
#          无 systemctl 自动降级 nohup 由 service.sh 处理）
#   host   × 远程：     ssh 在目标机调用同样的 service.sh
#   docker × localhost：本机 docker compose <up -d|stop|restart|ps|logs>
#   docker × 远程：     ssh 在目标机执行 compose
#
# 动作语义：
#   start   host: service.sh start        docker: compose up -d（不重新构建）
#   stop    host: service.sh stop         docker: compose stop（容器停止但不删除）
#   restart host: service.sh restart      docker: compose restart
#   status  host: service.sh status       docker: compose ps + 容器状态
#   logs    host: service.sh logs [--follow]   docker: compose logs [-f]
#   health  curl /api/health（远程在目标机本地 curl；--wait <s> 可设重试窗口）
#           .env 配了 NGINX_ROOT_PATH 时自动做两段验证：源服务 → 目标机 127.0.0.1 前缀链路
#           --via <base-url> 从控制机对反代入口端到端验证（跨机反代场景）
#
# 前置：目标机已完成部署（host: $DIR/scripts/ops/service.sh 存在；docker: compose 目录存在）。
# 用法（推荐经统一入口调用）:
#   scripts/deploy/deploy.sh start
#   scripts/deploy/deploy.sh logs --deploy-host ubuntu@ibot.sanway.tech:22 --follow
#   scripts/deploy/deploy.sh health --wait 30
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
# shellcheck source=../lib/common.sh
source "$PROJECT_ROOT/scripts/lib/common.sh"
# shellcheck source=../lib/deploy-common.sh
source "$PROJECT_ROOT/scripts/lib/deploy-common.sh"

# 从参数中摘取动作词（可出现在选项前或后），其余保留原顺序交后面解析
ACTION=""
ARGS=()
for a in "$@"; do
  if [[ -z "$ACTION" && "$a" != -* ]]; then
    case "$a" in
      start|stop|restart|status|logs|health) ACTION="$a"; continue ;;
    esac
  fi
  ARGS+=("$a")
done
[[ -n "$ACTION" ]] || die "用法: deploy-ops.sh <start|stop|restart|status|logs|health> [--deploy-mode ...] [--deploy-host ...] [--deploy-dir ...] [--service-mode ...] [--follow] [--wait <s>] [--via <反代base-url>]"
set -- ${ARGS[@]+"${ARGS[@]}"}
log_info "运维动作: $ACTION"

# ---- 默认值来自 .env ----
DEF_MODE="$(env_get "$PROJECT_ROOT/.env" DEPLOY_MODE "host")"
DEF_HOST="$(env_get "$PROJECT_ROOT/.env" DEPLOY_HOST "localhost")"
DEF_DIR="$(env_get "$PROJECT_ROOT/.env" DEPLOY_DIR "~/wecom-bot")"
DEF_SVC="$(env_get "$PROJECT_ROOT/.env" SERVICE_MODE "systemd")"
DEF_FROM="$(env_get "$PROJECT_ROOT/.env" DEPLOY_FROM "local-repo")"

MODE="$DEF_MODE"
DEPLOY_HOST="$DEF_HOST"
DIR="$DEF_DIR"
SERVICE_MANAGER="$DEF_SVC"
DEPLOY_FROM="$DEF_FROM"
HOST=""
SSH_USER=""
SSH_PORT="${SSH_PORT:-22}"
FOLLOW=0
WAIT=10
CHECK_PROXY=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --deploy-mode)     MODE="${2:?需要值}"; shift 2 ;;
    --deploy-host)     DEPLOY_HOST="${2:?需要值}"; shift 2 ;;
    --deploy-dir)      DIR="${2:?需要值}"; shift 2 ;;
    --dir)             DIR="${2:?需要值}"; shift 2 ;;
    --service-mode)    SERVICE_MANAGER="${2:?需要值}"; shift 2 ;;
    --deploy-service-manager) SERVICE_MANAGER="${2:?需要值}"; shift 2 ;;
    --deploy-from)     DEPLOY_FROM="${2:?需要值}"; shift 2 ;;
    --host)            HOST="${2:?需要值}"; shift 2 ;;
    --user)            SSH_USER="${2:?需要值}"; shift 2 ;;
    --ssh-port)        SSH_PORT="${2:?需要值}"; shift 2 ;;
    --key)             die "--key 已废除：私钥统一由 ssh-agent 或 ~/.ssh 默认密钥提供" ;;
    --follow|-f)       FOLLOW=1; shift ;;
    --wait)            WAIT="${2:?--wait 需要秒数}"; shift 2 ;;
    --via)             CHECK_PROXY="${2:?--via 需要反代 base URL，如 https://host/wecom-bot/api}"; shift 2 ;;
    *)                 die "未知参数: $1" ;;
  esac
done

case "$MODE" in host|docker) ;; *) die "DEPLOY_MODE 只能是 host|docker，当前: $MODE" ;; esac

# ---------- 目标解析 ----------
SSH_MODE=0
if [[ -n "$HOST" ]]; then
  SSH_MODE=1
elif [[ "$DEPLOY_HOST" != "localhost" && "$DEPLOY_HOST" != "127.0.0.1" ]]; then
  parse_host_spec "$DEPLOY_HOST"
  SSH_MODE=1
fi
if (( SSH_MODE == 1 )); then
  [[ -n "$SSH_USER" ]] || SSH_USER="ubuntu"
  require_cmd ssh
  log_info "运维 [$MODE/远程 $SSH_USER@$HOST:$SSH_PORT] 动作: $ACTION"
else
  log_info "运维 [$MODE/本机] 动作: $ACTION"
fi

# ---------- 来源与编排目录（docker 用）----------
SRC=""; REPO_URL=""
parse_deploy_from "$DEPLOY_FROM"

# DEPLOY_DIR 含 ~ 时展开（远程需 ssh，连通性随后由具体命令暴露）
expand_deploy_dir

# 端口读取：健康检查面向「部署实例」的配置。host 模式与远程 docker 的实例配置在 $DIR/.env；
# 本机 docker + local-repo 场景实例即工程根（COMPOSE_DIR=LOCAL_DIR），$DIR 可能不存在，回退读工程根 .env。
PORT=""
NRP=""
if (( SSH_MODE == 1 )); then
  PORT="$(ssh_exec "grep -E '^WSYS_PORT=' '$DIR/.env' 2>/dev/null | tail -1 | cut -d= -f2 | tr -d ' '" 2>/dev/null || true)"
  NRP="$(ssh_exec "grep -E '^NGINX_ROOT_PATH=' '$DIR/.env' 2>/dev/null | tail -1 | cut -d= -f2 | tr -d ' '" 2>/dev/null || true)"
else
  PORT="$(env_get "$DIR/.env" WSYS_PORT "" 2>/dev/null || true)"
  NRP="$(env_get "$DIR/.env" NGINX_ROOT_PATH "" 2>/dev/null || true)"
  if [[ -z "$PORT" && "$MODE" == "docker" && "${SRC:-}" == "local" ]]; then
    PORT="$(env_get "$LOCAL_DIR/.env" WSYS_PORT "" 2>/dev/null || true)"
    NRP="$(env_get "$LOCAL_DIR/.env" NGINX_ROOT_PATH "" 2>/dev/null || true)"
  fi
fi
# --via 探测的是现成反代 URL，不依赖部署目录 .env，故此时即便 PORT 读不到也不报错
[[ -n "$PORT" || -n "$CHECK_PROXY" || "$ACTION" != "health" ]] || die "$DIR/.env 不存在或无 WSYS_PORT，无法健康检查（请确认已部署 / --deploy-dir 正确）"
PORT="${PORT:-8080}"

# ============================================================
# --via 反代端到端探测：不依赖部署目录/compose 编排，统一先行处理
# ============================================================
if [[ "$ACTION" == "health" && -n "$CHECK_PROXY" ]]; then
  BASE="${CHECK_PROXY%/}"
  [[ "$BASE" == http* ]] || die "--via 需要含 scheme 的 base URL，如 https://host/wecom-bot/api"
  log_info "经反代探测: $BASE/api/health"
  if BODY="$(wait_health_url "$BASE/api/health" "$WAIT")"; then log_ok "反代链路健康: $BODY"
  else die "反代健康检查失败（$BASE/api/health）。排查: 1) nginx 前缀 location 是否 proxy_pass 剥离前缀（尾斜杠） 2) 后端端口/防火墙 3) 证书"; fi
  exit 0
fi

# ============================================================
# 分派
# ============================================================
if [[ "$MODE" == "host" ]]; then
  # health 不经 service.sh：它就是 curl /api/health（远程在目标机本地执行）。
  # 配了 NGINX_ROOT_PATH 时，在目标机探测「127.0.0.1:80 前缀路径」验证反代是否真的通
  # （需 nginx 与本服务同机；跨机反代用 --via <base-url> 从控制机端到端验证）。
  if [[ "$ACTION" == "health" ]]; then
    HP="/api/health"
    if (( SSH_MODE == 1 )); then
      if [[ -n "$NRP" ]]; then
        log_info "检测到 NGINX_ROOT_PATH=$NRP，将先验源服务再经本机 nginx 验证前缀链路"
        if ! BODY="$(wait_health_remote "$PORT" "$WAIT")"; then die "源服务不健康（127.0.0.1:$PORT/api/health）。排查: ssh $SSH_USER@$HOST '$DIR/scripts/ops/service.sh logs --dir $DIR'"; fi
        log_ok "源服务健康 ($HOST:$PORT): $BODY"
        # 带 Host: <部署主机名>：多站点 nginx 按 Host 分流，不带 Host 会被
        # default_server 接走导致假阴性（301/502/默认页）；-k 因本机对 127.0.0.1
        # 验证不了公网证书。仅探测，绝不改动 nginx 配置。
        if BODY2="$(ssh_exec "curl -sk --noproxy '*' --max-time 5 -H \"Host: $HOST\" https://127.0.0.1${NRP}/api/health" 2>/dev/null || true)" \
           && grep -q '"ok"[[:space:]]*:[[:space:]]*true' <<<"$BODY2"; then
          log_ok "反代链路健康 (目标机 https+Host:$HOST $NRP/api/health): $BODY2"
        else
          die "源服务健康但反代链路失败（目标机 127.0.0.1$NRP/api/health，Host: $HOST）。排查（均为只读，勿动 nginx 以外先核对）：1) 该 server 块内前缀 location 是否存在且 proxy_pass 带尾斜杠 2) nginx 模板改过须重启容器（官方镜像仅在启动时渲染 template，reload 不重渲染）3) 上游端口连通。参考: $DIR/scripts/deploy/nginx-proxy.conf"
        fi
        exit 0
      fi
      if BODY="$(wait_health_remote "$PORT" "$WAIT")"; then log_ok "远程服务健康 ($HOST:$PORT): $BODY"
      else die "远程健康检查失败（$HOST:$PORT/api/health）。排查: ssh $SSH_USER@$HOST '$DIR/scripts/ops/service.sh logs --dir $DIR'"; fi
    else
      if [[ -n "$NRP" ]]; then
        if ! BODY="$(wait_health "$PORT" "$WAIT")"; then die "源服务不健康（127.0.0.1:$PORT/api/health）。排查: bash $DIR/scripts/ops/service.sh logs --dir $DIR"; fi
        log_ok "源服务健康 ($PORT): $BODY"
        if BODY2="$(curl -fsS --noproxy '*' --max-time 5 "http://127.0.0.1${NRP}/api/health" 2>/dev/null || true)" && grep -q '"ok"[[:space:]]*:[[:space:]]*true' <<<"$BODY2"; then
          log_ok "反代链路健康 (127.0.0.1$NRP/api/health): $BODY2"
        else
          die "源服务健康但反代链路失败（127.0.0.1$NRP/api/health）。检查本机 nginx 前缀 location 配置（模板: $DIR/scripts/deploy/nginx-proxy.conf）"
        fi
        exit 0
      fi
      if BODY="$(wait_health "$PORT" "$WAIT")"; then log_ok "本机服务健康 ($PORT): $BODY"
      else die "健康检查失败（127.0.0.1:$PORT/api/health）。排查: bash $DIR/scripts/ops/service.sh logs --dir $DIR"; fi
    fi
    exit 0
  fi
  # host：本机与远程共用安装目录里的 service.sh
  SVC_SCRIPT="$DIR/scripts/ops/service.sh"
  FOLLOW_ARG=""; (( FOLLOW == 1 )) && FOLLOW_ARG="--follow"
  if (( SSH_MODE == 1 )); then
    ssh_exec "[ -f '$SVC_SCRIPT' ] || { echo '未部署：缺少 $SVC_SCRIPT'; exit 3; }; \
      bash '$SVC_SCRIPT' '$ACTION' --dir '$DIR' --service-manager '$SERVICE_MANAGER' $FOLLOW_ARG"
  else
    [[ -f "$SVC_SCRIPT" ]] || die "未部署：缺少 $SVC_SCRIPT（请先运行 deploy.sh）"
    # 本地调用统一用 bash 解释，不依赖可执行位
    bash "$SVC_SCRIPT" "$ACTION" --dir "$DIR" --service-manager "$SERVICE_MANAGER" $FOLLOW_ARG
  fi
  exit $?
fi

# ---------- docker ----------
# 编排目录判定：安装目录里有 compose 文件则用它（release/远程场景）；
# 否则本机 local-repo 场景用源码 repo 目录（LOCAL_DIR）。
if (( SSH_MODE == 1 )); then
  CMP="docker compose"
  if ! ssh_exec "test -f '$DIR/docker-compose.yml'" 2>/dev/null; then
    die "远程 docker 编排目录缺 docker-compose.yml: $DIR（请确认 --deploy-dir 指向部署目录）"
  fi
  CDP="$DIR"
else
  if [[ -f "$DIR/docker-compose.yml" ]]; then
    CDP="$DIR"
  elif [[ "$SRC" == "local" && -f "$LOCAL_DIR/docker-compose.yml" ]]; then
    CDP="$LOCAL_DIR"
  else
    die "找不到 docker-compose.yml（DIR=$DIR, local-repo=$LOCAL_DIR）。docker 运维需在部署目录执行，或用 --deploy-dir 指定"
  fi
  require_cmd docker
  if docker compose version >/dev/null 2>&1; then CMP="docker compose"
  elif has_cmd docker-compose; then CMP="docker-compose"
  else die "未找到 docker compose"; fi
fi
log_info "compose 编排目录: $CDP"

FOLLOW_FLAG=""; (( FOLLOW == 1 )) && FOLLOW_FLAG="-f"

case "$ACTION" in
  start)
    # 只启动已部署的容器，绝不做 compose up（会按默认 VERSION 重建镜像、丢镜像透传，
    # 国内机器重建要重拉依赖，可能几十分钟——重建是 deploy 的职责，不是 ops start 的）。
    # 容器已被 down 删除时需重新运行 deploy.sh。
    if (( SSH_MODE == 1 )); then
      ssh_exec "cd '$CDP' && $CMP start" 2>/dev/null \
        || die "启动失败：容器不存在或已被卸载，请重新部署：deploy.sh --deploy-mode docker --deploy-host $DEPLOY_HOST"
    else
      ( cd "$CDP" && $CMP start ) 2>/dev/null \
        || die "启动失败：容器不存在或已被卸载，请重新部署：deploy.sh --deploy-mode docker"
    fi
    ;;
  stop)
    if (( SSH_MODE == 1 )); then ssh_exec "cd '$CDP' && $CMP stop"; else ( cd "$CDP" && $CMP stop ); fi
    ;;
  restart)
    if (( SSH_MODE == 1 )); then ssh_exec "cd '$CDP' && $CMP restart"; else ( cd "$CDP" && $CMP restart ); fi
    ;;
  status)
    # -a：已停止/退出的容器也要显示——否则 stop 后 status 是空表，无法判断服务状态
    if (( SSH_MODE == 1 )); then ssh_exec "cd '$CDP' && $CMP ps -a"; else ( cd "$CDP" && $CMP ps -a ); fi
    ;;
  logs)
    if (( SSH_MODE == 1 )); then ssh_exec "cd '$CDP' && $CMP logs $FOLLOW_FLAG --tail 200"
    else ( cd "$CDP" && $CMP logs $FOLLOW_FLAG --tail 200 ); fi
    ;;
  health)
    # --via 已在统一前置处理；这里只剩"容器本地 + 可选 NRP 链路"两段
    if (( SSH_MODE == 1 )); then
      if BODY="$(wait_health_remote "$PORT" "$WAIT")"; then log_ok "远程容器健康 ($HOST:$PORT): $BODY"
      else die "远程健康检查失败（$HOST:$PORT/api/health）。排查: ssh $SSH_USER@$HOST 'cd $CDP && $CMP logs --tail 100'"; fi
      if [[ -n "$NRP" ]]; then
        if BODY2="$(ssh_exec "curl -sk --noproxy '*' --max-time 5 -H \"Host: $HOST\" https://127.0.0.1${NRP}/api/health" 2>/dev/null || true)" \
           && grep -q '"ok"[[:space:]]*:[[:space:]]*true' <<<"$BODY2"; then
          log_ok "反代链路健康 (目标机 https+Host:$HOST $NRP/api/health): $BODY2"
        else
          die "容器健康但反代链路失败（目标机 127.0.0.1$NRP/api/health，Host: $HOST）。排查：1) 该 server 内前缀 location 与 proxy_pass 尾斜杠 2) 模板改动需重启容器（官方镜像启动时才渲染 template）3) 上游连通。参考: $DIR/scripts/deploy/nginx-proxy.conf"
        fi
      fi
    else
      if BODY="$(wait_health "$PORT" "$WAIT")"; then log_ok "本机容器健康 ($PORT): $BODY"
      else die "健康检查失败（127.0.0.1:$PORT/api/health）。排查: cd $CDP && $CMP logs --tail 100"; fi
      if [[ -n "$NRP" ]]; then
        if BODY2="$(curl -fsS --noproxy '*' --max-time 5 "http://127.0.0.1${NRP}/api/health" 2>/dev/null || true)" && grep -q '"ok"[[:space:]]*:[[:space:]]*true' <<<"$BODY2"; then
          log_ok "反代链路健康 (127.0.0.1$NRP/api/health): $BODY2"
        else
          die "容器健康但反代链路失败（127.0.0.1$NRP/api/health）。检查本机 nginx 前缀配置（模板: $DIR/scripts/deploy/nginx-proxy.conf）"
        fi
      fi
    fi
    ;;
esac
log_ok "docker $ACTION 完成"

