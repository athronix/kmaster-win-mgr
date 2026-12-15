/**
 * wsys REST API 客户端。
 *
 * 通过配置的 baseUrl + token 访问 wsys serve 的 REST API。
 * 所有请求走 X-WSYS-Token 头。
 */

const DEFAULT_BASE_URL = 'http://127.0.0.1:7711'

/** 从 localStorage 读取配置，或返回默认值。 */
export function loadConfig() {
  const saved = localStorage.getItem('wsys_config')
  if (saved) {
    try {
      return JSON.parse(saved)
    } catch {
      // 忽略解析错误，返回默认
    }
  }
  return { baseUrl: DEFAULT_BASE_URL, token: '' }
}

/** 保存配置到 localStorage。 */
export function saveConfig(config) {
  localStorage.setItem('wsys_config', JSON.stringify(config))
}

/** 执行 API 请求。 */
async function request(config, method, path, body) {
  try {
    const url = `${config.baseUrl}${path}`
    const headers = {
      'Content-Type': 'application/json',
    }
    if (config.token) {
      headers['X-WSYS-Token'] = config.token
    }

    const resp = await fetch(url, {
      method,
      headers,
      body: body ? JSON.stringify(body) : undefined,
    })

    if (!resp.ok) {
      const text = await resp.text()
      let errorCode = 'E_INTERNAL'
      let message = text
      try {
        const parsed = JSON.parse(text)
        errorCode = parsed.error?.code || 'E_INTERNAL'
        message = parsed.error?.message || text
      } catch {
        // 非 JSON 响应，用原始文本
      }
      return { ok: false, errorCode, message }
    }

    const json = await resp.json()
    return { ok: true, data: json }
  } catch (err) {
    return {
      ok: false,
      errorCode: 'E_NETWORK',
      message: err instanceof Error ? err.message : String(err),
    }
  }
}

/** 获取健康检查。 */
export function health(config) {
  return request(config, 'GET', '/api/health')
}

/** 获取服务状态。 */
export function status(config) {
  return request(config, 'GET', '/status')
}

/** 获取动作目录。 */
export function actions(config) {
  return request(config, 'GET', '/api/actions')
}

/** 获取页面列表。 */
export function pages(config) {
  return request(config, 'GET', '/api/pages')
}

/** 获取单个页面详情。 */
export function pageDetail(config, pageId) {
  return request(config, 'GET', `/api/page/${pageId}`)
}

/** 创建审批单。 */
export function createApproval(config, pageId, actionId, itemIds) {
  return request(config, 'POST', '/api/approval', {
    pageId,
    actionId,
    itemIds,
  })
}

/** 批准/拒绝审批单。 */
export function decideApproval(config, approvalId, decision, typedText) {
  return request(config, 'POST', `/api/approval/${approvalId}/decide`, {
    decision,
    typedText,
  })
}

/** 触发执行。 */
export function execute(config, pageId, actionId, itemIds, approvalId, dryRun) {
  return request(config, 'POST', '/api/execute', {
    pageId,
    actionId,
    itemIds,
    approvalId,
    dryRun,
  })
}

/** 轮询执行进度。 */
export function progress(config, jobId) {
  return request(config, 'GET', `/api/progress/${jobId}`)
}

/** 调用工具生成新页面。 */
export function callTool(config, toolName, args) {
  return request(config, 'POST', '/api/tool', {
    tool: toolName,
    args,
  })
}
