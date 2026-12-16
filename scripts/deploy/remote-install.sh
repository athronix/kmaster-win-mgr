#!/usr/bin/env bash
# [TEMPLATE] 本文件是部署套件脚本模板，蓝本经 wecom-bot 项目 8 组合×8 动作全矩阵实战验证。
# [TEMPLATE] 目标机安装器（本机/远程复用同一份；exit 0/2/其它 契约）。
# [TEMPLATE] 定制点（wsys）：Rust 二进制自包含，无 Python/uv 依赖；
# [TEMPLATE] 必填项仅 WSYS_BIND_ADDR；systemd 降级 nohup 保留。
# 远程侧安装脚本：校验产物 → 停旧实例 → 解压保留配置 → 依赖 → 启动 → 健康检查
#
# 设计要点：
#   - 本脚本被 deploy-remote.sh 通过 scp + ssh 推到目标机执行，因此**自包含**，
#     只依赖同目录下的 common.sh（找不到就报错，不依赖 sdist 里的 scripts/）
#   - 目标机不需要 gh / GITHUB_TOKEN：产物已在本地下载并校验后传过来
#   - 退出码 2 = .env 是占位值（首次部署的预期行为），调用方据此提示填配置
#
# 用法（通常由 deploy-remote.sh 调用，也可在目标机手工执行）：
#   bash remote-install.sh --pkg /tmp/x/wecom_bot-1.0.2.tar.gz \
#        --sums /tmp/x/SHA256SUMS.txt --dir /opt/wecom-bot --service-manager systemd
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# 自包含：依次尝试 lib/common.sh、上级 lib/common.sh、同目录 common.sh
for _c in "$SCRIPT_DIR/lib/common.sh" "$SCRIPT_DIR/../lib/common.sh" "$SCRIPT_DIR/common.sh"; do
  if [[ -f "$_c" ]]; then
    # shellcheck source=../lib/common.sh
    source "$_c"
    COMMON_OK=1
    break
  fi
done
[[ "${COMMON_OK:-0}" == "1" ]] || { echo "[ERROR] 缺少 common.sh（应与本脚本同目录）" >&2; exit 1; }

PKG=""
SUMS=""
DIR="/opt/wecom-bot"
SERVICE_MANAGER="${SERVICE_MANAGER:-systemd}"
VERSION=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --pkg)              PKG="${2:?--pkg 需要路径}"; shift 2 ;;
    --sums)             SUMS="${2:-}"; shift 2 ;;
    --dir)              DIR="${2:?--dir 需要路径}"; shift 2 ;;
    --service-manager)  SERVICE_MANAGER="${2:?需要值}"; shift 2 ;;
    --version)          VERSION="${2:?--version 需要值}"; shift 2 ;;
    -h|--help)          sed -n '2,18p' "$0"; exit 0 ;;
    *)                  die "未知参数: $1（用 --help 查看用法）" ;;
  esac
done

[[ -n "$PKG" ]] || die "缺少 --pkg（发布包路径）"
[[ -f "$PKG" ]] || die "产物不存在: $PKG"
require_cmd tar

log_info "远程侧安装 | 产物: $(basename "$PKG") | 目录: $DIR | 管理方式: $SERVICE_MANAGER"

# ---------- 1. 校验和 ----------
if [[ -n "$SUMS" && -f "$SUMS" ]]; then
  log_info "校验 SHA256…"
  PKG_DIR="$(cd "$(dirname "$PKG")" && pwd)"
  SUMS_BASENAME="$(basename "$SUMS")"
  if [[ "$(cd "$(dirname "$SUMS")" && pwd)" != "$PKG_DIR" ]]; then
    cp "$SUMS" "$PKG_DIR/$SUMS_BASENAME"
  fi
  # 容错校验：SHA256SUMS 可能列出未下载的文件（如 wheel），仅校验本地实际存在的条目
  TMP_SUMS="$PKG_DIR/.sha256check"
  : > "$TMP_SUMS"
  while read -r _sum _fname; do
    # 兼容sha256sum 二进制模式输出（"hash *file"）与文本模式（"hash  file"）：
    # 前导 * 是校验工具的模式标记，不是文件名的一部分，必须剥离，否则 -f 判断失败、
    # 过滤结果为空，sha256sum -c 会报 "no properly formatted SHA256 checksum lines found"。
    _fname="${_fname#\*}"
    [[ -n "$_fname" && -f "$PKG_DIR/$_fname" ]] && echo "$_sum  $_fname" >> "$TMP_SUMS"
  done < "$PKG_DIR/$SUMS_BASENAME"
  if has_cmd sha256sum; then
    ( cd "$PKG_DIR" && sha256sum -c "$TMP_SUMS" ) || die "校验和不匹配，已中止"
  elif has_cmd shasum; then
    ( cd "$PKG_DIR" && shasum -a 256 -c "$TMP_SUMS" ) || die "校验和不匹配，已中止"
  else
    die "缺少 sha256sum/shasum，无法校验产物完整性"
  fi
  rm -f "$TMP_SUMS"
  log_ok "校验和通过"
else
  log_warn "未提供 SHA256SUMS.txt，跳过完整性校验"
fi

# ---------- 2. 停旧实例（单机器人仅允许一个长连接）----------
if [[ -f "$DIR/scripts/ops/service.sh" ]]; then
  log_info "停止旧实例（避免长连接争抢）…"
  # 用 bash 显式解释执行，避免 sdist 解压后丢失可执行位导致 Permission denied（126）
  bash "$DIR/scripts/ops/service.sh" stop --dir "$DIR" --service-manager "$SERVICE_MANAGER" || true
fi

# ---------- 3. 解压安装（保留 .env 与 data）----------
PKG_NAME="$(basename "$PKG" .tar.gz)"
EXTRACT_PARENT="$(to_posix_path "$(dirname "$DIR")")"
mkdir -p "$EXTRACT_PARENT"
log_info "解压到 $DIR …"
tar -xzf "$PKG" -C "$EXTRACT_PARENT" || die "解压失败: $PKG → $EXTRACT_PARENT"
EXTRACTED="$EXTRACT_PARENT/$PKG_NAME"
[[ -d "$EXTRACTED" ]] || die "解压后未找到目录: $EXTRACTED"

if [[ -f "$DIR/.env" ]]; then cp "$DIR/.env" "$EXTRACTED/.env"; fi
[[ -d "$DIR/data" ]] && cp -r "$DIR/data" "$EXTRACTED/data" 2>/dev/null || true
rm -rf "$DIR"
mv "$EXTRACTED" "$DIR"
# Windows 上构建的 sdist 可能带 CRLF 行尾；Linux 下 bash 会把 "pipefail\r" 判为非法选项
# （报 set: pipefail: invalid option name），因此解压后统一把脚本/配置转回 LF。
find "$DIR" -type f \( -name '*.sh' -o -name '*.py' -o -name '*.toml' -o -name '*.yml' -o -name '*.yaml' -o -name '*.txt' -o -name '*.md' -o -name '.env*' \) \
  -exec sed -i 's/\r$//' {} + 2>/dev/null || true
# sdist 解压可能不保留可执行位，统一补上（stop/start 虽已用 bash 调用，此处再兜一层）
find "$DIR/scripts" -name '*.sh' -exec chmod +x {} + 2>/dev/null || true
log_ok "代码就位于 $DIR"
cd "$DIR"

# ---------- 4. 环境与依赖（Rust 二进制自包含，无需 Python/uv）----------
log_ok "Rust 二进制自包含，无需额外依赖"

# ---------- 5. .env ----------
if [[ ! -f "$DIR/.env" ]]; then
  if [[ -f "$DIR/.env.example" ]]; then
    cp "$DIR/.env.example" "$DIR/.env"
    chmod 600 "$DIR/.env"
  else
    die "缺少 .env 且无 .env.example 可生成，请手工创建 $DIR/.env"
  fi
  log_err "已生成 $DIR/.env，但仍是占位值。"
  log_err "请填写真实配置后启动："
  log_err "  $DIR/scripts/ops/service.sh start --dir $DIR --service-manager $SERVICE_MANAGER"
  exit 2
fi
chmod 600 "$DIR/.env"

PORT="$(env_get "$DIR/.env" WSYS_PORT "7711")"
validate_port "$PORT"

MISSING=()
# wsys 服务无必填密钥（可选 --bind 控制绑定地址，可选 --allow-write 控制写权限）
[[ -n "$(env_get "$DIR/.env" WSYS_BIND_ADDR '')" ]] || MISSING+=("WSYS_BIND_ADDR 可选（默认 127.0.0.1）")
if (( ${#MISSING[@]} > 0 )); then
  log_warn ".env 提示: ${MISSING[*]}（不影响启动，可后续调整）"
fi

DATA_DIR="$(env_get "$DIR/.env" WSYS_DATA_DIR "${DIR}/data")"
mkdir -p "$DATA_DIR"
NGINX_ROOT_PATH="$(env_get "$DIR/.env" NGINX_ROOT_PATH '')"
validate_nginx_root_path "$NGINX_ROOT_PATH"
[[ -n "$NGINX_ROOT_PATH" ]] && log_info "已启用 nginx 反代前缀: $NGINX_ROOT_PATH（外部 /api/health → ${NGINX_ROOT_PATH}/api/health）"
log_ok "配置校验通过 | 端口: $PORT"

# ---------- 5.5 自动降级：目标机无 systemctl 时 systemd → nohup ----------
if [[ "$SERVICE_MANAGER" == "systemd" ]] && ! has_cmd systemctl; then
  log_warn "目标机无 systemctl，SERVICE_MANAGER 从 systemd 自动降级为 nohup"
  SERVICE_MANAGER="nohup"
fi

# ---------- 6. 启动与健康检查 ----------
log_info "启动服务…"
# 同样用 bash 解释执行，不依赖文件可执行位
bash "$DIR/scripts/ops/service.sh" start --dir "$DIR" --service-manager "$SERVICE_MANAGER"

log_info "等待健康检查 (最多 40s)…"
if BODY="$(wait_health "$PORT" 40)"; then
  log_ok "部署成功 ${VERSION:+($VERSION)}: $BODY"
  if [[ -n "$NGINX_ROOT_PATH" ]]; then
    log_ok "直连地址 → http://127.0.0.1:${PORT}/api/health ｜ 反代前缀 → <nginx入口>${NGINX_ROOT_PATH}/api/health（send/callback 同前缀）"
  else
    log_ok "健康地址 → http://127.0.0.1:${PORT}/api/health"
  fi
else
  log_err "健康检查失败。排查："
  log_err "  $DIR/scripts/ops/service.sh logs --dir $DIR --service-manager $SERVICE_MANAGER"
  exit 1
fi

