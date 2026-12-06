import { createApp, watch } from 'vue'
import { libConfig as faceLibrary } from '@/common/config'
import { recordFaceDiagnostic } from '@/common/faceDiagnostics'
import { useToast } from '@/common/toast'
import { i18n, initializeLanguage, resolveSystemLanguage } from '@/common/i18n'
import { locale as getSystemLanguage } from '@tauri-apps/plugin-os'
import { createPinia } from 'pinia'
import piniaPersistedState from 'pinia-plugin-persistedstate'
import { emit, listen } from '@tauri-apps/api/event'
import { invoke } from '@tauri-apps/api/core'
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow'
import { message } from '@tauri-apps/plugin-dialog'
import { initializeOriginalMedia } from '@/common/utils'
import { getSystemRegionLocale } from '@/common/api'
import 'cally'
import router from '@/common/router'
import App from '@/App.vue'
import { normalizeStatusBarFields } from '@/common/statusBarFields'
import { useConfigStore } from '@/stores/configStore'
import '@/assets/app.css'
import { applyAiConfiguration } from '@/common/aiModels'
import { applyMapServices, migrateLegacyMapServices } from '@/common/mapServices'
import { fileInfoRevision } from '@/common/fileInfoRefresh'
import { installDesktopCloseProtection } from '@/common/desktopClose'

performance.mark('startup-frontend-started')

// Create the app instance
const app = createApp(App)

// Create Pinia store and use the persisted state plugin
const pinia = createPinia()
pinia.use(piniaPersistedState)
app.use(pinia) // Use Pinia
const config = useConfigStore() // Use the config store
const currentWindowLabel = getCurrentWebviewWindow().label
const isMainWindow = currentWindowLabel === 'main'
const isSettingsWindow = currentWindowLabel === 'settings'
async function refreshMapServices() {
  try {
    let state = await invoke('get_map_services');
    if (!state.configured && isMainWindow) {
      try { state = await invoke('save_map_services', { settings: migrateLegacyMapServices(config.settings), expectedRevision: state.revision }); }
      catch { state = await invoke('get_map_services'); }
    }
    applyMapServices(config, state);
  } catch { console.error('Failed to load map service configuration'); }
}
void refreshMapServices();
listen('sdk-browser-proxy-changed', () => { config.settings.sdkProxyRevision = (config.settings.sdkProxyRevision || 0) + 1; });
listen('map-services-changed', event => { applyMapServices(config, event.payload); });
listen('map-location-changed', event => { if (event.payload.library_id === faceLibrary._libraryId) fileInfoRevision.value++; });

let aiRefreshRequest = 0
async function refreshAiConfiguration() {
  const request = ++aiRefreshRequest
  try {
    const view = await invoke('get_ai_configuration')
    if (request === aiRefreshRequest) applyAiConfiguration(config, view)
  } catch (error) { console.error('Failed to load AI configuration:', error) }
}
void refreshAiConfiguration()
listen('ai-configuration-changed', () => { void refreshAiConfiguration() })
listen('library-switched', () => { void refreshAiConfiguration() })
let settingsSyncRequest = 0
const originalMediaReady = initializeOriginalMedia().then(() => true, error => {
  console.error(error)
  return false
})

listen('status-bar-fields-changed', ({ payload }) => {
  const fields = normalizeStatusBarFields(payload)
  if (JSON.stringify(config.settings.statusBarFields) !== JSON.stringify(fields)) {
    config.settings.statusBarFields = fields
  }
})

listen('montage-config-changed', (event) => {
  // Keep other windows current so their later writes preserve collage preferences.
  if (currentWindowLabel !== 'montage') {
    Object.assign(config.montage, event.payload)
  }
})

listen('image-editor-config-changed', (event) => {
  // Keep other windows current so their later writes preserve editor preferences.
  if (currentWindowLabel !== 'imageeditor') {
    Object.assign(config.imageEditor, event.payload)
  }
})

listen('dedup-config-changed', (event) => {
  // Keep other windows current so their later writes preserve dedup keep rules.
  if (currentWindowLabel !== 'main') {
    Object.assign(config.dedup, event.payload)
  }
})

listen('af-area-display-changed', (event) => {
  // All open windows keep the same preference so later store writes preserve it.
  if (typeof event.payload === 'boolean' && config.mediaViewer.showAfAreas !== event.payload) {
    config.mediaViewer.showAfAreas = event.payload
  }
})

// Resolve Regional Format before components first render dates.
await getSystemRegionLocale().then((loc) => config.setSystemLocale(loc)).catch(() => {})

if (isMainWindow) {
  config.$subscribe((_mutation, state) => {
    void emit('config-settings-synced', JSON.parse(JSON.stringify(state.settings)))
  })
  watch(() => config.dedup.keepRules, () => {
    void emit('dedup-config-changed', JSON.parse(JSON.stringify(config.dedup)))
  }, { deep: true })
} else {
  listen('config-settings-synced', async (event) => {
    const request = ++settingsSyncRequest
    if (isSettingsWindow) {
      // Keep shared preferences in sync while preserving other edits in Settings.
      if (event.payload.fileDeleteBehavior === 'trash' || event.payload.fileDeleteBehavior === 'permanent') {
        config.settings.fileDeleteBehavior = event.payload.fileDeleteBehavior
      }
      config.setLanguage(event.payload.language)
      config.setMediaChat(event.payload.mediaChat)
      if (Object.hasOwn(event.payload, 'sidebarOrder')) config.setSidebarOrder(event.payload.sidebarOrder)
    } else {
      const { language, ...settings } = event.payload
      await config.setLanguage(language)
      if (request !== settingsSyncRequest) return
      Object.assign(config.settings, settings)
    }
  })
}

// Load only the active language and English before components read messages.
if (!config.settings.languageInitialized) {
  const systemLanguage = await getSystemLanguage().catch(() => null)
  if (!config.settings.languageInitialized) config.settings.language = resolveSystemLanguage(systemLanguage)
}
const initialLanguage = config.settings.language
const loadedLanguage = await initializeLanguage(initialLanguage)
if (config.settings.language === initialLanguage) {
  config.settings.language = loadedLanguage
  config.settings.languageInitialized = true
}
else i18n.global.locale.value = config.settings.language
performance.mark('startup-language-ready')
if (isMainWindow) void invoke('record_startup_stage', { stage: 'language-ready' }).catch(console.error)

listen('face-person-changed', event => {
  const change = event.payload || {}
  if (change.library_id !== faceLibrary._libraryId) return
  if (change.mode === 'rename' && faceLibrary.person?.id === change.personId) faceLibrary.person.name = change.name || null
})

// Keep detailed face reports; background progress and errors belong to the sidebar indicator.
if (!isSettingsWindow) {
  listen('face_index_finished', event => {
    const result = event.payload || {}
    if (result.library_id !== faceLibrary._libraryId) return
    recordFaceDiagnostic(result, faceLibrary._libraryId)
  })
}

// Set up global properties
app.config.globalProperties.$invoke = invoke

// Use the router and i18n
app.use(router)
app.use(i18n)

// Apply restored preferences once per WebView storage, before rendering. The
// backend settings have already been applied before any startup workers ran.
async function restoreUiPreferences() {
  if (!isMainWindow) return;
  try {
    const restored = await invoke('get_restored_ui_preferences');
    if (!restored || localStorage.getItem('lap-restored-preferences') === restored.revision) return;
    const { applyBackupPreferences } = await import('@/common/backupPreferences');
    applyBackupPreferences(config, restored.preferences);
    // Restored languages may not have been loaded by the lazy startup path.
    config.settings.language = await initializeLanguage(config.settings.language);
    localStorage.setItem('lap-restored-preferences', restored.revision);
  } catch (error) {
    console.error('Could not restore UI preferences', error);
    if (String(error).startsWith('Settings restore failed:')) {
      useToast().error(i18n.global.t('settings.database.restore_apply_failed'), { duration: 10000 });
    }
  }
}

// Cleanup belongs to the approved exit transaction, never an independent close
// listener: cancelling a draft dialog must not flush state early.
// Index progress is runtime-only and active scan markers are removed by the
// backend on exit, so only the library state has to be flushed here.
async function flushAppStateBeforeExit() {
  if (!faceLibrary._initialized) return;
  await faceLibrary.save({ throwOnError: true });
}

// Mount the app
function mountApp() {
  app.mount('#app');
  performance.mark('startup-app-mounted');
  if (isMainWindow) void invoke('record_startup_stage', { stage: 'app-mounted' }).catch(console.error);
}
// Wait for both restored preferences and the shared draft/exit transaction.
// A close-protection failure must not bypass a still-pending settings restore.
// The original-media server must settle before the first viewer mounts.
Promise.all([
  restoreUiPreferences(),
  installDesktopCloseProtection(key => i18n.global.t(key), flushAppStateBeforeExit).catch(error => {
    console.error('Window close protection could not be initialized', error);
  }),
]).then(async () => {
  const originalMediaAvailable = await originalMediaReady;
  mountApp();
  if (!originalMediaAvailable && isMainWindow) {
    void message(i18n.global.t('image_viewer.media_server_unavailable'), { title: 'Lap', kind: 'error' }).catch(console.error);
  }
});

// Listen for events
if (isMainWindow) {
  listen('settings-scale-changed', (event) => {
    config.setScale(event.payload)
  })
  listen('settings-externalApps-changed', (event) => {
    config.setExternalApps(event.payload)
  })
  listen('settings-language-changed', (event) => {
    config.setLanguage(event.payload, { fromUser: true })
  })
  listen('settings-fileDeleteBehavior-changed', (event) => {
    if (event.payload === 'trash' || event.payload === 'permanent') {
      config.settings.fileDeleteBehavior = event.payload
    }
  })
  listen('settings-showToolTip-changed', (event) => {
    config.setShowToolTip(event.payload)
  })
  listen('settings-showStatusBar-changed', (event) => {
    config.setShowStatusBar(event.payload)
  })
  listen('settings-mediaChat-changed', (event) => {
    config.setMediaChat(event.payload)
  })
  listen('settings-autoCheckUpdates-changed', (event) => {
    config.setAutoCheckUpdates(event.payload)
  })
  listen('settings-debugMode-changed', (event) => {
    config.setDebugMode(event.payload)
  })
  listen('settings-settingsTabIndex-changed', (event) => {
    config.setSettingsTabIndex(event.payload)
  })
  listen('settings-folderSort-changed', (event) => {
    config.setFolderSort(event.payload)
  })
  listen('settings-dateTimeFormat-changed', (event) => {
    config.setDateTimeFormat(event.payload)
  })
  listen('settings-showSubfolderFiles-changed', (event) => {
    config.setShowSubfolderFiles(event.payload)
  })
  listen('settings-thumbnailSize-changed', (event) => {
    config.setThumbnailSize(event.payload)
  })
  listen('settings-rawPairDisplaySource-changed', (event) => {
    config.setRawPairDisplaySource(event.payload)
  })
  listen('settings-rawPreviewSource-changed', (event) => {
    config.setRawPreviewSource(event.payload)
  })
  listen('settings-mapProvider-changed', (event) => {
    config.setMapProvider(event.payload)
  })
  listen('settings-tiandituToken-changed', (event) => {
    config.setTiandituToken(event.payload)
  })
  listen('settings-mapMarkerSize-changed', (event) => {
    config.setMapMarkerSize(event.payload)
  })
  listen('settings-gridStyle-changed', (event) => {
    config.setGridStyle(event.payload)
  })
  listen('settings-gridScaling-changed', (event) => {
    config.setGridScaling(event.payload)
  })
  listen('settings-gridThumbnailCorners-changed', (event) => {
    config.setGridThumbnailCorners(event.payload)
  })
  listen('settings-gridSpacing-changed', (event) => {
    config.setGridSpacing(event.payload)
  })
  listen('settings-gridLabelPrimary-changed', (event) => {
    config.setGridLabelPrimary(event.payload)
  })
  listen('settings-gridLabelSecondary-changed', (event) => {
    config.setGridLabelSecondary(event.payload)
  })
  listen('settings-gridThumbnailBadge-changed', (event) => {
    config.setGridThumbnailBadge(event.payload)
  })
  listen('settings-gridHoverInfoTooltip-changed', (event) => {
    config.setGridHoverInfoTooltip(event.payload)
  })
  listen('settings-filmStripViewPreviewPosition-changed', (event) => {
    config.setFilmStripViewPreviewPosition(event.payload)
  })
  listen('settings-mouseWheelMode-changed', (event) => {
    config.setMouseWheelMode(event.payload)
  })
  listen('settings-slideShowInterval-changed', (event) => {
    config.setSlideShowInterval(event.payload)
  })
  listen('settings-autoPlayVideo-changed', (event) => {
    config.setAutoPlayVideo(event.payload)
  })
  listen('settings-loopVideo-changed', (event) => {
    config.settings.loopVideo = event.payload
  })
  listen('settings-groupRawJpegPairs-changed', (event) => {
    config.settings.groupRawJpegPairs = event.payload
  })
  listen('settings-navigatorViewMode-changed', (event) => {
    config.setNavigatorViewMode(event.payload)
  })
  listen('settings-navigatorViewSize-changed', (event) => {
    config.setNavigatorViewSize(event.payload)
  })
  listen('settings-navigatorSharpnessGrid-changed', (event) => {
    config.settings.navigatorSharpnessGrid = event.payload
  })
  listen('settings-viewBackground-changed', (event) => {
    config.setViewBackground(event.payload)
  })
  listen('settings-slideShowTransition-changed', (event) => {
    config.setSlideShowTransition(event.payload)
  })
  listen('settings-imageSearchThresholdIndex-changed', (event) => {
    config.setImageSearchThresholdIndex(event.payload)
  })
  listen('settings-similarPhotoGroupingThresholdIndex-changed', (event) => {
    config.setSimilarPhotoGroupingThresholdIndex(event.payload)
  })
  listen('settings-faceEnabled-changed', (event) => {
    config.setFaceEnabled(event.payload)
  })
  listen('libraries-changed', () => {
    config.notifyLibrariesChanged()
  })
}

// Theme state must reach every webview except the Settings window that emits it.
// Listening there would echo the new array back into its own watcher and cause
// repeated theme application/flicker.
if (currentWindowLabel !== 'settings') {
  listen('settings-theme-changed', (event) => {
    const payload = event.payload || {}
    config.setAppearance(payload.appearance)
    config.setLightThemeId(payload.lightThemeId)
    config.setDarkThemeId(payload.darkThemeId)
    config.setCustomThemes(payload.customThemes)
  })
}
