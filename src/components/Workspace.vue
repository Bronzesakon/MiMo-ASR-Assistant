<script setup lang="ts">
import { useFilesStore } from '../stores/files'
import { ref, watch, nextTick, computed, onMounted, onUnmounted } from 'vue'
import { markdownToHtml, escapeHtml, needsMarkdownParsing } from '../utils/markdown'
import FlashTranscript from './FlashTranscript.vue'

const store = useFilesStore()
const textRef = ref<HTMLElement | null>(null)
const polishRef = ref<HTMLElement | null>(null)
const autoScrollOriginal = ref(true)
const autoScrollPolished = ref(true)
const copiedOriginal = ref(false)
const copiedPolished = ref(false)

// 清单 F-01：markdownToHtml 内部已经 DOMPurify 消毒；escapeHtml 路径天然安全。
// 渲染模式实时按内容判定（不再依赖完成后才切换的非响应式 Map）：
// 含 markdown 语法则渲染为 HTML，否则走纯文本转义。这样流式输出时 `# 标题`
// 换行后即渲染为标题，任务完成后也无需额外切换模式。
const transcriptionHtml = computed(() => {
  const text = store.selectedFile?.transcription || ''
  if (!text) return ''
  return needsMarkdownParsing(text) ? markdownToHtml(text) : escapeHtml(text)
})

const polishedHtml = computed(() => {
  const text = store.selectedFile?.polished || ''
  if (!text) return ''
  return needsMarkdownParsing(text) ? markdownToHtml(text) : escapeHtml(text)
})

// 双栏模式：文件有规整内容或正在规整中 → 显示双栏（不依赖 polishEnabledFileId）
const showDualPanel = computed(() => {
  const file = store.selectedFile
  if (!file) return false
  const hasPolishState = (file.polished?.length ?? 0) > 0 || file.status === 'polishing'
  return hasPolishState && (file.transcription?.length ?? 0) > 0
})

const isTranscriptionPlain = computed(() =>
  !needsMarkdownParsing(store.selectedFile?.transcription || '')
)
const isPolishPlain = computed(() =>
  !needsMarkdownParsing(store.selectedFile?.polished || '')
)

const hasOriginal = computed(() =>
  (store.selectedFile?.transcription?.length ?? 0) > 0
)
const hasPolished = computed(() =>
  (store.selectedFile?.polished?.length ?? 0) > 0
)

function isAtBottom(el: HTMLElement): boolean {
  return Math.abs(el.scrollHeight - el.scrollTop - el.clientHeight) < 60
}

// 行满即时跟踪（修复换行后新行被底部遮挡）：
// store 的渲染 tick 带 150ms debounce，持续输出时会被不断重置，只有停顿≥150ms
// 才触发滚动，导致文本行满换行时界面不下移。改用 MutationObserver 监听文本容器，
// 内容变化（含换行）时若处于自动跟踪状态就立即滚到底（rAF 合并同帧多次变化）。
let originalObserver: MutationObserver | null = null
let polishObserver: MutationObserver | null = null
let scrollRaf = 0

function scrollTrack(el: HTMLElement | null, enabled: () => boolean) {
  cancelAnimationFrame(scrollRaf)
  scrollRaf = requestAnimationFrame(() => {
    if (el && enabled()) el.scrollTop = el.scrollHeight
  })
}

function setupTrackers() {
  originalObserver?.disconnect()
  polishObserver?.disconnect()
  if (textRef.value) {
    originalObserver = new MutationObserver(() =>
      scrollTrack(textRef.value, () => !store.selectedFile?.flash && autoScrollOriginal.value)
    )
    originalObserver.observe(textRef.value, { childList: true, characterData: true, subtree: true })
  }
  if (polishRef.value) {
    polishObserver = new MutationObserver(() =>
      scrollTrack(polishRef.value, () => autoScrollPolished.value)
    )
    polishObserver.observe(polishRef.value, { childList: true, characterData: true, subtree: true })
  }
}

onMounted(() => setupTrackers())
onUnmounted(() => {
  originalObserver?.disconnect()
  polishObserver?.disconnect()
  cancelAnimationFrame(scrollRaf)
})

// 切换文件时重置两个面板
watch(() => store.selectedFileId, () => {
  autoScrollOriginal.value = true
  autoScrollPolished.value = true
  nextTick(() => setupTrackers())
})

// 单栏↔双栏切换时，根据实际 scrollTop 重新判定追踪状态
watch(showDualPanel, () => {
  nextTick(() => {
    if (textRef.value) autoScrollOriginal.value = isAtBottom(textRef.value)
    if (polishRef.value) autoScrollPolished.value = isAtBottom(polishRef.value)
    setupTrackers()
  })
})

// 结构化结果从首片开始阅读，展开词级时间时不自动跳到底部。
watch(() => store.selectedFile?.flash, flash => {
  if (flash && textRef.value) textRef.value.scrollTop = 0
}, { flush: 'post' })

// 转写渲染 tick → 追踪原文面板
watch(() => store.transcriptionRenderTick, () => {
  if (store.selectedFile?.flash) return
  if (autoScrollOriginal.value) nextTick(() => textRef.value && (textRef.value.scrollTop = textRef.value.scrollHeight))
})

// 规整渲染 tick → 追踪规整面板
watch(() => store.polishRenderTick, () => {
  if (autoScrollPolished.value) nextTick(() => polishRef.value && (polishRef.value.scrollTop = polishRef.value.scrollHeight))
})

// 追踪状态滞回（修复「跳转到底部」按钮在滑动时反复闪烁）：
// 追踪中需滚离底部超过 SCROLL_LEAVE_GAP 才关闭；关闭后需滚回距底部
// SCROLL_RETURN_GAP 内才重新开启。中间死区内保持原状态，避免在阈值附近
// 因 scrollTop 抖动反复切换，导致按钮出现/消失闪烁。
const SCROLL_LEAVE_GAP = 60
const SCROLL_RETURN_GAP = 8

function updateScroll(el: HTMLElement | null, flag: { value: boolean }): void {
  if (!el) return
  const gap = el.scrollHeight - el.scrollTop - el.clientHeight
  if (flag.value) {
    if (gap > SCROLL_LEAVE_GAP) flag.value = false
  } else if (gap < SCROLL_RETURN_GAP) {
    flag.value = true
  }
}

function onScrollOriginal() { updateScroll(textRef.value, autoScrollOriginal) }

function onScrollPolished() { updateScroll(polishRef.value, autoScrollPolished) }

function goBottomOriginal() {
  autoScrollOriginal.value = true
  if (textRef.value) textRef.value.scrollTop = textRef.value.scrollHeight
}

function goBottomPolished() {
  autoScrollPolished.value = true
  if (polishRef.value) polishRef.value.scrollTop = polishRef.value.scrollHeight
}

async function copyText(type: 'original' | 'polished') {
  const text = type === 'original' ? store.selectedFile?.transcription : store.selectedFile?.polished
  if (!text) return
  try {
    await navigator.clipboard.writeText(text)
    if (type === 'original') {
      copiedOriginal.value = true
      setTimeout(() => { copiedOriginal.value = false }, 1500)
    } else {
      copiedPolished.value = true
      setTimeout(() => { copiedPolished.value = false }, 1500)
    }
  } catch (e) {
    console.error('Copy failed:', e)
  }
}
</script>

<template>
  <div class="workspace">
    <!-- 空状态 -->
    <div v-if="!store.selectedFile" class="ws-empty">
      <div class="ws-empty-content">
        <svg width="32" height="32" viewBox="0 0 32 32" fill="none" class="ws-empty-icon">
          <rect x="3" y="3" width="26" height="26" rx="4" stroke="currentColor" stroke-width="1.5"/>
          <path d="M10 12h12M10 16h8M10 20h10" stroke="currentColor" stroke-width="1.2" stroke-linecap="round"/>
        </svg>
        <span class="ws-empty-text">转写结果将在此显示</span>
      </div>
    </div>

    <!-- 单栏 -->
    <div v-else-if="!showDualPanel" class="ws-single">
      <div class="ws-header">
        <span class="ws-title">转写结果</span>
        <span v-if="store.selectedFile.transcriptionWordCount > 0" class="ws-count">{{ store.selectedFile.transcriptionWordCount }} 字</span>
        <div class="ws-header-right">
          <button v-if="hasOriginal" class="ws-btn" :class="{ copied: copiedOriginal }" @click="copyText('original')">
            {{ copiedOriginal ? '已复制' : '复制' }}
          </button>
          <button v-if="hasOriginal && !autoScrollOriginal" class="ws-btn" @click="goBottomOriginal">
            <svg width="10" height="10" viewBox="0 0 10 10" fill="none"><path d="M5 1v8M2 6l3 3 3-3" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"/></svg>
          </button>
        </div>
      </div>
      <div ref="textRef" class="ws-body" @scroll="onScrollOriginal">
        <FlashTranscript v-if="store.selectedFile.flash" :key="store.selectedFile.id" :file="store.selectedFile" :result="store.selectedFile.flash" />
        <div v-else-if="store.selectedFile.transcription" class="ws-text">{{ store.selectedFile.transcription }}</div>
        <div v-else class="ws-hint">
          <template v-if="store.selectedFile.status === 'queued'">正在排队</template>
          <template v-else-if="store.selectedFile.status === 'waiting'">点击左侧"转写"按钮开始</template>
          <template v-else-if="store.selectedFile.status === 'processing'">音频处理中...</template>
          <template v-else-if="store.selectedFile.status === 'transcribing'">正在转写...</template>
          <template v-else-if="store.selectedFile.status === 'failed'">转写失败</template>
          <template v-else>暂无内容</template>
        </div>
      </div>
    </div>

    <!-- 双栏 -->
    <div v-else class="ws-dual">
      <div class="ws-panel">
        <div class="ws-header">
          <span class="ws-title">转写原文</span>
          <span v-if="store.selectedFile.transcriptionWordCount > 0" class="ws-count">{{ store.selectedFile.transcriptionWordCount }} 字</span>
          <div class="ws-header-right">
            <button v-if="hasOriginal" class="ws-btn" :class="{ copied: copiedOriginal }" @click="copyText('original')">
              {{ copiedOriginal ? '已复制' : '复制' }}
            </button>
            <button v-if="hasOriginal && !autoScrollOriginal" class="ws-btn" @click="goBottomOriginal">
              <svg width="10" height="10" viewBox="0 0 10 10" fill="none"><path d="M5 1v8M2 6l3 3 3-3" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"/></svg>
            </button>
          </div>
        </div>
        <div ref="textRef" class="ws-body" @scroll="onScrollOriginal">
          <FlashTranscript v-if="store.selectedFile.flash" :key="store.selectedFile.id" :file="store.selectedFile" :result="store.selectedFile.flash" />
          <div v-else-if="store.selectedFile.transcription" class="ws-text md-content" :class="{ 'ws-plain': isTranscriptionPlain }" v-html="transcriptionHtml"></div>
          <div v-else class="ws-hint">暂无内容</div>
        </div>
      </div>
      <div class="ws-divider" />
      <div class="ws-panel">
        <div class="ws-header">
          <span class="ws-title">AI 规整</span>
          <span v-if="store.selectedFile.polishedWordCount > 0" class="ws-count">{{ store.selectedFile.polishedWordCount }} 字</span>
          <div class="ws-header-right">
            <button v-if="hasPolished" class="ws-btn" :class="{ copied: copiedPolished }" @click="copyText('polished')">
              {{ copiedPolished ? '已复制' : '复制' }}
            </button>
            <button v-if="hasPolished && !autoScrollPolished" class="ws-btn" @click="goBottomPolished">
              <svg width="10" height="10" viewBox="0 0 10 10" fill="none"><path d="M5 1v8M2 6l3 3 3-3" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round"/></svg>
            </button>
          </div>
        </div>
        <div ref="polishRef" class="ws-body" @scroll="onScrollPolished">
          <div v-if="store.selectedFile.polished" class="ws-text md-content" :class="{ 'ws-plain': isPolishPlain }" v-html="polishedHtml"></div>
          <div v-else class="ws-hint">
            <template v-if="store.selectedFile.status === 'polishing'">{{ store.selectedFile.polishStage === 'sending' ? '发送中…' : store.selectedFile.polishStage === 'receiving' ? '接收中…' : '规整中…' }}</template>
            <template v-else>等待转写完成</template>
          </div>
        </div>
      </div>
    </div>
    <details v-if="store.selectedFile?.paths?.length" class="output-paths">
      <summary>{{ store.selectedFile.source === 'mcp' ? 'MCP 输出' : '已导出' }} · {{ store.selectedFile.paths.length }} 个文件</summary>
      <div v-for="path in store.selectedFile.paths" :key="path">{{ path }}</div>
    </details>
  </div>
</template>

<style scoped>
.output-paths {
  border-top: 1px solid var(--border-default); padding: var(--space-2) var(--space-4);
  max-height: 25%; overflow: auto; overflow-wrap: anywhere; user-select: text;
  font-size: 12px; line-height: 1.7; color: var(--text-secondary);
}
.output-paths summary { cursor: pointer; }

.workspace {
  flex: 1;
  display: flex;
  flex-direction: column;
  overflow: hidden;
  background: var(--bg-base);
}

.ws-empty {
  flex: 1;
  display: flex;
  align-items: center;
  justify-content: center;
}

/* App entrance animation */
@keyframes ws-fade-in {
  from { opacity: 0; transform: translateY(8px); }
  to { opacity: 1; transform: translateY(0); }
}

.ws-empty-content {
  display: flex;
  flex-direction: column;
  align-items: center;
  gap: var(--space-3);
  animation: ws-fade-in 0.5s var(--ease-out) 0.1s both;
}

.ws-empty-icon { color: var(--text-disabled); opacity: 0.5; }
.ws-empty-text { font-size: 13px; color: var(--text-disabled); }

.ws-header {
  height: 36px;
  padding: 0 var(--space-4);
  display: flex;
  align-items: center;
  gap: var(--space-3);
  border-bottom: 1px solid var(--border-default);
  background: var(--bg-surface);
  flex-shrink: 0;
}

.ws-title {
  font-size: 11px;
  font-weight: 500;
  color: var(--text-tertiary);
  text-transform: uppercase;
  letter-spacing: 0.04em;
}

.ws-count {
  font-size: 10px;
  font-family: var(--font-mono);
  color: var(--text-disabled);
}

.ws-header-right {
  display: flex;
  align-items: center;
  gap: var(--space-1);
  margin-left: auto;
}

.ws-btn {
  height: 24px;
  padding: 0 var(--space-2);
  border: 1px solid var(--border-default);
  border-radius: var(--radius-sm);
  background: transparent;
  color: var(--text-tertiary);
  font-size: 11px;
  font-family: var(--font-sans);
  cursor: pointer;
  display: flex;
  align-items: center;
  gap: var(--space-1);
  transition: all var(--duration-fast) var(--ease-out);
}

.ws-btn:hover { background: var(--bg-hover); border-color: var(--accent); color: var(--accent); }
.ws-btn.copied { color: var(--success); border-color: var(--success); background: var(--success-muted); }

.ws-body {
  flex: 1;
  overflow-y: auto;
  padding: var(--space-5) var(--space-6);
}

.ws-text {
  font-size: 14px;
  line-height: 1.75;
  color: var(--text-primary);
  word-break: break-word;
  user-select: text;
  -webkit-user-select: text;
  cursor: text;
}
.ws-text.ws-plain { white-space: pre-wrap; }

.ws-hint {
  display: flex;
  align-items: center;
  justify-content: center;
  height: 100%;
  font-size: 13px;
  color: var(--text-disabled);
}

.ws-single { flex: 1; display: flex; flex-direction: column; overflow: hidden; }
.ws-dual { flex: 1; display: flex; overflow: hidden; }
.ws-panel { flex: 1; display: flex; flex-direction: column; overflow: hidden; }
.ws-divider { width: 1px; background: var(--border-subtle); flex-shrink: 0; }

/* Markdown 样式 */
:deep(.md-content) h1,
:deep(.md-content) h2,
:deep(.md-content) h3 {
  font-weight: 600;
  color: var(--text-primary);
  margin: 1em 0 0.5em;
  line-height: 1.4;
}
:deep(.md-content) h1 { font-size: 1.3em; }
:deep(.md-content) h2 { font-size: 1.15em; }
:deep(.md-content) h3 { font-size: 1.05em; }

:deep(.md-content) p {
  margin: 0.4em 0;
}

:deep(.md-content) strong {
  font-weight: 600;
  color: var(--text-primary);
}

:deep(.md-content) em {
  font-style: italic;
}

:deep(.md-content) code {
  font-family: var(--font-mono);
  font-size: 0.9em;
  background: var(--bg-elevated);
  padding: 1px 5px;
  border-radius: 3px;
  color: var(--accent);
}

:deep(.md-content) pre {
  background: var(--bg-elevated);
  border: 1px solid var(--border-default);
  border-radius: var(--radius-md);
  padding: var(--space-3);
  margin: 0.6em 0;
  overflow-x: auto;
}

:deep(.md-content) pre code {
  background: none;
  padding: 0;
  color: var(--text-primary);
  font-size: 0.85em;
}

:deep(.md-content) ul,
:deep(.md-content) ol {
  padding-left: 1.5em;
  margin: 0.4em 0;
}

:deep(.md-content) li {
  margin: 0.15em 0;
}

:deep(.md-content) blockquote {
  border-left: 3px solid var(--accent);
  padding-left: var(--space-3);
  margin: 0.6em 0;
  color: var(--text-secondary);
}

:deep(.md-content) hr {
  border: none;
  border-top: 1px solid var(--border-default);
  margin: 1em 0;
}

:deep(.md-content) a {
  color: var(--accent);
  text-decoration: none;
}
:deep(.md-content) a:hover {
  text-decoration: underline;
}

:deep(.md-content) del {
  color: var(--text-tertiary);
}

:deep(.md-content) table {
  width: 100%;
  border-collapse: collapse;
  margin: 0.6em 0;
  font-size: 13px;
}

:deep(.md-content) th,
:deep(.md-content) td {
  border: 1px solid var(--border-default);
  padding: 6px 10px;
  text-align: left;
  word-break: break-word;
}

:deep(.md-content) th {
  background: var(--bg-elevated);
  font-weight: 600;
  color: var(--text-primary);
}

:deep(.md-content) tr:nth-child(even) td {
  background: var(--bg-elevated);
}
</style>
