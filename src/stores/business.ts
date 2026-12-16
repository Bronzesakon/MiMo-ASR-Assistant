import { computed, ref, watch } from 'vue'
import { defineStore } from 'pinia'
import { invoke } from '@tauri-apps/api/core'
import type { FileInfo, FlashResult, TaskEvent, TaskOperation } from '../types'
import { useFilesStore } from './files'
import { useSettingsStore } from './settings'
import { usePromptsStore } from './prompts'
import { useUiStore } from './ui'

interface BusinessConfig {
  provider: 'mimo' | 'qwen'
  concurrency: number
  qwen_configured: boolean
}
export interface BusinessCall {
  request: string
  name: string
  args: Record<string, unknown>
}
interface Job {
  file: FileInfo
  operation: TaskOperation
  resume?: boolean
  prompt?: string
}

const interrupted = new Set(['queued', 'processing', 'transcribing', 'pausing', 'paused', 'polishing', 'cancelling'])
const flashModel = 'qwen-audio-3.1-asr-flash'
class BusinessError extends Error {}
function message(error: unknown) {
  return error instanceof BusinessError ? error.message : '操作失败，请检查设置后重试'
}
function required(value: unknown): string {
  if (typeof value !== 'string' || !value.trim()) throw new BusinessError('参数无效')
  return value
}

// 只保存业务字段，不保存请求、运行凭据、临时目录、提示词快照和后端原始错误。
function cleanFlash(result: FlashResult): FlashResult {
  // 凭据仅能存在于请求中。保留 usage.input_tokens 等计数，不保留鉴权字段。
  return JSON.parse(JSON.stringify(result, (key, value) =>
    /key|secret|authorization|password|credential|token$|headers/i.test(key) ? undefined : value))
}

function historyItem(f: FileInfo): FileInfo {
  return {
    id: f.id, source: f.source ?? 'manual', name: f.name, path: f.path, size: f.size,
    duration: f.duration, status: f.status, progress: f.progress, language: f.language,
    transcription: f.transcription, transcriptionWordCount: f.transcriptionWordCount,
    polished: f.polished, polishedWordCount: f.polishedWordCount, polishStage: f.polishStage,
    flash: f.flash, model: f.model, paths: f.paths, outputDir: f.outputDir, error: f.error,
  }
}

function summary(f: FileInfo) {
  return {
    id: f.id, name: f.name, filename: f.name, source: f.source ?? 'manual', status: f.status,
    progress: f.progress, polishStage: f.polishStage, error: f.error ?? null,
    model: f.flash?.model ?? f.model ?? '', duration_ms: f.flash?.duration_ms ?? Math.round(f.duration * 1000),
    paths: f.paths ?? [],
  }
}
function record(f: FileInfo) {
  const chunks = f.flash?.chunks ?? []
  const speakers = chunks.flatMap(({ index, sentences }) => {
    const ids = new Set<number>()
    for (const sentence of sentences) {
      if (sentence.speaker_id != null) ids.add(sentence.speaker_id)
      for (const word of sentence.words) if (word.speaker_id != null) ids.add(word.speaker_id)
    }
    return [...ids].map(speaker_id => ({ index, speaker_id }))
  })
  return {
    ...summary(f), text: f.transcription, polished_text: f.polished,
    parameters: f.flash?.parameters ?? { language: f.language ?? 'auto' },
    usage: f.flash?.usage ?? {}, chunks, speakers, outputDir: f.outputDir,
  }
}

export const useBusinessStore = defineStore('business', () => {
  const files = useFilesStore()
  const settings = useSettingsStore()
  const prompts = usePromptsStore()
  const ui = useUiStore()
  const config = ref<BusinessConfig>({ provider: 'mimo', concurrency: 1, qwen_configured: false })
  const configured = computed(() => config.value.provider === 'qwen' ? config.value.qwen_configured : !!settings.asrKey.trim())
  const bailian = computed(() => settings.committedConfig.polishProvider === 'bailian')
  const polishConfigured = computed(() => bailian.value ? config.value.qwen_configured : !!settings.polishKey.trim())
  const queue: Job[] = []
  const running = new Map<string, Job>()
  const cancelling = new Set<string>()
  let loaded = false
  let revision = 0
  let saving = false
  let dirty = false

  function get(id: string) {
    const file = files.files.find(f => f.id === id)
    if (!file) throw new BusinessError('任务不存在')
    return file
  }

  // 后一次写入始终包含前一次等待期间发生的所有更新，不并发覆盖历史。
  async function persist() {
    if (!loaded) return
    dirty = true
    if (saving) return
    saving = true
    try {
      while (dirty) {
        dirty = false
        try {
          await invoke('history_save', { files: files.files.map(historyItem) })
        } catch {
          ui.showToastMessage('任务记录保存失败，请检查磁盘空间和写入权限', 'error')
        }
      }
    } finally { saving = false }
  }

  async function reload() {
    const current = ++revision
    const next = await invoke<BusinessConfig>('business_get')
    if (current !== revision) return
    config.value = {
      provider: next.provider, qwen_configured: next.qwen_configured,
      concurrency: Number.isSafeInteger(next.concurrency) && next.concurrency > 0 ? next.concurrency : 1,
    }
    files.asrModel = next.provider === 'qwen' ? flashModel : ''
    pump()
  }

  async function initialize() {
    if (loaded) return
    const [history] = await Promise.all([invoke<FileInfo[]>('history_get'), reload()])
    let changed = false
    files.files = history.map(item => {
      const file = historyItem(item)
      if (file.flash) file.flash = cleanFlash(file.flash)
      if (interrupted.has(file.status)) {
        if (file.status === 'polishing') file.polishStage = 'failed'
        file.status = 'failed'
        file.error = '任务因应用退出而中断，请重试'
        changed = true
      }
      return file
    })
    if (files.files.length) files.selectFile(files.files[0].id)
    loaded = true
    // 监听成员、状态和结果替换，不遍历流式正文或逐词时间戳。
    watch(() => files.files.map(f => [f.id, f.status, f.error, f.paths, f.flash, f.duration, f.polishStage]), persist)
    if (changed) await persist()
  }

  function release(job: Job) {
    if (running.get(job.file.id) !== job) return
    running.delete(job.file.id)
    ui.isTranscribing = files.hasActiveFiles
    pump()
  }

  function pump() {
    while (queue.length && running.size < config.value.concurrency) {
      const job = queue.shift()!
      running.set(job.file.id, job)
      void execute(job)
    }
  }

  function assertAvailable(file: FileInfo) {
    if (running.has(file.id) || cancelling.has(file.id) || file.status === 'queued') throw new BusinessError('任务已在队列中')
  }

  function enqueue(job: Job) {
    const { file, operation } = job
    assertAvailable(file)
    file.status = 'queued'
    file.queuedOperation = operation
    file.error = undefined
    queue.push(job)
    pump()
  }

  function transcribe(id: string, language?: string, resume = false) {
    const file = get(id)
    assertAvailable(file)
    if (resume !== (file.status === 'paused')) throw new BusinessError('当前任务状态不支持此操作')
    if (!configured.value) throw new BusinessError('请先配置转写服务的 API Key')
    file.language = language ?? file.language ?? 'auto'
    enqueue({ file, operation: 'transcription', resume })
  }

  async function polish(id: string, promptId?: string) {
    const file = get(id)
    const runId = file.runId
    assertAvailable(file)
    if (!file.transcription || file.status === 'paused') throw new BusinessError('暂无可规整的转写结果')
    if (!polishConfigured.value) throw new BusinessError('请先配置规整服务的 API Key')
    if (!await prompts.ensureLoaded()) throw new BusinessError('提示词加载失败')
    const selected = promptId ?? prompts.selectedPromptId
    const doc = await prompts.selectPrompt(selected)
    const prompt = doc.prompts.find(p => p.id === selected)
    if (!prompt || get(id) !== file || file.runId !== runId || !file.transcription) throw new BusinessError('无法开始规整')
    enqueue({ file, operation: 'polish', prompt: prompt.content })
  }

  async function execute(job: Job) {
    const { file, operation, resume } = job
    const fileId = file.id
    const runId = crypto.randomUUID()
    file.queuedOperation = undefined
    const qwen = config.value.provider === 'qwen'
    if (operation === 'transcription') {
      if (!resume) {
        files.updateFile(fileId, {
          progress: 0, transcription: '', polished: '', transcriptionWordCount: 0, polishedWordCount: 0,
          flash: undefined, paths: undefined, polishStage: 'idle', lastCompletedIndex: undefined,
          resumeTotal: undefined, model: qwen ? flashModel : settings.committedConfig.transcriptionModel,
        })
      }
      file.stage = undefined
      file.status = 'processing'
      ui.isTranscribing = true
    } else {
      file.polished = ''
      file.polishedWordCount = 0
      file.status = 'polishing'
      file.polishStage = 'sending'
    }
    files.startTask(fileId, operation, runId)
    try {
      let generation: number
      if (operation === 'polish') {
        if (!polishConfigured.value) throw new BusinessError('请先配置规整服务的 API Key')
        generation = await invoke<number>('start_chat', {
          runId, request: {
            fileId, fileName: file.name, systemPrompt: job.prompt, userText: file.transcription,
            audioDataUrl: null, responseFormat: null,
            apiParams: {
              base_url: bailian.value ? '' : settings.polishBaseUrl,
              api_key: bailian.value ? '' : settings.polishKey,
              model: bailian.value ? 'qwen3.8-flash' : settings.committedConfig.polishModel, language: 'auto',
            },
          },
        })
      } else {
        if (!configured.value) throw new BusinessError('请先配置转写服务的 API Key')
        generation = await invoke<number>(resume ? 'resume_transcription' : 'process_and_transcribe', {
          fileId, operation, runId, ...(resume ? { fileName: file.name } : { filePath: file.path }),
          apiParams: {
            base_url: qwen ? '' : settings.asrBaseUrl, api_key: qwen ? '' : settings.asrKey,
            model: file.model, language: file.language,
          },
        })
      }
      // Rust 可能先发终态事件，再返回 generation；不可污染已经开始的下一轮。
      if (file.runId === runId) files.setTaskGeneration(fileId, operation, generation)
    } catch (error) {
      if (running.get(fileId) !== job) return
      file.error = error instanceof BusinessError ? error.message : operation === 'polish' ? '规整失败' : '转写失败'
      file.status = operation === 'polish' ? 'completed' : 'failed'
      if (operation === 'polish') file.polishStage = 'failed'
      ui.showToastMessage(file.error, 'error')
      files.flushRender(fileId)
      release(job)
    }
  }

  async function autoExport(job: Job) {
    const { file } = job
    file.status = 'processing'
    file.stage = '保存结果中'
    try {
      const data = record(file)
      file.paths = await invoke<string[]>('job_export', {
        id: file.id, record: data, formats: ['txt', 'json', 'meta'], speakers: data.speakers.length > 0,
      })
    } catch {
      file.error = '自动导出失败，转写结果已保留'
      ui.showToastMessage(file.error, 'error')
    } finally {
      file.stage = undefined
      file.status = 'completed'
      release(job)
    }
  }

  function applyEvent(event: TaskEvent) {
    const job = running.get(event.fileId)
    if (!job || job.operation !== event.operation || job.file.runId !== event.runId) return false
    if (event.kind === 'failed') {
      event = { ...event, payload: { error: job.operation === 'polish' ? '规整失败' : '转写失败' } }
    }
    const { file } = job
    const previous = file.status
    if (!files.reduceTaskEvent(event)) return false
    if (['completed', 'failed', 'cancelled', 'paused'].includes(event.kind)) {
      if (job.operation === 'polish') file.status = 'completed'
      if (job.operation === 'transcription' && event.kind === 'completed') {
        if (file.flash) {
          file.transcription = file.flash.text
          file.transcriptionWordCount = files.countWords(file.transcription)
        }
        if (file.source === 'mcp') {
          void autoExport(job)
          return true
        }
      }
      release(job)
    } else if (previous === 'pausing' || previous === 'cancelling') file.status = previous
    return true
  }

  function flashResult({ fileId, result }: { fileId: string; result: FlashResult }) {
    const file = files.files.find(f => f.id === fileId)
    if (!file || !['processing', 'transcribing', 'pausing', 'completed'].includes(file.status)) return
    // parameters 为开放结构，移除任意层级的凭据；不要把 API 请求对象存进历史。
    file.flash = cleanFlash(result)
    file.model = result.model
    file.duration = result.duration_ms / 1000
  }

  async function pause(id: string) {
    const file = get(id)
    if (file.status !== 'transcribing') throw new BusinessError('当前任务无法暂停')
    const runId = file.runId
    file.status = 'pausing'
    try {
      await invoke('pause_task', { fileId: id, fileName: file.name, runId, generation: file.runGeneration ?? 0 })
    } catch {
      if (file.runId === runId && file.status === 'pausing') file.status = 'transcribing'
      throw new BusinessError('暂停失败')
    }
  }

  async function cancel(id: string, operation: TaskOperation) {
    const file = get(id)
    const index = queue.findIndex(j => j.file === file)
    const job = index >= 0 ? queue[index] : running.get(id)
    if (cancelling.has(id) || (job?.operation ?? 'transcription') !== operation || (!job && file.status !== 'paused')) {
      throw new BusinessError('当前任务无法取消')
    }
    if (file.stage === '保存结果中') throw new BusinessError('正在保存结果')
    if (index >= 0) {
      queue.splice(index, 1)
      file.queuedOperation = undefined
      if (!job?.resume) {
        file.status = operation === 'polish' ? 'completed' : 'cancelled'
        return
      }
      file.status = 'paused'
    }
    const previous = file.status
    cancelling.add(id)
    file.status = 'cancelling'
    try {
      await files.requestCancelFile(id, operation)
      // 已暂停的任务由 Rust 直接清理，没有 cancelled 事件。
      if (file.status === 'cancelling') {
        file.status = operation === 'polish' ? 'completed' : 'cancelled'
        if (operation === 'polish') file.polishStage = 'idle'
        if (job) release(job)
      }
    } catch {
      if (file.status === 'cancelling') file.status = previous
      throw new BusinessError('取消失败，记录已保留')
    } finally { cancelling.delete(id) }
  }

  async function remove(id: string) {
    const file = get(id)
    if (interrupted.has(file.status)) await cancel(id, file.queuedOperation ?? running.get(id)?.operation ?? 'transcription')
    files.removeFile(id)
  }

  async function task(id: string, action: string) {
    switch (action) {
      case 'pause': return pause(id)
      case 'resume': return transcribe(id, undefined, true)
      case 'cancel': return cancel(id, 'transcription')
      case 'retry': return transcribe(id)
      default: throw new BusinessError('未知任务操作')
    }
  }

  function submit(items: unknown) {
    if (!configured.value) throw new BusinessError('请先配置转写服务的 API Key')
    if (!Array.isArray(items) || !items.length) throw new BusinessError('缺少文件')
    const inputs = items.map(item => ({ id: required(item.id), path: required(item.path), outputDir: required(item.outputDir) }))
    const ids = new Set(files.files.map(f => f.id))
    const paths = new Set(files.files.map(f => files.pathKey(f.path)))
    for (const input of inputs) {
      const path = files.pathKey(input.path)
      if (ids.has(input.id) || paths.has(path)) continue
      ids.add(input.id)
      paths.add(path)
    }
    if (ids.size > 500) throw new BusinessError('文件列表已达上限')
    return inputs.map(input => {
      const duplicate = files.findDuplicate(input.id, input.path)
      if (duplicate) return { ...summary(duplicate), duplicate: true }
      const result = files.addFile({
        ...input, name: input.path.split(/[/\\]/).pop()!, source: 'mcp', size: 0, duration: 0,
        status: 'waiting', progress: 0, transcription: '', polished: '', transcriptionWordCount: 0,
        polishedWordCount: 0, polishStage: 'idle',
      })
      if (result !== 'added') throw new BusinessError('文件列表已达上限')
      if (!files.selectedFileId) files.selectFile(input.id)
      transcribe(input.id)
      return summary(get(input.id))
    })
  }

  async function promptAction(args: BusinessCall['args']) {
    if (!await prompts.ensureLoaded()) throw new BusinessError('提示词加载失败')
    const id = args.id ?? args.prompt_id
    switch (args.action) {
      case 'list': return prompts.doc
      case 'select': return prompts.selectPrompt(required(id))
      case 'create': return prompts.createPrompt(required(args.title), required(args.content))
      case 'update': return prompts.updatePrompt(required(id), args.title == null ? null : required(args.title), required(args.content))
      case 'sort': {
        const ids = args.ordered_ids ?? args.ids
        if (!Array.isArray(ids)) throw new BusinessError('缺少排序列表')
        return prompts.reorderPrompts(ids.map(required))
      }
      default: throw new BusinessError('未知提示词操作')
    }
  }

  async function dispatch(name: string, args: BusinessCall['args']) {
    if (!loaded) throw new BusinessError('任务记录加载中，请稍后重试')
    switch (name) {
      case 'submit': return submit(args.items)
      case 'records': return args.id == null ? files.files.map(summary) : record(get(required(args.id)))
      case 'queue': return {
        concurrency: config.value.concurrency, running: [...running.values()].map(j => summary(j.file)),
        queued: queue.map(j => summary(j.file)),
      }
      case 'task': await task(required(args.id), required(args.action)); break
      case 'polish': await polish(required(args.id), args.prompt_id == null ? undefined : required(args.prompt_id)); break
      case 'cancel_polish': await cancel(required(args.id), 'polish'); break
      case 'prompts': return promptAction(args)
      case 'settings_reload':
        await settings.flush()
        await settings.loadConfig()
        return { ok: true }
      default: throw new BusinessError('未知业务操作')
    }
    return summary(get(required(args.id)))
  }

  async function reply({ request, name, args }: BusinessCall) {
    let value: unknown = null
    let error: string | null = null
    try { value = await dispatch(name, args) ?? null } catch (e) { error = message(e) }
    await invoke('business_reply', { request, value, error }).catch(() => ui.showToastMessage('任务响应发送失败', 'error'))
  }

  async function fromUi(action: () => void | Promise<void>) {
    try { await action(); return true } catch (e) { ui.showToastMessage(message(e), 'error'); return false }
  }
  return { initialize, reload, configured, task, transcribe, polish, cancel, remove, applyEvent, flashResult, reply, fromUi }
})
