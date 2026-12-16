// 导出单飞（P6）：按 fileId 维护 exporting 状态，保存对话框与写入期间禁用该文件导出按钮。
// 导出前按 UTF-8 bytes 校验 ≤ capabilities.export.maxBytes；用户取消不显示错误；
// 文件已删除时忽略迟到结果，不创建任何 file state。
import { reactive, ref } from 'vue'
import { invoke } from '@tauri-apps/api/core'
import { useCapabilitiesStore } from '../stores/capabilities'
import { useUiStore } from '../stores/ui'
import { useFilesStore } from '../stores/files'
import type { FlashResult } from '../types'

export type ExportType = 'original' | 'polished'
export type ExportFormat = 'txt' | 'md' | 'json'

// 工作区和文件列表共享同一文件的导出锁；删除或重新转写时不继承前缀选项。
const exporting = ref<Record<string, boolean>>({})
export const prefixed = reactive(new WeakSet<FlashResult>())

export function timestamp(ms: number) {
  const seconds = Math.floor(ms / 1000)
  return [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60, seconds % 60]
    .map(n => String(n).padStart(2, '0')).join(':') + '.' + String(ms % 1000).padStart(3, '0')
}

export function annotatedText(result: FlashResult) {
  // 同步响应可能只有末句带时间。保留未匹配的原文，不能用句子列表替代全文。
  const lines: string[] = []
  let cursor = 0
  for (const chunk of result.chunks) {
    for (const sentence of chunk.sentences) {
      if (!sentence.text) continue
      const at = result.text.indexOf(sentence.text, cursor)
      if (at < 0) continue
      const gap = result.text.slice(cursor, at)
      if (gap.trim()) lines.push(gap)
      const speaker = sentence.speaker_id == null ? '' : ` · 说话人 ${sentence.speaker_id}`
      lines.push(`[第 ${chunk.index} 片 · ${timestamp(sentence.begin_time)}–${timestamp(sentence.end_time)}${speaker}] ${sentence.text}`)
      cursor = at + sentence.text.length
    }
  }
  if (cursor < result.text.length) lines.push(result.text.slice(cursor))
  return lines.join('\n')
}

export interface ExportResult {
  ok: boolean
  code?: 'EMPTY' | 'TOO_LARGE' | 'FAILED'
}

export function useExportFlow() {
  const caps = useCapabilitiesStore()
  const ui = useUiStore()
  const files = useFilesStore()

  function isExporting(fileId: string): boolean {
    return !!exporting.value[fileId]
  }

  function setExporting(fileId: string, v: boolean) {
    if (v) exporting.value[fileId] = true
    else delete exporting.value[fileId]
  }

  function utf8Bytes(text: string): number {
    return new TextEncoder().encode(text).length
  }

  /**
   * 导出内容：先做 UTF-8 bytes 上限校验，再进行后端保存（对话框+写入一体）。
   * callbacks：getContent 取文本，getDefaultName 生成建议文件名（均在文件仍存在时读取）。
   */
  async function exportFile(
    fileId: string,
    type: ExportType,
    format: ExportFormat,
    getContent: (fileId: string, type: ExportType) => string,
    getDefaultName: (fileId: string, type: ExportType) => string,
  ): Promise<ExportResult> {
    if (isExporting(fileId)) return { ok: false }

    setExporting(fileId, true)
    try {
      await caps.ensureLoaded()
      const flash = type === 'original' ? files.files.find(f => f.id === fileId)?.flash : undefined
      let content = getContent(fileId, type)
      if (format === 'json') content = flash ? JSON.stringify(flash, null, 2) : ''
      else if (flash && prefixed.has(flash)) content = annotatedText(flash)
      if (!content) {
        ui.showToastMessage('暂无导出内容', 'error')
        return { ok: false, code: 'EMPTY' }
      }
      const maxBytes = caps.caps?.export.maxBytes ?? 16 * 1024 * 1024
      if (utf8Bytes(content) > maxBytes) {
        ui.showToastMessage(`导出内容超过 ${maxBytes / 1048576} MiB 上限，无法导出`, 'error')
        return { ok: false, code: 'TOO_LARGE' }
      }
      const savedPath = await invoke<string | null>('export_file', {
        content,
        suggestedName: `${getDefaultName(fileId, type)}.${format}`,
        format,
      })
      // 用户取消时后端返回 null，不报错；文件已删除时忽略迟到结果（export 不创建 state）
      if (savedPath) ui.showToastMessage(`已保存: ${savedPath}`, 'success')
      return { ok: true }
    } catch (e) {
      console.error('[导出] 失败:', e)
      ui.showToastMessage('导出失败', 'error')
      return { ok: false, code: 'FAILED' }
    } finally {
      setExporting(fileId, false)
    }
  }

  return { exporting, isExporting, exportFile }
}