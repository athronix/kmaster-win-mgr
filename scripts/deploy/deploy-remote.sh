#!/usr/bin/env bash
# [TEMPLATE] 本文件是部署套件脚本模板，蓝本经 wecom-bot 项目 8 组合×8 动作全矩阵实战验证。
# [TEMPLATE] host 象限（本机安装 + SSH 推送同一入口）。
# [TEMPLATE] 定制点：SSH_USER 缺省（现 ubuntu，按项目目标机约定改）；
# [TEMPLATE] scp 推送的文件清单（.env / common.sh 等）；健康验证段路径 /api/health；远程安装器文件名。
# 主机部署（host 模式）：在宿主机上以进程方式运行（systemd / nohup / compose）。
#
# 两个维度（与 .env 的 DEPLOY_HOST / DEPLOY_FROM 对应，命令行同名参数可覆盖）：
#   目标  --deploy-host: localhost（本机） | [user@]host[:port]（SSH 推送；用户缺省 ubuntu）
#   来源  --deploy-from: local-repo[:<path>] | github-repo:URL | github-release:URL
#   版本  --deploy-version: 仅 github-release 生效（latest | 具体 tag），默认取 .env DEPLOY_VERSION
#
# 兼容旧参数：--host/--user/--ssh-port/--version/--repo/--dir/--service-manager/--dry-run
# 已废除：--key（私钥统一由 ssh-agent 或 ~/.ssh 默认密钥提供）
#
# 前置：
#   - 来源为 github-* 时需认证：已登录的 gh（gh auth login）或环境变量 GITHUB_TOKEN
#   - SSH 推送时本机需 ssh/scp；目标机需 bash / python3(+venv) / tar
#
# 用法:
#   # 本机，用本地源码（默认）          scripts/deploy/deploy.sh
#   # SSH 推送到远程（从本机源码构建）   scripts/deploy/deploy.sh --deploy-host ubuntu@ibot.sanway.tech:22
#   # 远程，从 Release 下载             scripts/deploy/deploy.sh --deploy-host ubuntu@ibot.sanway.tech:22 \
#   #                                      --deploy-from github-release:https://github.com/athronix/my-wecom-bot/releases/latest
#   scripts/deploy/deploy-remote.sh --deploy-host 10.0.0.5 --user root --dir /opt/wecom-bot --dry-run
#
# 注意：私钥仓库 Release 匿名下载会 404，必须认证。
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
# shellcheck source=../lib/common.sh
source "$PROJECT_ROOT/scripts/lib/common.sh"
# shellcheck source=../lib/deploy-common.sh
source "$PROJECT_ROOT/scripts/lib/deploy-common.sh"

# ============================================================
# 主流程
# ============================================================

# ---- 默认值来自 .env（可被命令行参数覆盖）----
DEF_HOST="$(env_get "$PROJECT_ROOT/.env" DEPLOY_HOST "localhost")"
DEF_FROM="$(env_get "$PROJECT_ROOT/.env" DEPLOY_FROM "local-repo")"
DEF_SVC="$(env_get "$PROJECT_ROOT/.env" SERVICE_MODE "systemd")"
DEF_DIR="$(env_get "$PROJECT_ROOT/.env" DEPLOY_DIR "~/wecom-bot")"
DEF_VERSION="$(env_get "$PROJECT_ROOT/.env" DEPLOY_VERSION "latest")"

REPO="${REPO:-athronix/my-wecom-bot}"
VERSION="$DEF_VERSION"
DIR="$DEF_DIR"
SERVICE_MANAGER="$DEF_SVC"
DRY_RUN=0
UNINSTALL=0
UNINSTALL_YES=0
KEEP_DATA=0

DEPLOY_HOST="$DEF_HOST"
DEPLOY_FROM="$DEF_FROM"
EXPLICIT_FROM=0
HOST=""            # 解析后的 SSH 主机（空 = 本机）
SSH_USER=""
SSH_PORT="${SSH_PORT:-22}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version)          VERSION="${2:?--version 需要值}"; shift 2 ;;
    --deploy-version)   VERSION="${2:?--deploy-version 需要值}"; shift 2 ;;
    --repo)             REPO="${2:?--repo 需要值}"; shift 2 ;;
    --dir)              DIR="${2:?--dir 需要路径}"; shift 2 ;;
    --service-mode)     SERVICE_MANAGER="${2:?需要值}"; shift 2 ;;
    --deploy-host)      DEPLOY_HOST="${2:?--deploy-host 需要值}"; shift 2 ;;
    --deploy-from)      DEPLOY_FROM="${2:?--deploy-from 需要值}"; EXPLICIT_FROM=1; shift 2 ;;
    --deploy-service-manager) SERVICE_MANAGER="${2:?需要值}"; log_warn "--deploy-service-manager 已并入 --service-mode"; shift 2 ;;
    --deploy-dir)       DIR="${2:?需要值}"; shift 2 ;;
    --deploy-mode)      shift 2 ;;   # host 脚本忽略（由 deploy.sh 分派）
    --host)             HOST="${2:?--host 需要主机}"; shift 2 ;;
    --user)             SSH_USER="${2:?--user 需要用户名}"; shift 2 ;;
    --ssh-port)         SSH_PORT="${2:?--ssh-port 需要端口}"; shift 2 ;;
    --key)              die "--key 已废除：私钥统一由 ssh-agent 或 ~/.ssh 默认密钥提供" ;;
    --uninstall)        UNINSTALL=1; shift ;;
    --yes)              UNINSTALL_YES=1; shift ;;
    --keep-data)        KEEP_DATA=1; shift ;;
    --dry-run)          DRY_RUN=1; shift ;;
    -h|--help)          sed -n '2,38p' "$0"; exit 0 ;;
    *)                  die "未知参数: $1（用 --help 查看用法）" ;;
  esac
done

case "$SERVICE_MANAGER" in
  systemd|nohup|compose) ;;
  *) die "SERVICE_MODE 只能是 systemd | nohup | compose，当前: $SERVICE_MANAGER" ;;
esac

TAG="${VERSION#v}"; [[ "$TAG" == "latest" ]] && TAG=""
TAG_DISPLAY="${TAG:-latest}"

# ---------- 来源解析（支持 local-repo[:<path>]）----------
parse_deploy_from "$DEPLOY_FROM"

# ---------- 目标解析 ----------
SSH_MODE=0
if [[ -n "$HOST" ]]; then
  SSH_MODE=1
elif [[ "$DEPLOY_HOST" != "localhost" && "$DEPLOY_HOST" != "127.0.0.1" ]]; then
  parse_host_spec "$DEPLOY_HOST"
  SSH_MODE=1
fi
if (( SSH_MODE == 1 )); then
  # 用户优先级：--user > DEPLOY_HOST 中的 user@ > 默认 ubuntu（设计约定）
  [[ -n "$SSH_USER" ]] || SSH_USER="ubuntu"
  [[ "$SSH_PORT" =~ ^[0-9]+$ ]] || die "--ssh-port / --deploy-host 端口必须是数字，当前: $SSH_PORT"
  require_cmd ssh scp
  log_info "主机部署 [SSH 推送] | $SSH_USER@$HOST:$SSH_PORT | 来源: $SRC | 版本: $TAG_DISPLAY | 目录: $DIR | 管理: $SERVICE_MANAGER"
  # 提前连通性检查，快速失败（避免先耗时构建/下载才发现连不上）
  if ! ssh -o StrictHostKeyChecking=accept-new -o ConnectTimeout=15 -p "$SSH_PORT" "$SSH_USER@$HOST" "echo connected" >/dev/null 2>&1; then
    die "无法 SSH 到 $SSH_USER@$HOST:$SSH_PORT。检查：
  1) 主机与端口可达  2) 用户 $SSH_USER 有登录权限  3) 私钥已加入 ssh-agent 或在 ~/.ssh/config 指定 IdentityFile
  4) 首次连接需信任主机指纹（脚本已用 accept-new，若仍失败请手工 ssh 一次）"
  fi
  log_ok "SSH 连通正常"
else
  log_info "主机部署 [本机] | 来源: $SRC | 版本: $TAG_DISPLAY | 目录: $DIR | 管理: $SERVICE_MANAGER"
  log_info "提示：要推送到远程服务器请用 --deploy-host <主机> 或 --host <主机>"
fi

# DEPLOY_DIR 含 ~ 时展开（远程在目标机解析其 $HOME）
expand_deploy_dir

# ---------- 卸载分支（必须在 SSH_MODE / DIR 展开之后）----------
if (( UNINSTALL == 1 )); then
  uninstall_host
  exit $?
fi

# ---------- 自动降级：本机无 systemctl 且为本地安装时，systemd → nohup ----------
# （SSH 远程安装由目标机自行决定；remote-install.sh 内也有同样的降级）
if (( SSH_MODE == 0 )) && [[ "$SERVICE_MANAGER" == "systemd" ]] && ! has_cmd systemctl; then
  log_warn "本机无 systemctl，SERVICE_MANAGER 从 systemd 自动降级为 nohup"
  SERVICE_MANAGER="nohup"
fi

# ---------- 依赖 ----------
require_cmd curl tar
[[ "$SRC" == "repo" ]] && require_cmd git

# ---------- 获取产物（统一产出 sdist）----------
TMP_DIR="$(make_tmpdir)"
trap 'rm -rf "$TMP_DIR" >/dev/null 2>&1 || true' EXIT

PKG=""; SUMS=""
case "$SRC" in
  local)
    PKG="$(build_sdist "$LOCAL_DIR" "$TMP_DIR")"
    log_ok "已从本地源码构建: $(basename "$PKG")（repo 目录: $LOCAL_DIR）"
    ;;
  repo)
    CLONE="$TMP_DIR/clone"
    git_clone_repo "$REPO_URL" "$CLONE"
    PKG="$(build_sdist "$CLONE" "$TMP_DIR")"
    log_ok "已从 $REPO_URL 克隆并构建: $(basename "$PKG")"
    ;;
  release)
    obtain_release_assets "$TMP_DIR"
    ;;
esac

# ---------- dry-run ----------
if (( DRY_RUN == 1 )); then
  log_ok "dry-run 完成：产物就绪（$(basename "$PKG")），未安装"
  files=("$PKG"); [[ -n "$SUMS" ]] && files+=("$SUMS")
  ls -lh "${files[@]}"
  exit 0
fi

# ---------- 安装 ----------
INSTALLER="$SCRIPT_DIR/remote-install.sh"
[[ -f "$INSTALLER" ]] || die "缺少远程安装脚本: $INSTALLER"

if (( SSH_MODE == 0 )); then
  # 本机：直接用本地构建/下载的 sdist 安装
  bash "$INSTALLER" --pkg "$PKG" --sums "${SUMS:-}" --dir "$DIR" \
       --service-manager "$SERVICE_MANAGER" --version "${TAG_DISPLAY:-local}"
  exit $?
fi

# SSH 推送模式（连通性已在上方校验）
REMOTE_TMP="/tmp/wecom-bot-deploy-$$"

log_info "创建远程临时目录 $REMOTE_TMP …"
ssh_exec "mkdir -p '$REMOTE_TMP'"

log_info "上传产物与安装脚本…"
scp_to "$PKG" "$REMOTE_TMP/"
[[ -n "$SUMS" ]] && scp_to "$SUMS" "$REMOTE_TMP/"
scp_to "$INSTALLER" "$REMOTE_TMP/"
scp_to "$PROJECT_ROOT/scripts/lib/common.sh" "$REMOTE_TMP/"
log_ok "上传完成"

log_info "在目标机执行安装…"
set +e
ssh_exec "bash '$REMOTE_TMP/remote-install.sh' --pkg '$REMOTE_TMP/$(basename "$PKG")' \
  --sums '$REMOTE_TMP/$(basename "${SUMS:-SHA256SUMS.txt}")' \
  --dir '$DIR' --service-manager '$SERVICE_MANAGER' --version '$TAG_DISPLAY'"
RC=$?
set -e

ssh_exec "rm -rf '$REMOTE_TMP'" >/dev/null 2>&1 || true

if (( RC == 2 )); then
  log_err "目标机已生成 $DIR/.env，但仍是占位值。"
  log_err "请登录目标机填写配置后启动："
  log_err "  ssh $SSH_USER@$HOST  # 然后 vim $DIR/.env"
  log_err "  $DIR/scripts/ops/service.sh start --dir $DIR --service-manager $SERVICE_MANAGER"
  exit 2
elif (( RC != 0 )); then
  log_err "远程安装失败（退出码 $RC）。排查："
  log_err "  ssh $SSH_USER@$HOST '$DIR/scripts/ops/service.sh logs --dir $DIR --service-manager $SERVICE_MANAGER'"
  exit "$RC"
fi

REMOTE_PORT="$(ssh_exec "grep -E '^WSYS_PORT=' '$DIR/.env' 2>/dev/null | tail -1 | cut -d= -f2 | tr -d ' '" 2>/dev/null || true)"
REMOTE_NRP="$(ssh_exec "grep -E '^NGINX_ROOT_PATH=' '$DIR/.env' 2>/dev/null | tail -1 | cut -d= -f2 | tr -d ' '" 2>/dev/null || true)"
# 部署后必须验证健康（remote-install 已在目标机内做过一次 wait_health，这里再从调用侧复核，
# 确保「部署完成」这句话本身就是健康通过后的结论，而不是仅凭脚本退出码）。
log_info "验证远程服务健康（最多 40s）…"
if BODY="$(wait_health_remote "${REMOTE_PORT:-8080}" 40)"; then
  log_ok "远程服务健康: $BODY"
  if [[ -n "$REMOTE_NRP" ]]; then
    log_ok "远程部署完成 → 直连 $HOST:${REMOTE_PORT:-8080}/api/health（端口需放通）；反代入口 <nginx>${REMOTE_NRP}/{healthz,send,wecom/callback}"
  else
    log_ok "远程部署完成 → $HOST:${REMOTE_PORT:-8080}/api/health（端口需放通才能从外部访问）"
  fi
else
  log_err "远程健康检查失败（$HOST:${REMOTE_PORT:-8080}/api/health）。排查："
  log_err "  ssh $SSH_USER@$HOST '$DIR/scripts/ops/service.sh logs --dir $DIR --service-manager $SERVICE_MANAGER'"
  exit 1
fi

