#!/usr/bin/env bash
# [TEMPLATE] 本文件是部署套件脚本模板，蓝本经 wecom-bot 项目 8 组合×8 动作全矩阵实战验证。
# [TEMPLATE] 部署专用库（parse_host_spec / parse_deploy_from / expand_deploy_dir / guard_dir / build_sdist / 卸载族）。
# [TEMPLATE] 定制点：build_sdist 换项目打包方式（npm pack / go build archive / 直接 tar 源码）；
# [TEMPLATE] guard_dir 拒绝清单按目标 OS 调整；release 下载段按发布渠道（GitHub Releases 为默认实现）。
# 部署专用辅助函数：供 deploy-remote.sh / deploy-docker.sh 共用。
# 需先 source common.sh（依赖 log_*/pick_python/make_tmpdir/to_posix_path/env_get 等）。

# 解析 [user@]host[:port] → 设置全局 HOST / SSH_USER / SSH_PORT
parse_host_spec() {
  local spec="$1" user="" host="" port=""
  if [[ "$spec" == *@* ]]; then user="${spec%%@*}"; spec="${spec#*@}"; fi
  if [[ "$spec" == *:* ]]; then
    host="${spec%%:*}"; port="${spec##*:}"
    [[ "$port" =~ ^[0-9]+$ ]] || die "--deploy-host 端口不合法: $port（$1）"
    (( port >= 1 && port <= 65535 )) || die "--deploy-host 端口超出范围(1-65535): $port（$1）"
  else
    host="$spec"
  fi
  [[ -n "$host" ]] || die "--deploy-host 主机为空: $1"
  HOST="$host"
  [[ -n "$user" ]] && SSH_USER="$user"
  [[ -n "$port" ]] && SSH_PORT="$port"
  return 0
}

# 从 GitHub URL 解析 owner/repo（去掉 https://、github.com/、/releases、/tree、.git、尾部 /）
parse_github_repo() {
  local u="$1"
  u="$(printf '%s' "$u" | sed -E 's#^https?://##; s#^github\.com/##; s#/releases/.*$##; s#/tag/.*$##; s#/tree/.*$##; s#\.git$##; s#/+$##')"
  local owner="${u%%/*}" repo="${u##*/}"
  [[ -n "$owner" && -n "$repo" && "$repo" != "$owner" ]] \
    || die "无法从 URL 解析 owner/repo: $1（请使用完整仓库 URL，如 https://github.com/athronix/my-wecom-bot）"
  printf '%s/%s' "$owner" "$repo"
}

# 解析 DEPLOY_FROM → 设置全局 SRC / REPO_URL / REPO / LOCAL_DIR
#   local-repo | local-repo:./ | local-repo:<path>  → SRC=local；<path> 为项目 repo 目录，
#            相对路径基于 PROJECT_ROOT 解析，缺省 ./（即当前工程根）
#   github-repo:URL                                 → SRC=repo
#   github-release:URL                              → SRC=release（REPO 自 URL 解析）
parse_deploy_from() {
  local from="$1"
  LOCAL_DIR="$PROJECT_ROOT"
  REPO_URL=""
  case "$from" in
    local-repo|local-repo:)
      SRC=local ;;
    local-repo:*)
      SRC=local
      local p="${from#local-repo:}"
      [[ -n "$p" ]] || p="."
      if [[ "$p" != /* && ! "$p" =~ ^[A-Za-z]:[/\\] && ! "$p" =~ ^[A-Za-z]:\\\\ ]]; then
        p="$PROJECT_ROOT/$p"       # 相对路径基于工程根
      fi
      LOCAL_DIR="$(cd "$p" 2>/dev/null && pwd)" \
        || die "DEPLOY_FROM 的 local-repo 路径不存在: ${from#local-repo:}（解析为 $p）"
      [[ -f "$LOCAL_DIR/Cargo.toml" ]] \
        || die "local-repo 路径不是项目 repo（缺 Cargo.toml）: $LOCAL_DIR"
      ;;
    github-repo:*)     SRC=repo;    REPO_URL="${from#github-repo:}" ;;
    github-release:*)  SRC=release; REPO_URL="${from#github-release:}"; REPO="$(parse_github_repo "$REPO_URL")" ;;
    *) die "DEPLOY_FROM 不合法: $from（应为 local-repo[:<path>] | github-repo:URL | github-release:URL）" ;;
  esac
}

# 安装目录 DEPLOY_DIR 的 ~ 展开（本地 $HOME；远程在目标机解析其 $HOME）。
# 远程模式必须在 SSH_MODE 解析且 ssh 连通检查之后调用。
expand_deploy_dir() {
  [[ "$DIR" == "~" || "$DIR" == "~/"* ]] || return 0
  if (( SSH_MODE == 1 )); then
    local rh; rh="$(ssh_exec 'echo "$HOME"' 2>/dev/null | tr -d '\r' | tail -1)"
    [[ -n "$rh" ]] || die "无法在目标机解析 HOME 目录以展开 DEPLOY_DIR: $DIR"
    DIR="${rh}${DIR#\~}"
    log_info "DEPLOY_DIR 已在目标机展开: $DIR"
  else
    DIR="${HOME}${DIR#\~}"
    log_info "DEPLOY_DIR 已展开: $DIR"
  fi
}

# 在 src_dir 构建发布包 → 返回其路径（输出到 out_dir）
# wsys 项目：优先用预构建二进制；无 cargo 时从 Windows 宿主机复制
build_sdist() {
  local src_dir="$1" out_dir="$2"
  local bin=""

  # 1. 优先：查找预构建二进制（Windows 宿主机 target-build/release/wsys.exe）
  for _c in "$src_dir/target-build/release/wsys.exe" "$src_dir/target/release/wsys.exe" \
            "$src_dir/target-build/release/wsys" "$src_dir/target/release/wsys"; do
    if [[ -f "$_c" ]]; then bin="$_c"; break; fi
  done

  if [[ -n "$bin" ]]; then
    log_info "使用预构建二进制: $bin"
  elif has_cmd cargo; then
    # 2. 次选：从源码构建
    log_info "从 $src_dir 构建 Rust 发布包…"
    local cargo_dir="$src_dir/target-deploy"
    ( cd "$src_dir" && CARGO_TARGET_DIR="$cargo_dir" cargo build --release -p wsys >/dev/null 2>&1 ) \
      || die "cargo build --release 失败: $src_dir"
    bin="$(find "$cargo_dir/release" -maxdepth 1 -name "wsys.exe" -o -name "wsys" 2>/dev/null | head -n1)"
    [[ -n "$bin" ]] || die "构建后未找到 wsys 二进制"
    log_info "构建完成: $bin"
  else
    die "未找到 wsys 二进制且无 cargo。请先在 Windows 宿主机构建（cargo build --release -p wsys）或安装 Rust 工具链"
  fi

  # 打包：二进制（内嵌 Web UI：assets/app.html + report.html）+ 部署脚本 + .env.example
  # 包内结构：wsys-<version>/
  #   ├── wsys.exe
  #   ├── scripts/deploy/ + scripts/ops/ + scripts/lib/
  #   └── .env.example
  # 读应用 crate 的版本（根 Cargo.toml 的 version 是 vendored MangoDisk 的 2.x，不是本应用的版本）
  local pkg_name="wsys-$(read_version "$src_dir/crates/wsys/Cargo.toml")"
  local pkg="$out_dir/${pkg_name}.tar.gz"
  local staging; staging="$out_dir/${pkg_name}"
  rm -rf "$staging"; mkdir -p "$staging"
  cp "$bin" "$staging/"
  # 包含部署脚本（目标机需要 scripts/ops/service.sh 等）
  if [[ -d "$src_dir/scripts" ]]; then
    cp -r "$src_dir/scripts" "$staging/scripts"
  fi
  # 包含 .env.example（首次部署时生成 .env）
  if [[ -f "$src_dir/.env.example" ]]; then
    cp "$src_dir/.env.example" "$staging/.env.example"
  fi
  ( cd "$out_dir" && tar czf "$pkg" "$pkg_name") || die "打包失败"
  rm -rf "$staging"
  printf '%s' "$pkg"
}

# 克隆仓库到 out_dir（私有仓库需 gh 登录或 GITHUB_TOKEN）
git_clone_repo() {
  local url="$1" out_dir="$2"
  local owner; owner="$(parse_github_repo "$url")"
  require_cmd git
  mkdir -p "$out_dir"
  if has_cmd gh && gh auth status >/dev/null 2>&1; then
    gh repo clone "$owner" "$out_dir" || die "gh repo clone 失败: $owner"
  elif [[ -n "${GITHUB_TOKEN:-}" ]]; then
    git clone "https://x-access-token:${GITHUB_TOKEN}@github.com/${owner}.git" "$out_dir" \
      || die "git clone 失败（检查 GITHUB_TOKEN 权限）"
  else
    die "克隆私有仓库需要认证：gh auth login 或 export GITHUB_TOKEN=<token>"
  fi
}

# 从 GitHub Release 下载 sdist + SHA256SUMS 到 outdir，设置全局 PKG / SUMS / RELEASE_TAG
# 依赖全局变量：REPO TAG TAG_DISPLAY
# RELEASE_TAG = 实际解析出的 release tag（含 v 前缀，如 v1.2.3）。latest 必须解析为具体
# release tag——镜像 tag 与 release tag 一致的凭据来源（deploy-docker.sh 消费）。
resolve_release_tag() {
  local t
  if [[ -n "$TAG" ]]; then
    t="v${TAG#v}"   # 防御双前缀：上游约定 TAG 不带 v，输入带 v 也归一
  elif has_cmd gh && gh auth status >/dev/null 2>&1; then
    t="$(gh release view -R "$REPO" --json tagName --jq .tagName 2>/dev/null || true)"
  elif [[ -n "${GITHUB_TOKEN:-}" ]]; then
    t="$(curl -fsS -H "Authorization: Bearer ${GITHUB_TOKEN}" -H "Accept: application/vnd.github+json" \
         "https://api.github.com/repos/${REPO}/releases/latest" 2>/dev/null \
         | grep -oE '"tag_name"[[:space:]]*:[[:space:]]*"[^"]+"' | head -n1 | sed 's/.*: *"//; s/"$//')"
  else
    die "解析 release 版本需要认证：gh auth login 或 export GITHUB_TOKEN=<token>"
  fi
  [[ -n "$t" ]] || die "无法解析 release 具体版本号（repo=$REPO）。检查 release 是否存在、认证是否有效"
  RELEASE_TAG="$t"
  TAG_DISPLAY="$RELEASE_TAG"
  log_info "Release 具体版本: $RELEASE_TAG"
}

obtain_release_assets() {
  local outdir="$1"
  AUTH_MODE="none"
  if has_cmd gh && gh auth status >/dev/null 2>&1; then
    AUTH_MODE="gh"; log_info "使用 gh 认证下载"
  elif [[ -n "${GITHUB_TOKEN:-}" ]]; then
    AUTH_MODE="token"; log_info "使用 GITHUB_TOKEN 下载（token 仅内存使用，不落盘）"
  else
    die "私仓 Release 需要认证。请任选其一：
  1) gh auth login
  2) export GITHUB_TOKEN=<token>   # 需 repo 权限"
  fi

  resolve_release_tag
  log_info "下载 Release 产物（repo=$REPO, 版本=$TAG_DISPLAY）…"
  case "$AUTH_MODE" in
    gh)
      # RELEASE_TAG 已由 resolve_release_tag 定死具体版本，直接按 tag 下载
      # （不再走 latest+pattern 分支，避免"下载 latest"与"镜像 tag"两条解析漂移）
      gh release download "$RELEASE_TAG" -R "$REPO" -D "$outdir" 2>&1 | tail -n 3
      ;;
    token)
      local api="https://api.github.com/repos/${REPO}/releases/tags/${RELEASE_TAG}"
      local assets
      assets="$(curl -fsS -H "Authorization: Bearer ${GITHUB_TOKEN}" -H "Accept: application/vnd.github+json" "$api" \
                | grep -oE '"browser_download_url"[[:space:]]*:[[:space:]]*"[^"]+"' | sed 's/.*: *"//; s/"$//')"
      [[ -n "$assets" ]] || die "未找到 release assets（版本: $TAG_DISPLAY）"
      while IFS= read -r url; do
        [[ -n "$url" ]] || continue
        curl -fsSL -H "Authorization: Bearer ${GITHUB_TOKEN}" -H "Accept: application/octet-stream" \
             -o "$outdir/$(basename "$url")" "$url"
        log_info "已下载: $(basename "$url")"
      done <<< "$assets"
      ;;
  esac

  PKG="$(to_posix_path "$(find "$outdir" -maxdepth 1 -name "*.tar.gz" | head -n1)")"
  SUMS="$(to_posix_path "$(find "$outdir" -maxdepth 1 -name "SHA256SUMS.txt" | head -n1)")"
  [[ -n "$PKG" ]] || die "未下载到 sdist（*.tar.gz）。Release 必须包含 sdist 才能独立部署。"
  [[ -n "$SUMS" ]] || log_warn "未找到 SHA256SUMS.txt，跳过完整性校验（建议补上）"

  if [[ -n "$SUMS" ]]; then
    log_info "校验 SHA256…"
    if [[ ! -f "$outdir/SHA256SUMS.txt" ]]; then cp "$SUMS" "$outdir/SHA256SUMS.txt"; fi
    # Release 的 SHA256SUMS.txt 可能含 wheel 等我们未下载的产物；只校验本地实际存在
    # Release 的 SHA256SUMS.txt 可能含 wheel 等我们未下载的产物；只校验本地实际存在
    # 的文件，缺失条目跳过，避免 "FAILED open or read" 误报导致中止。
    local check_list="$outdir/.sha256-present.txt"
    : > "$check_list"
    while IFS= read -r line; do
      [[ -n "$line" ]] || continue
      local fname; fname="$(printf '%s' "$line" | sed -E 's/^[0-9a-fA-F]{64}[[:space:]]+[ *]?//')"
      [[ -f "$outdir/$fname" ]] && printf '%s\n' "$line" >> "$check_list"
    done < "$outdir/SHA256SUMS.txt"
    if [[ -s "$check_list" ]]; then
      if has_cmd sha256sum; then
        ( cd "$outdir" && sha256sum -c .sha256-present.txt ) || die "校验和不匹配，产物可能被篡改或下载不完整，已中止"
      elif has_cmd shasum; then
        ( cd "$outdir" && shasum -a 256 -c .sha256-present.txt ) || die "校验和不匹配，已中止"
      else
        die "本机缺少 sha256sum/shasum，无法校验产物完整性"
      fi
      log_ok "校验和通过"
    else
      log_warn "SHA256SUMS.txt 中无可本地校验的文件，跳过校验"
    fi
  fi
}

# 远程健康等待：在目标机本地 curl /api/health（依赖全局 SSH_USER/HOST/SSH_PORT 与 ssh_exec）。
# 成功时把响应体打印到 stdout 并返回 0；超时返回 1。
# 说明：远程 docker 之前只打印「部署完成」而不校验，属于假成功；这里补上硬门槛。
wait_health_remote() {
  local port="${1:-8080}" max="${2:-60}" i=0 body=""
  while (( i < max )); do
    body="$(ssh_exec "curl -fsS --noproxy '*' --max-time 5 http://127.0.0.1:${port}/api/health" 2>/dev/null || true)"
    if [[ -n "$body" ]]; then printf '%s' "$body"; return 0; fi
    sleep 2; i=$(( i + 2 ))
  done
  return 1
}

# ============================================================
# 卸载辅助（host / docker 共用）
# ============================================================

# 拒绝卸载危险根路径：仅当 DIR 本身是一级系统/盘根时才拒绝，
# 其子目录（如 /opt/wecom-bot、/tmp/wb-test、C:\wecom-bot）一律放行。
# 返回 0 = 安全可卸载；返回 1 = 拒绝。
# 注意：此处不做 to_posix_path 转换——Git Bash 会把 C:\ 翻成 /c/，反而让拒绝失效。
guard_dir() {
  local d="$1"
  [[ -n "$d" ]] || return 1
  d="${d%/}"                                   # 去尾斜杠
  case "$d" in
    /|/opt|/usr|/etc|/var|/home|/root|/tmp|/bin|/sbin|/lib|/srv|/mnt|/media|/Applications|/System|/private|/Users|/cygdrive)
      return 1 ;;
  esac
  # Windows 盘根（含 C:\ C:/ C: 以及 Git Bash 的 /c /c/ 形式）
  [[ "$d" =~ ^[A-Za-z]:[\\/]?$ ]] && return 1
  [[ "$d" =~ ^/[a-z]$ ]] && return 1
  [[ "$d" =~ ^/[a-z]/?$ ]] && return 1
  return 0
}

# 生成「删除安装目录」的 shell 片段（本地执行用；远程用 ssh_exec 包裹同样内容）。
# 默认整目录删除；--keep-data 时仅删除代码/venv/运行产物，保留 .env 与 data/。
# 用法: build_rm_cmd "$DIR" "$KEEP_DATA"
build_rm_cmd() {
  local d="$1" keep="${2:-0}"
  if (( keep == 1 )); then
    printf "cd %q && find . -mindepth 1 -maxdepth 1 ! -name '.env' ! -name 'data' -exec rm -rf {} + && echo 'KEPT .env/data, removed the rest'" "$d"
  else
    printf "rm -rf %q && echo 'REMOVED %q'" "$d" "$d"
  fi
}

# 删除安装目录（带重试）：Windows 上若仍有进程把该目录当 CWD，rm 会先报
# "Device or resource busy"，给几点缓冲重试通常即可成功（停服逻辑已先 taskkill）。
rm_dir_retry() {
  local d="$1" keep="${2:-0}" i
  for i in 1 2 3 4 5; do
    if eval "$(build_rm_cmd "$d" "$keep")" >/dev/null 2>&1; then return 0; fi
    sleep 1
  done
  log_warn "rm 多次重试仍失败，最后再尝试一次并暴露错误"
  eval "$(build_rm_cmd "$d" "$keep")"
}

# host 模式卸载：停服 → 删除安装目录（本地或经 SSH 远程）。
# 依赖全局：DIR SSH_MODE SSH_USER HOST SERVICE_MANAGER KEEP_DATA DRY_RUN UNINSTALL_YES
uninstall_host() {
  guard_dir "$DIR" || die "拒绝卸载危险/根路径: $DIR（请指定具体子目录，如 /opt/wecom-bot）"
  if (( DRY_RUN == 1 )); then
    log_info "[dry-run] host 卸载将：停止服务($SERVICE_MANAGER) 并删除 $DIR$( (( KEEP_DATA == 1 )) && echo '（保留 .env/data）')"
    return 0
  fi
  (( UNINSTALL_YES == 1 )) || die "卸载将删除 $DIR，请显式加 --yes 确认（或 --dry-run 预览）"

  # 1) 停服（容错，找不到服务脚本或停不掉都不阻断卸载）
  if (( SSH_MODE == 1 )); then
    log_info "远程停止服务…"
    ssh_exec "bash '$DIR/scripts/ops/service.sh' stop --dir '$DIR' --service-manager '$SERVICE_MANAGER' >/dev/null 2>&1 || true"
  elif [[ -x "$DIR/scripts/ops/service.sh" ]]; then
    log_info "停止服务…"
    "$DIR/scripts/ops/service.sh" stop --dir "$DIR" --service-manager "$SERVICE_MANAGER" >/dev/null 2>&1 || true
  fi

  # 2) 删除
  local rmcmd; rmcmd="$(build_rm_cmd "$DIR" "$KEEP_DATA")"
  if (( SSH_MODE == 1 )); then
    log_info "远程删除 $DIR …"
    ssh_exec "$rmcmd"
  else
    log_info "删除 $DIR …"
    rm_dir_retry "$DIR" "$KEEP_DATA"
  fi
  log_ok "host 卸载完成: $DIR"
}

# docker 模式卸载：compose down -v → 删除构建上下文目录（本地或经 SSH 远程）。
uninstall_docker() {
  guard_dir "$DIR" || die "拒绝卸载危险/根路径: $DIR（请指定具体子目录，如 /opt/wecom-bot）"
  if (( DRY_RUN == 1 )); then
    log_info "[dry-run] docker 卸载将：compose down -v 并删除 $DIR$( (( KEEP_DATA == 1 )) && echo '（保留 .env/data）')"
    return 0
  fi
  (( UNINSTALL_YES == 1 )) || die "卸载将删除 $DIR，请显式加 --yes 确认（或 --dry-run 预览）"

  # 编排工作目录：本地源码构建时是 PROJECT_ROOT（不是 $DIR），必须分开处理
  local cdir="${COMPOSE_DIR:-$DIR}"
  local cmp="docker compose"
  local down_rc=0
  if (( SSH_MODE == 1 )); then
    log_info "远程 compose down -v …"
    ssh_exec "cd '$cdir' >/dev/null 2>&1 && $cmp down -v >/dev/null 2>&1" || down_rc=$?
  else
    require_cmd docker
    if docker compose version >/dev/null 2>&1; then cmp="docker compose"; elif has_cmd docker-compose; then cmp="docker-compose"; fi
    log_info "本地 compose down -v（目录 $cdir）…"
    ( cd "$cdir" >/dev/null 2>&1 && $cmp down -v ) >/dev/null 2>&1 || down_rc=$?
  fi
  (( down_rc == 0 )) || log_warn "compose down 返回 $down_rc（编排目录可能已不存在），继续按容器名兜底清理"

  # 兜底：compose down 只移除同一 project 的容器。固定 container_name 的残留
  # （卸载时来源推断与部署时不一致、编排目录被替换/删除等）不会被 down 删掉，
  # 否则会出现「卸载完成」但旧容器仍占用端口的假成功。
  # 注意：远程模式的编排目录在目标机上，控制机本地读它必然失败——grep 非零退出码
  # 会经 pipefail + set -e 中止脚本（实测静默退出）。远程必须在目标机上读并删。
  if (( SSH_MODE == 1 )); then
    ssh_exec "cd '$cdir' >/dev/null 2>&1 || true; \
      c=\$(docker compose config 2>/dev/null | awk '/container_name:/{print \$2; exit}'); \
      docker rm -f \"\${c:-wecom-bot}\" >/dev/null 2>&1 || true" >/dev/null 2>&1 || true
  else
    local cname
    cname="$(grep -E '^[[:space:]]*container_name:' "$cdir/docker-compose.yml" 2>/dev/null \
             | head -1 | awk '{print $2}' | tr -d "\"'\r" || true)"
    cname="${cname:-wecom-bot}"
    docker rm -f "$cname" >/dev/null 2>&1 || true
  fi

  # 安全阀：若编排目录就是源码 repo 目录（本地源码直接构建，含 local-repo:<path> 指定的其它 repo），
  # 只 down 容器，绝不删除工程源码目录本身
  local srcdir="${LOCAL_DIR:-${PROJECT_ROOT:-}}"
  if [[ -n "$srcdir" ]] && \
     [[ "$(cd "$cdir" 2>/dev/null && pwd)" == "$(cd "$srcdir" 2>/dev/null && pwd)" ]]; then
    log_ok "docker 卸载完成（构建上下文为源码目录，已保留 $srcdir，仅移除容器）"
    return 0
  fi

  local rmcmd; rmcmd="$(build_rm_cmd "$DIR" "$KEEP_DATA")"
  if (( SSH_MODE == 1 )); then
    log_info "远程删除 $DIR …"
    ssh_exec "$rmcmd"
  else
    log_info "删除 $DIR …"
    rm_dir_retry "$DIR" "$KEEP_DATA"
  fi
  log_ok "docker 卸载完成: $DIR"
}

