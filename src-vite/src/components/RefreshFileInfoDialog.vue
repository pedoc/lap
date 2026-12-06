<template>
  <ModalDialog :title="$t('menu.file.refresh_file_info')" :width="440" @cancel="closeOrCancel">
    <section class="rounded-box p-2 space-y-2 bg-base-300/30 border border-base-content/5 shadow-sm">
      <template v-if="!ready">
        <div class="font-bold uppercase text-[10px] tracking-widest text-base-content/30">{{ $t('msgbox.file_refresh.status') }}</div>
        <div class="space-y-2 px-1 text-xs" role="status" aria-live="polite">
          <div class="flex items-center justify-between gap-2 text-base-content/75">
            <span>{{ $t(checking ? (cancelled ? 'msgbox.file_refresh.cancelling' : 'msgbox.file_refresh.checking') : running ? (cancelled ? 'msgbox.file_refresh.cancelling' : 'msgbox.file_refresh.running') : cancelled ? 'msgbox.file_refresh.cancelled' : 'msgbox.file_refresh.complete') }}</span>
            <span class="tabular-nums">{{ processed.toLocaleString() }} / {{ activeIds.length.toLocaleString() }}</span>
          </div>
          <progress class="progress progress-primary w-full" :value="processed" :max="Math.max(activeIds.length, 1)"></progress>
          <div v-if="!checking" class="flex flex-wrap gap-x-3 gap-y-1 text-base-content/60">
            <span>{{ $t('msgbox.file_refresh.succeeded', { count: succeeded.toLocaleString() }) }}</span>
            <span v-if="warned" class="text-warning">{{ $t('msgbox.file_refresh.metadata_failed', { count: warned.toLocaleString() }) }}</span>
            <span v-if="skipped">{{ $t('msgbox.file_refresh.skipped', { count: skipped.toLocaleString() }) }}</span>
            <span :class="{ 'text-error/70': failed > 0 }">{{ $t('msgbox.file_refresh.failed', { count: failed.toLocaleString() }) }}</span>
          </div>
        </div>
      </template>
      <p v-else class="px-1 text-xs text-base-content/75" role="status">
        {{ $t(filesToUpdate().length ? 'msgbox.file_refresh.pending' : lastError ? 'msgbox.file_refresh.check_failed' : 'msgbox.file_refresh.up_to_date', { count: filesToUpdate().length.toLocaleString() }) }}
      </p>
      <label v-if="ready" class="flex items-center gap-2 px-1 text-xs text-base-content/75 cursor-pointer">
        <input v-model="rebuildPreviews" type="checkbox" class="checkbox checkbox-xs" />
        {{ $t('msgbox.file_refresh.rebuild_previews') }}
      </label>
      <p v-if="lastError" class="text-xs text-error/70 break-words" role="alert">{{ lastError }}</p>
    </section>
    <div class="mt-4 flex justify-end gap-4">
      <button class="t-button-default" :disabled="running && cancelled" @click="closeOrCancel">
        {{ $t(running || (ready && filesToUpdate().length) ? 'msgbox.cancel' : 'msgbox.close') }}
      </button>
      <button v-if="ready && filesToUpdate().length" class="t-button-primary" @click="runRefresh(filesToUpdate())">{{ $t('msgbox.file_refresh.update') }}</button>
    </div>
  </ModalDialog>
</template>

<script setup lang="ts">
import { onMounted, onBeforeUnmount, ref, watch } from 'vue';
import { invoke } from '@tauri-apps/api/core';
import { config, libConfig } from '@/common/config';
import { useUIStore } from '@/stores/uiStore';
import ModalDialog from '@/components/ModalDialog.vue';

type FileRefreshResult = { file: any; size_delta: number; skipped: boolean; warning?: string | null; error?: string | null };
const props = defineProps<{ fileIds: number[]; libraryId: string; finishRefresh: (results: FileRefreshResult[]) => Promise<void> }>();
const emit = defineEmits(['close']);
const uiStore = useUIStore();
const selectionIds = [...new Set(props.fileIds)];
const activeIds = ref(selectionIds);
const pendingIds = ref<number[]>([]);
const checking = ref(true);
const ready = ref(false);
const rebuildPreviews = ref(false);
function filesToUpdate() { return rebuildPreviews.value ? selectionIds : pendingIds.value; }
const running = ref(true);
const cancelled = ref(false);
const processed = ref(0);
const succeeded = ref(0);
const skipped = ref(0);
const failed = ref(0);
const warned = ref(0);
const lastError = ref('');
let disposed = false;

function closeOrCancel() {
  if (running.value) {
    cancelled.value = true;
  } else emit('close');
}
function handleKeyDown(event: KeyboardEvent) {
  if (!uiStore.isInputActive('RefreshFileInfoDialog')) return;
  if (event.key === 'Escape' || (event.key === 'Enter' && !running.value)) {
    event.preventDefault();
    if (event.key === 'Enter' && ready.value && filesToUpdate().length) void runRefresh(filesToUpdate());
    else closeOrCancel();
  }
}
watch(() => libConfig._libraryId, () => { cancelled.value = true; if (!running.value) emit('close'); });
onMounted(async () => {
  uiStore.pushInputHandler('RefreshFileInfoDialog');
  window.addEventListener('keydown', handleKeyDown);
  await checkSelection();
});
async function checkSelection() {
  let batchId: number | undefined;
  try {
    batchId = await invoke<number>('begin_file_refresh_batch', { libraryId: props.libraryId });
    for (const fileId of selectionIds) {
      if (disposed || cancelled.value || libConfig._libraryId !== props.libraryId) break;
      try {
        if (await invoke<boolean>('check_selected_file_info', { libraryId: props.libraryId, fileId, batchId })) pendingIds.value.push(fileId);
      } catch (error) { lastError.value = String(error); }
      processed.value++;
    }
  } catch (error) { lastError.value = String(error); }
  finally {
    if (batchId !== undefined) {
      try { await invoke('end_file_refresh_batch', { batchId }); }
      catch (error) { console.error('Failed to release refresh index:', error); }
    }
    checking.value = false;
    running.value = false;
    ready.value = true;
    if (!disposed && cancelled.value) emit('close');
  }
}
async function runRefresh(ids: number[]) {
  if (disposed || libConfig._libraryId !== props.libraryId) { running.value = false; return; }
  const results: FileRefreshResult[] = [];
  ready.value = false;
  running.value = true;
  activeIds.value = [...ids];
  processed.value = 0;
  lastError.value = '';
  // Sequential background commands bound memory and permit cancellation between
  // files. The backend also checks the library under its library-switch lock.
  let batchId: number | undefined;
  try {
    batchId = await invoke<number>('begin_file_refresh_batch', { libraryId: props.libraryId });
    for (const fileId of activeIds.value) {
      if (disposed || cancelled.value || libConfig._libraryId !== props.libraryId) {
        cancelled.value = true;
        break;
      }
      try {
        const result = await invoke<FileRefreshResult | null>('refresh_selected_file_info', { libraryId: props.libraryId, fileId, batchId, rebuildPreviews: rebuildPreviews.value });
        if (result) {
          results.push(result);
          if (result.warning) warned.value++;
          if (result.error) {
            failed.value++;
            lastError.value = result.error;
          } else if (result.warning) {
            // Warning-only results are reported through the metadata warning count.
          } else if (result.skipped) skipped.value++;
          else succeeded.value++;
        }
        else failed.value++;
      } catch (error) {
        console.error('Failed to refresh selected file:', fileId, error);
        lastError.value = String(error);
        failed.value++;
      }
      processed.value++;
    }
  } catch (error) {
    lastError.value = String(error);
  } finally {
    if (batchId !== undefined) {
      try { await invoke('end_file_refresh_batch', { batchId }); }
      catch (error) { console.error('Failed to release refresh index:', error); }
    }
    try {
      if (!disposed && libConfig._libraryId === props.libraryId) await props.finishRefresh(results);
    } catch (error) {
      lastError.value = String(error);
    } finally {
      running.value = false;
      if (!disposed && cancelled.value) emit('close');
    }
  }
}
onBeforeUnmount(() => {
  disposed = true;
  cancelled.value = true;
  window.removeEventListener('keydown', handleKeyDown);
  uiStore.removeInputHandler('RefreshFileInfoDialog');
});
</script>
