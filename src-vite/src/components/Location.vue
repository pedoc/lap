<template>
  <div class="sidebar-panel">
    <div class="sidebar-panel-header">
      <span class="sidebar-panel-header-title flex-1">{{ titlebar }}<template v-if="locations.length"> ({{ locations.length.toLocaleString() }})</template></span>
      <button type="button" class="btn btn-ghost btn-xs" :title="$t('location_batch.title')" @click="showLocationResolution = true"><IconRefresh class="w-4 h-4" /></button>
      <SortMenuButton v-model="config.settings.locationSort" kind="category" />
    </div>
    <!-- search -->
    <div v-if="locations.length > 0" class="mx-1 mb-2 px-1 shrink-0">
      <div
        :class="[
          'h-8 flex items-center rounded-box transition-colors bg-base-100/40',
          isSearchFocused ? 'border-2 border-primary' : 'border border-base-content/10 hover:border-base-content/30',
        ]"
        @click="searchInputRef?.focus()"
      >
        <IconSearch
          class="ml-2 w-4 h-4 shrink-0"
          :class="isSearchFocused ? 'text-primary/70' : 'text-base-content/30'"
        />
        <input
          ref="searchInputRef"
          type="text"
          v-model="search"
          :placeholder="$t('menu.location.search')"
          class="w-full min-w-0 bg-transparent border-none focus:ring-0 px-2 text-sm placeholder-base-content/30 focus:outline-none"
          maxlength="255"
          @focus="isSearchFocused = true"
          @blur="isSearchFocused = false"
        />
        <button
          v-if="search"
          type="button"
          class="cursor-pointer mr-1 p-1 rounded-box text-base-content/30 hover:text-base-content/70"
          @click.stop="search = ''; searchInputRef?.focus()"
        >
          <IconClose class="w-4 h-4" />
        </button>
      </div>
    </div>
    <div v-if="rows.length" class="flex-1 overflow-auto" role="tree">
      <div v-for="node in rows" :key="node.id" role="treeitem" :aria-level="node.depth + 1" :aria-selected="libConfig.location.nodeId === node.id" :aria-expanded="node.hasChildren ? (expanded.has(node.id) || !!search.trim()) : undefined">
        <div :class="['sidebar-item', libConfig.location.nodeId === node.id ? 'sidebar-item-selected' : 'sidebar-item-hover']" :style="{paddingLeft: `${node.depth * 14}px`}" :title="node.label" @click="selectNode(node)">
          <button v-if="node.hasChildren" type="button" class="shrink-0" :aria-label="node.name" @click.stop="toggleNode(node.id)"><IconRight :class="['w-6 h-6 p-1', (expanded.has(node.id) || search.trim()) && 'rotate-90']" /></button>
          <IconLocation v-else class="w-4 h-4 mx-1 shrink-0" />
          <span class="sidebar-item-label">{{ node.name }}</span>
          <span class="sidebar-item-count">{{ node.count.toLocaleString() }}</span>
        </div>
      </div>
    </div>
    <div v-else-if="!loading" class="mt-2 px-2 text-sm text-center text-base-content/40">{{ search ? $t('tooltip.not_found.location') : $t('tooltip.not_found.location_hint') }}</div>
    <p v-if="error" role="alert" class="px-2 text-xs text-error break-all">{{ error }}</p>
  </div>
  <LocationResolutionDialog v-if="showLocationResolution" :selection="{...libConfig.location}" @cancel="showLocationResolution = false" @resolved="getLocations" />
</template>
<script setup lang="ts">
import { ref, computed, watch, onMounted, onUnmounted } from 'vue';
import { useI18n } from 'vue-i18n';
import { config, libConfig } from '@/common/config';
import { getLocationInfo } from '@/common/api';
import { getCountryName } from '@/common/utils';
import { fileInfoRevision } from '@/common/fileInfoRefresh';
import { visibleLocationRows, locationNodePath, locationNodeChain } from '@/common/locationNames';
import { IconLocation, IconRight, IconSearch, IconClose, IconRefresh } from '@/common/icons';
import SortMenuButton from './SortMenuButton.vue';
import LocationResolutionDialog from './LocationResolutionDialog.vue';
defineProps({titlebar: String});
const locations = ref<any[]>([]);
const expanded = ref(new Set<number>()), search = ref(''), loading = ref(false), error = ref('');
const searchInputRef = ref<HTMLInputElement | null>(null);
const isSearchFocused = ref(false);
const showLocationResolution = ref(false);
// Country rows group their regions; show the localized country name for the
// ISO code the provider stored instead of the raw token.
const { locale } = useI18n();
const displayNodes = computed(() => locations.value.map(node => node.kind === 'country' && node.code
  ? { ...node, name: getCountryName(node.code, locale.value) || node.name }
  : node));
const rows = computed(() => visibleLocationRows(displayNodes.value, expanded.value, search.value, config.settings.locationSort));
let alive = true, generation = 0;
function toggleNode(id:number) {
  const next = new Set(expanded.value); if (next.has(id)) next.delete(id); else next.add(id); expanded.value = next;
}
function selectNode(node:any) {
  Object.assign(libConfig.location, {nodeId:node.id, label:node.label, path:locationNodeChain(node,displayNodes.value)});
  if (node.hasChildren && !expanded.value.has(node.id)) toggleNode(node.id);
}
async function getLocations() {
  const ticket = ++generation, libraryId = libConfig._libraryId;
  loading.value = true; error.value = '';
  try {
    const nodes = await getLocationInfo(config.settings.locationSort, libraryId);
    if (!alive || ticket !== generation || libraryId !== libConfig._libraryId) return;
    locations.value = nodes || [];
    const selected = locations.value.find(node => node.id === libConfig.location.nodeId);
    if (selected) {
      Object.assign(libConfig.location,{label:locationNodePath(selected,displayNodes.value),path:locationNodeChain(selected,displayNodes.value)});
      const byId = new Map(locations.value.map(node => [node.id,node]));
      const next = new Set(expanded.value), visited = new Set();
      for (let node = selected; node && !visited.has(node.id); node = byId.get(node.parentId)) {visited.add(node.id); next.add(node.id);}
      expanded.value = next;
    } else if (libConfig.location.nodeId) Object.assign(libConfig.location,{nodeId:null,label:'',path:[]});
  } catch (reason:any) {if (alive && ticket === generation) error.value = reason?.message || String(reason);}
  finally {if (alive && ticket === generation) loading.value = false;}
}
watch(fileInfoRevision, getLocations);
watch(() => libConfig._libraryId, () => {locations.value = []; expanded.value = new Set(); search.value = ''; showLocationResolution.value = false; void getLocations();});
onMounted(getLocations);
onUnmounted(() => {alive = false; generation++;});
</script>
