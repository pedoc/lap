<template>
  <ModalDialog class="w-160" :title="isFilterMode ? $t('structured_search.title') : isThemeMode ? $t(isNew ? 'themes.add' : 'themes.edit') : isNew ? $t('album.smart_edit.title_add') : $t('album.smart_edit.title_edit')" :position-key="isFilterMode ? 'structured-search' : 'smart-album-edit'" @cancel="clickCancel">
    <SmartAlbumPhotoPicker v-if="referenceRule" @select="(id:number)=>{referenceRule.value.fileId=id;referenceRule=null;}" @cancel="referenceRule=null" />
    <section
      class="min-h-0 max-h-[50vh] overflow-y-auto pr-1"
      @dragenter.stop
      @dragover.stop
      @dragleave.stop
      @drop.stop
    >
      <p v-if="locationOptionsError" role="alert" class="mb-2 text-xs text-error break-all">{{ locationOptionsError }}</p>
      <p v-if="isFilterMode" class="mb-3 text-xs leading-relaxed text-base-content/60">{{ $t('structured_search.scope') }}</p>
      <p v-if="optionsError" role="alert" class="mb-2 text-xs text-error">{{ $t('structured_search.options_error', { error: optionsError }) }} <button type="button" class="link" @click="initializeOptions">{{ $t('structured_search.retry') }}</button></p>
      <div v-if="!isFilterMode && (!isThemeMode || themeAdvanced)" class="flex gap-2 mb-3">
        <select v-model="template" class="select select-sm flex-1" @change="applyTemplate"><option value="">{{ $t('smart_albums.template') }}</option><option v-for="item in SMART_TEMPLATES" :key="item" :value="item">{{ $t(`smart_albums.templates.${item}`) }}</option></select>
        <select v-model="parentId" class="select select-sm flex-1" :aria-label="$t('smart_albums.move')"><option :value="null">{{ $t('smart_albums.root') }}</option><option v-for="row in folderOptions" :key="row.node.id" :value="row.node.id">{{ row.path }}</option></select>
      </div>
      <div class="w-full grid grid-cols-[92px_1fr] gap-x-4 gap-y-3 items-start text-xs select-none">
        <template v-if="!isFilterMode">
        <div class="h-8 flex items-center text-[10px] uppercase tracking-widest font-bold text-base-content/30">{{ $t('album.smart_edit.name') }}</div>
        <input ref="inputNameRef" v-model="name" type="text" maxlength="255" class="w-full input input-sm text-xs font-semibold" :placeholder="$t('album.smart_edit.validation_name')" />

        <template v-if="!isThemeMode || themeAdvanced">
        <div class="h-8 flex items-start pt-2 text-[10px] uppercase tracking-widest font-bold text-base-content/30">{{ $t('album.smart_edit.description') }}</div>
        <textarea
          v-if="showDescription"
          ref="descriptionRef"
          v-model="description"
          rows="2"
          maxlength="1024"
          class="w-full textarea textarea-sm min-h-[56px] max-h-[120px] text-xs font-semibold"
        ></textarea>
        <TButton
          v-else
          :icon="IconEdit"
          :buttonSize="'small'"
          :tooltip="$t('album.smart_edit.description')"
          @click="showDescriptionInput"
        />
        </template>
        </template>

        <section v-if="isThemeMode && !themeAdvanced && simpleThemeRule" class="col-span-2 rounded-box border border-base-content/10 bg-base-300/20 p-3 shadow-sm space-y-2">
          <label class="block space-y-1">
            <span class="block text-xs text-base-content/70">{{ $t('themes.match_by') }}</span>
            <select :value="simpleThemeRule.field" class="select select-sm text-xs w-full" @change="setThemeMatchType(($event.target as HTMLSelectElement).value)">
              <option value="semantic">{{ $t('themes.match_text') }}</option>
              <option value="similar_image">{{ $t('themes.match_reference') }}</option>
            </select>
          </label>
          <RuleValueControl :rule="simpleThemeRule" :tag-options="tagOptions" :person-options="personOptions" :album-options="albumOptions" :collection-options="collectionOptions" :camera-options="cameraOptions" :lens-options="lensOptions" :location-options="locationOptions" :file-type-options="fileTypeOptions" :culling-options="cullingOptions" :media-subtype-options="mediaSubtypeOptions" :extension-options="extensionOptions" />
        </section>

        <section v-if="!isFilterMode && (!isThemeMode || themeAdvanced)" class="col-span-2 rounded-box border border-base-content/10 bg-base-300/20 p-3 shadow-sm">
          <div class="grid grid-cols-3 gap-2">
            <label class="min-w-0 space-y-1">
              <span class="block text-[10px] uppercase tracking-widest font-bold text-base-content/30">{{ $t('album.smart_edit.sort') }}</span>
              <select v-model.number="sortType" class="select select-sm text-xs w-full">
                <option v-for="option in sortOptions" :key="option.value" :value="option.value">{{ option.label }}</option>
              </select>
            </label>
            <label class="min-w-0 space-y-1">
              <span class="block text-[10px] uppercase tracking-widest font-bold text-base-content/30">{{ $t('album.smart_edit.order') }}</span>
              <select v-model.number="sortOrder" class="select select-sm text-xs w-full" :disabled="isRandomSort">
                <option v-for="option in sortOrderOptions" :key="option.value" :value="option.value">{{ option.label }}</option>
              </select>
            </label>
            <label class="min-w-0 space-y-1">
              <span class="block text-[10px] uppercase tracking-widest font-bold text-base-content/30">{{ $t('album.smart_edit.group') }}</span>
              <select v-model.number="displayedGroupType" class="select select-sm text-xs w-full" :disabled="isRandomSort">
                <option v-for="option in groupOptions" :key="option.value" :value="option.value">{{ option.label }}</option>
              </select>
            </label>
          </div>
        </section>

        <section v-if="!isThemeMode || themeAdvanced" class="col-span-2 rounded-box border border-base-content/10 bg-base-300/20 p-3 shadow-sm">
          <SmartAlbumRules :group="rootGroup" :depth="0" :total="ruleCount" :make-rule="makeRule">
            <template #rule="{rule}">
              <div class="grid grid-cols-[minmax(0,1fr)_88px] gap-2">
                <select v-model="rule.field" class="select select-sm text-xs w-full" @change="resetRule(rule)"><option v-for="field in fieldOptions" :key="field.value" :value="field.value">{{ field.label }}</option></select>
                <select v-model="rule.operator" class="select select-sm text-xs w-full" @change="resetRuleValue(rule)"><option v-for="operator in getOperatorOptions(rule.field)" :key="operator.value" :value="operator.value">{{ operator.label }}</option></select>
                <RuleValueControl class="col-span-2" :rule="rule" :tag-options="tagOptions" :person-options="personOptions" :album-options="albumOptions" :collection-options="collectionOptions" :camera-options="cameraOptions" :lens-options="lensOptions" :location-options="locationOptions" :file-type-options="fileTypeOptions" :culling-options="cullingOptions" :media-subtype-options="mediaSubtypeOptions" :extension-options="extensionOptions" />
              </div>
            </template>
          </SmartAlbumRules>
          <p v-if="hasObjectRules(rules)" class="text-xs mt-2 opacity-60">{{ $t('objects.smart_hint') }}</p>
          <p v-if="hasOcrRules(rules)" class="text-xs mt-2 opacity-60">{{ $t('ocr.smart_hint') }}</p>
          <div class="text-xs mt-2 text-base-content/40">{{ $t('album.smart_edit.rules_count',{count:ruleCount,max:maxRules}) }}</div>
        </section>
        <button v-if="isThemeMode" type="button" class="col-span-2 btn btn-ghost btn-sm justify-self-start" :disabled="themeAdvanced && !simpleThemeRule" :aria-expanded="themeAdvanced" @click="themeAdvanced = !themeAdvanced">{{ $t(themeAdvanced ? 'themes.simple_mode' : 'themes.more_conditions') }}</button>
      </div>
    </section>

    <section class="mt-3 max-h-[25vh] overflow-y-auto space-y-2">
      <div class="flex gap-2"><button class="btn btn-sm" :disabled="!!validationMessage || previewBusy" @click="previewResults"><span v-if="previewBusy" class="loading loading-spinner loading-xs"></span>{{ $t('smart_albums.preview') }}</button><button v-if="hasSemanticRules(rules)" class="btn btn-ghost btn-sm" @click="recalibrate">{{ $t('smart_albums.model_changed') }}</button></div>
      <p v-if="previewError" role="alert" class="text-error text-xs break-all">{{ $t('smart_albums.preview_error',{error:previewError}) }}</p>
      <p v-if="preview" class="text-xs" :class="previewStale ? 'text-warning' : ''">{{ previewStale ? $t('smart_albums.preview_stale') : $t('smart_albums.preview_count',{count:preview.count}) }}</p>
      <div v-if="preview && !previewStale" class="flex gap-1 overflow-x-auto"><img v-for="file in preview.files" :key="file.id" :src="file.previewUrl" :title="file.name" class="w-12 h-12 object-cover rounded" /></div>
      <SmartAlbumStatus v-if="hasAiRules(rules)" :params="queryParams()" @retry="previewResults" />
      <details v-if="includeIds.length || excludeIds.length" class="text-xs"><summary class="cursor-pointer">{{ $t('smart_albums.adjustments') }} — {{ $t('smart_albums.included',{count:includeIds.length}) }} / {{ $t('smart_albums.excluded',{count:excludeIds.length}) }}</summary>
        <div class="max-h-28 overflow-auto mt-2"><div v-for="id in includeIds" :key="'i'+id">+ #{{ id }} <button class="link" @click="includeIds = includeIds.filter(v=>v!==id)">{{ $t('smart_albums.reset') }}</button></div><div v-for="id in excludeIds" :key="'e'+id">− #{{ id }} <button class="link" @click="excludeIds = excludeIds.filter(v=>v!==id)">{{ $t('smart_albums.reset') }}</button></div></div>
        <button class="btn btn-ghost btn-xs mt-1" @click="includeIds=[];excludeIds=[]">{{ $t('smart_albums.clear_adjustments') }}</button>
      </details>
    </section>
    <p v-if="hasSemanticRules(rules) && (!preview || previewStale)" class="text-xs mt-2 text-warning">{{ $t('smart_albums.preview_required') }}</p>
    <div v-if="validationMessage" class="mt-3 text-xs text-warning">{{ validationMessage }}</div>

    <div class="mt-2 p-2 flex justify-end space-x-4">
      <button class="t-button-default" @click="clickCancel">{{ $t('msgbox.cancel') }}</button>
      <button class="t-button-primary" :disabled="!canSave || (isFilterMode && optionsBusy)" @click="clickOk"><span v-if="isFilterMode && optionsBusy" class="loading loading-spinner loading-xs"></span>{{ $t(isFilterMode ? 'structured_search.apply' : 'msgbox.ok') }}</button>
    </div>
  </ModalDialog>
</template>

<script setup lang="ts">
import { mediaViewSortOptions } from '@/common/mediaViews';
import { mediaSortOptions } from '@/common/mediaTitle';
import { computed, defineComponent, h, nextTick, onMounted, onUnmounted, ref, watch } from 'vue';
import { useI18n } from 'vue-i18n';
import SmartAlbumPhotoPicker from './SmartAlbumPhotoPicker.vue';
import SmartAlbumRules from './SmartAlbumRules.vue';
import SmartAlbumStatus from './SmartAlbumStatus.vue';
import { SMART_TAG_CATEGORIES } from '@/common/smartTags';
import { themeDisplayName } from '@/common/smartThemes';
import { useObjects } from '@/common/objects';
import { OBJECT_STATES, objectClassName } from '@/common/objectUi';
import { MAX_SMART_RULES, smartChildren, smartRuleCount, smartTemplateRules, SMART_TEMPLATES, smartTreeRows, isSmartFolder, visitSmartRules, hasSemanticRules, hasOcrRules, hasViewRules, hasObjectRules, hasAiRules } from '@/common/smartAlbums';
import { listen } from '@tauri-apps/api/event';
import { config, libConfig } from '@/common/config';
import { getSmartQueryCountAndSum, getSmartQueryFiles, getSmartAlbumStatus, getFileThumbById } from '@/common/api';
import { getThumbnailDataUrl, isWin, getThumbUrl } from '@/common/utils';
import { locationNodePath } from '@/common/locationNames';
import { getAllTags, getCameraInfo, getLensInfo, getLocationInfo, getPersons, getSupportedFormatExtensions, listAlbums, listCollections } from '@/common/api';
import { IconAdd, IconEdit, IconTrash } from '@/common/icons';
import { useUIStore } from '@/stores/uiStore';
import { GROUP } from '@/common/constants';
import ModalDialog from '@/components/ModalDialog.vue';
import SearchableSelect from '@/components/SearchableSelect.vue';
import TButton from '@/components/TButton.vue';

const props = defineProps({
  mode: { type: String, default: 'album' },
  parentId: { type: String, default: null },
  nodes: { type: Array, default: () => [] },
  smartAlbum: {
    type: Object,
    default: null,
  },
});

const emit = defineEmits(['ok', 'cancel']);
const isFilterMode = computed(() => props.mode === 'filter');
const isThemeMode = computed(() => props.mode === 'theme');
const { t, locale, messages } = useI18n();
const { view: objectModelView } = useObjects();
const objectOptions = computed(() => (objectModelView.value?.classes || []).map((label:any) => ({value:label.key,label:objectClassName(label,t)})));
const uiStore = useUIStore();
const localeMsg = computed(() => messages.value[locale.value] as any);
const inputNameRef = ref<HTMLInputElement | null>(null);
const descriptionRef = ref<HTMLTextAreaElement | null>(null);
const rulesListRef = ref<HTMLElement | null>(null);
const editLibraryId = libConfig._libraryId;
const referenceRule = ref<any>(null);
const maxRules = MAX_SMART_RULES;
const parentId = ref(props.smartAlbum?.parentId || props.parentId || null);
const folderOptions = computed(() =>
  smartTreeRows((props.nodes as any[]).map((n) => ({ ...n, expanded: true }))).filter((r) =>
    isSmartFolder(r.node),
  ),
);
const includeIds = ref<number[]>([...(props.smartAlbum?.query?.includeFileIds || [])]);
const excludeIds = ref<number[]>([...(props.smartAlbum?.query?.excludeFileIds || [])]);
const template = ref('');
const preview = ref<any>(null);
const previewError = ref('');
const previewBusy = ref(false);
let previewToken = 0;
let editDisposed = false;
const rootGroup = computed(() => ({
  id: 'root',
  field: 'group',
  get operator() {
    return matchMode.value;
  },
  set operator(value: string) {
    matchMode.value = value;
  },
  value: { rules: rules.value },
}));
const ruleCount = computed(() => smartRuleCount(rules.value));
function serializeRule(rule: any): any {
  return {
    id: rule.id,
    field: rule.field,
    operator: rule.operator,
    value:
      rule.field === 'group' ? { rules: smartChildren(rule).map(serializeRule) } : normalizeRuleValue(rule),
  };
}
function queryParams() {
  return {
    version: 2,
    match: matchMode.value,
    rules: rules.value.map(serializeRule),
    includeFileIds: includeIds.value,
    excludeFileIds: excludeIds.value,
    sortType: sortType.value,
    sortOrder: sortOrder.value,
    groupBy: 0,
  };
}
const ocrPreviewRevision = ref(0);
const viewPreviewRevision = ref(0);
const ocrPreviewStops: Array<() => void> = [];
const previewSignature = computed(() => JSON.stringify([queryParams(), hasOcrRules(rules.value) ? [config.settings.ai?.ocrProfile, ocrPreviewRevision.value] : null, hasObjectRules(rules.value) ? [config.settings.ai?.detectionProfile, ocrPreviewRevision.value] : null, (hasViewRules(rules.value) || [11,12].includes(sortType.value)) ? viewPreviewRevision.value : null]));
const previewStale = computed(() => preview.value && preview.value.signature !== previewSignature.value);
function applyTemplate() {
  if (!template.value) return;
  rules.value = smartTemplateRules(template.value, makeRule);
  matchMode.value = 'all';
  if (!name.value.trim()) name.value = t(`smart_albums.templates.${template.value}`);
  template.value = '';
}
function recalibrate() {
  visitSmartRules(rules.value, (rule) => {
    if (['semantic', 'similar_image'].includes(rule.field)) delete rule.value.modelProfile;
  });
  preview.value = null;
  previewError.value = '';
}
async function previewResults() {
  if (validationMessage.value) return;
  const token = ++previewToken;
  const library = libConfig._libraryId;
  const signature = previewSignature.value;
  const params = JSON.parse(signature)[0];
  previewBusy.value = true;
  previewError.value = '';
  try {
    const [count, files, status] = await Promise.all([
      getSmartQueryCountAndSum(params),
      getSmartQueryFiles(params, 0, 12),
      hasAiRules(rules.value) ? getSmartAlbumStatus(params) : Promise.resolve({}),
    ]);
    if (
      editDisposed ||
      token !== previewToken ||
      library !== libConfig._libraryId ||
      signature !== previewSignature.value
    )
      return;
    const previews = await Promise.all(
      files.map(async (file: any) => {
        try {
          return {
            ...file,
            previewUrl: isWin
              ? getThumbnailDataUrl(await getFileThumbById(file.id, 128, false), '', false, 128)
              : getThumbUrl(file.id, false, 128),
          };
        } catch {
          return { ...file, previewUrl: '' };
        }
      }),
    );
    if (
      editDisposed ||
      token !== previewToken ||
      library !== libConfig._libraryId ||
      signature !== previewSignature.value
    )
      return;
    if (status.profile)
      visitSmartRules(rules.value, (rule) => {
        if (['semantic', 'similar_image'].includes(rule.field) && !rule.value.modelProfile)
          rule.value.modelProfile = status.profile;
      });
    preview.value = { count: count[0], files: previews, status, signature: previewSignature.value };
  } catch (error) {
    if (!editDisposed && token === previewToken && signature === previewSignature.value)
      previewError.value = String(error);
  } finally {
    if (token === previewToken) previewBusy.value = false;
  }
}

watch(
  () => libConfig._libraryId,
  (library) => {
    if (library !== editLibraryId) {
      previewToken++;
      emit('cancel');
    }
  },
);
const isNew = computed(() => !props.smartAlbum?.id);
const initialDisplayName = props.smartAlbum ? themeDisplayName(props.smartAlbum, t) : '';
const name = ref(initialDisplayName);
const description = ref(props.smartAlbum?.description || '');
const showDescription = ref(description.value.trim().length > 0);
const matchMode = ref(props.smartAlbum?.query?.match === 'any' ? 'any' : 'all');
const sortType = ref(Number(props.smartAlbum?.sort?.type ?? config.search.sortType ?? 0));
const sortOrder = ref(Number(props.smartAlbum?.sort?.order ?? config.search.sortOrder ?? 1));
const groupType = ref(Number(props.smartAlbum?.group?.type ?? config.search.groupBy ?? 0));
const isRandomSort = computed(() => sortType.value === 7);
const displayedGroupType = computed({
  get: () => isRandomSort.value ? GROUP.NONE : groupType.value,
  set: (value: number) => { groupType.value = Number(value); },
});

const tagOptions = ref<any[]>([]);
const personOptions = ref<any[]>([]);
const albumOptions = ref<any[]>([]);
const collectionOptions = ref<any[]>([]);
const cameraOptions = ref<any[]>([]);
const lensOptions = ref<any[]>([]);
const locationOptions = ref<any[]>([]);
const locationOptionsError = ref('');
const extensionOptions = ref<any[]>([]);
const rules = ref<any[]>(cloneRules(props.smartAlbum?.query?.rules));
const simpleThemeRule = computed(() => rules.value.length === 1 && ['semantic', 'similar_image'].includes(rules.value[0].field) && rules.value[0].operator === 'matches' ? rules.value[0] : null);
const themeAdvanced = ref(isThemeMode.value && !simpleThemeRule.value);
function setThemeMatchType(field: string) {
  if (!simpleThemeRule.value || !['semantic', 'similar_image'].includes(field) || simpleThemeRule.value.field === field) return;
  simpleThemeRule.value.field = field;
  resetRule(simpleThemeRule.value);
}

const fileTypeOptions = computed(() => [
  { value: 1, label: localeMsg.value.toolbar.filter?.file_type_options?.[1] || 'Images' },
  { value: 4, label: localeMsg.value.toolbar.filter?.file_type_options?.[2] || 'RAW' },
  { value: 2, label: localeMsg.value.toolbar.filter?.file_type_options?.[3] || 'Video' },
]);

const cullingOptions = computed(() => [
  { value: 0, label: t('culling.unreviewed') },
  { value: 1, label: t('culling.picks') },
  { value: 2, label: t('culling.rejected') },
]);

const mediaSubtypeOptions = computed(() => [
  ...['animated', 'screenshot', 'burst', 'panorama'].map(value => ({ value, label: t('media_lifecycle.types.' + value) })),
  { value: 'motion_photo', label: t('album.smart_edit.media_subtypes.live_motion_photos') },
  { value: 'raw_jpeg_pair', label: t('album.smart_edit.media_subtypes.raw_jpeg_pair') },
]);

function indexedOptions(labels: unknown, fallbacks: string[]) {
  const values = Array.isArray(labels) ? labels : [];
  return fallbacks.map((fallback, value) => ({
    value,
    label: String(values[value] || fallback),
  }));
}

const sortOptions = computed(() => mediaViewSortOptions(mediaSortOptions(indexedOptions(
  localeMsg.value.toolbar.filter?.sort_type_options,
  ['Taken Date', 'Created Date', 'Modified Date', 'Name', 'Size', 'Dimension', 'Duration', 'Random'],
), t('media_title.filename'), t('media_title.sort')), t('media_views.count'), t('media_views.last_viewed')));

const sortOrderOptions = computed(() => indexedOptions(
  localeMsg.value.toolbar.filter?.sort_order_options,
  ['Ascending', 'Descending'],
));

const groupOptions = computed(() => {
  const labels = localeMsg.value.toolbar.filter?.group_type_options || [];
  return [GROUP.NONE, GROUP.FOLDER, GROUP.DAY, GROUP.MONTH, GROUP.YEAR, GROUP.FILE_TYPE, GROUP.CULLING, GROUP.RATING, GROUP.CAMERA, GROUP.LENS, GROUP.LOCATION]
    .map(value => ({ value, label: String(labels[value] || '') }))
    .filter(option => option.label);
});

const fieldOptions = computed(() => [
  { value: 'object_state', label: t('objects.smart_state') },
  { value: 'object_class', label: t('objects.smart_class') },
  { value: 'object_count', label: t('objects.smart_count') },
  { value: 'ocr_text', label: t('ocr.smart_text') },
  { value: 'ocr_state', label: t('ocr.smart_state') },
  { value: 'semantic', label: t('smart_albums.semantic') },
  { value: 'similar_image', label: t('smart_albums.similar_image') },
  { value: 'anniversary', label: t('smart_albums.anniversary') },
  // Source
  { value: 'album', label: t('album.smart_edit.fields.album') },
  { value: 'collection', label: t('album.smart_edit.fields.collection') },

  // Workflow
  { value: 'favorite', label: t('album.smart_edit.fields.favorite') },
  { value: 'rating', label: t('album.smart_edit.fields.rating') },
  { value: 'view_count', label: t('media_views.count') },
  { value: 'date_viewed', label: t('media_views.last_viewed') },
  { value: 'culling', label: t('album.smart_edit.fields.culling') },

  // Organization
  { value: 'tag', label: t('album.smart_edit.fields.tag') },
  { value: 'person', label: t('album.smart_edit.fields.person') },

  // Date
  { value: 'date_taken', label: t('album.smart_edit.fields.date_taken') },
  { value: 'date_created', label: t('album.smart_edit.fields.date_created') },
  { value: 'date_modified', label: t('album.smart_edit.fields.date_modified') },

  // File
  { value: 'folder_name', label: t('album.smart_edit.fields.folder_name') },
  { value: 'title', label: t('media_title.label') },
  { value: 'name', label: t('media_title.filename') },
  { value: 'file_type', label: t('album.smart_edit.fields.file_type') },
  { value: 'media_subtype', label: t('album.smart_edit.fields.media_subtype') },
  { value: 'extension', label: t('album.smart_edit.fields.extension') },
  { value: 'orientation', label: t('album.smart_edit.fields.orientation') },
  { value: 'width', label: t('album.smart_edit.fields.width') },
  { value: 'height', label: t('album.smart_edit.fields.height') },
  { value: 'duration', label: t('album.smart_edit.fields.duration') },
  { value: 'size', label: t('album.smart_edit.fields.size') },

  // Capture
  { value: 'camera', label: t('album.smart_edit.fields.camera') },
  { value: 'lens', label: t('album.smart_edit.fields.lens') },

  // Location
  { value: 'location', label: t('album.smart_edit.fields.location') },
  { value: 'has_gps', label: t('album.smart_edit.fields.has_gps') },
].filter(option => !isFilterMode.value || !['semantic', 'similar_image'].includes(option.value)));

const allRulesComplete = computed(() => rules.value.length > 0 && rules.value.every(rule => isRuleValid(rule)));

const validationMessage = computed(() => {
  if (ruleCount.value > maxRules) return t('album.smart_edit.validation_rule');
  if (rules.value.length === 0) return t('album.smart_edit.validation_rule');
  const incomplete = rules.value.filter(rule => !isRuleValid(rule));
  if (incomplete.length === 0) return '';
  // Library-backed rules start empty by design; the empty picker already shows
  // what is expected, so don't flash the warning until a value is chosen.
  if (incomplete.every(rule => rule.value === null || rule.value === undefined || rule.value === '')) return '';
  return t('album.smart_edit.validation_rule');
});
const canSave = computed(
  () =>
    libConfig._libraryId === editLibraryId &&
    (isFilterMode.value || name.value.trim().length > 0) &&
    (!isFilterMode.value || !hasSemanticRules(rules.value)) &&
    validationMessage.value.length === 0 &&
    (!hasSemanticRules(rules.value) || Boolean(preview.value && !previewStale.value && !previewError.value)),
);


function makeRule(field = 'date_taken') {
  const rule = {
    id: crypto.randomUUID?.() || `${Date.now()}-${Math.random()}`,
    field,
    operator: getOperatorOptions(field)[0]?.value || 'is',
    value: null,
  };
  setDefaultRuleValue(rule);
  return rule;
}

function cloneRules(source: any[] | undefined) {
  const cloned = Array.isArray(source)
    ? source.map(rule => normalizeRuleForEdit(rule))
    : [];
  return cloned.length > 0 ? cloned : [makeRule(isThemeMode.value ? 'semantic' : 'date_taken')];
}

function normalizeRuleForEdit(rule: any) {
  const sourceField = rule.field || 'file_type';
  const field = normalizeRuleFieldForEdit(rule);
  return {
    id: rule.id || crypto.randomUUID?.() || `${Date.now()}-${Math.random()}`,
    field,
    operator: rule.operator || getOperatorOptions(field)[0]?.value || 'is',
    value: sourceField === 'group' ? {rules: smartChildren(rule).map(normalizeRuleForEdit)} : normalizeRuleValueForEdit(sourceField, cloneValue(rule.value)),
  };
}

function getOperatorOptions(field: string) {
  const op = (key: string) => ({ value: key, label: t(`album.smart_edit.operators.${key}`) });
  if (['semantic','similar_image'].includes(field)) return [{value:'matches',label:'≥'}, {value:'not_matches',label:'<'}];
  if (field === 'anniversary') return [op('is')];
  if (field === 'title') return [op('contains'), op('not_contains'), op('empty'), op('not_empty')];
  if (['folder_name', 'name', 'ocr_text'].includes(field)) return [op('contains'), op('not_contains')];
  if (field === 'object_state') return [op('is'),op('is_not')];
  if (field === 'object_class') return [op('has'),op('not_has')];
  if (field === 'object_count') return [{value:'eq',label:'='},{value:'gte',label:'≥'},{value:'lte',label:'≤'}];
  if (field === 'ocr_state') return [op('is'), op('is_not')];
  if (['file_type', 'media_subtype', 'extension', 'album'].includes(field)) return [op('is'), op('is_not')];
  if (['collection', 'camera', 'lens', 'location'].includes(field)) return [op('is'), op('is_not'), op('empty'), op('not_empty')];
  if (field === 'favorite' || field === 'has_gps') return [op('is')];
  if (field === 'culling') return [op('is'), op('is_not')];
  if (field === 'orientation') return [op('is')];
  if (['rating', 'view_count'].includes(field)) return [op('is'), op('is_not'), op('gt'), op('gte'), op('lt'), op('lte'), op('between'), op('empty'), op('not_empty')];
  if (isDateRuleField(field)) return [{ value: 'is', label: t('album.smart_edit.operators.in_period') }, op('on'), op('before'), op('after'), op('between'), op('in_last'), op('older_than')];
  if (['size', 'width', 'height', 'duration'].includes(field)) return [op('is'), op('is_not'), op('gt'), op('gte'), op('lt'), op('lte'), op('between'), op('empty'), op('not_empty')];
  if (field === 'tag' || field === 'person') return [op('has'), op('not_has'), op('empty'), op('not_empty')];
  return [op('is')];
}

function resetRule(rule: any) {
  rule.operator = getOperatorOptions(rule.field)[0]?.value || 'is';
  setDefaultRuleValue(rule);
}

function resetRuleValue(rule: any) {
  setDefaultRuleValue(rule);
}

function setDefaultRuleValue(rule: any) {
  if (rule.field === 'semantic') rule.value = {prompt:'',threshold:0.25};
  else if (rule.field === 'similar_image') rule.value = {fileId:null,threshold:0.5};
  else if (rule.field === 'anniversary') rule.value = true;
  else if (['folder_name', 'name', 'title', 'ocr_text'].includes(rule.field)) rule.value = '';
  else if (rule.field === 'object_state') rule.value = 'detected';
  else if (rule.field === 'object_class') rule.value = objectOptions.value[0]?.value || '';
  else if (rule.field === 'object_count') rule.value = {classKey:objectOptions.value[0]?.value || '',count:1};
  else if (rule.field === 'ocr_state') rule.value = 'text';
  else if (rule.field === 'file_type') rule.value = 1;
  else if (rule.field === 'media_subtype') rule.value = 'motion_photo';
  else if (rule.field === 'extension') rule.value = '';
  else if (rule.field === 'favorite' || rule.field === 'has_gps') rule.value = true;
  else if (rule.field === 'orientation') rule.value = 'landscape';
  else if (rule.field === 'view_count') rule.value = rule.operator === 'between' ? { min: 0, max: 10 } : 0;
  else if (rule.field === 'rating') rule.value = rule.operator === 'between' ? { min: 1, max: 5 } : 1;
  else if (rule.field === 'culling') rule.value = 0;
  else if (isDateRuleField(rule.field)) {
    if (rule.operator === 'between') rule.value = { start: dateToUnix(new Date()), end: dateToUnix(addDays(new Date(), 1)) };
    else if (isRelativeDateOperator(rule.operator)) rule.value = { amount: 7, unit: 'day' };
    else if (rule.operator === 'is') rule.value = 'this_month';
    else rule.value = { value: dateToUnix(new Date()) };
  }
  else if (rule.field === 'size') rule.value = rule.operator === 'between' ? { min: 1, max: 10 } : 1;
  else if (rule.field === 'duration') rule.value = rule.operator === 'between' ? { min: 60, max: 600 } : 60;
  else if (rule.field === 'width' || rule.field === 'height') rule.value = rule.operator === 'between' ? { min: 1000, max: 4000 } : 1000;
  // Library-backed fields have no safe default: picking the first tag/person/
  // camera would silently create a rule the user never chose.
  else if (rule.field === 'tag') rule.value = null;
  else if (rule.field === 'person') rule.value = null;
  else if (rule.field === 'album') rule.value = null;
  else if (rule.field === 'collection') rule.value = null;
  else if (rule.field === 'camera') rule.value = null;
  else if (rule.field === 'lens') rule.value = null;
  else if (rule.field === 'location') rule.value = null;
}

function isRuleValid(rule: any) {
  if (!rule.field || !rule.operator) return false;
  // contains/not_contains accept any text, including empty: an empty value
  // matches all (contains) or none (not_contains) on the backend.
  if (['folder_name', 'name'].includes(rule.field)) return true;
  if(rule.field==='group')return smartChildren(rule).length>0 && smartChildren(rule).every(isRuleValid);
  if(['semantic','similar_image'].includes(rule.field))return Number.isFinite(Number(rule.value?.threshold)) && Number(rule.value.threshold)>=0 && Number(rule.value.threshold)<=1 && (rule.field==='semantic'?Boolean(rule.value?.prompt?.trim()):Number.isSafeInteger(Number(rule.value?.fileId))&&Number(rule.value.fileId)>0);
  if(rule.field==='anniversary')return true;
  if (rule.field === 'object_state') return ['is','is_not'].includes(rule.operator) && OBJECT_STATES.filter(s=>s!=='all').includes(rule.value);
  if (rule.field === 'object_class') return ['has','not_has'].includes(rule.operator) && typeof rule.value === 'string' && rule.value.length > 0 && rule.value.length <= 512;
  if (rule.field === 'object_count') return ['gte','lte','eq'].includes(rule.operator) && typeof rule.value?.classKey === 'string' && rule.value.classKey.length > 0 && rule.value.classKey.length <= 512 && Number.isSafeInteger(rule.value.count) && rule.value.count >= 0 && rule.value.count <= 10000;
  if (rule.field === 'ocr_text') return ['contains','not_contains'].includes(rule.operator) && typeof rule.value === 'string' && rule.value.trim().length > 0 && rule.value.length <= 512;
  if (rule.field === 'ocr_state') return ['is','is_not'].includes(rule.operator) && ['text','pending','empty','failed'].includes(rule.value);
  if (rule.field === 'view_count') {
    if (['empty', 'not_empty'].includes(rule.operator)) return true;
    const valid = (value: any) => Number.isSafeInteger(value) && value >= 0;
    return rule.operator === 'between'
      ? valid(rule.value?.min) && valid(rule.value?.max) && rule.value.min <= rule.value.max
      : ['is', 'is_not', 'gt', 'gte', 'lt', 'lte'].includes(rule.operator) && valid(rule.value);
  }
  if (['empty', 'not_empty'].includes(rule.operator)) return true;
  if (['rating', 'width', 'height', 'duration', 'size', 'culling'].includes(rule.field)) {
    const validNumber = (value: any) => typeof value === 'number' && Number.isFinite(value) && value >= 0
      && (rule.field === 'size' ? Number.isSafeInteger(Math.round(value * 1_000_000)) : Number.isSafeInteger(value))
      && (rule.field !== 'rating' || value <= 5) && (rule.field !== 'culling' || value <= 2);
    return rule.operator === 'between'
      ? validNumber(rule.value?.min) && validNumber(rule.value?.max) && rule.value.min <= rule.value.max
      : validNumber(rule.value);
  }
  if (isDateRuleField(rule.field) && rule.operator === 'between') {
    return isDateTimestampValid(rule.value?.start) && isDateTimestampValid(rule.value?.end)
      && rule.value.start < rule.value.end;
  }
  if (isDateRuleField(rule.field) && isRelativeDateOperator(rule.operator)) return isRelativeDateValueValid(rule.value);
  if (isDateRuleField(rule.field) && rule.operator === 'is') return isDatePeriodValueValid(rule.value);
  if (rule.field === 'orientation') return isOrientationValueValid(rule.value);
  if (rule.field === 'file_type') return Boolean(getFileTypeValue(rule.value));
  if (rule.field === 'media_subtype') return mediaSubtypeOptions.value.some(option => option.value === rule.value);
  if (isDateRuleField(rule.field)) return isDateTimestampValid(rule.value?.value);
  return rule.value !== null && rule.value !== undefined && rule.value !== '';
}

async function addRule() {
  if (rules.value.length >= maxRules) return;
  rules.value.push(makeRule());
  await nextTick();
  rulesListRef.value?.scrollTo({
    top: rulesListRef.value.scrollHeight,
    behavior: 'smooth',
  });
}

function removeRule(index: number) {
  if (rules.value.length <= 1) return;
  rules.value.splice(index, 1);
}

async function showDescriptionInput() {
  showDescription.value = true;
  await nextTick();
  descriptionRef.value?.focus();
}

function clickCancel() {
  emit('cancel');
}

function handleKeyDown(event: KeyboardEvent) {
  if (!uiStore.isInputActive('SmartAlbumEdit')) return;

  if (event.key === 'Escape') {
    event.preventDefault();
    if (closeActiveDateDropdown()) return;
    clickCancel();
  }
}

function closeActiveDateDropdown() {
  for (const popover of document.querySelectorAll<HTMLElement>('[id^="smart-date-"]')) {
    if (popover.matches(':popover-open')) {
      popover.hidePopover?.();
      return true;
    }
  }
  return false;
}

function clickOk() {
  if (!canSave.value) return;
  if (isFilterMode.value) {
    if (optionsBusy.value) return;
    const displayValues: Record<string, string> = {};
    const options: Record<string, any[]> = {
      tag: tagOptions.value, person: personOptions.value, album: albumOptions.value,
      collection: collectionOptions.value, camera: cameraOptions.value, lens: lensOptions.value,
      location: locationOptions.value, file_type: fileTypeOptions.value, culling: cullingOptions.value,
      media_subtype: mediaSubtypeOptions.value, object_class: objectOptions.value,
    };
    visitSmartRules(rules.value, rule => {
      const option = options[rule.field]?.find(item => String(item.value) === String(rule.value));
      if (option) displayValues[rule.id] = option.label;
      if (rule.field === 'object_count') {
        const label = objectOptions.value.find(item => item.value === rule.value?.classKey)?.label || rule.value?.classKey;
        displayValues[rule.id] = `${label} × ${rule.value?.count}`;
      }
    });
    emit('ok', { query: queryParams(), displayValues });
    return;
  }
  const now = Math.floor(Date.now() / 1000);
  emit('ok', {
    id: props.smartAlbum?.id || crypto.randomUUID?.() || `${Date.now()}`,
    name: props.smartAlbum?.themeNameKey && name.value.trim() === initialDisplayName ? props.smartAlbum.name : name.value.trim(),
    ...(isThemeMode.value || typeof props.smartAlbum?.themePinned === 'boolean' ? { themePinned: isThemeMode.value || props.smartAlbum.themePinned } : {}),
    ...(props.smartAlbum?.themeTemplateId ? { themeTemplateId: props.smartAlbum.themeTemplateId } : {}),
    ...(props.smartAlbum?.themeNameKey && name.value.trim() === initialDisplayName ? { themeNameKey: props.smartAlbum.themeNameKey } : {}),
    description: description.value.trim(),
    kind: 'album',
    parentId: parentId.value,
    source: 'rules',
    query: {
      version: 2,
      match: matchMode.value,
      rules: rules.value.map(serializeRule),
      includeFileIds: includeIds.value,
      excludeFileIds: excludeIds.value,
    },
    group: { type: groupType.value },
    sort: { type: sortType.value, order: sortOrder.value },
    coverFileId: props.smartAlbum?.coverFileId || null,
    // Editing rules changes the result set, so its lazily populated count
    // must be requested again rather than carried over from the old query.
    count: null,
    createdAt: props.smartAlbum?.createdAt || now,
    updatedAt: now,
  });
}

function normalizeRuleValue(rule: any) {
  // Similarity thresholds use fractional values rather than integer media units.
  if (['semantic', 'similar_image'].includes(rule.field)) return rule.value;
  if (rule.field.startsWith('object_')) return rule.value;
  if (rule.field === 'file_type') return getFileTypeValue(rule.value);
  if (rule.field === 'extension') return getExtensionValue(rule.value);
  if (rule.field === 'size') return normalizeNumericValue(rule.value, 1_000_000);
  if (isDateRuleField(rule.field)) return normalizeDateValue(rule.value);
  return normalizeNumericValue(rule.value, 1);
}

function cloneValue(value: any) {
  if (value === undefined) return value;
  return JSON.parse(JSON.stringify(value));
}

function normalizeRuleValueForEdit(field: string, value: any) {
  if (field === 'file_type') {
    return getFileTypeValue(value);
  }
  if (field === 'media_subtype' && value === 'live_photo') {
    return 'motion_photo';
  }
  if (field === 'extension') {
    return getExtensionValue(value);
  }
  if (isDateRuleField(field)) return normalizeDateValue(value);
  if (field !== 'size') return value;
  if (value && typeof value === 'object' && !Array.isArray(value)) {
    const next: any = { ...value };
    if (typeof next.min === 'number') next.min = next.min / 1_000_000;
    if (typeof next.max === 'number') next.max = next.max / 1_000_000;
    return next;
  }
  return typeof value === 'number' ? value / 1_000_000 : value;
}

function normalizeRuleFieldForEdit(rule: any) {
  const field = rule.field || 'file_type';
  return field;
}

function isDateRuleField(field: string) {
  return ['date_taken', 'date_created', 'date_modified', 'date_viewed'].includes(field);
}

function isDateTimestampValid(value: any) {
  return Number.isSafeInteger(value) && Number.isFinite(new Date(value * 1000).getTime());
}

function isRelativeDateOperator(operator: string) {
  return ['in_last', 'older_than'].includes(operator);
}

function isRelativeDateValueValid(value: any) {
  const amount = Number(value?.amount);
  const daysPerUnit: Record<string, number> = { day: 1, month: 30, year: 365 };
  return Number.isSafeInteger(amount) && amount > 0
    && Number.isSafeInteger(amount * daysPerUnit[value?.unit] * 86_400);
}

function isDatePeriodValueValid(value: any) {
  return ['this_week', 'this_month', 'this_year'].includes(value);
}

function isOrientationValueValid(value: any) {
  return ['landscape', 'portrait', 'square'].includes(value);
}

function normalizeDateValue(value: any) {
  return value;
}

function getFileTypeValue(value: any) {
  if (value && typeof value === 'object' && !Array.isArray(value)) {
    return Number(value.fileType ?? value.file_type ?? 1);
  }
  return Number(value || 1);
}

function getExtensionValue(value: any) {
  if (Array.isArray(value)) return String(value[0] || '').trim().replace(/^\./, '').toLowerCase();
  if (typeof value === 'string') return value.trim().replace(/^\./, '').toLowerCase();
  if (!value || typeof value !== 'object' || Array.isArray(value)) return '';
  return String(value.extension || '').trim().replace(/^\./, '').toLowerCase();
}

function normalizeNumericValue(value: any, multiplier: number) {
  if (value && typeof value === 'object' && !Array.isArray(value)) {
    const next: any = {};
    for (const key of Object.keys(value)) {
      next[key] = typeof value[key] === 'number' ? Math.round(value[key] * multiplier) : value[key];
    }
    return next;
  }
  return typeof value === 'number' ? Math.round(value * multiplier) : value;
}

function dateToUnix(date: Date) {
  return Math.floor(new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime() / 1000);
}

function addDays(date: Date, days: number) {
  const next = new Date(date);
  next.setDate(next.getDate() + days);
  return next;
}

function unixToDateInput(value: number) {
  if (!isDateTimestampValid(value)) return '';
  const date = new Date(value * 1000);
  const month = `${date.getMonth() + 1}`.padStart(2, '0');
  const day = `${date.getDate()}`.padStart(2, '0');
  return `${date.getFullYear()}-${month}-${day}`;
}

function dateInputToUnix(value: string) {
  if (!value) return null;
  const [year, month, day] = value.split('-').map(Number);
  return Math.floor(new Date(year, month - 1, day).getTime() / 1000);
}

function isValidDateInput(value: string) {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(value)) return false;
  const [year, month, day] = value.split('-').map(Number);
  const date = new Date(year, month - 1, day);
  return date.getFullYear() === year && date.getMonth() === month - 1 && date.getDate() === day;
}

function unixToDateInputInclusiveEnd(value: number) {
  if (!isDateTimestampValid(value)) return '';
  return unixToDateInput(value - 1);
}

function dateInputToUnixExclusiveEnd(value: string) {
  const timestamp = dateInputToUnix(value);
  return timestamp === null ? null : dateToUnix(addDays(new Date(timestamp * 1000), 1));
}

async function loadOptions() {
  const [tags, persons, albums, collections, cameras, lenses, locations] = await Promise.all([
    getAllTags(),
    getPersons(),
    listAlbums(),
    listCollections(),
    getCameraInfo(),
    getLensInfo(),
    getLocationInfo().catch(reason => {
      locationOptionsError.value = reason?.message || String(reason);
      return [];
    }),
  ]);
  tagOptions.value = (tags || []).map((tag: any) => ({ value: tag.id, label: tag.path || tag.name }));
  personOptions.value = (persons || []).map((person: any) => ({ value: person.id, label: person.name || `Person ${person.id}` }));
  albumOptions.value = (albums || []).map((album: any) => ({ value: album.id, label: album.name }));
  collectionOptions.value = (collections || []).map((collection: any) => ({ value: collection.id, label: collection.name }));
  cameraOptions.value = flattenMakeModelOptions(cameras || []);
  lensOptions.value = flattenMakeModelOptions(lenses || []);
  locationOptions.value = flattenLocationOptions(locations || []);
  for (const rule of rules.value) {
    if (rule.value === null || rule.value === undefined || rule.value === '') {
      setDefaultRuleValue(rule);
    }
  }
}

async function loadSupportedFormatOptions() {
  const formats = await getSupportedFormatExtensions();
  extensionOptions.value = (formats.options || [])
    .map((option: any) => ({
      value: String(option.value || '').toLowerCase(),
      label: option.label || String(option.value || '').toUpperCase(),
    }))
    .filter((option: any) => option.value)
    .sort((a: any, b: any) => a.value.localeCompare(b.value));

}

function flattenMakeModelOptions(items: any[]) {
  const options: any[] = [];
  for (const item of items) {
    if (!item.make) continue;
    options.push({ value: `${item.make}||`, label: item.make });
    for (const model of item.models || []) {
      options.push({ value: `${item.make}||${model}`, label: `${item.make} › ${model}` });
    }
  }
  return options;
}

function flattenLocationOptions(items: any[]) {
  const byId = new Map(items.map(node => [node.id,node]));
  return items.map(node => ({value: String(node.id),label: locationNodePath(node,byId)}));
}

const optionsBusy = ref(false);
const optionsError = ref('');
async function initializeOptions() {
  if (optionsBusy.value) return;
  optionsBusy.value = true;
  optionsError.value = '';
  try {
    const results = await Promise.allSettled([loadSupportedFormatOptions(), loadOptions()]);
    const failures = results.filter(result => result.status === 'rejected');
    if (failures.length) throw new Error(failures.map(result => (result as PromiseRejectedResult).reason).join('; '));
  } catch (error) {
    if (!editDisposed) optionsError.value = String(error);
  } finally {
    optionsBusy.value = false;
  }
}

onMounted(async () => {
  window.addEventListener('keydown', handleKeyDown);
  uiStore.pushInputHandler('SmartAlbumEdit');
  await initializeOptions();
  await nextTick();
  if (!editDisposed) inputNameRef.value?.focus();
});

onUnmounted(() => {
  ocrPreviewStops.forEach(off => off());
  editDisposed = true; previewToken++;
  window.removeEventListener('keydown', handleKeyDown);
  uiStore.removeInputHandler('SmartAlbumEdit');
});

watch([tagOptions, personOptions, albumOptions, collectionOptions, cameraOptions, lensOptions, locationOptions], () => {
  visitSmartRules(rules.value, rule => {
    if (rule.value === null || rule.value === undefined || rule.value === '') setDefaultRuleValue(rule);
  });
});

onMounted(async () => {
  for (const name of ['ocr-index-updated','ocr-annotations-changed','object-index-updated','object-annotations-changed','media-view-changed']) {
    const off = await listen(name, (event:any) => {
      if (name === 'media-view-changed') {
        if (event.payload?.library_id === libConfig._libraryId && (hasViewRules(rules.value) || [11,12].includes(sortType.value))) viewPreviewRevision.value++;
        return;
      }
      if (event.payload?.libraryId && event.payload.libraryId !== libConfig._libraryId || !(name.startsWith('object-') ? hasObjectRules(rules.value) : hasOcrRules(rules.value))) return;
      ocrPreviewRevision.value++;
    });
    if (editDisposed) off(); else ocrPreviewStops.push(off);
  }
});
const RuleValueControl = defineComponent({
  props: {
    rule: { type: Object, required: true },
    tagOptions: { type: Array, default: () => [] },
    personOptions: { type: Array, default: () => [] },
    albumOptions: { type: Array, default: () => [] },
    collectionOptions: { type: Array, default: () => [] },
    cameraOptions: { type: Array, default: () => [] },
    lensOptions: { type: Array, default: () => [] },
    locationOptions: { type: Array, default: () => [] },
    fileTypeOptions: { type: Array, default: () => [] },
    cullingOptions: { type: Array, default: () => [] },
    mediaSubtypeOptions: { type: Array, default: () => [] },
    extensionOptions: { type: Array, default: () => [] },
  },
  setup(props: any) {
    const suppressDatePopoverUntil = ref(0);
    const inputClass = 'input input-sm text-sm w-full';
    const selectClass = 'select select-sm text-sm w-full';
    const numberInput = (value: any, onInput: any, attrs: Record<string, any> = {}) => h('input', { class: inputClass, type: 'number', value, onInput, ...attrs });
    const inputWithUnit = (inputNode: any, unit: string) => {
      if (!unit) return inputNode;
      return h('label', { class: 'input input-sm w-full flex items-center gap-1 px-0 overflow-hidden' }, [
        h('div', { class: 'min-w-0 flex-1' }, [
          inputNode,
        ]),
        h('span', { class: 'pr-2 text-xs uppercase text-base-content/40 shrink-0' }, unit),
      ]);
    };
    const unitNumberInput = (value: any, unit: string, onInput: any, attrs: Record<string, any> = {}) => inputWithUnit(
      h('input', {
        class: 'w-full min-w-0 bg-transparent px-2 text-sm outline-none',
        type: 'number',
        value,
        onInput,
        ...attrs,
      }),
      unit,
    );
    const calendarIcon = (label: string, path: string, slot: string) => h('svg', {
      'aria-label': label,
      class: 'fill-current size-4',
      slot,
      xmlns: 'http://www.w3.org/2000/svg',
      viewBox: '0 0 24 24',
    }, [
      h('path', { fill: 'currentColor', d: path }),
    ]);
    const closeDateDropdown = (popoverId: string) => {
      const popover = document.getElementById(popoverId) as HTMLElement & { hidePopover?: () => void } | null;
      popover?.hidePopover?.();
    };
    const dateInput = (value: string, onSelect: any, key: string) => {
      const popoverId = `smart-date-${props.rule.id}-${key}`;
      const calendarId = `${popoverId}-calendar`;
      const anchorName = `--${popoverId}`;
      const showDateDropdown = () => {
        if (Date.now() < suppressDatePopoverUntil.value) return;
        const popover = document.getElementById(popoverId) as HTMLElement & { showPopover?: () => void } | null;
        popover?.showPopover?.();
      };
      const closeDateDropdownAfterSelect = () => {
        suppressDatePopoverUntil.value = Date.now() + 250;
        setTimeout(() => {
          closeDateDropdown(popoverId);
          (document.activeElement as HTMLElement | null)?.blur?.();
        });
      };
      const syncDateValue = (nextValue: string) => {
        onSelect(nextValue);
        const calendar = document.getElementById(calendarId) as HTMLElement & { value?: string; focusedDate?: string } | null;
        if (calendar) {
          calendar.value = nextValue;
          calendar.focusedDate = nextValue;
        }
      };
      const commitDateInput = (event: Event) => {
        const target = event.currentTarget as HTMLInputElement;
        if (target.value === '' || isValidDateInput(target.value)) syncDateValue(target.value);
      };
      return h('div', { class: 'w-full' }, [
        h('input', {
          type: 'text',
          class: 'input input-sm w-full text-sm',
          value,
          placeholder: 'YYYY-MM-DD',
          style: `anchor-name:${anchorName}`,
          onFocus: showDateDropdown,
          onClick: showDateDropdown,
          onInput: commitDateInput,
          onChange: commitDateInput,
          onKeydown: (event: KeyboardEvent) => {
            if (event.key === 'Enter') {
              commitDateInput(event);
              (event.currentTarget as HTMLInputElement).blur();
            }
          },
        }),
        h('div', {
          id: popoverId,
          popover: 'auto',
          class: 'dropdown bg-base-100 rounded-box shadow-lg',
          style: `position-anchor:${anchorName}`,
          onClick: (event: Event) => event.stopPropagation(),
        }, [
          h('calendar-date', {
            id: calendarId,
            class: 'cally',
            value,
            focusedDate: value || undefined,
            onSelectday: closeDateDropdownAfterSelect,
            onChange: (event: Event) => {
              const target = event.currentTarget as HTMLElement & { value?: string };
              syncDateValue(target.value || '');
              closeDateDropdownAfterSelect();
            },
            onKeydown: (event: KeyboardEvent) => {
              if (event.key === 'Escape') {
                event.stopPropagation();
                closeDateDropdown(popoverId);
              }
            },
          }, [
            calendarIcon('Previous', 'M15.75 19.5 8.25 12l7.5-7.5', 'previous'),
            calendarIcon('Next', 'm8.25 4.5 7.5 7.5-7.5 7.5', 'next'),
            h('calendar-month'),
          ]),
        ]),
      ]);
    };
    const textInput = () => h('input', {
      class: inputClass,
      type: 'text',
      value: props.rule.value,
      onInput: (event: any) => { props.rule.value = event.target.value; },
    });
    const selectInput = (options: any[]) => h('select', {
      class: selectClass,
      value: props.rule.value,
      onChange: (event: any) => { props.rule.value = coerceOptionValue(event.target.value, options); },
    }, options.map(option => h('option', { value: option.value }, option.label)));

    // Fields backed by library-wide lists (tags, people, cameras, lenses,
    // locations, ...) can grow large, so they use a filterable picker instead
    // of a native <select>; the user still has to pick a concrete option.
    const searchableInput = (options: any[]) => h(SearchableSelect, {
      options,
      modelValue: props.rule.value,
      'onUpdate:modelValue': (value: any) => { props.rule.value = value; },
      placeholder: t('album.smart_edit.select_value'),
      searchPlaceholder: t('album.smart_edit.search_options'),
      emptyText: t('album.smart_edit.no_matches'),
    });
    const fileTypeInput = () => h('select', {
      class: selectClass,
      value: getFileTypeValue(props.rule.value),
      onChange: (event: any) => { props.rule.value = Number(event.target.value); },
    }, props.fileTypeOptions.map((option: any) => h('option', { value: option.value }, option.label)));
    const mediaSubtypeInput = () => selectInput(props.mediaSubtypeOptions);
    const extensionInput = () => {
      const extension = getExtensionValue(props.rule.value);
      const options = !extension || props.extensionOptions.some((option: any) => option.value === extension)
        ? props.extensionOptions
        : [
          ...props.extensionOptions,
          { value: extension, label: `${extension.toUpperCase()} (Custom Extension)` },
        ];
      return searchableInput(options);
    };
    const boolSelect = () => selectInput([
      { value: 'true', label: t('album.smart_edit.boolean.yes') },
      { value: 'false', label: t('album.smart_edit.boolean.no') },
    ]);
    const rangeInput = (unit = '', scale = 1, attrs: Record<string, any> = {}) => h('div', { class: 'grid grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)] items-center gap-1' }, [
      unitNumberInput(scaleValue(props.rule.value?.min, scale), unit, (event: any) => {
        props.rule.value = { ...(props.rule.value || {}), min: readNumberInput(event) };
      }, attrs),
      h('span', { class: 'text-base-content/40 select-none' }, '-'),
      unitNumberInput(scaleValue(props.rule.value?.max, scale), unit, (event: any) => {
        props.rule.value = { ...(props.rule.value || {}), max: readNumberInput(event) };
      }, attrs),
    ]);
    const dateControl = () => {
      const value = props.rule.value || {};
      if (props.rule.operator === 'is') {
        return h('select', {
          class: selectClass,
          value: isDatePeriodValueValid(props.rule.value) ? props.rule.value : 'this_week',
          onChange: (event: any) => { props.rule.value = event.target.value; },
        }, ['this_week', 'this_month', 'this_year'].map(period => h('option', { value: period }, t(`album.smart_edit.date_periods.${period}`))));
      }
      if (isRelativeDateOperator(props.rule.operator)) {
        return h('div', { class: 'grid grid-cols-[minmax(0,1fr)_6.875rem] gap-1' }, [
          h('input', {
            class: inputClass,
            type: 'number',
            min: 1,
            step: 1,
            value: value.amount ?? 7,
            onInput: (event: any) => {
              props.rule.value = { amount: readNumberInput(event), unit: value.unit || 'day' };
            },
          }),
          h('select', {
            class: selectClass,
            value: value.unit || 'day',
            onChange: (event: any) => {
              props.rule.value = { amount: Number(value.amount || 7), unit: event.target.value };
            },
          }, ['day', 'month', 'year'].map(unit => h('option', { value: unit }, t(`album.smart_edit.date_units.${unit}`)))),
        ]);
      }
      if (props.rule.operator === 'between') {
        return h('div', { class: 'grid grid-cols-[1fr_1fr] gap-1' }, [
          dateInput(unixToDateInput(value.start), (nextValue: string) => { props.rule.value = { ...value, start: dateInputToUnix(nextValue) }; }, 'start'),
          dateInput(unixToDateInputInclusiveEnd(value.end), (nextValue: string) => { props.rule.value = { ...value, end: dateInputToUnixExclusiveEnd(nextValue) }; }, 'end'),
        ]);
      }
      return dateInput(unixToDateInput(value.value), (nextValue: string) => { props.rule.value = { ...value, value: dateInputToUnix(nextValue) }; }, 'value');
    };
    const orientationSelect = () => h('select', {
      class: selectClass,
      value: isOrientationValueValid(props.rule.value) ? props.rule.value : 'landscape',
      onChange: (event: any) => { props.rule.value = event.target.value; },
    }, ['landscape', 'portrait', 'square'].map(orientation => h('option', { value: orientation }, t(`album.smart_edit.orientation_values.${orientation}`))));
    const valueUnit = () => {
      if (props.rule.field === 'size') return 'MB';
      if (props.rule.field === 'width' || props.rule.field === 'height') return 'px';
      if (props.rule.field === 'duration') return 's';
      return '';
    };
    return () => {
      if (props.rule.field === 'anniversary') return h('span',{class:'text-xs'},t('smart_albums.anniversary'));
      if (['semantic','similar_image'].includes(props.rule.field)) return h('div',{class:'space-y-1'},[
        ...(props.rule.field==='semantic' ? [h('select',{class:selectClass,value:'',onChange:(e:any)=>{props.rule.value.prompt=e.target.value;}},[h('option',{value:''},t('smart_albums.template')),...SMART_TAG_CATEGORIES.flatMap(category=>category.items.map(item=>h('option',{value:item.prompt},t(`subject.items.${item.id}`))))]),h('input',{class:inputClass,value:props.rule.value.prompt,placeholder:t('smart_albums.prompt'),maxlength:1000,onInput:(e:any)=>{props.rule.value.prompt=e.target.value;}})] : [h('div',{class:'flex gap-1'},[numberInput(props.rule.value.fileId,(e:any)=>{props.rule.value.fileId=Number(e.target.value);},{min:1,step:1,placeholder:t('smart_albums.reference_id')}),h('button',{type:'button',class:'btn btn-sm',onClick:()=>{referenceRule.value=props.rule;}},t('smart_albums.choose_reference'))])]),
        h('label',{class:'flex items-center gap-2 text-xs'},[t('smart_albums.threshold'),numberInput(props.rule.value.threshold,(e:any)=>{props.rule.value.threshold=Number(e.target.value);},{min:0,max:1,step:0.01})]),
      ]);
      if (['empty', 'not_empty'].includes(props.rule.operator) && !isDateRuleField(props.rule.field)) return null;
      if (props.rule.field === 'object_state') return selectInput(OBJECT_STATES.filter(s=>s!=='all').map(value=>({value,label:t('objects.state_'+value)})));
      if (['object_class','object_count'].includes(props.rule.field)) {
        const selected=props.rule.field==='object_class'?props.rule.value:props.rule.value?.classKey;
        const options=[{value:'',label:t('objects.select_class')},...objectOptions.value];
        if(selected && !options.some(o=>o.value===selected))options.push({value:selected,label:selected});
        const select=h('select',{class:selectClass,value:selected,onChange:(event:any)=>{if(props.rule.field==='object_class')props.rule.value=event.target.value;else props.rule.value.classKey=event.target.value;}},options.map(o=>h('option',{value:o.value},o.label)));
        return props.rule.field==='object_class'?select:h('div',{class:'flex flex-col gap-2'},[select,numberInput(props.rule.value?.count,(event:any)=>{props.rule.value.count=Number(event.target.value);},{min:0,max:10000,step:1})]);
      }
      if (props.rule.field === 'ocr_state') return selectInput(['text','pending','empty','failed'].map(value => ({ value, label: t('ocr.state_' + value) })));
      if (props.rule.field === 'ocr_text') return h('input', { class: inputClass, value: props.rule.value, maxlength: 512, placeholder: t('ocr.smart_text_placeholder'), onInput: (event:any) => { props.rule.value = event.target.value; } });
      if (props.rule.field === 'file_type') return fileTypeInput();
      if (props.rule.field === 'culling') return selectInput(props.cullingOptions);
      if (props.rule.field === 'media_subtype') return mediaSubtypeInput();
      if (props.rule.field === 'extension') return extensionInput();
      if (props.rule.field === 'favorite' || props.rule.field === 'has_gps') return boolSelect();
      if (props.rule.field === 'orientation') return orientationSelect();
      if (props.rule.field === 'view_count') return props.rule.operator === 'between' ? rangeInput('', 1, { min: 0, step: 1 }) : numberInput(props.rule.value, (event: any) => { props.rule.value = readNumberInput(event); }, { min: 0, step: 1 });
      if (props.rule.field === 'rating') return props.rule.operator === 'between' ? rangeInput('', 1, { min: 0, max: 5, step: 1 }) : numberInput(props.rule.value, (event: any) => { props.rule.value = readNumberInput(event); }, { min: 0, max: 5, step: 1 });
      if (isDateRuleField(props.rule.field)) return dateControl();
      if (props.rule.field === 'size') return props.rule.operator === 'between' ? rangeInput(valueUnit()) : unitNumberInput(props.rule.value, valueUnit(), (event: any) => { props.rule.value = readNumberInput(event); });
      if (['width', 'height', 'duration'].includes(props.rule.field)) return props.rule.operator === 'between' ? rangeInput(valueUnit()) : unitNumberInput(props.rule.value, valueUnit(), (event: any) => { props.rule.value = readNumberInput(event); });
      if (props.rule.field === 'tag') return searchableInput(props.tagOptions);
      if (props.rule.field === 'person') return searchableInput(props.personOptions);
      if (props.rule.field === 'album') return searchableInput(props.albumOptions);
      if (props.rule.field === 'collection') return searchableInput(props.collectionOptions);
      if (props.rule.field === 'camera') return searchableInput(props.cameraOptions);
      if (props.rule.field === 'lens') return searchableInput(props.lensOptions);
      if (props.rule.field === 'location') return searchableInput(props.locationOptions);
      return textInput();
    };
  },
});

function readNumberInput(event: Event) {
  const input = event.target as HTMLInputElement;
  return input.value === '' ? '' : input.valueAsNumber;
}

function scaleValue(value: any, scale: number) {
  return typeof value === 'number' && scale !== 1 ? value / scale : value;
}

function coerceOptionValue(value: string, options: any[]) {
  const option = options.find(item => String(item.value) === String(value));
  return option ? option.value : value;
}
</script>
