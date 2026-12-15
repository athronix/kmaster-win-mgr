<script setup>
import { ref, computed, onMounted, watch } from 'vue'
import * as api from './api'

// ── 配置 ──
const config = ref(api.loadConfig())
const showConfig = ref(false)

function saveConfig() {
  api.saveConfig(config.value)
  showConfig.value = false
  refreshAll()
}

// ── 连接状态 ──
const healthData = ref(null)
const healthError = ref(null)
const connected = computed(() => healthData.value !== null && !healthError.value)

async function checkHealth() {
  healthData.value = null
  healthError.value = null
  const res = await api.health(config.value)
  if (res.ok) {
    healthData.value = res.data
  } else {
    healthError.value = res.message
  }
}

// ── 页面列表 ──
const pagesList = ref([])
const selectedPageId = ref(null)
const pageDetailData = ref(null)
const loadingPage = ref(false)

async function refreshPages() {
  const res = await api.pages(config.value)
  if (res.ok) {
    pagesList.value = res.data || []
  }
}

async function loadPage(pageId) {
  selectedPageId.value = pageId
  loadingPage.value = true
  pageDetailData.value = null
  const res = await api.pageDetail(config.value, pageId)
  if (res.ok) {
    pageDetailData.value = res.data
  }
  loadingPage.value = false
}

// ── 勾选状态 ──
const selectedItems = ref(new Set())

function toggleItem(itemId) {
  if (selectedItems.value.has(itemId)) {
    selectedItems.value.delete(itemId)
  } else {
    selectedItems.value.add(itemId)
  }
  // 触发响应式更新
  selectedItems.value = new Set(selectedItems.value)
}

function selectAll() {
  if (!pageDetailData.value) return
  const allIds = pageDetailData.value.sections
    ?.flatMap((s) => (s.items || []).map((i) => i.id))
    .filter((id) => !id.startsWith('detail:')) || []
  selectedItems.value = new Set(allIds)
}

function clearSelection() {
  selectedItems.value = new Set()
}

const selectedCount = computed(() => selectedItems.value.size)

// ── 动作执行 ──
const executing = ref(false)
const executionResult = ref(null)
const executionProgress = ref(null)
const showApprovalModal = ref(false)
const approvalData = ref(null)
const typedText = ref('')

const availableActions = computed(() => {
  if (!pageDetailData.value?.actions) return []
  return Object.entries(pageDetailData.value.actions).map(([id, def]) => ({
    id,
    ...def,
  }))
})

async function startExecution(actionId, dryRun = false) {
  if (!selectedPageId.value || selectedItems.value.size === 0) return

  // 先创建审批单
  const itemIds = Array.from(selectedItems.value)
  const apvRes = await api.createApproval(
    config.value,
    selectedPageId.value,
    actionId,
    itemIds,
  )
  if (!apvRes.ok) {
    executionResult.value = { error: apvRes.message }
    return
  }

  approvalData.value = apvRes.data

  // 非演练需要用户确认
  if (!dryRun) {
    showApprovalModal.value = true
    return
  }

  // 演练直接执行
  await doExecute(actionId, itemIds, apvRes.data.approvalId, true)
}

async function confirmApproval() {
  showApprovalModal.value = false
  if (!approvalData.value) return

  const decisionRes = await api.decideApproval(
    config.value,
    approvalData.value.approvalId,
    'approve',
    typedText.value || undefined,
  )
  if (!decisionRes.ok) {
    executionResult.value = { error: decisionRes.message }
    return
  }

  // 执行
  const itemIds = Array.from(selectedItems.value)
  await doExecute(
    approvalData.value.actionId,
    itemIds,
    approvalData.value.approvalId,
    false,
  )
}

async function doExecute(actionId, itemIds, approvalId, dryRun) {
  executing.value = true
  executionResult.value = null
  executionProgress.value = null

  const execRes = await api.execute(
    config.value,
    selectedPageId.value,
    actionId,
    itemIds,
    approvalId,
    dryRun,
  )
  if (!execRes.ok) {
    executionResult.value = { error: execRes.message }
    executing.value = false
    return
  }

  const jobId = execRes.data?.jobId
  if (!jobId) {
    executionResult.value = execRes.data
    executing.value = false
    return
  }

  // 轮询进度
  await pollProgress(jobId)
  executing.value = false
}

async function pollProgress(jobId) {
  const interval = 250
  while (true) {
    const res = await api.progress(config.value, jobId)
    if (!res.ok) {
      executionResult.value = { error: res.message }
      return
    }
    executionProgress.value = res.data
    if (res.data?.state === 'done' || res.data?.state === 'failed') {
      executionResult.value = res.data
      return
    }
    await new Promise((r) => setTimeout(r, interval))
  }
}

// ── 刷新 ──
async function refreshAll() {
  await checkHealth()
  await refreshPages()
}

onMounted(() => {
  refreshAll()
})

watch(config, () => {
  refreshAll()
})
</script>

<template>
  <div class="layout">
    <!-- 侧边栏 -->
    <aside class="sidebar">
      <div class="sidebar-header">
        <div class="sidebar-title">win-systemmgr-mcp</div>
        <div class="sidebar-subtitle">管理台</div>
      </div>
      <nav class="sidebar-nav">
        <button
          class="nav-item"
          :class="{ active: !selectedPageId }"
          @click="selectedPageId = null; pageDetailData = null"
        >
          连接状态
        </button>
        <button
          class="nav-item"
          :class="{ active: selectedPageId === null && pagesList.length > 0 }"
          @click="selectedPageId = null; refreshPages()"
        >
          页面列表
        </button>
        <button class="nav-item" @click="showConfig = true">
          配置
        </button>
      </nav>
    </aside>

    <!-- 主区域 -->
    <main class="main">
      <!-- 连接状态视图 -->
      <div v-if="!selectedPageId">
        <!-- 连接状态卡片 -->
        <div class="card">
          <div class="card-title">连接状态</div>
          <div v-if="connected" class="status-row">
            <span class="status-dot status-ok"></span>
            <span>已连接</span>
            <span style="margin-left: 12px; color: var(--text-secondary)">
              {{ healthData?.version || '未知版本' }} · PID {{ healthData?.pid || '?' }}
            </span>
          </div>
          <div v-else class="status-row">
            <span class="status-dot status-fail"></span>
            <span>未连接</span>
            <span style="margin-left: 12px; color: var(--text-secondary)">
              {{ healthError || '请检查服务是否运行' }}
            </span>
          </div>
        </div>

        <!-- 页面列表 -->
        <div class="card">
          <div class="card-title">
            结果页（{{ pagesList.length }}）
            <button class="btn" style="float: right" @click="refreshPages">刷新</button>
          </div>
          <div v-if="pagesList.length === 0" class="empty-state">
            暂无结果页，请先通过 MCP 工具或 CLI 生成
          </div>
          <table v-else class="table">
            <thead>
              <tr>
                <th>标题</th>
                <th>域</th>
                <th>条目数</th>
                <th>时间</th>
                <th></th>
              </tr>
            </thead>
            <tbody>
              <tr v-for="p in pagesList" :key="p.pageId">
                <td>{{ p.title || p.pageId }}</td>
                <td>{{ p.domain }}</td>
                <td>{{ p.itemCount }}</td>
                <td>{{ p.createdAt || '?' }}</td>
                <td>
                  <button class="btn" @click="loadPage(p.pageId)">查看</button>
                </td>
              </tr>
            </tbody>
          </table>
        </div>
      </div>

      <!-- 页面详情视图 -->
      <div v-else>
        <div class="card">
          <div class="card-title">
            {{ pageDetailData?.title || '页面详情' }}
            <button class="btn" style="float: right" @click="selectedPageId = null">
              返回
            </button>
          </div>
          <div v-if="pageDetailData?.subtitle" style="color: var(--text-secondary); margin-bottom: 12px">
            {{ pageDetailData.subtitle }}
          </div>
          <div v-if="loadingPage">加载中...</div>
          <div v-else-if="!pageDetailData" class="empty-state">页面不存在或已过期</div>
          <div v-else>
            <!-- 摘要卡片 -->
            <div v-if="pageDetailData.summary?.length" style="display: flex; gap: 12px; margin-bottom: 16px; flex-wrap: wrap">
              <div
                v-for="s in pageDetailData.summary"
                :key="s.key"
                class="card"
                style="margin-bottom: 0; padding: 12px 16px; min-width: 120px"
              >
                <div style="font-size: 12px; color: var(--text-secondary)">{{ s.label }}</div>
                <div style="font-size: 18px; font-weight: 600" :class="`tier-${s.tier || 'gray'}`">
                  {{ s.value }}
                </div>
              </div>
            </div>

            <!-- 警告 -->
            <div v-if="pageDetailData.warnings?.length" style="margin-bottom: 16px">
              <div
                v-for="(w, i) in pageDetailData.warnings"
                :key="i"
                class="card"
                style="border-color: var(--warning); background: #fffbeb"
              >
                ⚠ {{ w.message || w.code }}
              </div>
            </div>

            <!-- 动作栏 -->
            <div class="card" v-if="availableActions.length">
              <div style="display: flex; align-items: center; gap: 12px; flex-wrap: wrap">
                <span style="color: var(--text-secondary)">已选 {{ selectedCount }} 项</span>
                <button class="btn" @click="selectAll" :disabled="!pageDetailData">全选</button>
                <button class="btn" @click="clearSelection">清空</button>
                <div style="flex: 1"></div>
                <button
                  v-for="a in availableActions"
                  :key="a.id"
                  class="btn"
                  :class="a.level && a.level >= 'L7' ? 'btn-danger' : 'btn-primary'"
                  :disabled="selectedCount === 0 || executing"
                  @click="startExecution(a.id, false)"
                >
                  {{ a.label || a.id }}
                </button>
                <button
                  class="btn"
                  :disabled="selectedCount === 0 || executing"
                  @click="startExecution(availableActions[0]?.id, true)"
                  v-if="availableActions.length"
                >
                  演练
                </button>
              </div>
            </div>

            <!-- 分区列表 -->
            <div v-for="section in pageDetailData.sections" :key="section.id" class="card">
              <div class="card-title">
                <span :class="`tier-${section.tier || 'gray'}`">{{ section.title }}</span>
                <span style="color: var(--text-secondary); font-weight: 400; font-size: 12px; margin-left: 8px">
                  {{ section.items?.length || 0 }} 项
                </span>
              </div>
              <table class="table">
                <thead>
                  <tr>
                    <th style="width: 32px"></th>
                    <th>名称</th>
                    <th>详情</th>
                    <th>标签</th>
                  </tr>
                </thead>
                <tbody>
                  <tr v-for="item in section.items" :key="item.id">
                    <td>
                      <input
                        type="checkbox"
                        class="checkbox"
                        :checked="selectedItems.has(item.id)"
                        :disabled="item.selectable === false"
                        @change="toggleItem(item.id)"
                      />
                    </td>
                    <td>{{ item.name }}</td>
                    <td style="color: var(--text-secondary); font-size: 13px">{{ item.detail || '' }}</td>
                    <td>
                      <span
                        v-for="t in item.tags || []"
                        :key="t.text"
                        class="tag"
                        :class="`tier-${t.tier || 'gray'}`"
                        style="margin-right: 4px"
                      >
                        {{ t.text }}
                      </span>
                    </td>
                  </tr>
                </tbody>
              </table>
            </div>

            <!-- 执行结果 -->
            <div v-if="executing || executionResult || executionProgress" class="card">
              <div class="card-title">执行结果</div>
              <div v-if="executing">
                <div style="margin-bottom: 8px">执行中...</div>
                <div class="progress-bar">
                  <div
                    class="progress-bar-fill"
                    :style="{
                      width: (executionProgress?.total ? (executionProgress.done / executionProgress.total * 100) : 0) + '%'
                    }"
                  ></div>
                </div>
                <div style="font-size: 12px; color: var(--text-secondary); margin-top: 4px">
                  {{ executionProgress?.done || 0 }} / {{ executionProgress?.total || 0 }}
                </div>
              </div>
              <div v-else-if="executionResult?.error" style="color: var(--danger)">
                错误：{{ executionResult.error }}
              </div>
              <div v-else-if="executionResult?.results" style="font-size: 13px">
                <div v-for="r in executionResult.results" :key="r.itemId" style="margin-bottom: 4px">
                  <span class="status-dot" :class="r.ok ? 'status-ok' : 'status-fail'"></span>
                  {{ r.name }} — {{ r.message }}
                </div>
              </div>
            </div>
          </div>
        </div>
      </div>
    </main>

    <!-- 配置弹窗 -->
    <div v-if="showConfig" class="modal-overlay" @click.self="showConfig = false">
      <div class="modal">
        <div class="modal-title">服务配置</div>
        <div class="config-form">
          <div class="config-row">
            <label class="config-label">服务地址</label>
            <input v-model="config.baseUrl" class="input" placeholder="http://127.0.0.1:7711" />
          </div>
          <div class="config-row">
            <label class="config-label">访问令牌（X-WSYS-Token）</label>
            <input v-model="config.token" class="input" placeholder="32 hex token" />
          </div>
          <div class="modal-actions">
            <button class="btn" @click="showConfig = false">取消</button>
            <button class="btn btn-primary" @click="saveConfig">保存</button>
          </div>
        </div>
      </div>
    </div>

    <!-- 审批确认弹窗 -->
    <div v-if="showApprovalModal && approvalData" class="modal-overlay" @click.self="showApprovalModal = false">
      <div class="modal">
        <div class="modal-title">确认执行</div>
        <div style="font-size: 14px; line-height: 1.6">
          <div style="margin-bottom: 12px">
            <strong>动作：</strong>{{ approvalData.action?.label || approvalData.actionId }}
          </div>
          <div style="margin-bottom: 12px">
            <strong>级别：</strong>
            <span :class="`tier-${approvalData.level?.toLowerCase() || 'gray'}`">
              {{ approvalData.levelName || approvalData.level }}
            </span>
          </div>
          <div v-if="approvalData.requires?.dialog" style="margin-bottom: 12px">
            <strong>影响：</strong>{{ approvalData.requires?.dialog ? '需要确认' : '无需确认' }}
          </div>
          <div v-if="approvalData.requires?.doubleConfirm" style="margin-bottom: 12px; color: var(--danger)">
            ⚠ 该操作不可逆，需要二次确认
          </div>
          <div v-if="approvalData.requires?.typeConfirm" style="margin-bottom: 12px">
            <strong>请输入「{{ approvalData.requires.typeConfirm }}」以确认：</strong>
            <input v-model="typedText" class="input" style="margin-top: 8px" />
          </div>
          <div style="color: var(--text-secondary); font-size: 13px">
            已选 {{ selectedCount }} 项
          </div>
        </div>
        <div class="modal-actions">
          <button class="btn" @click="showApprovalModal = false">取消</button>
          <button
            class="btn btn-danger"
            :disabled="approvalData.requires?.typeConfirm && typedText !== approvalData.requires.typeConfirm"
            @click="confirmApproval"
          >
            确认执行
          </button>
        </div>
      </div>
    </div>
  </div>
</template>
