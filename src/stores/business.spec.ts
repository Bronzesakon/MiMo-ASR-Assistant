import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createPinia, setActivePinia } from 'pinia'
import { nextTick } from 'vue'
import { useBusinessStore } from './business'
import { useFilesStore } from './files'
import type { FileInfo, TaskEvent } from '../types'

const ipc = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', () => ({ invoke: ipc }))
vi.mock('./settings', () => ({ useSettingsStore: () => ({
  committedConfig: { polishProvider: 'bailian' }, asrKey: '', polishKey: '',
}) }))

function item(id: string) {
  return { id, path: `E:/audio/${id}.wav`, outputDir: 'E:/results' }
}
function manual(id: string): FileInfo {
  return { ...item(id), name: id, size: 0, duration: 1, progress: 0, status: 'waiting', source: 'manual',
    transcription: '', polished: '', transcriptionWordCount: 0, polishedWordCount: 0, polishStage: 'idle' }
}
async function call(name: string, args: Record<string, unknown>) {
  await useBusinessStore().reply({ request: 'r', name, args })
  return ipc.mock.calls.filter(([cmd]) => cmd === 'business_reply').pop()![1]
}
function event(file: FileInfo, kind: TaskEvent['kind'], sequence = 1) {
  return useBusinessStore().applyEvent({ fileId: file.id, kind, operation: 'transcription', runId: file.runId!,
    schemaVersion: 1, generation: 1, sequence, payload: { text: '内容', error: 'E:/private/secret' } })
}

describe('共享任务业务', () => {
  let history: FileInfo[]
  let concurrency: number
  beforeEach(() => {
    history = []
    concurrency = 1
    setActivePinia(createPinia())
    ipc.mockReset().mockImplementation(async (cmd, args) => {
      if (cmd === 'business_get') return { provider: 'qwen', qwen_configured: true, concurrency }
      if (cmd === 'history_get') return history
      if (cmd === 'history_save') history = args.files
      if (cmd === 'job_export') return ['result.txt', 'result.json', 'result.meta']
      if (cmd === 'load_prompts' || cmd === 'select_prompt') return { selected_prompt_id: 'p', prompts: [{ id: 'p', content: '规整' }] }
      return 1
    })
  })

  it('跨来源 FIFO、路径去重、暂停重排、取消与动态并发', async () => {
    const service = useBusinessStore()
    await service.initialize()
    const files = useFilesStore()
    files.addFile(manual('a'))
    service.transcribe('a')
    const added = await call('submit', { items: [item('b'), item('c'), { ...item('d'), path: 'e:/AUDIO/a.wav' }] })
    expect(added.value[2]).toMatchObject({ id: 'a', duplicate: true })
    const [a, b, c] = files.files
    expect(b.status).toBe('queued')
    event(a, 'progress')
    await call('task', { id: 'a', action: 'pause' })
    event(a, 'paused', 2)
    expect(b.status).toBe('processing')
    await service.task('a', 'resume')
    expect((await call('queue', {})).value.queued.map((f: FileInfo) => f.id)).toEqual(['c', 'a'])
    concurrency = 2
    await service.reload()
    expect(c.status).toBe('processing')
    await service.task('b', 'cancel')
    expect(b.status).toBe('cancelled')
    expect(ipc).toHaveBeenCalledWith('resume_transcription', expect.objectContaining({ fileId: 'a' }))
    event(c, 'failed')
    expect(c.error).toBe('转写失败')
    expect(JSON.stringify(history)).not.toContain('private')
  })

  it('无 MiMo 密钥时转写、自动导出、规整及恢复，历史无凭据', async () => {
    const service = useBusinessStore()
    history = [{ ...manual('old'), status: 'queued' }]
    await service.initialize()
    expect(history[0].status).toBe('failed')
    await call('submit', { items: [item('b')] })
    const file = useFilesStore().files[1]
    const sentence = { speaker_id: 0, text: '结果', begin_time: 0, end_time: 1000, words: [] }
    service.flashResult({ fileId: 'b', result: { model: 'qwen-audio-3.1-asr-flash', text: '结果', duration_ms: 1000,
      usage: { input_tokens: 1 }, parameters: { nested: { api_key: 'sensitive' } },
      chunks: [{ index: 0, start_ms: 0, end_ms: 1000, sentences: [sentence] }] } })
    expect(event(file, 'completed')).toBe(true)
    expect(event(file, 'completed')).toBe(false)
    await nextTick()
    const details = (await call('records', { id: 'b' })).value
    expect(details).toMatchObject({ text: '结果', speakers: [{ index: 0, speaker_id: 0 }], status: 'completed', source: 'mcp' })
    expect(details.paths).toHaveLength(3)
    expect(history[1].paths).toEqual(details.paths)
    expect(JSON.stringify(history)).not.toContain('sensitive')
    await call('polish', { id: 'b' })
    expect(ipc.mock.calls.find(([cmd]) => cmd === 'start_chat')![1].request.apiParams).toMatchObject({
      model: 'qwen3.8-flash', api_key: '', base_url: '',
    })
    await call('cancel_polish', { id: 'b' })
    expect(file.status).toBe('completed')
    expect(ipc.mock.calls.filter(([cmd]) => cmd === 'job_export')).toHaveLength(1)
  })
})
