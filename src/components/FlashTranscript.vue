<script setup lang="ts">
import { computed, ref } from 'vue'
import type { FileInfo, FlashResult } from '../types'
import { prefixed, timestamp, useExportFlow, type ExportFormat } from '../composables/useExportFlow'

const props = defineProps<{ file: FileInfo; result: FlashResult }>()
const flow = useExportFlow()
const hasTimes = computed(() => props.result.chunks.some(c => c.sentences.length))
const timeline = ref(hasTimes.value)
const expanded = ref(new Set<string>())
const includePrefix = computed({
  get: () => prefixed.has(props.result),
  set: (enabled: boolean) => enabled ? prefixed.add(props.result) : prefixed.delete(props.result),
})
function download(format: ExportFormat) {
  const { file, result } = props
  const name = file.name.replace(/\.[^.]+$/, '')
  void flow.exportFile(file.id, 'original', format, () => result.text,
    () => `${name}_${format === 'json' ? '转写结果' : '原文'}`)
}
</script>

<template>
  <section class="flash">
    <div class="bar">
      <button :aria-pressed="!timeline" @click="timeline = false">全文</button>
      <button :aria-pressed="timeline" :disabled="!result.chunks.length" @click="timeline = true">时间轴</button>
      <details>
        <summary>用量与参数</summary>
        <div>{{ result.model }} · 音频 {{ timestamp(result.duration_ms) }}</div>
        <div v-if="result.usage.duration != null">累计请求时长（含重叠）{{ result.usage.duration }} 秒</div>
        <div>Token：输入 {{ result.usage.input_tokens ?? '未知' }}，输出 {{ result.usage.output_tokens ?? '未知' }}，合计 {{ result.usage.total_tokens ?? '未知' }}</div>
        <pre>{{ JSON.stringify(result.parameters, null, 2) }}</pre>
      </details>
    </div>
    <div class="bar">
      <span>导出</span>
      <button v-for="format in (['txt', 'md', 'json'] as const)" :key="format" :disabled="flow.isExporting(file.id)" @click="download(format)">{{ format.toUpperCase() }}</button>
      <label v-if="hasTimes"><input v-model="includePrefix" type="checkbox" /> 文本附带片号、时间和说话人</label>
    </div>
    <template v-if="timeline">
      <p v-if="result.parameters.speaker_diarization_enabled">说话人编号仅在当前分片内有效。</p>
      <div v-for="chunk in result.chunks" :key="chunk.index" class="chunk">
        <div class="meta">第 {{ chunk.index }} 片 · {{ timestamp(chunk.start_ms) }} – {{ timestamp(chunk.end_ms) }}</div>
        <p v-if="!chunk.sentences.length">本片没有句级时间戳</p>
        <div v-for="(sentence, i) in chunk.sentences" :key="i" class="sentence">
          <div class="meta">{{ timestamp(sentence.begin_time) }} – {{ timestamp(sentence.end_time) }}
            <strong v-if="sentence.speaker_id != null">说话人 {{ sentence.speaker_id }}</strong>
          </div>
          <div class="text">{{ sentence.text }}</div>
          <details v-if="sentence.words.length" @toggle="($event.target as HTMLDetailsElement).open ? expanded.add(`${chunk.index}:${i}`) : expanded.delete(`${chunk.index}:${i}`)">
            <summary>逐词时间 · {{ sentence.words.length }}</summary>
            <template v-if="expanded.has(`${chunk.index}:${i}`)">
              <div v-for="(word, j) in sentence.words" :key="j" class="word">
                <span class="meta">{{ timestamp(word.begin_time) }} – {{ timestamp(word.end_time) }}</span>
                <strong v-if="word.speaker_id != null">说话人 {{ word.speaker_id }}</strong>
                <span>{{ word.text }}{{ word.punctuation }}</span>
              </div>
            </template>
          </details>
        </div>
      </div>
    </template>
    <div v-else class="text">{{ result.text || file.transcription }}</div>
  </section>
</template>

<style scoped>
.flash { font-size: 12px; line-height: 1.65; color: var(--text-secondary); overflow-wrap: anywhere; }
.bar, .word { display: flex; align-items: center; flex-wrap: wrap; gap: var(--space-2); margin-bottom: var(--space-2); }
button { height: 26px; padding: 0 var(--space-2); border: 1px solid var(--border-default); border-radius: var(--radius-sm); background: transparent; color: inherit; font: inherit; }
button, summary, label { cursor: pointer; }
button:hover:not(:disabled), button[aria-pressed='true'] { color: var(--accent); border-color: var(--accent); background: var(--bg-hover); }
button:disabled { opacity: .6; cursor: default; }
input { accent-color: var(--accent); vertical-align: middle; }
.bar details[open] { width: 100%; }
pre { white-space: pre-wrap; max-height: 180px; overflow: auto; user-select: text; }
.chunk { border-top: 1px solid var(--border-default); margin-top: var(--space-4); padding-top: var(--space-3); user-select: text; }
.meta { font-variant-numeric: tabular-nums; }
.chunk > .meta { font-weight: 600; color: var(--text-primary); }
.sentence { margin-top: var(--space-3); }
.text { font-size: 14px; line-height: 1.75; color: var(--text-primary); user-select: text; white-space: pre-wrap; }
strong { color: var(--accent); font-weight: 500; margin-left: var(--space-1); }
.word { margin: var(--space-1) 0; }
</style>
