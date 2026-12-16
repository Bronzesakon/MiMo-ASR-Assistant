<script setup lang="ts">
import { computed, nextTick, onMounted, onUnmounted, ref, shallowRef } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { open } from '@tauri-apps/plugin-dialog'
import { useUiStore } from '../stores/ui'
import CustomSelect from './CustomSelect.vue'

defineProps<{ bailianPolish: boolean }>()
interface Qwen {
  region: 'cn-beijing' | 'ap-southeast-1'
  workspace_id: string
  base_url: string
  speaker_diarization_enabled: boolean
  keep_dialect: boolean
  language_hints: string[]
  vocabulary: Record<string, number>
  vocabulary_id: string
  context: { user: string; assistant: string }[]
  sse: boolean
}
interface Business {
  provider: 'mimo' | 'qwen'
  qwen: Qwen
  qwen_key: string
  qwen_configured: boolean
  languages: string[]
  concurrency: number
  rpm: number
  mcp_enabled: boolean
  mcp_running: boolean
  executable: string
  workspace: string
  output_dir: string
}

const ui = useUiStore()
const saved = shallowRef<Business>()
const draft = ref<Business>()
const q = computed(() => draft.value?.qwen)
const keyInput = ref<HTMLInputElement>()
const replacement = ref('')
const words = ref('')
const error = ref('')
const alert = ref<HTMLElement>()
const saving = ref(false)
const languageNames = new Intl.DisplayNames(['zh-CN'], { type: 'language' })
const clientConfig = computed(() => JSON.stringify({
  mcpServers: { mimo: { command: saved.value?.executable, args: ['--mcp'] } },
}, null, 2))
const writable = ['provider', 'concurrency', 'rpm', 'mcp_enabled', 'workspace', 'output_dir'] as const

function changes<T extends object>(before: T, after: T, keys: readonly (keyof T)[]) {
  return Object.fromEntries(keys.filter(k => JSON.stringify(before[k]) !== JSON.stringify(after[k]))
    .map(k => [k, after[k]]))
}

function vocabularyText(value: Qwen) {
  return Object.entries(value.vocabulary).map(([word, weight]) => `${word} ${weight}`).join('\n')
}

// 事件刷新只替换未编辑项。密钥始终独立于脱敏快照，不作为表单初值。
function fill(next: Business, preserve = false) {
  const before = saved.value
  const current = draft.value
  const form = structuredClone(next)
  if (preserve && before && current) {
    Object.assign(form, changes(before, current, writable))
    Object.assign(form.qwen, changes(before.qwen, current.qwen, Object.keys(before.qwen) as (keyof Qwen)[]))
    if (words.value === vocabularyText(before.qwen)) words.value = vocabularyText(next.qwen)
  } else {
    replacement.value = ''
    words.value = vocabularyText(next.qwen)
    error.value = ''
  }
  saved.value = next
  draft.value = form
}

let generation = 0
let unlisten: UnlistenFn | undefined
let disposed = false
async function refresh() {
  const id = ++generation
  try {
    const next = await invoke<Business>('business_get')
    if (generation === id && !saving.value) fill(next, !!draft.value)
  } catch {
    if (generation === id) error.value = '无法读取转写和 MCP 设置，请重试。'
  }
}
onMounted(async () => {
  try {
    unlisten = await listen('business-changed', refresh)
    if (disposed) unlisten()
  } catch {
    ui.showToastMessage('设置变更监听失败，请重新打开设置刷新。', 'error')
  }
  if (!disposed) await refresh()
})
onUnmounted(() => { disposed = true; generation++; unlisten?.() })

function parseWords(text: string) {
  const entries = new Map<string, number>()
  let strong = 0
  for (const [i, line] of text.split('\n').entries()) {
    if (!line.trim()) continue
    const match = line.trim().match(/^(.+?)\s+([1-5]|50)$/u)
    if (!match) throw `第 ${i + 1} 行请填写热词、空格和权重（1–5 或 50）。`
    const word = match[1]
    if (entries.has(word)) throw `第 ${i + 1} 行热词重复。`
    if (/[^\u0020-\u007e]/u.test(word) ? [...word].length > 15 : word.split(/\s+/).length > 7) {
      throw `第 ${i + 1} 行过长：纯 ASCII 最多 7 段，其他热词含空格最多 15 字。`
    }
    if (match[2] === '50' && ++strong > 50) throw '权重为 50 的超级热词最多 50 个。'
    if (entries.size >= 2000) throw '即时热词最多 2000 个。'
    entries.set(word, Number(match[2]))
  }
  return Object.fromEntries(entries)
}

async function save() {
  if (saving.value) return false
  const form = draft.value
  const before = saved.value
  if (!form || !before) return true
  saving.value = true
  generation++
  try {
    const patch: Record<string, unknown> = changes(before, form, writable)
    const options = { ...form.qwen }
    if (options.speaker_diarization_enabled) {
      options.language_hints = []
      options.keep_dialect = false
    }
    if (words.value !== vocabularyText(before.qwen)) options.vocabulary = parseWords(words.value)
    for (const [i, round] of options.context.entries()) {
      if (!round.user.trim() || (round.assistant && !round.assistant.trim()) || [...round.user, ...round.assistant].length > 400) {
        throw `第 ${i + 1} 轮上下文须有用户内容，回复可留空，合计最多 400 字。`
      }
    }
    const delta = changes(before.qwen, options, Object.keys(options) as (keyof Qwen)[])
    if (Object.keys(delta).length) patch.qwen = delta
    if (replacement.value.trim()) {
      if (replacement.value.trim() === before.qwen_key || replacement.value.includes('*')) throw '请输入完整的百炼 API Key。'
      patch.qwen_key = replacement.value.trim()
    }
    if (![form.concurrency, form.rpm].every(Number.isInteger) || form.concurrency < 1 || form.concurrency > 8 || form.rpm < 1 || form.rpm > 90) {
      throw '并发数须为 1–8 的整数，每分钟请求上限须为 1–90 的整数。'
    }
    if (form.mcp_enabled && !form.workspace) throw '请先选择 MCP 授权根目录。'
    if (Object.keys(patch).length) {
      fill(await invoke<Business>('business_set', { patch }))
      ui.showToastMessage('转写和 MCP 设置已保存', 'success')
    } else fill(before)
    return true
  } catch (e) {
    error.value = typeof e === 'string' && e.length < 160 && !e.includes(replacement.value || '\0') ? e : '设置保存失败，请检查输入后重试。'
    await nextTick()
    alert.value?.focus()
    return false
  } finally {
    saving.value = false
  }
}

async function choose(field: 'workspace' | 'output_dir') {
  try {
    const path = await open({ directory: true, multiple: false, title: field === 'workspace' ? '授权 MCP 工作区' : '选择输出目录' })
    if (path && draft.value) draft.value[field] = path
  } catch { ui.showToastMessage('无法打开目录选择器', 'error') }
}
async function copyClient() {
  try {
    await navigator.clipboard.writeText(clientConfig.value)
    ui.showToastMessage('已复制 MCP 配置', 'success')
  } catch { ui.showToastMessage('复制失败，请手动选择配置文本', 'error') }
}
function focusKey() { keyInput.value?.focus() }
defineExpose({ save, focusKey })
</script>

<template>
  <div v-if="error" ref="alert" class="problem" role="alert" tabindex="-1">
    {{ error }}
    <button v-if="!saved" @click="refresh">重试</button>
    <button v-else @click="fill(saved)">放弃转写和 MCP 更改</button>
  </div>
  <fieldset v-if="draft && q && saved" class="business" :disabled="saving">
    <label class="caption">转写模型</label>
    <CustomSelect v-model="draft.provider" :options="[
      { value: 'mimo', label: 'MiMo-V2.5-ASR' },
      { value: 'qwen', label: 'Qwen Audio 3.1 Flash · qwen-audio-3.1-asr-flash' },
    ]" />
    <div class="block" />
    <slot v-if="draft.provider === 'mimo'" />
    <div v-if="draft.provider === 'qwen' || bailianPolish" class="block">
      <label class="caption" for="bailian-key">百炼 API Key · {{ saved.qwen_configured ? '已配置' : '未配置' }}</label>
      <input id="bailian-key" ref="keyInput" v-model="replacement" type="password" autocomplete="new-password"
        :placeholder="saved.qwen_configured ? `${saved.qwen_key}  留空保持不变` : '输入百炼 API Key'" />
      <p>Qwen 转写与百炼规整共用此密钥。</p>
      <div class="pair">
        <div>
          <label class="caption">百炼地域</label>
          <CustomSelect v-model="q.region" :options="[{ value: 'cn-beijing', label: '北京' }, { value: 'ap-southeast-1', label: '新加坡' }]" />
        </div>
        <label>工作空间 ID<input v-model.trim="q.workspace_id" placeholder="Workspace ID" /></label>
      </div>
      <label>官方地址（可替代工作空间 ID）<input v-model.trim="q.base_url" :placeholder="`https://${q.workspace_id || '{WorkspaceId}'}.${q.region}.maas.aliyuncs.com`" /></label>
    </div>
    <template v-if="draft.provider === 'qwen'">
      <div class="row">
        <label><input v-model="q.sse" type="checkbox" /> 流式响应（SSE）</label>
        <label><input v-model="q.speaker_diarization_enabled" type="checkbox" /> 分离说话人</label>
        <label><input v-model="q.keep_dialect" type="checkbox" :disabled="q.speaker_diarization_enabled" /> 保留方言</label>
      </div>
      <p>{{ q.speaker_diarization_enabled ? '说话人编号仅在本片有效。保存后将清除方言和语种提示。' : '方言请选择中文或自动识别。模型可能自动整理口头重复。' }}</p>
      <details class="block">
        <summary>语种提示 · {{ q.speaker_diarization_enabled ? '分离时不可用' : q.language_hints.join('、') || '自动识别' }}</summary>
        <div class="languages">
          <label v-for="code in saved.languages" :key="code">
            <input v-model="q.language_hints" type="checkbox" :value="code"
              :disabled="q.speaker_diarization_enabled || (q.language_hints.length >= 4 && !q.language_hints.includes(code))" />
            {{ languageNames.of(code) }} ({{ code }})
          </label>
        </div>
        <p>最多选择 4 种，不选则自动识别。</p>
      </details>
      <details class="block">
        <summary>热词和上下文</summary>
        <label>即时热词，每行一个，末尾用空格分隔权重<textarea v-model="words" rows="4" placeholder="阿里云百炼 5&#10;Qwen Flash 50" /></label>
        <p>权重 1–5，超级热词用 50（最多 50 个）。与预编译表合并超过 2000 个时，服务端随机取 2000 个。</p>
        <label>预编译热词表 ID<input v-model.trim="q.vocabulary_id" placeholder="可选" /></label>
        <div v-for="(round, i) in q.context" :key="i" class="round">
          <div class="row">第 {{ i + 1 }} 轮 · {{ [...round.user, ...round.assistant].length }}/400 字
            <button @click="q.context.splice(i, 1)">移除</button>
          </div>
          <div class="pair">
            <label>用户<textarea v-model="round.user" rows="3" /></label>
            <label>助手（可选）<textarea v-model="round.assistant" rows="3" /></label>
          </div>
        </div>
        <button :disabled="q.context.length >= 5" @click="q.context.push({ user: '', assistant: '' })">添加上下文（{{ q.context.length }}/5）</button>
      </details>
    </template>
    <slot name="queue" />
    <div class="pair block">
      <label>转写并发数（1–8）<input v-model.number="draft.concurrency" type="number" min="1" max="8" /></label>
      <label>每分钟请求上限（1–90）<input v-model.number="draft.rpm" type="number" min="1" max="90" /></label>
    </div>
    <div class="row">
      <label><input v-model="draft.mcp_enabled" type="checkbox" :disabled="!draft.workspace && !draft.mcp_enabled" /> 启用内置 MCP</label>
      <span>{{ saved.mcp_running ? '运行中' : saved.mcp_enabled ? '已启用，未运行' : '未启用' }}</span>
    </div>
    <p>必须先授权根目录。客户端工作目录在授权范围内时优先使用；未授权时拒绝访问。</p>
    <div v-for="field in (['workspace', 'output_dir'] as const)" :key="field" class="row directory">
      <input readonly :value="draft[field]" :title="draft[field]" :aria-label="field === 'workspace' ? '授权根目录' : '输出目录'"
        :placeholder="field === 'workspace' ? '尚未授权' : '默认输出目录'" />
      <button @click="choose(field)">{{ field === 'workspace' ? '授权目录' : '输出目录' }}</button>
      <button v-if="draft[field]" @click="draft[field] = ''; if (field === 'workspace') draft.mcp_enabled = false">{{ field === 'workspace' ? '撤销' : '重置' }}</button>
    </div>
    <details class="block">
      <summary>MCP 客户端配置（stdio）</summary>
      <template v-if="saved.executable">
        <pre>{{ clientConfig }}</pre>
        <button @click="copyClient">复制配置</button>
      </template>
      <p v-else>无法获取当前程序路径。</p>
    </details>
    <div class="row block">
      <button @click="save">{{ saving ? '保存中…' : '保存转写和 MCP 设置' }}</button>
      <button @click="refresh">刷新状态</button>
    </div>
  </fieldset>
  <p v-else-if="!error">正在读取设置…</p>
</template>

<style scoped>
.business { border: 0; margin: 0; padding: 0; min-width: 0; color: var(--text-secondary); font-size: 12px; }
.block { margin-bottom: var(--space-6); }
.caption { display: block; font-weight: 600; margin-bottom: var(--space-2); }
.row, .problem { display: flex; align-items: center; flex-wrap: wrap; gap: var(--space-3); }
.problem { margin-bottom: var(--space-3); color: var(--danger); font-size: 12px; }
.pair, .languages { display: grid; grid-template-columns: repeat(auto-fit, minmax(min(170px, 100%), 1fr)); gap: var(--space-3); margin-bottom: var(--space-3); }
.languages { grid-template-columns: repeat(auto-fit, minmax(130px, 1fr)); max-height: 190px; overflow-y: auto; }
input:not([type='checkbox']), textarea, button, pre {
  display: block; width: 100%; min-width: 0; padding: var(--space-2) var(--space-3);
  color: var(--text-primary); font: inherit; border-radius: var(--radius-md);
  border: 1px solid var(--border-default); background: var(--bg-elevated);
}
input:not([type='checkbox']), button { height: 36px; }
label > input:not([type='checkbox']), textarea { margin-top: var(--space-2); }
input[type='checkbox'] { accent-color: var(--accent); vertical-align: middle; }
input:focus-visible, textarea:focus-visible, button:focus-visible { outline: 1px solid var(--accent); }
textarea { resize: vertical; line-height: 1.6; }
button, summary { cursor: pointer; }
button { width: auto; background: transparent; color: var(--text-secondary); }
button:hover:not(:disabled) { background: var(--bg-hover); border-color: var(--border-strong); }
button:disabled, label:has(input:disabled) { opacity: .6; cursor: default; }
p { margin: var(--space-2) 0 var(--space-3); color: var(--text-secondary); line-height: 1.6; font-size: 12px; }
summary { font-weight: 600; }
details[open] > summary, .round, .round > .row, .directory, details > label { margin-bottom: var(--space-3); }
details > label { display: block; }
.round > .row { justify-content: space-between; }
.directory input:not([type='checkbox']) { flex: 1; }
pre { user-select: text; white-space: pre-wrap; overflow-wrap: anywhere; font-family: var(--font-mono); margin-bottom: var(--space-2); }
</style>
