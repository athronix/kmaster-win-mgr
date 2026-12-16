#!/usr/bin/env bash
# [TEMPLATE] 本文件是部署套件脚本模板，蓝本经 wecom-bot 项目 8 组合×8 动作全矩阵实战验证。
# [TEMPLATE] docker 象限（本机 compose + 远程 compose，含镜像源透传）。
# [TEMPLATE] 定制点：镜像构建参数名（PIP_INDEX_URL 为 Python 项目示例，Node 换 NPM_CONFIG_REGISTRY、Go 换 GOPROXY）；
# [TEMPLATE] container_name 兜底名 wecom-bot；compose 文件名 docker-compose.yml。
# [TEMPLATE] 镜像 tag 规范：compose 文件的 image: 必须写成 <name>:${IMAGE_TAG}（脚本导出
#            IMAGE_TAG=release tag 含 v 前缀）；硬编码 tag 或只写 latest 会破坏"镜像版本
#            tag 与 release tag 一致"规范（脚本构建后按 ${IMAGE_NAME}:${IMAGE_TAG} 校验并滚动 latest 别名）。
# Docker 部署（docker 模式）：本地构建 或 从 Release/仓库 获取 sdist 后容器化运行。
#
# 两个维度（与 .env 的 DEPLOY_HOST / DEPLOY_FROM 对应，命令行同名参数可覆盖）：
#   目标  --deploy-host: localhost（本机 docker） | [user@]host[:port]（SSH 到远程跑 docker）
#   来源  --deploy-from: local-repo | github-repo:URL | github-release:URL
#
# 说明：docker 模式固定用 compose 编排；--deploy-service-manager 在此模式下忽略。
# 兼容旧参数：--version/--repo/--dir/--host/--user/--ssh-port/--key/--dry-run
#
# 前置：
#   - 本机/远程需 docker daemon 可用、docker compose 插件可用
#   - 来源为 github-* 时需认证（gh 登录或 GITHUB_TOKEN）
#
# 用法:
#   scripts/deploy/deploy.sh --deploy-mode docker                         # 本机，本地源码
#   scripts/deploy/deploy.sh --deploy-mode docker --deploy-host ubuntu@ibot.sanway.tech:22 \
#       --deploy-from github-release:https://github.com/athronix/my-wecom-bot/releases/latest
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
# shellcheck source=../lib/common.sh
source "$PROJECT_ROOT/scripts/lib/common.sh"
# shellcheck source=../lib/deploy-common.sh
source "$PROJECT_ROOT/scripts/lib/deploy-common.sh"

# ---- 默认值来自 .env ----
DEF_FROM="$(env_get "$PROJECT_ROOT/.env" DEPLOY_FROM "local-repo")"
DEF_HOST="$(env_get "$PROJECT_ROOT/.env" DEPLOY_HOST "localhost")"
DEF_DIR="$(env_get "$PROJECT_ROOT/.env" DEPLOY_DIR "~/wecom-bot")"
DEF_VERSION="$(env_get "$PROJECT_ROOT/.env" DEPLOY_VERSION "latest")"

REPO="${REPO:-athronix/my-wecom-bot}"
VERSION="$DEF_VERSION"
DIR="$DEF_DIR"
DRY_RUN=0
UNINSTALL=0
UNINSTALL_YES=0
KEEP_DATA=0

DEPLOY_HOST="$DEF_HOST"
DEPLOY_FROM="$DEF_FROM"
EXPLICIT_FROM=0
HOST=""
SSH_USER=""
SSH_PORT="${SSH_PORT:-22}"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version)          VERSION="${2:?--version 需要值}"; shift 2 ;;
    --deploy-version)   VERSION="${2:?--deploy-version 需要值}"; shift 2 ;;
    --repo)             REPO="${2:?--repo 需要值}"; shift 2 ;;
    --dir)              DIR="${2:?--dir 需要路径}"; shift 2 ;;
    --deploy-host)      DEPLOY_HOST="${2:?--deploy-host 需要值}"; shift 2 ;;
    --deploy-from)      DEPLOY_FROM="${2:?--deploy-from 需要值}"; EXPLICIT_FROM=1; shift 2 ;;
    --service-mode)     shift 2 ;;   # docker 固定用 compose，忽略
    --deploy-service-manager) shift 2 ;;   # docker 固定用 compose，忽略
    --deploy-dir)       DIR="${2:?需要值}"; shift 2 ;;
    --deploy-mode)      shift 2 ;;          # docker 脚本忽略（由 deploy.sh 分派）
    --host)             HOST="${2:?--host 需要主机}"; shift 2 ;;
    --user)             SSH_USER="${2:?--user 需要用户名}"; shift 2 ;;
    --ssh-port)         SSH_PORT="${2:?--ssh-port 需要端口}"; shift 2 ;;
    --key)              die "--key 已废除：私钥统一由 ssh-agent 或 ~/.ssh 默认密钥提供" ;;
    --uninstall)        UNINSTALL=1; shift ;;
    --yes)              UNINSTALL_YES=1; shift ;;
    --keep-data)        KEEP_DATA=1; shift ;;
    --dry-run)          DRY_RUN=1; shift ;;
    -h|--help)          sed -n '2,30p' "$0"; exit 0 ;;
    *)                  die "未知参数: $1（用 --help 查看用法）" ;;
  esac
done

# 镜像 tag 规范（硬约束）：docker 镜像版本 tag 必须与 release 版本 tag 完全一致（含 v 前缀）。
# release 来源 → RELEASE_TAG（resolve_release_tag 解析的具体 tag，latest 也解析为具体版本）；
# local/repo 来源 → v<项目版本文件>。latest 仅作为附加别名滚动指向本次部署的镜像。
TAG="${VERSION#v}"; [[ "$TAG" == "latest" ]] && TAG=""
TAG_DISPLAY="${TAG:-latest}"
RELEASE_TAG=""    # obtain_release_assets 内部 resolve_release_tag 赋值
IMAGE_TAG=""      # 最终镜像 tag，compose 渲染与校验消费

# ---------- 来源解析（支持 local-repo[:<path>]）----------
parse_deploy_from "$DEPLOY_FROM"
if [[ -n "$VERSION" && "$EXPLICIT_FROM" == "0" && "$SRC" != "local" ]]; then SRC=release; fi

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
  [[ "$SSH_PORT" =~ ^[0-9]+$ ]] || die "--ssh-port / --deploy-host 端口必须是数字，当前: $SSH_PORT"
  require_cmd ssh scp
  log_info "Docker 部署 [SSH 远程] | $SSH_USER@$HOST:$SSH_PORT | 来源: $SRC | 版本: $TAG_DISPLAY | 目录: $DIR"
  if ! ssh -o StrictHostKeyChecking=accept-new -o ConnectTimeout=15 -p "$SSH_PORT" "$SSH_USER@$HOST" "echo connected" >/dev/null 2>&1; then
    die "无法 SSH 到 $SSH_USER@$HOST:$SSH_PORT。检查：
  1) 主机与端口可达  2) 用户 $SSH_USER 有登录权限  3) 私钥已加入 ssh-agent 或在 ~/.ssh/config 指定 IdentityFile
  4) 首次连接需信任主机指纹（脚本已用 accept-new，若仍失败请手工 ssh 一次）"
  fi
  log_ok "SSH 连通正常（远程需已安装 docker 与 docker compose）"
else
  require_cmd docker
  log_info "Docker 部署 [本机] | 来源: $SRC | 版本: $TAG_DISPLAY | 目录: $DIR"
fi

# DEPLOY_DIR 含 ~ 时展开（远程在目标机解析其 $HOME）
expand_deploy_dir

# ---------- 编排工作目录 ----------
# 本机 + local-repo[:<path>]：直接用该 repo 目录作构建上下文（最快），编排目录=LOCAL_DIR；
# 其余情况：解压 sdist 到 $DIR，编排目录=$DIR。
# 必须在卸载分支前算好，否则卸载会去不存在的 $DIR 里 compose down。
BUILD_FROM_LOCAL=0
COMPOSE_DIR="$DIR"
if (( SSH_MODE == 0 )) && [[ "$SRC" == "local" ]]; then
  BUILD_FROM_LOCAL=1
  COMPOSE_DIR="$LOCAL_DIR"
fi

# ---------- 卸载分支（必须在 SSH_MODE 解析之后）----------
if (( UNINSTALL == 1 )); then
  uninstall_docker
  exit $?
fi

compose_cmd() {
  if docker compose version >/dev/null 2>&1; then echo "docker compose"
  elif has_cmd docker-compose; then echo "docker-compose"
  else die "未找到 docker compose（需 Docker Compose v2 插件或 docker-compose）"; fi
}

# ---------- 获取产物（统一产出 sdist；localhost+local-repo 直接复用 PROJECT_ROOT）----------
TMP_DIR="$(make_tmpdir)"
trap 'rm -rf "$TMP_DIR" >/dev/null 2>&1 || true' EXIT

PKG=""; SUMS=""
if (( BUILD_FROM_LOCAL == 0 )); then
  case "$SRC" in
    local)  PKG="$(build_sdist "$LOCAL_DIR" "$TMP_DIR")" ;;
    repo)   CLONE="$TMP_DIR/clone"; git_clone_repo "$REPO_URL" "$CLONE"; PKG="$(build_sdist "$CLONE" "$TMP_DIR")" ;;
    release) obtain_release_assets "$TMP_DIR" ;;
  esac
  log_ok "已就绪产物: $(basename "$PKG")"
fi

# ---------- dry-run ----------
if (( DRY_RUN == 1 )); then
  if (( SSH_MODE == 1 )); then
    log_ok "SSH 连通正常（dry-run：未启动容器）"
  else
    log_info "检查 Docker daemon…"
    docker info >/dev/null 2>&1 || die "Docker daemon 不可用"
    log_ok "Docker daemon 正常（dry-run：未启动容器）"
  fi
  exit 0
fi

# ---------- 安装并启动 ----------
if (( SSH_MODE == 1 )); then
  # 远程 docker：把 sdist 传到远程，解压为构建上下文，远程 compose up
  REMOTE_TMP="/tmp/wecom-bot-deploy-$$"
  ssh_exec "mkdir -p '$REMOTE_TMP'"
  scp_to "$PKG" "$REMOTE_TMP/"
  [[ -n "$SUMS" ]] && scp_to "$SUMS" "$REMOTE_TMP/"

  # 远程：解压 sdist → 构建上下文（保留已有 .env/data），确保 .env 存在，compose up
  PKG_NAME="$(basename "$PKG" .tar.gz)"
  EXTRACT_PARENT="$(dirname "$DIR")"
  # sdist 解压产物是 <PKG_NAME>/ 子目录，需重命名到 $DIR。
  # 关键：即使 $DIR 已存在（上次失败遗留的旧版本产物）也必须用本次新产物整体替换，
  # 否则会继续用旧 Dockerfile/compose（例如缺 PyPI 镜像参数导致构建卡死 pypi.org）。
  # 替换前先把旧目录里的 .env / data 备份出来，替换后原样放回（幂等重部署不丢配置）。
  ssh_exec "set -e; mkdir -p '$EXTRACT_PARENT'; \
    rm -rf '$EXTRACT_PARENT/.wb-prev' '$EXTRACT_PARENT/$PKG_NAME'; \
    if [ -d '$DIR' ]; then mkdir -p '$EXTRACT_PARENT/.wb-prev'; \
      cp -a '$DIR/.env' '$EXTRACT_PARENT/.wb-prev/.env' 2>/dev/null || true; \
      cp -a '$DIR/data' '$EXTRACT_PARENT/.wb-prev/data' 2>/dev/null || true; fi; \
    rm -rf '$DIR'; \
    tar -xzf '$REMOTE_TMP/$PKG_NAME.tar.gz' -C '$EXTRACT_PARENT'; \
    [ -d '$EXTRACT_PARENT/$PKG_NAME' ] || { echo '解压未产生 $PKG_NAME'; exit 1; }; \
    mv '$EXTRACT_PARENT/$PKG_NAME' '$DIR'; \
    cp -a '$EXTRACT_PARENT/.wb-prev/.env' '$DIR/.env' 2>/dev/null || true; \
    cp -a '$EXTRACT_PARENT/.wb-prev/data' '$DIR/' 2>/dev/null || true; \
    rm -rf '$EXTRACT_PARENT/.wb-prev'; \
    cd '$DIR' || { echo '目标目录不可用: $DIR'; exit 1; }; \
    [ -f .env ] || { [ -f .env.example ] && cp .env.example .env && echo '已生成 .env（占位，请填写）'; }; \
    chmod 600 .env 2>/dev/null || true"
  # 把本机 .env 推到远程（如有），覆盖占位
  if [[ -f "$PROJECT_ROOT/.env" ]]; then
    scp_to "$PROJECT_ROOT/.env" "$DIR/.env"
    log_info "已推送本机 .env 到远程 $DIR/.env"
  fi

  # 远程路径：release 来源时 RELEASE_TAG 已解析；镜像 tag 用具体 RELEASE_TAG（禁 latest-only）
  REMOTE_VERSION="${RELEASE_TAG:-${TAG:+v${TAG}}}"
  [[ -n "$REMOTE_VERSION" ]] || REMOTE_VERSION="v$(ssh_exec "grep -E '^version' '$DIR/pyproject.toml' | head -1 | sed -E 's/.*\"([^\"]+)\".*/\1/'")"
  # 目标机 pip 镜像透传给容器构建：容器内没有 pip.conf，直连 pypi.org 会超时
  REMOTE_PIP_INDEX="$(ssh_exec "pip3 config get global.index-url 2>/dev/null || true" 2>/dev/null | tr -d '\r' | head -1)"
  REMOTE_PIP_TRUSTED="$(ssh_exec "pip3 config get global.trusted-host 2>/dev/null || true" 2>/dev/null | tr -d '\r' | head -1)"
  [[ -n "$REMOTE_PIP_INDEX" ]] && log_info "容器构建 PyPI 索引: $REMOTE_PIP_INDEX"
  log_info "远程启动容器…"
  set +e
  ssh_exec "cd '$DIR' && \
    c=\$(docker compose config 2>/dev/null | awk '/container_name:/{print \$2; exit}'); \
    if [ -n \"\$c\" ]; then docker rm -f \"\$c\" >/dev/null 2>&1 || true; fi; \
    PIP_INDEX_URL='$REMOTE_PIP_INDEX' PIP_TRUSTED_HOST='$REMOTE_PIP_TRUSTED' \
    VERSION='$REMOTE_VERSION' IMAGE_TAG='$REMOTE_VERSION' BUILD_DATE='$(date -u +%Y-%m-%dT%H:%M:%SZ)' \
    VCS_REF='' docker compose up -d --build"
  RC=$?
  set -e
  # latest 滚动别名（规范：版本 tag == release tag；latest 仅附加别名指向本次部署）
  if (( RC == 0 )); then
    ssh_exec "cd '$DIR' && img=\$(docker compose config 2>/dev/null | awk '/^ *image:/{print \$2; exit}' | sed 's/:.*//'); \
      [ -n \"\$img\" ] && docker tag \"\$img:$REMOTE_VERSION\" \"\$img:latest\" 2>/dev/null || true" >/dev/null 2>&1 || true
  fi
  ssh_exec "rm -rf '$REMOTE_TMP'" >/dev/null 2>&1 || true
  (( RC == 0 )) || die "远程 docker compose 失败（退出码 $RC）；请 ssh $SSH_USER@$HOST 到 $DIR 排查"

  REMOTE_PORT="$(ssh_exec "grep -E '^WSYS_PORT=' '$DIR/.env' 2>/dev/null | tail -1 | cut -d= -f2" 2>/dev/null || true)"
  # 部署后必须验证健康：仅 compose up 返回 0 不代表服务可用（容器可能崩溃重启）。
  log_info "验证远程服务健康（最多 60s）…"
  if BODY="$(wait_health_remote "${REMOTE_PORT:-8080}" 60)"; then
    log_ok "远程容器健康: $BODY"
    R_NRP="$(ssh_exec "grep -E '^NGINX_ROOT_PATH=' '$DIR/.env' 2>/dev/null | tail -1 | cut -d= -f2 | tr -d ' '" 2>/dev/null || true)"
    if [[ -n "$R_NRP" ]]; then
      log_ok "远程 Docker 部署完成 → 直连 $HOST:${REMOTE_PORT:-?}/api/health；反代入口 <nginx>${R_NRP}/{healthz,send,wecom/callback}"
    else
      log_ok "远程 Docker 部署完成 → $HOST:${REMOTE_PORT:-?}/api/health"
    fi
  else
    log_err "远程健康检查失败（$HOST:${REMOTE_PORT:-?}/api/health）。排查："
    log_err "  ssh $SSH_USER@$HOST 'cd $DIR && docker compose logs --tail 100'"
    log_err "  ssh $SSH_USER@$HOST 'cd $DIR && docker compose ps'"
    exit 1
  fi
  exit 0
fi

# ---------- 本机 docker ----------
CMP="$(compose_cmd)"
log_info "使用编排命令: $CMP"

if (( BUILD_FROM_LOCAL == 1 )); then
  # 直接用工程根作为构建上下文（最快，无需 sdist 中转）
  cd "$COMPOSE_DIR"
  [[ -f .env ]] || { cp .env.example .env && chmod 600 .env && log_warn "已生成 .env（占位），请填写真实配置"; }
  VERSION="v$(read_version "$COMPOSE_DIR/pyproject.toml" 2>/dev/null || echo "${VERSION#v}" | sed 's/^v//')"
  IMAGE_TAG="$VERSION"
else
  # 解压 sdist 到 DIR 作为构建上下文（保留已有 .env/data）
  PKG_NAME="$(basename "$PKG" .tar.gz)"
  EXTRACT_PARENT="$(to_posix_path "$(dirname "$DIR")")"
  mkdir -p "$EXTRACT_PARENT"
  tar -xzf "$PKG" -C "$EXTRACT_PARENT" || die "解压失败: $PKG"
  EXTRACTED="$EXTRACT_PARENT/$PKG_NAME"
  if [[ -d "$EXTRACTED" ]]; then
    [[ -f "$DIR/.env" ]] && cp "$DIR/.env" "$EXTRACTED/.env"
    [[ -d "$DIR/data" ]] && cp -r "$DIR/data" "$EXTRACTED/data" 2>/dev/null || true
    rm -rf "$DIR"; mv "$EXTRACTED" "$DIR"
  fi
  cd "$COMPOSE_DIR"
  [[ -f .env ]] || { cp .env.example .env && chmod 600 .env && log_warn "已生成 .env（占位），请填写真实配置"; }
  # release/repo 产物：镜像 tag 必须与 release tag 一致（RELEASE_TAG 由 resolve_release_tag 给出）；
  # repo 来源无 release 概念，退回产物版本文件规范化 v<version>。
  if [[ -n "$RELEASE_TAG" ]]; then
    VERSION="$RELEASE_TAG"
  else
    VERSION="v$(read_version "$COMPOSE_DIR/pyproject.toml" 2>/dev/null || echo 1.0.0)"
  fi
  IMAGE_TAG="$VERSION"
fi
log_ok "构建上下文就绪: $COMPOSE_DIR"

PORT="$(env_get "$COMPOSE_DIR/.env" WSYS_PORT "8080")"
validate_port "$PORT"
MODE="$(env_get "$COMPOSE_DIR/.env" WECOM_MODE "longconn")"

# 配置解析校验（不启动容器也能发现语法/变量错误）
log_info "校验 compose 配置…"
( cd "$COMPOSE_DIR" && VERSION="$VERSION" $CMP config >/dev/null ) \
  || die "docker-compose.yml 配置解析失败，请检查语法与变量"
log_ok "compose 配置合法"

log_info "停止并移除旧容器…"
( cd "$COMPOSE_DIR" && $CMP down ) 2>/dev/null || true

# 固定 container_name 时，残留同名容器可能属于别的 compose project，down 不会按名字清理，
# 直接 up 会报 "container name already in use"。按 compose 配置里的 container_name 强制移除。
CN="$( cd "$COMPOSE_DIR" && $CMP config 2>/dev/null | awk '/container_name:/{print $2; exit}' )"
if [[ -n "$CN" ]] && docker ps -a --format '{{.Names}}' | grep -qx "$CN"; then
  log_warn "清理残留同名容器: $CN"
  docker rm -f "$CN" >/dev/null 2>&1 || true
fi

# 本机 pip 镜像透传给容器构建（容器内无 pip.conf；为空则走默认 PyPI）
PIP_INDEX_URL="${PIP_INDEX_URL:-$(pip3 config get global.index-url 2>/dev/null || pip config get global.index-url 2>/dev/null || true)}"
PIP_TRUSTED_HOST="${PIP_TRUSTED_HOST:-$(pip3 config get global.trusted-host 2>/dev/null || pip config get global.trusted-host 2>/dev/null || true)}"
export PIP_INDEX_URL PIP_TRUSTED_HOST
[[ -n "$PIP_INDEX_URL" ]] && log_info "容器构建 PyPI 索引: $PIP_INDEX_URL"

export VERSION VERSION BUILD_DATE="$(date -u +'%Y-%m-%dT%H:%M:%SZ')" VCS_REF="$(git rev-parse --short HEAD 2>/dev/null || echo '')" IMAGE_TAG
log_info "构建并后台启动…（镜像 tag: $IMAGE_TAG，与 release tag 一致）"
( cd "$COMPOSE_DIR" && $CMP up -d --build )

# 镜像 tag 一致性校验 + latest 滚动别名（规范：镜像版本 tag == release tag；latest 仅附加别名）
IMAGE_NAME="$( cd "$COMPOSE_DIR" && $CMP config 2>/dev/null | awk '/^ *image:/{print $2; exit}' | sed 's/:.*//' )"
if [[ -n "$IMAGE_NAME" ]]; then
  if docker image inspect "${IMAGE_NAME}:${IMAGE_TAG}" >/dev/null 2>&1; then
    docker tag "${IMAGE_NAME}:${IMAGE_TAG}" "${IMAGE_NAME}:latest" && \
      log_ok "镜像 tag 校验通过: ${IMAGE_NAME}:${IMAGE_TAG}（latest 别名已滚动指向）"
  else
    log_warn "未找到 ${IMAGE_NAME}:${IMAGE_TAG}——compose 文件中 image: 需使用 \${IMAGE_TAG} 变量（规范：与 release tag 一致，含 v 前缀）；本次部署的镜像可能未对齐 release 版本"
  fi
fi

log_info "等待健康检查（最多 60s）…"
if BODY="$(wait_health "$PORT" 60)"; then
  log_ok "容器健康: $BODY"
  ( cd "$COMPOSE_DIR" && $CMP ps )
  NRP_L="$(env_get "${DIR}/.env" NGINX_ROOT_PATH "" 2>/dev/null || true)"
  [[ -n "$NRP_L" || ! -f "${DIR}/.env" ]] || NRP_L="$(env_get "$COMPOSE_DIR/.env" NGINX_ROOT_PATH "" 2>/dev/null || true)"
  if [[ -n "$NRP_L" ]]; then
    log_ok "Docker 部署完成 → 直连 http://127.0.0.1:${PORT}/api/health ｜ 反代 <nginx>${NRP_L}/{healthz,send,wecom/callback}"
  else
    log_ok "Docker 部署完成 → http://127.0.0.1:${PORT}/api/health"
  fi
else
  log_err "健康检查失败。排查："
  log_err "  cd $DIR && $CMP logs --tail 100"
  log_err "  cd $DIR && $CMP ps"
  exit 1
fi

