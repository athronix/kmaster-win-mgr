#!/usr/bin/env bash
# [TEMPLATE] 本文件是部署套件脚本模板，蓝本经 wecom-bot 项目 8 组合×8 动作全矩阵实战验证。
# [TEMPLATE] 统一入口模板（8 动作分派 + .env 默认值 + --deploy-* 覆盖，动作词位置无关）。
# [TEMPLATE] 定制点：PROJECT 名；DEF_* 各 env_get 的内置缺省值（DEPLOY_DIR 缺省、SERVICE_MODE 缺省）；
# [TEMPLATE] 分派目标脚本名（deploy-remote.sh/deploy-docker.sh/deploy-ops.sh 可改名但需同步）；
# [TEMPLATE] 项目必填环境变量名不在本层（在 remote-install.sh.tpl）。
# 统一部署入口：读取 .env 的 DEPLOY_MODE / DEPLOY_HOST / DEPLOY_FROM /
# SERVICE_MODE / DEPLOY_DIR / DEPLOY_VERSION 作为默认，命令行同名参数可覆盖。
# 根据 deploy-mode 分派到 docker 或 host 部署脚本。
#
# 动作全集（第一个位置参数）：
#   （缺省）deploy | uninstall|undeploy | start | stop | restart | status | logs | health
#   运维类动作转 deploy-ops.sh，与部署共用同一组 --deploy-* 维度参数。
#
# 三个维度（正交）：
#   deploy-mode  运行方式：host（宿主机进程） | docker（容器）
#   deploy-host  目标机器：localhost（本机） | [user@]host[:port]（SSH 推送）
#   deploy-from  产物来源：local-repo[:<path>] | github-repo:URL | github-release:URL
#
# 其它参数：
#   --service-mode <systemd|nohup|compose>  服务管理方式（仅 host 模式生效）
#   --deploy-version <latest|tag>           仅对 github-release 来源生效：版本选择
#   私钥不再支持 --key：请统一用 ssh-agent 或 ~/.ssh 默认密钥
#
# 用法:
#   scripts/deploy/deploy.sh                                  # 全部用 .env 默认值
#   scripts/deploy/deploy.sh --dry-run                        # 只校验，不安装
#   scripts/deploy/deploy.sh --deploy-mode docker --deploy-host ubuntu@ibot.sanway.tech:22 \
#       --deploy-from github-release:https://github.com/athronix/my-wecom-bot/releases/latest
#   scripts/deploy/deploy.sh --deploy-from github-repo:https://github.com/athronix/my-wecom-bot
set -euo pipefail

# 动作解析：动作词可出现在任意位置（如 `deploy.sh --deploy-mode docker undeploy --yes`）。
# 动作词与选项取值无冲突（取值不会是 start/stop/… 这些词），扫描首个出现并摘除/分派。
ACTION="deploy"
NEWARGS=(); removed=0
for a in "$@"; do
  if (( removed == 0 )); then
    case "$a" in
      start|stop|restart|status|logs|health)
        # 运维动作：原参数整体转 deploy-ops.sh（其内部按同样规则找动作词）
        SCRIPT_DIR_EARLY="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
        exec "$SCRIPT_DIR_EARLY/deploy-ops.sh" "$@" ;;
      uninstall|undeploy) ACTION="uninstall"; removed=1; continue ;;
    esac
  fi
  NEWARGS+=("$a")
done
if (( ${#NEWARGS[@]} > 0 )); then set -- "${NEWARGS[@]}"; else set --; fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
# shellcheck source=../lib/common.sh
source "$PROJECT_ROOT/scripts/lib/common.sh"

DEF_MODE="$(env_get "$PROJECT_ROOT/.env" DEPLOY_MODE "host")"
DEF_HOST="$(env_get "$PROJECT_ROOT/.env" DEPLOY_HOST "localhost")"
DEF_FROM="$(env_get "$PROJECT_ROOT/.env" DEPLOY_FROM "local-repo")"
DEF_SVC="$(env_get "$PROJECT_ROOT/.env" SERVICE_MODE "nohup")"
DEF_DIR="$(env_get "$PROJECT_ROOT/.env" DEPLOY_DIR "${APPDATA:-$HOME/AppData/Roaming}/kmaster-win-mgr")"
DEF_VERSION="$(env_get "$PROJECT_ROOT/.env" DEPLOY_VERSION "latest")"

MODE="$DEF_MODE"
HOST_SPEC="$DEF_HOST"
FROM="$DEF_FROM"
SVC="$DEF_SVC"
DIR="$DEF_DIR"
VERSION="$DEF_VERSION"
DRY_RUN=0
UNINSTALL_YES=0
KEEP_DATA=0
EXTRA=()

while [[ $# -gt 0 ]]; do
  case "$1" in
    --deploy-mode)            MODE="${2:?--deploy-mode 需要值}"; shift 2 ;;
    --deploy-host)            HOST_SPEC="${2:?--deploy-host 需要值}"; shift 2 ;;
    --deploy-from)            FROM="${2:?--deploy-from 需要值}"; shift 2 ;;
    --service-mode)           SVC="${2:?需要值}"; shift 2 ;;
    --deploy-service-manager) SVC="${2:?需要值}"; log_warn "--deploy-service-manager 已并入 --service-mode，本次按 --service-mode 生效"; shift 2 ;;
    --deploy-dir)             DIR="${2:?需要值}"; shift 2 ;;
    --deploy-version)         VERSION="${2:?--deploy-version 需要值}"; shift 2 ;;
    --version)                VERSION="${2:?--version 需要值}"; log_warn "--version 已并入 --deploy-version（仅 github-release 生效）"; shift 2 ;;
    --dir)                    DIR="${2:?--dir 需要路径}"; shift 2 ;;
    --repo)                   EXTRA+=(--repo "$2"); shift 2 ;;
    --host)                   EXTRA+=(--host "$2"); shift 2 ;;
    --user)                   EXTRA+=(--user "$2"); shift 2 ;;
    --ssh-port)               EXTRA+=(--ssh-port "$2"); shift 2 ;;
    --key)                    die "--key 已废除：私钥统一由 ssh-agent 或 ~/.ssh 默认密钥提供（可在 ~/.ssh/config 为目标主机指定 IdentityFile）" ;;
    --uninstall)              ACTION="uninstall"; shift ;;
    --yes)                    UNINSTALL_YES=1; EXTRA+=(--yes); shift ;;
    --keep-data)              KEEP_DATA=1; EXTRA+=(--keep-data); shift ;;
    --dry-run)                DRY_RUN=1; EXTRA+=(--dry-run); shift ;;
    -h|--help)                sed -n '2,25p' "$0"; exit 0 ;;
    *)                        die "未知参数: $1（用 --help 查看用法）" ;;
  esac
done

case "$MODE" in
  host|docker) ;;
  *) die "DEPLOY_MODE 只能是 host 或 docker，当前: $MODE（可在 .env 或 --deploy-mode 设置）" ;;
esac
case "$SVC" in
  systemd|nohup|compose) ;;
  *) die "SERVICE_MODE 只能是 systemd | nohup | compose，当前: $SVC" ;;
esac

# --deploy-version 仅对 github-release 来源有意义（版本选择）；其它来源忽略并提示
if [[ "$FROM" != github-release* && -n "$VERSION" && "$VERSION" != "latest" ]]; then
  log_warn "--deploy-version=$VERSION 仅对 github-release 来源生效（当前来源: $FROM），已忽略"
  VERSION="latest"
fi

# 验证卸载专属标志只在卸载模式有意义
if [[ "$ACTION" == "uninstall" ]]; then
  log_info "卸载模式: $MODE | 目标: $HOST_SPEC | 目录: $DIR | $( (( KEEP_DATA == 1 )) && echo '保留数据' || echo '全删' )$( (( UNINSTALL_YES == 0 && DRY_RUN == 0 )) && echo ' (预览，加 --yes 真正执行)' )"
else
  log_info "部署模式: $MODE | 目标: $HOST_SPEC | 来源: $FROM | 管理: $SVC | 目录: $DIR | 版本: ${VERSION:-latest}"
fi

if (( DRY_RUN == 1 )); then EXTRA+=(--dry-run); fi

if [[ "$ACTION" == "uninstall" ]]; then
  if (( UNINSTALL_YES == 0 )) && (( DRY_RUN == 0 )); then
    # 未给 --yes 也未给 --dry-run：强制先预览，避免误删生产目录
    EXTRA+=(--dry-run)
    log_warn "未指定 --yes，已切换为预览模式；确认无误后加 --yes 真正卸载"
  fi
  # 卸载也必须传 --deploy-from：deploy-docker.sh 靠 SRC 推断 COMPOSE_DIR
  # （本机+local-repo 时编排目录是工程根，其余是 $DIR）。不传会回落到 .env 默认值，
  # 导致 compose down 跑在错误目录、漏删容器却仍报「卸载完成」。
  if [[ "$MODE" == "docker" ]]; then
    exec "$SCRIPT_DIR/deploy-docker.sh" --uninstall --deploy-host "$HOST_SPEC" \
         --deploy-from "$FROM" --service-mode "$SVC" --dir "$DIR" "${EXTRA[@]}"
  else
    exec "$SCRIPT_DIR/deploy-remote.sh" --uninstall --deploy-host "$HOST_SPEC" \
         --deploy-from "$FROM" --service-mode "$SVC" --dir "$DIR" "${EXTRA[@]}"
  fi
fi

if [[ "$MODE" == "docker" ]]; then
  exec "$SCRIPT_DIR/deploy-docker.sh" --deploy-host "$HOST_SPEC" --deploy-from "$FROM" \
       --service-mode "$SVC" --dir "$DIR" --deploy-version "$VERSION" "${EXTRA[@]}"
else
  exec "$SCRIPT_DIR/deploy-remote.sh" --deploy-host "$HOST_SPEC" --deploy-from "$FROM" \
       --service-mode "$SVC" --dir "$DIR" --deploy-version "$VERSION" "${EXTRA[@]}"
fi
