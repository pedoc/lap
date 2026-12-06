<template>
  <div class="flex flex-col bg-base-300 text-base-content/70 overflow-hidden" :class="props.embedded ? 'w-full h-full min-w-0 min-h-0' : 'w-screen h-screen'">
    <!-- Title Bar -->
    <TitleBar v-if="!props.embedded" :titlebar="$t('sidebar.settings')" :resizable="false" viewName="Settings" class="shrink-0 z-50" />
    <div v-else class="flex shrink-0 items-center justify-between gap-3 border-b border-base-content/10 px-3 py-2">
      <h1 class="text-sm font-semibold">{{ $t('sidebar.settings') }}</h1>
      <button type="button" class="btn btn-sm btn-ghost gap-1" :aria-label="$t('settings.close')" @click="requestClose"><IconClose class="h-4 w-4" aria-hidden="true" />{{ $t('settings.close') }}</button>
    </div>

    <div class="flex flex-1 min-w-0 min-h-0 overflow-hidden relative">
      <!-- Sidebar -->
      <div class="w-40 m-1 p-2 bg-base-200/30 flex flex-col rounded-box overflow-y-auto shrink-0 select-none">
        <div
          v-for="tab in settingsTabs"
          :key="tab.id"
          :class="[
            'px-3 py-2 rounded-box cursor-pointer transition-colors duration-200 flex items-center text-base',
            config.settings.tabIndex === tab.id
              ? 'bg-base-100 text-primary' 
              : 'hover:text-base-content hover:bg-base-100/30'
          ]"
          @click="selectSettingsTab(tab.id)"
        >
          {{ $t(tab.label) }}
        </div>
      </div>

      <!-- Main Content -->
      <div class="px-4 flex-1 min-w-0 overflow-y-auto scrollbar-hide bg-base-300 cursor-default select-none">
          
        <!-- General Tab -->
        <div v-if="config.settings.tabIndex === SETTINGS_TAB.GENERAL" class="flex flex-col space-y-2">
          
          <!-- languange -->
          <div class="ui-section">
            <div class="ui-section-header">
              <span >{{ $t('settings.general.section_language') }}</span>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.general.select_language') }}</div>
                <div v-if="config.settings.language !== 'en'" class="ui-section-label-desp">Select language</div>
              </div>
              <select class="select  select-bordered select-sm min-w-32" :value="config.settings.language" @change="changeLanguage(($event.target as HTMLSelectElement).value)">
                <option v-for="(lang, index) in languages" :key="index" :value="lang.value">{{ lang.label }}</option>
              </select>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.general.date_time_format') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-40" v-model="config.settings.dateTimeFormat">
                <option v-for="option in dateTimeFormatOptions" :key="option.value" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
          </div>

          <!-- appearance -->
          <div class="ui-section">
            <div class="ui-section-header">
              <span >{{ $t('settings.general.section_appearance') }}</span>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.general.appearance') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.appearance">
                <option v-for="(item, index) in appearanceOptions" :key="index" :value="item.value">{{ item.label }}</option>
              </select>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.general.theme') }}</div>
              </div>
              <div class="flex items-center gap-1">
                <select :key="JSON.stringify(themeOptions)" class="select select-bordered select-sm min-w-32" :value="currentTheme" @change="selectTheme">
                  <optgroup :label="$t('settings.general.theme_builtin')" class="text-base-content/30 [&>option]:text-base-content/70">
                    <option v-for="option in builtinThemeOptions" :key="option.value" :value="option.value">{{ option.label }}</option>
                  </optgroup>
                  <optgroup :label="$t('settings.general.theme_custom')" class="text-base-content/30 [&>option]:text-base-content/70">
                    <option v-for="option in customThemeOptions" :key="option.value" :value="option.value">{{ option.label }}</option>
                    <option value="__new__">{{ $t('settings.general.theme_new') }}</option>
                  </optgroup>
                </select>
                <TButton
                  v-if="currentThemeIsCustom"
                  :icon="IconEdit"
                  buttonSize="small"
                  :tooltip="$t('settings.general.theme_edit')"
                  @click="openThemeEditor(true)"
                />
              </div>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.general.font_size') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.scale">
                <option v-for="(option, index) in scaleOptions" :key="index" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
          </div>

          <!-- display -->
          <div class="ui-section">
            <div class="ui-section-header">
              <span >{{ $t('settings.general.section_interface') }}</span>
            </div>
            <div class="ui-section-row py-1">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.general.show_tool_tip') }}</div>
              </div>
              <input type="checkbox" class="toggle toggle-primary toggle-sm" v-model="config.settings.showToolTip" />
            </div>
            <div class="ui-section-row py-1">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.general.show_status_bar') }}</div>
              </div>
              <div class="flex shrink-0 items-center gap-2">
                <button
                  :disabled="!config.settings.showStatusBar"
                  class="btn btn-sm btn-ghost rounded-box bg-base-100 border border-base-content/30 text-base-content/70 hover:text-base-content"
                  @click="showStatusBarFieldsDialog = true"
                >
                  {{ $t('statusbar.customize') }}
                </button>
                <input
                  v-model="config.settings.showStatusBar"
                  type="checkbox"
                  class="toggle toggle-primary toggle-sm"
                  :aria-label="$t('settings.general.show_status_bar')"
                />
              </div>
            </div>
            <div class="flex items-center justify-between gap-3 p-1 rounded-box hover:bg-base-100/10 transition-colors duration-200">
              <div class="flex flex-col gap-0.5 text-sm leading-5"><label for="show-floating-media-chat">{{ $t('media_chat.show_floating_button') }}</label><div class="text-xs text-base-content/40">{{ $t('media_chat.floating_button_hint') }}</div></div>
              <input id="show-floating-media-chat" type="checkbox" class="toggle toggle-primary toggle-sm shrink-0" v-model="showFloatingChatButton" />
            </div>
            <div class="flex items-center justify-between gap-3 p-1 rounded-box hover:bg-base-100/10 transition-colors duration-200">
              <div class="flex flex-col gap-0.5 text-sm leading-5"><label for="auto-dock-media-chat">{{ $t('media_chat.auto_dock_window') }}</label><div class="text-xs text-base-content/40">{{ $t('media_chat.auto_dock_window_hint') }}</div></div>
              <input id="auto-dock-media-chat" type="checkbox" class="toggle toggle-primary toggle-sm shrink-0" v-model="autoDockChatWindow" />
            </div>
            <div class="flex items-center justify-between gap-3 p-1 rounded-box hover:bg-base-100/10 transition-colors duration-200">
              <div class="flex flex-col gap-0.5 text-sm leading-5"><label for="floating-media-chat-position">{{ $t('media_chat.default_position') }}</label><div class="text-xs text-base-content/40">{{ $t('media_chat.floating_position_hint') }}</div></div>
              <select id="floating-media-chat-position" class="select select-bordered select-sm min-w-32 shrink-0" v-model="floatingChatDefaultPosition"><option v-for="position in FLOATING_CHAT_POSITIONS" :key="position" :value="position">{{ $t('media_chat.position_' + position.replace('-', '_')) }}</option></select>
            </div>
            <div class="flex items-center justify-between gap-3 p-1 rounded-box hover:bg-base-100/10 transition-colors duration-200">
              <div class="flex flex-col gap-0.5 text-sm leading-5"><div>{{ $t('media_chat.floating_button_position') }}</div><div class="text-xs text-base-content/40">{{ $t('media_chat.reset_position_hint') }}</div></div>
              <button type="button" class="btn btn-sm btn-ghost shrink-0" :disabled="mediaChatPreferences.floatingPosition === null" @click="resetFloatingChatPosition">{{ $t('media_chat.reset_position') }}</button>
            </div>
          </div>

          <!-- album folder -->
          <div class="rounded-box p-2 space-y-2 bg-base-300/30 border border-base-content/5 shadow-sm">
            <div class="flex items-center gap-2 text-base-content/30">
              <span class="font-bold uppercase text-[10px] tracking-widest">{{ $t('settings.browse.section_album') }}</span>
            </div>
            <div class="flex items-center justify-between p-1 rounded-box hover:bg-base-100/10 transition-colors duration-200">
              <div class="flex flex-col gap-0.5 text-sm leading-5">
                <div>{{ $t('settings.browse.show_subfolder_files') }}</div>
                <div class="text-xs text-base-content/30">{{ $t('settings.browse.show_subfolder_files_hint') }}</div>
              </div>
              <input type="checkbox" class="toggle toggle-primary toggle-sm" v-model="config.settings.showSubfolderFiles" />
            </div>
            <div class="flex items-center justify-between p-1 rounded-box hover:bg-base-100/10 transition-colors duration-200">
              <div class="flex flex-col gap-0.5 text-sm leading-5">
                <div>{{ $t('settings.browse.folder_sort') }}</div>
                <div class="text-xs text-base-content/30">{{ $t('settings.browse.folder_sort_hint') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-40" v-model="config.settings.folderSort">
                <option v-for="option in folderSortOptions" :key="option.value" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
          </div>

        </div>

        <!-- Grid Tab -->
        <div v-else-if="config.settings.tabIndex === SETTINGS_TAB.NETWORK" class="flex flex-col space-y-2">
          <div class="rounded-box p-3 space-y-3 bg-base-300/30 border border-base-content/5 shadow-sm">
            <div class="text-sm font-semibold">{{ $t('settings.network.proxy_title') }}</div>
            <div class="text-xs text-base-content/50">{{ $t('settings.network.proxy_hint') }}</div>
            <label class="flex items-center gap-2 text-sm">
              <input v-model="proxyEnabled" type="checkbox" class="toggle toggle-primary toggle-sm" />
              {{ $t('settings.network.proxy_enabled') }}
            </label>
            <input v-model="networkProxyUrl" class="input input-bordered input-sm w-full" :disabled="!proxyEnabled" placeholder="http://127.0.0.1:7890" />
            <p class="text-xs text-base-content/50">{{ $t('settings.network.proxy_dns_hint') }}</p>
            <div class="flex justify-end gap-2">
              <button class="btn btn-outline btn-sm" :disabled="!proxyEnabled || !networkProxyUrl.trim() || isTestingProxy" @click="testNetworkProxyNow">
                {{ isTestingProxy ? $t('settings.network.testing_proxy') : $t('settings.network.test_proxy') }}
              </button>
              <button class="btn btn-primary btn-sm" :disabled="isSavingProxy || (proxyEnabled && !networkProxyUrl.trim())" @click="saveNetworkProxy">
                {{ $t('settings.network.save_proxy') }}
              </button>
            </div>
          </div>
          <div class="rounded-box p-3 space-y-3 bg-base-300/30 border border-base-content/5 shadow-sm">
            <div>
              <div class="text-sm font-semibold">{{ $t('settings.network.resources_title') }}</div>
              <div class="text-xs text-base-content/50 mt-1">{{ $t('settings.network.resources_hint') }}</div>
            </div>
            <div class="flex items-center justify-between gap-3 text-sm">
              <span>{{ $t('settings.network.ffmpeg') }}</span>
              <span :class="appResources.ffmpegReady ? 'text-success' : 'text-warning'">{{ appResources.ffmpegReady ? $t('settings.network.ready') : $t('settings.network.missing') }}</span>
            </div>
            <button class="btn btn-outline btn-sm self-end" :disabled="!!downloadingResource || appResources.ffmpegReady" @click="downloadResources('ffmpeg')">
              {{ downloadingResource === 'ffmpeg' ? `${$t('settings.network.downloading')} ${appResourcesProgress}%` : $t('settings.network.download_ffmpeg') }}
            </button>
          </div>
        </div>

        <div v-else-if="config.settings.tabIndex === SETTINGS_TAB.GRID" class="flex flex-col space-y-2">

          <!-- grid view -->
          <div class="ui-section">
            <div class="ui-section-header">
              <span >{{ $t('settings.grid.section_grid') }}</span>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.grid.style') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.grid.style">
                <option v-for="(option, index) in gridStyleOptions" :key="index" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.grid.scaling') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.grid.scaling" :disabled="config.settings.grid.style !== 0 && config.settings.grid.style !== 1">
                <option v-for="(option, index) in gridScalingOptions" :key="index" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.grid.spacing') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.grid.spacing">
                <option v-for="(label, value) in localeMsg.settings.grid.spacing_options" :key="value" :value="value">{{ label }}</option>
              </select>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.grid.thumbnail_corners') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.grid.thumbnailCorners">
                <option v-for="option in thumbnailCornerOptions" :key="option.value" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.grid.show_thumbnail_badges') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.grid.thumbnailBadge">
                <option v-for="option in thumbnailBadgeOptions" :key="option.value" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.grid.label_primary') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.grid.labelPrimary" :disabled="config.settings.grid.style !== 0">
                  <option v-for="(option, index) in gridLabelOptions" :key="index" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.grid.label_secondary') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.grid.labelSecondary" :disabled="config.settings.grid.style !== 0">
                  <option v-for="(option, index) in gridLabelOptions" :key="index" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.grid.hover_info_tooltip') }}</div>
              </div>
              <input type="checkbox" class="toggle toggle-primary toggle-sm" v-model="config.settings.grid.hoverInfoTooltip" />
            </div>
          </div>

          <!-- filmstrip -->
          <div class="ui-section">
            <div class="ui-section-header">
              <span >{{ $t('settings.grid.filmstrip_view.title') }}</span>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.grid.filmstrip_view.preview_position') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.grid.previewPosition">
                <option v-for="(option, index) in filmStripViewPreviewPositionOptions" :key="index" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
          </div>

          <!-- map -->
          <div class="ui-section">
            <div class="ui-section-header">
              <span >{{ $t('settings.grid.section_map') }}</span>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.grid.map_marker_size') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.mapMarkerSize">
                <option v-for="(option, index) in mapMarkerSizeOptions" :key="index" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
          </div>

        </div>

        <!-- Viewer Tab -->
        <div v-else-if="config.settings.tabIndex === SETTINGS_TAB.IMAGE_VIEW" class="flex flex-col space-y-2">

          <!-- navigation -->
          <div class="ui-section">
            <div class="ui-section-header">
              <span >{{ $t('settings.image_view.section_navigation') }}</span>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.image_view.mouse_wheel') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.mouseWheelMode">
                <option v-for="(item, index) in wheelOptions" :key="index" :value="item.value">
                  {{ item.label }}
                </option>
              </select>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.image_view.navigator_view') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.navigatorViewMode">
                  <option v-for="(option, index) in navigatorViewModeOptions" :key="index" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.image_view.navigator_view__size') }}</div>
              </div>
                <select class="select select-bordered select-sm min-w-32" v-model="config.settings.navigatorViewSize">
                  <option v-for="(option, index) in navigatorViewSizeOptions" :key="index" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
            <label class="ui-section-row">
              <span class="flex flex-col gap-0.5 ui-section-label">
                <span>{{ $t('image_viewer.sharpness_grid') }}</span>
                <span class="ui-section-label-desp">{{ $t('image_viewer.sharpness_grid_hint') }}</span>
              </span>
              <input type="checkbox" class="toggle toggle-primary toggle-sm" v-model="config.settings.navigatorSharpnessGrid" />
            </label>
          </div>

          <!-- view -->
          <div class="ui-section">
            <div class="ui-section-header">
              <span >{{ $t('settings.image_view.section_view') }}</span>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.image_view.view_background') }}</div>
                <div class="ui-section-label-desp">
                  {{ $t('settings.image_view.view_background_hint') }}
                </div>
              </div>
              <select class="select select-bordered select-sm min-w-32" v-model="config.settings.viewBackground">
                <option v-for="option in viewBackgroundOptions" :key="option.value" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
            <div class="ui-section-row">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.image_view.slide_show_transition') }}</div>
              </div>
                <select class="select select-bordered select-sm min-w-32" v-model="config.settings.slideShowTransition">
                  <option v-for="(option, index) in slideShowTransitionOptions" :key="index" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
          </div>

          <!-- video -->
          <div class="ui-section">
            <div class="ui-section-header">
              <span >{{ $t('settings.image_view.section_video') }}</span>
            </div>
            <div class="ui-section-row h-8">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.image_view.auto_play_video') }}</div>
              </div>
              <input type="checkbox" class="toggle toggle-primary toggle-sm" v-model="config.settings.autoPlayVideo" />
            </div>
            <div class="ui-section-row h-8">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.image_view.loop_video') }}</div>
              </div>
              <input type="checkbox" class="toggle toggle-primary toggle-sm" v-model="config.settings.loopVideo" />
            </div>
          </div>

        </div>

        <!-- RAW Tab -->
        <div v-else-if="config.settings.tabIndex === SETTINGS_TAB.RAW" class="flex flex-col space-y-2">
          <div class="ui-section">
            <div class="ui-section-header">
              <span >{{ $t('settings.raw.section_pairs') }}</span>
            </div>
            <div class="ui-section-row gap-3">
              <label for="raw-group-pairs" class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <span>{{ $t('settings.browse.group_raw_jpeg_pairs') }}</span>
                <span class="ui-section-label-desp">{{ $t('settings.browse.group_raw_jpeg_pairs_hint') }}</span>
              </label>
              <input id="raw-group-pairs" type="checkbox" class="toggle toggle-primary toggle-sm shrink-0" v-model="config.settings.groupRawJpegPairs" />
            </div>
            <div v-if="config.settings.groupRawJpegPairs" class="ui-section-row gap-3">
              <label for="raw-pair-source" class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <span>{{ $t('settings.raw.pair_source') }}</span>
                <span class="ui-section-label-desp">{{ $t('settings.raw.pair_source_hint') }}</span>
              </label>
              <select id="raw-pair-source" class="select select-bordered select-sm w-40 shrink-0 max-w-full" v-model="config.settings.rawPairDisplaySource">
                <option value="jpeg">{{ $t('settings.raw.pair_jpeg') }}</option>
                <option value="raw">RAW</option>
              </select>
            </div>
          </div>
          <div class="ui-section">
            <div class="ui-section-header">
              <span id="raw-preview-heading" >{{ $t('settings.raw.preview_mode') }}</span>
            </div>
            <div v-for="field in rawPreviewFields" :key="field.key" class="ui-section-row gap-3">
              <label :for="field.key" class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <span>{{ $t('settings.raw.' + field.key) }}</span>
                <span v-if="field.hint" class="ui-section-label-desp">{{ $t('settings.raw.' + field.hint) }}</span>
              </label>
              <select :id="field.key" class="select select-bordered select-sm w-48 shrink-0 max-w-full" v-model="config.settings[field.key]">
                <option v-for="option in field.options" :key="option" :value="option">{{ $t('settings.raw.option_' + option) }}</option>
              </select>
            </div>
          </div>
        </div>

        <!-- Metadata Tab -->
        <div v-else-if="config.settings.tabIndex === SETTINGS_TAB.METADATA" class="flex flex-col space-y-2">
          <section aria-labelledby="metadata-import-heading" class="ui-section">
            <div class="ui-section-header">
              <span id="metadata-import-heading" role="heading" aria-level="2" >{{ $t('settings.metadata.section_import') }}</span>
            </div>
            <div class="ui-section-row gap-4">
              <label for="metadata-import" class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <span>{{ $t('settings.metadata.import') }}</span>
                <span id="metadata-import-hint" class="ui-section-label-desp">{{ $t('settings.metadata.import_hint') }}</span>
              </label>
              <input id="metadata-import" type="checkbox" class="toggle toggle-primary toggle-sm shrink-0" v-model="config.settings.importXmpSidecars" aria-describedby="metadata-import-hint" />
            </div>
          </section>
        </div>

        <!-- Search Tab -->
        <div v-else-if="config.settings.tabIndex === SETTINGS_TAB.IMAGE_SEARCH" class="flex flex-col overflow-hidden space-y-2">
          <AiModelSettings ref="aiModelsRef" />
        </div>

        <!-- Advanced Tab -->
        <div v-else-if="config.settings.tabIndex === SETTINGS_TAB.ADVANCED" class="flex flex-col space-y-2">
          <section class="ui-section" aria-labelledby="file-delete-settings">
            <div class="ui-section-header">
              <h2 id="file-delete-settings" >{{ $t('settings.advanced.file_delete_section') }}</h2>
            </div>
            <label class="ui-section-row gap-4">
              <span class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <span>{{ $t('settings.advanced.file_delete_behavior') }}</span>
                <span class="ui-section-label-desp">{{ $t(config.settings.fileDeleteBehavior === 'permanent' ? 'settings.advanced.file_delete_permanent_hint' : 'settings.advanced.file_delete_trash_hint') }}</span>
              </span>
              <select v-model="config.settings.fileDeleteBehavior" class="select select-bordered select-sm w-auto min-w-36 shrink-0">
                <option value="trash">{{ $t('msgbox.move_to_trash.title') }}</option>
                <option value="permanent">{{ $t('msgbox.permanent_delete.title') }}</option>
              </select>
            </label>
          </section>


          <!-- thumbnail cache -->
          <div class="ui-section">
            <div class="ui-section-header">
              <span >{{ $t('settings.advanced.thumbnail_cache.section_thumbnail_cache') }}</span>
            </div>

            <!-- cache location -->
            <div class="ui-section-row gap-4">
              <div class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.advanced.thumbnail_cache.current_location') }}</div>
                <div class="ui-section-label-desp truncate" :title="thumbnailCacheDir">
                  {{ hasCustomThumbnailCache ? thumbnailCacheDir : $t('settings.database.system_default') }}
                </div>
                <div v-if="!thumbnailCacheAvailable" class="text-xs text-warning" role="status">
                  {{ $t('settings.advanced.thumbnail_cache.unavailable') }}
                </div>
              </div>
              <div class="shrink-0 flex items-center gap-2">
                <button
                  class="btn btn-sm btn-ghost rounded-box bg-base-100 border border-base-content/30 text-base-content/70 hover:text-base-content"
                  :disabled="isChangingThumbnailCache || isChangingDbStorage"
                  @click="chooseThumbnailCacheDir"
                >
                  {{ isChangingThumbnailCache ? $t('tooltip.loading') : $t('settings.database.change_location') }}
                </button>
                <TButton
                  v-if="hasCustomThumbnailCache"
                  :icon="IconRestore"
                  :buttonSize="'small'"
                  :disabled="isChangingThumbnailCache || isChangingDbStorage"
                  :tooltip="$t('settings.database.restore_default_location')"
                  @click="prepareThumbnailMigration(null)"
                />
              </div>
            </div>

            <!-- cache quality -->
            <div class="ui-section-row gap-4">
              <div class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.advanced.thumbnail_cache.thumbnail_quality') }}</div>
                <div class="ui-section-label-desp">{{ $t('settings.advanced.thumbnail_cache.thumbnail_quality_hint') }}</div>
              </div>
              <select class="select select-bordered select-sm min-w-40 shrink-0" :value="config.settings.thumbnailSize" @change="onThumbnailSizeChange">
                <option v-for="option in thumbnailQualityOptions" :key="option.value" :value="option.value">{{ option.label }}</option>
              </select>
            </div>
            <div class="ui-section-row gap-4">
              <div class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <div>
                  {{ $t(cleanupKey + '.title') }}<span role="status">（{{ thumbnailCacheSizeText }}）</span>
                </div>
                <div class="ui-section-label-desp">{{ $t(cleanupKey + '.hint') }}</div>
              </div>
              <button
                class="btn btn-sm btn-ghost rounded-box bg-base-100 border border-base-content/30 text-base-content/70 hover:text-base-content"
                :disabled="!cleanupLibraryCount || cleanupOpen || isChangingThumbnailCache || isChangingDbStorage"
                @click="cleanThumbnailCache"
              >
                {{ $t(cleanupKey + '.button') }}
              </button>
            </div>
          </div>

          <MapServicesSettings />

          <!-- data -->
          <div class="ui-section">
            <div class="ui-section-header">
              <span >{{ $t('settings.database.section_storage') }}</span>
            </div>

            <div class="ui-section-row gap-4">
              <div class="min-w-0 flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.database.current_location') }}</div>
                <div class="ui-section-label-desp truncate" :title="dbStorageDir || ''">
                  {{ hasCustomDbStorage ? (dbStorageDir || '-') : $t('settings.database.system_default') }}
                </div>
              </div>
              <div class="shrink-0 flex items-center gap-2">
                <button
                  class="btn btn-sm btn-ghost rounded-box bg-base-100 border border-base-content/30 text-base-content/70 hover:text-base-content"
                  :disabled="isChangingDbStorage || isChangingThumbnailCache"
                  @click="selectDbStorageDir"
                >
                  {{ isChangingDbStorage ? $t('tooltip.loading') : $t('settings.database.change_location') }}
                </button>
                <TButton
                  v-if="hasCustomDbStorage"
                  :icon="IconRestore"
                  :buttonSize="'small'"
                  :disabled="isChangingDbStorage || isChangingThumbnailCache"
                  :tooltip="$t('settings.database.restore_default_location')"
                  @click="restoreDefaultDbStorageDir"
                />
              </div>
            </div>

            <div class="ui-section-row gap-4">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.database.backup_title') }}</div>
                <div class="ui-section-label-desp">{{ $t('settings.database.backup_hint') }}</div>
              </div>
              <button
                class="btn btn-sm btn-ghost rounded-box bg-base-100 border border-base-content/30 text-base-content/70 hover:text-base-content"
                @click="showBackupDialog = true"
              >
                {{ $t('settings.database.backup') }}
              </button>
            </div>

            <div class="ui-section-row gap-4">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.database.restore_title') }}</div>
                <div class="ui-section-label-desp">{{ $t('settings.database.restore_hint') }}</div>
              </div>
              <button
                class="btn btn-sm btn-ghost rounded-box bg-base-100 border border-base-content/30 text-base-content/70 hover:text-base-content"
                @click="showRestoreDialog = true"
              >
                {{ $t('settings.database.restore') }}
              </button>
            </div>
          </div>

          <!-- diagnostics -->
          <div class="ui-section">
            <div class="ui-section-header">
              <span >{{ $t('settings.advanced.section_diagnostics') }}</span>
            </div>
            <div class="ui-section-row py-1">
              <div class="flex flex-col gap-0.5 ui-section-label">
                <div>{{ $t('settings.advanced.debug_mode') }}</div>
              </div>
              <input type="checkbox" class="toggle toggle-primary toggle-sm" v-model="config.settings.debugMode" />
            </div>
          </div>
        </div>

        <!-- Shortcuts Tab -->
        <div v-else-if="config.settings.tabIndex === SETTINGS_TAB.SHORTCUTS" class="@container flex flex-col space-y-2">
          <div
            v-for="section in shortcutSections"
            :key="section.key"
            class="ui-section"
          >
            <div class="ui-section-header">
              <span >{{ section.title }}</span>
            </div>
            <div class="sr-only" role="list">
              <div v-for="item in section.items" :key="item.actionId" role="listitem">
                <div v-for="(row, rowIndex) in item.rows" :key="rowIndex">
                  {{ row.label }}: {{ row.keys.join(' ') }}
                </div>
              </div>
            </div>
            <div class="flex flex-col @[36rem]:flex-row @[36rem]:gap-4" aria-hidden="true">
              <div
                v-for="(column, columnIndex) in section.columns"
                :key="columnIndex"
                class="contents @[36rem]:block @[36rem]:flex-1 @[36rem]:min-w-0"
              >
                <div
                  v-for="item in column"
                  :key="item.actionId"
                  :style="{ order: item.order }"
                  class="mb-1"
                >
                  <div
                    v-for="(row, rowIndex) in item.rows"
                    :key="rowIndex"
                    class="ui-section-row min-h-9 gap-4 py-1"
                  >
                    <div class="min-w-0 ui-section-label">{{ row.label }}</div>
                    <div class="shrink-0 flex items-center gap-1">
                      <kbd
                        v-for="(key, keyIndex) in row.keys"
                        :key="keyIndex"
                        class="kbd text-base-content/70"
                      >
                        {{ key }}
                      </kbd>
                    </div>
                  </div>
                </div>
              </div>
            </div>
          </div>
        </div>
        <!-- About Tab -->
        <div v-else-if="config.settings.tabIndex === SETTINGS_TAB.ABOUT" class="py-2">
            <SettingsAbout />
        </div>

      </div>
    </div>

    <StatusBarFieldsDialog v-if="showStatusBarFieldsDialog" @cancel="showStatusBarFieldsDialog = false" />
    <ThemeEditorDialog
      v-if="showThemeEditor"
      :theme="editingTheme"
      :appearance="themeEditorAppearance"
      @save="saveCustomTheme"
      @delete="deleteCustomTheme"
      @close="showThemeEditor = false"
    />
    <ModalDialog class="w-110" v-if="cleanupOpen" :title="$t(cleanupKey + '.title')" hide-close>
      <div class="p-1 space-y-2 text-sm" role="status">
        <template v-if="cleanupRunning">
          <p class="wrap-break-word">{{ cleanupTotal
            ? $t(cleanupKey + '.progress', { current: cleanupCompleted + 1, total: cleanupTotal, name: cleanupLibraryName })
            : $t('tooltip.loading') }}</p>
          <progress class="progress progress-primary w-full" :value="cleanupCompleted" :max="Math.max(cleanupTotal, 1)" :aria-label="$t(cleanupKey + '.title')"></progress>
        </template>
        <template v-else>
          <p v-if="cleanupListError" class="text-error">{{ $t(cleanupKey + '.list_error') }}</p>
          <p v-else-if="cleanupFiles">{{ $t(cleanupKey + '.freed', { size: formatFileSize(cleanupBytes) }) }}</p>
          <p v-else-if="!cleanupFailures.length">{{ $t(cleanupKey + '.empty') }}</p>
          <template v-if="cleanupFailures.length">
            <p class="text-error">{{ $t(cleanupKey + '.failed') }}</p>
            <ul class="max-h-32 overflow-y-auto list-disc pl-5 wrap-break-word">
              <li v-for="failure in cleanupFailures" :key="failure.id">{{ failure.name }} — {{ failure.error }}</li>
            </ul>
          </template>
        </template>
      </div>
      <div v-if="!cleanupRunning" class="mt-4 flex justify-end">
        <button class="t-button-default" @click="cleanupOpen = false">{{ $t('msgbox.close') }}</button>
      </div>
    </ModalDialog>

    <ModalDialog class="w-120"
      v-if="showThumbnailMigrationDialog"
      :title="$t('settings.advanced.thumbnail_cache.current_location')"
      @cancel="cancelThumbnailMigration"
    >
      <div class="p-1 space-y-4">
        <p class="text-sm text-base-content/60">{{ $t('settings.advanced.thumbnail_cache.migration_hint') }}</p>
        <div class="text-sm text-base-content/75 break-all">{{ $t('settings.advanced.thumbnail_cache.new_location', { path: pendingThumbnailCacheDir === null ? $t('settings.database.system_default') : `${pendingThumbnailCacheDir}/lap-thumbnail-cache` }) }}</div>
        <div class="space-y-2 text-sm" role="status" aria-live="polite">
          <div class="flex items-center justify-between gap-2 text-base-content/75">
            <span>{{ thumbnailMigrationStatusText }}</span>
            <span v-if="thumbnailMigrationPreview === 'ready' && thumbnailCacheProgress.phase !== 'rolling_back'" class="tabular-nums shrink-0">{{ formatMigrationCount(thumbnailCacheProgress.completed) }} / {{ formatMigrationCount(thumbnailCacheProgress.total) }}</span>
          </div>
          <progress class="progress progress-primary w-full" :value="thumbnailCacheProgress.completed" :max="Math.max(thumbnailCacheProgress.total, 1)" :aria-label="$t('settings.advanced.thumbnail_cache.migration_progress')"></progress>
          <p v-if="thumbnailMigrationError" class="text-error/70 wrap-break-word" role="alert">{{ thumbnailMigrationError }}</p>
        </div>
      </div>
      <div class="mt-4 flex justify-end gap-4">
        <button class="t-button-default" :disabled="thumbnailMigrationCancelling" @click="cancelThumbnailMigration">{{ $t(thumbnailMigrationCancelled ? 'msgbox.close' : 'msgbox.cancel') }}</button>
        <button class="t-button-primary" :disabled="isChangingThumbnailCache || thumbnailMigrationPreview === 'counting' || thumbnailMigrationPreview === 'error'" @click="moveThumbnailCache(pendingThumbnailCacheDir)">{{ $t('settings.advanced.thumbnail_cache.start') }}</button>
      </div>
    </ModalDialog>

    <MessageBox
      v-if="showChangeDbStorageDialog"
      :title="$t('settings.database.prechange_title')"
      :message="$t('settings.database.prechange_message')"
      :OkText="$t('settings.database.change_location_confirm')"
      :cancelText="$t('msgbox.cancel')"
      @ok="chooseDbStorageDir"
      @cancel="showChangeDbStorageDialog = false"
    />

    <MessageBox
      v-if="showResetDbStorageDialog"
      :title="$t('settings.database.restore_default_confirm_title')"
      :message="$t('settings.database.restore_default_confirm_message')"
      :OkText="$t('settings.database.restore_default_confirm_ok')"
      :cancelText="$t('msgbox.cancel')"
      @ok="confirmResetDbStorageDir"
      @cancel="showResetDbStorageDialog = false"
    />

    <BackupDialog
      v-if="showBackupDialog"
      @done="showBackupDialog = false"
      @cancel="showBackupDialog = false"
    />

    <RestoreDialog
      v-if="showRestoreDialog"
      @done="onRestoreDone"
      @cancel="showRestoreDialog = false"
    />
  </div>
</template>

<script setup lang="ts">
import { mediaViewGridLabels } from '@/common/mediaViews';
import { mediaGridLabels } from '@/common/mediaTitle';

import { ref, watch, computed, nextTick, onMounted, onUnmounted } from 'vue';
import { LogicalSize } from '@tauri-apps/api/dpi';
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';
import { emit, listen } from '@tauri-apps/api/event';
import { ask, open as openDialog } from '@tauri-apps/plugin-dialog';
import { useI18n } from 'vue-i18n';
import { config, libConfig } from '@/common/config';
import { normalizeThumbnailSize } from '@/common/thumbnailProfiles';
import { THUMBNAIL_BADGE, MAP_MARKER_SIZES, SETTINGS_TAB, SETTINGS_BASE_WIDTH, SETTINGS_BASE_HEIGHT } from '@/common/constants';
import {
  getAppConfig,
  cleanUnusedThumbnailCache,
  getThumbnailCacheLocation,
  getThumbnailCacheSize,
  getThumbnailCacheMigrationCount,
  changeThumbnailCacheLocation,
  cancelThumbnailCacheMigration,
  getDbStorageDir,
  changeDbStorageDir,
  resetDbStorageDir,
  isFaceIndexing,
  isUsingCustomDbStorage,
  getNetworkProxy,
  setNetworkProxy,
  testNetworkProxy,
  getAppResourcesStatus,
  downloadAppResources,
  listenAppResourcesDownloadProgress,
} from '@/common/api';
import { formatFileSize, isLinux, isMac, SCALE_VALUES } from '@/common/utils';
import { useAppearance } from '@/composables/useAppearance';
import { BUILTIN_THEMES, sanitizeCustomTheme, themeLabel, type CustomTheme, type ThemeAppearance } from '@/common/themes';
import { getShortcutLabels, ShortcutActionId, ShortcutPlatform } from '@/common/shortcuts';
import { useToast } from '@/common/toast';
import { pendingChanges } from '@/common/pendingChanges';
import { FLOATING_CHAT_POSITIONS, normalizeMediaChatSettings, type FloatingChatAnchor } from '@/common/mediaChatPosition';
import { useUIStore } from '@/stores/uiStore';
import { IconClose, IconEdit, IconRestore } from '@/common/icons';

import AiModelSettings from '@/components/AiModelSettings.vue';
import MapServicesSettings from '@/components/MapServicesSettings.vue';
import TitleBar from '@/components/TitleBar.vue';
import SettingsAbout from '@/components/SettingsAbout.vue';
import MessageBox from '@/components/MessageBox.vue';
import StatusBarFieldsDialog from '@/components/StatusBarFieldsDialog.vue';
import ThemeEditorDialog from '@/components/ThemeEditorDialog.vue';
import ModalDialog from '@/components/ModalDialog.vue';
import BackupDialog from '@/components/BackupDialog.vue';
import RestoreDialog from '@/components/RestoreDialog.vue';
import TButton from '@/components/TButton.vue';

const props = withDefaults(defineProps<{ embedded?: boolean }>(), { embedded: false });
const componentEmit = defineEmits<{ close: [] }>();

/// i18n
const { locale, messages, t } = useI18n();
const localeMsg = computed(() => messages.value[config.settings.language] as any);
const toast = useToast();
const uiStore = useUIStore();
const mediaChatPreferences = computed(() => normalizeMediaChatSettings(config.settings.mediaChat));
const showFloatingChatButton = computed({
  get: () => mediaChatPreferences.value.showFloatingButton,
  set: (value: boolean) => config.setMediaChat({ showFloatingButton: value }),
});
const autoDockChatWindow = computed({
  get: () => mediaChatPreferences.value.autoDockWindow,
  set: (value: boolean) => config.setMediaChat({ autoDockWindow: value }),
});
const floatingChatDefaultPosition = computed({
  get: () => mediaChatPreferences.value.defaultPosition,
  set: (value: FloatingChatAnchor) => config.setMediaChat({ defaultPosition: value, floatingPosition: null }),
});
function resetFloatingChatPosition() { config.setMediaChat({ floatingPosition: null }); }
const shortcutPlatform: ShortcutPlatform = isMac ? 'mac' : (isLinux ? 'linux' : 'windows');
const settingsTabs = [
  { id: SETTINGS_TAB.GENERAL, label: 'settings.general.title' },
  { id: SETTINGS_TAB.NETWORK, label: 'settings.network.title' },
  { id: SETTINGS_TAB.GRID, label: 'settings.grid.title' },
  { id: SETTINGS_TAB.IMAGE_VIEW, label: 'settings.image_view.title' },
  { id: SETTINGS_TAB.RAW, label: 'settings.raw.title' },
  { id: SETTINGS_TAB.METADATA, label: 'settings.metadata.title' },
  { id: SETTINGS_TAB.IMAGE_SEARCH, label: 'settings.ai_models.title' },
  { id: SETTINGS_TAB.ADVANCED, label: 'settings.advanced.title' },
  { id: SETTINGS_TAB.SHORTCUTS, label: 'settings.shortcuts.title' },
  { id: SETTINGS_TAB.ABOUT, label: 'settings.about.title' },
];
const rawPreviewFields = [
  { key: 'rawPreviewSource', hint: 'preview_source_hint', options: ['embedded', 'rendered', 'brightened'] },
];

const appWindow = getCurrentWebviewWindow()
const aiModelsRef = ref<{ confirmDiscard: () => Promise<boolean>; changeTask: (task: string) => Promise<boolean> } | null>(null);
let disposed = false;
let changingTab = false;
async function confirmDiscard() { return pendingChanges.confirm('settings'); }
async function selectSettingsTab(id: number) {
  if (disposed || changingTab || !settingsTabs.some(tab => tab.id === id)) return false;
  if (id === config.settings.tabIndex) return true;
  changingTab = true;
  try {
    const modelEditor = aiModelsRef.value;
    if (!await confirmDiscard() || disposed || modelEditor !== aiModelsRef.value) return false;
    config.settings.tabIndex = id;
    return true;
  } finally { changingTab = false; }
}
async function openSection(tabIndex?: number, aiTask?: string) {
  const targetTab = tabIndex ?? (aiTask ? SETTINGS_TAB.IMAGE_SEARCH : config.settings.tabIndex);
  if (!await selectSettingsTab(targetTab)) return false;
  await nextTick();
  if (disposed || config.settings.tabIndex !== targetTab) return false;
  return aiTask ? await aiModelsRef.value?.changeTask(aiTask) ?? false : true;
}
function requestClose() {
  if (isChangingThumbnailCache.value) {
    toast.error(t('settings.advanced.thumbnail_cache.busy'));
    return;
  }
  if (props.embedded) componentEmit('close');
  else void appWindow.close();
}
const cleanupKey = 'settings.advanced.thumbnail_cache.cleanup';
const cleanupLibraryCount = ref(0);
const cleanupOpen = ref(false);
const cleanupRunning = ref(false);
const cleanupTotal = ref(0);
const cleanupCompleted = ref(0);
const cleanupLibraryName = ref('');
const cleanupBytes = ref(0);
const cleanupFiles = ref(0);
const cleanupListError = ref(false);
const cleanupFailures = ref<{ id: string; name: string; error: string }[]>([]);
const thumbnailCacheBytes = ref<number | null>(null);
const thumbnailCacheSizeFailed = ref(false);
let thumbnailCacheSizeRequest = 0;
const thumbnailCacheSizeText = computed(() =>
  thumbnailCacheSizeFailed.value
    ? t('msgbox.manage_libraries.unable_to_load')
    : thumbnailCacheBytes.value === null
      ? t('tooltip.loading')
      : formatFileSize(thumbnailCacheBytes.value),
);

async function refreshThumbnailCacheSize(force = false) {
  if (!force && thumbnailCacheBytes.value !== null && !thumbnailCacheSizeFailed.value) return;
  const request = ++thumbnailCacheSizeRequest;
  thumbnailCacheBytes.value = null;
  thumbnailCacheSizeFailed.value = false;
  try {
    const size = await getThumbnailCacheSize();
    if (request === thumbnailCacheSizeRequest) thumbnailCacheBytes.value = Number(size);
  } catch {
    if (request === thumbnailCacheSizeRequest) thumbnailCacheSizeFailed.value = true;
  }
}

watch(
  () => config.settings.tabIndex,
  (tab) => {
    if (tab === SETTINGS_TAB.ADVANCED) void refreshThumbnailCacheSize();
  },
  { immediate: true },
);
async function cleanThumbnailCache() {
  if (cleanupOpen.value || !cleanupLibraryCount.value) return;
  cleanupOpen.value = true;
  cleanupRunning.value = true;
  cleanupTotal.value = 0;
  cleanupCompleted.value = 0;
  cleanupBytes.value = 0;
  cleanupFiles.value = 0;
  cleanupFailures.value = [];
  cleanupListError.value = false;
  try {
    const appConfig = await getAppConfig();
    if (!appConfig) {
      cleanupListError.value = true;
      return;
    }
    const libraries = (appConfig.libraries ?? []).filter((library: { id: string }) => library.id);
    cleanupLibraryCount.value = libraries.length;
    cleanupTotal.value = libraries.length;
    for (const { id, name } of libraries) {
      cleanupLibraryName.value = name;
      try {
        const result = await cleanUnusedThumbnailCache(id) as { filesRemoved: number; bytesFreed: number };
        cleanupFiles.value += result.filesRemoved;
        cleanupBytes.value += result.bytesFreed;
      } catch (error) {
        cleanupFailures.value.push({ id, name, error: String(error) });
      }
      cleanupCompleted.value++;
    }
  } finally {
    cleanupRunning.value = false;
    void refreshThumbnailCacheSize(true);
  }
}

const thumbnailCacheDir = ref('');
const thumbnailCacheAvailable = ref(true);
const hasCustomThumbnailCache = ref(false);
const isChangingThumbnailCache = ref(false);
const showThumbnailMigrationDialog = ref(false);
const pendingThumbnailCacheDir = ref<string | null>(null);
const thumbnailMigrationCancelling = ref(false);
const thumbnailMigrationCancelled = ref(false);
const thumbnailMigrationError = ref('');
const thumbnailMigrationPreview = ref<'counting' | 'ready' | 'unavailable' | 'error'>('counting');
let thumbnailMigrationPreviewRequest = 0;
let thumbnailMigrationOperationId = '';
const thumbnailCacheProgress = ref({ phase: 'counting', completed: 0, total: 0 });
const migrationCountFormatter = computed(() => new Intl.NumberFormat(locale.value));
const formatMigrationCount = (count: number) => migrationCountFormatter.value.format(count);
const thumbnailMigrationStatusText = computed(() => {
  if (thumbnailMigrationCancelled.value) return t('settings.advanced.thumbnail_cache.cancelled');
  if (thumbnailCacheProgress.value.phase === 'rolling_back') return t('settings.advanced.thumbnail_cache.rolling_back');
  if (thumbnailMigrationCancelling.value) return t('settings.advanced.thumbnail_cache.cancelling');
  if (isChangingThumbnailCache.value) {
    const phase = thumbnailCacheProgress.value.phase;
    return t(`settings.advanced.thumbnail_cache.${phase === 'copying' ? 'migrating' : phase === 'finishing' ? 'finishing' : 'counting'}`);
  }
  if (thumbnailMigrationPreview.value === 'counting') return t('settings.advanced.thumbnail_cache.counting');
  if (thumbnailMigrationPreview.value === 'unavailable') return t('settings.advanced.thumbnail_cache.unavailable');
  if (thumbnailMigrationPreview.value === 'error') return '';
  return t('settings.advanced.thumbnail_cache.ready');
});
const dbStorageDir = ref('');
const isChangingDbStorage = ref(false);
let unregisterStorageGuard = () => {};
function registerStorageGuard() {
  unregisterStorageGuard = pendingChanges.register('settings-storage-migration', {
    scope: 'settings', dirty: () => false,
    busy: () => isChangingThumbnailCache.value || isChangingDbStorage.value,
    revision: () => thumbnailMigrationOperationId,
    confirm: () => false,
  });
}
const hasCustomDbStorage = ref(false);
const showChangeDbStorageDialog = ref(false);
const showResetDbStorageDialog = ref(false);
const showBackupDialog = ref(false);
const showStatusBarFieldsDialog = ref(false);
const showRestoreDialog = ref(false);
const networkProxyUrl = ref('');
const proxyEnabled = ref(false);
const isSavingProxy = ref(false);
const isTestingProxy = ref(false);
const appResources = ref({ ffmpegReady: false });
const downloadingResource = ref('');
const appResourcesProgress = ref(0);
let unlistenAppResourcesProgress: (() => void) | null = null;
let unlistenGridHoverInfoTooltip: (() => void) | null = null;

const onRestoreDone = () => {
  showRestoreDialog.value = false;
  emit('libraries-changed');
};

const languages = [
  { label: 'English', value: 'en' },
  { label: 'Česky', value: 'cs' },
  { label: 'Deutsch', value: 'de' },
  { label: 'Español', value: 'es' },
  { label: 'Français', value: 'fr' },
  { label: 'Italiano', value: 'it' },
  { label: 'Magyar', value: 'hu' },
  { label: 'Nederlands', value: 'nl' },
  { label: 'Polski', value: 'pl' },
  { label: 'Português', value: 'pt' },
  { label: 'Русский', value: 'ru' },
  { label: 'Українська', value: 'uk' },
  { label: 'Tiếng Việt', value: 'vi' },
  { label: '中文简体', value: 'zh' },
  { label: '中文繁體', value: 'zh-TW' },
  { label: '日本語', value: 'ja' },
  { label: '한국어', value: 'ko' },
];

const appearanceOptions = computed(() => {
  const options = localeMsg.value.settings.general.appearance_options;
  return Array.from({ length: options.length }, (_, i) => ({
    label: options[i],
    value: i,
  }));
});

const appearance = useAppearance();

// Show and edit the theme for the currently displayed appearance.
const themeAppearance = computed<ThemeAppearance>(() => appearance.value === 0 ? 'light' : 'dark');
const customThemes = computed<CustomTheme[]>(() => {
  const list = Array.isArray(config.settings.customThemes) ? config.settings.customThemes : [];
  return list
    .map(theme => sanitizeCustomTheme(theme))
    .filter((theme): theme is CustomTheme => Boolean(theme));
});
const builtinThemeOptions = computed(() =>
  BUILTIN_THEMES
    .filter(theme => theme.appearance === themeAppearance.value)
    .map(theme => ({
      label: themeLabel(theme, (key, fallback) => t(key, fallback)),
      value: theme.id,
    }))
);
const customThemeOptions = computed(() =>
  customThemes.value
    .filter(theme => theme.appearance === themeAppearance.value)
    .map(theme => ({ label: theme.name, value: theme.id }))
);
const themeOptions = computed(() => [...builtinThemeOptions.value, ...customThemeOptions.value]);
const currentTheme = computed({
  get() {
    const value = themeAppearance.value === 'light'
      ? config.settings.lightThemeId
      : config.settings.darkThemeId;
    return themeOptions.value.some(option => option.value === value) ? value : themeOptions.value[0]?.value;
  },
  set(value) {
    if (themeAppearance.value === 'light') config.settings.lightThemeId = value;
    else config.settings.darkThemeId = value;
  }
});
const currentThemeIsCustom = computed(() =>
  customThemeOptions.value.some(option => option.value === currentTheme.value)
);
const showThemeEditor = ref(false);
const editingTheme = ref<CustomTheme | null>(null);
const themeEditorAppearance = ref<ThemeAppearance>('dark');
function selectTheme(event: Event) {
  const select = event.target as HTMLSelectElement;
  if (select.value === '__new__') {
    openThemeEditor();
  } else {
    currentTheme.value = select.value;
  }
  // Commands open the editor without changing the active theme or select label.
  select.value = currentTheme.value || '';
}
function openThemeEditor(editExisting = false) {
  const existing = editExisting ? customThemes.value.find(theme => theme.id === currentTheme.value) : null;
  editingTheme.value = existing ? { ...existing, colors: { ...existing.colors } } : null;
  themeEditorAppearance.value = themeAppearance.value;
  showThemeEditor.value = true;
}
function saveCustomTheme(theme: CustomTheme) {
  const next = customThemes.value.filter(item => item.id !== theme.id);
  next.push(theme);
  config.$patch({ settings: {
    customThemes: next,
    ...(theme.appearance === 'light' ? { lightThemeId: theme.id } : { darkThemeId: theme.id }),
  } });
  showThemeEditor.value = false;
}
function deleteCustomTheme(id: string) {
  config.settings.customThemes = customThemes.value.filter(theme => theme.id !== id);
  if (config.settings.lightThemeId === id) config.settings.lightThemeId = 'light';
  if (config.settings.darkThemeId === id) config.settings.darkThemeId = 'dark';
  showThemeEditor.value = false;
}

const scaleOptions = computed(() => {
  const options = localeMsg.value.settings.general.font_size_options;
  const values = [0.8, 0.9, 1, 1.1, 1.2];
  return values.map((value, index) => ({
    value,
    label: options[index] ?? String(value),
  }));
});

const folderSortOptions = computed(() => {
  const options = localeMsg.value.settings.browse.folder_sort_options || [];
  const result = [];

  for (let i = 0; i < options.length; i++) {
    result.push({ label: options[i], value: i });
  }

  return result;
});

const dateTimeFormatOptions = computed(() => {
  const options = localeMsg.value.settings.general.date_time_format_options || [];
  return options.map((label: string, value: number) => ({ label, value }));
});

// Define the wheel options using computed to react to language changes
const wheelOptions = computed(() => {
  const options = localeMsg.value.settings.image_view.mouse_wheel_options; // returns an array
  return [
    { label: options[0], value: 0 },  // 0: previous / next
    { label: options[1], value: 1 },  // 1: zoom in / out
  ];
});

const thumbnailQualityOptions = computed(() => {
  const labels = localeMsg.value.settings.advanced.thumbnail_cache.thumbnail_quality_options || [
    'Low(256px)',
    'Standard(512px)',
    'High(1024px)',
  ];
  return [
    { value: 256, label: labels[0] },
    { value: 512, label: labels[1] },
    { value: 1024, label: labels[2] },
  ];
});

function onThumbnailSizeChange(event: Event) {
  const next = normalizeThumbnailSize((event.target as HTMLSelectElement).value);
  if (normalizeThumbnailSize(config.settings.thumbnailSize) === next) return;
  config.settings.thumbnailSize = next;
}

// Define the grid scaling options
const gridScalingOptions = computed(() => {
  const options = localeMsg.value.settings.grid.scaling_options;
  const result = [];

  for (let i = 0; i < options.length; i++) {
    result.push({ label: options[i], value: i });
  }

  return result;
});

const thumbnailCornerOptions = computed(() => {
  const options = localeMsg.value.settings.grid.thumbnail_corner_options;
  return options.map((label: string, index: number) => ({ label, value: index }));
});

// Define the grid style options
const gridStyleOptions = computed(() => {
  const options = localeMsg.value.settings.grid.style_options;
  const result = [];

  for (let i = 0; i < options.length; i++) {
    result.push({ label: options[i], value: i });
  }

  return result;
});

const mapMarkerSizeOptions = computed(() => {
  const labels = localeMsg.value.settings.grid.map_marker_size_options;
  return MAP_MARKER_SIZES.map((size, index) => ({ label: labels[index], value: size }));
});

// Define the grid label options
const gridLabelOptions = computed(() => {
  const options = mediaViewGridLabels(mediaGridLabels(localeMsg.value.settings.grid.label_options, t('media_title.display'), t('media_title.filename')), t('media_views.count'), t('media_views.last_viewed'));
  const result = [];

  for (let i = 0; i < options.length; i++) {
    result.push({ label: options[i], value: i });
  }

  return result;
});

const thumbnailBadgeOptions = computed(() => {
  const options = localeMsg.value.settings.grid.thumbnail_badge_options;
  const values = [
    THUMBNAIL_BADGE.EMPTY,
    THUMBNAIL_BADGE.FILE_FORMAT,
    THUMBNAIL_BADGE.ISO,
    THUMBNAIL_BADGE.SHUTTER_SPEED,
    THUMBNAIL_BADGE.APERTURE,
    THUMBNAIL_BADGE.FOCAL_LENGTH,
    THUMBNAIL_BADGE.EXPOSURE,
  ];
  return options.map((label: string, index: number) => ({
    label,
    value: values[index],
  }));
});

// Define the navigator view mode options
const navigatorViewModeOptions = computed(() => {
  const options = localeMsg.value.settings.image_view.navigator_view_options;
  const result = [];

  for (let i = 0; i < options.length; i++) {
    result.push({ label: options[i], value: i });
  }

  return result;
});

// Define the navigator view size options
const navigatorViewSizeOptions = computed(() => {
  const options = localeMsg.value.settings.image_view.navigator_view_size_options;
  const result = [];

  for (let i = 0; i < options.length; i++) {
    result.push({ label: options[i], value: parseInt(options[i].split('(')[1].split('px')[0]) });
  }

  return result;
});

const viewBackgroundOptions = computed(() => {
  const options = localeMsg.value.settings.image_view.view_background_options;
  return options.map((label: string, value: number) => ({ label, value }));
});
const slideShowTransitionOptions = computed(() => {
  const options = localeMsg.value.settings.image_view.slide_show_transition_options;
  const result = [];

  for (let i = 0; i < options.length; i++) {
    result.push({ label: options[i], value: i });
  }

  return result;
});

const filmStripViewPreviewPositionOptions = computed(() => {
  const options = localeMsg.value.settings.grid.filmstrip_view.preview_position_options;
  return options.map((label, i) => ({ label, value: i }));
});

type ShortcutDisplayItem = {
  actionId: ShortcutActionId;
  labelKey: string;
  advanceLabelKey?: string;
  keys?: string[];
  backgroundValue?: number;
};

const shortcutDisplaySections: Array<{ key: string; items: ShortcutDisplayItem[] }> = [
  {
    key: 'global',
    items: [
      { actionId: 'app.sidebar.toggle', labelKey: 'toggle_sidebar' },
      { actionId: 'app.preferences', labelKey: 'open_settings' },
      { actionId: 'app.scale.increase', labelKey: 'font_increase' },
      { actionId: 'app.scale.decrease', labelKey: 'font_decrease' },
      { actionId: 'app.scale.reset', labelKey: 'font_reset' },
      { actionId: 'app.search', labelKey: 'search' },
    ],
  },
  {
    key: 'image_browsing',
    items: [
      { actionId: 'view.zoomIn', labelKey: 'thumbnail_increase' },
      { actionId: 'view.zoomOut', labelKey: 'thumbnail_decrease' },
      { actionId: 'view.previous', labelKey: 'previous_image' },
      { actionId: 'view.next', labelKey: 'next_image' },
      { actionId: 'view.first', labelKey: 'first_image' },
      { actionId: 'view.last', labelKey: 'last_image' },
      { actionId: 'view.pageUp', labelKey: 'page_up' },
      { actionId: 'view.pageDown', labelKey: 'page_down' },
      { actionId: 'view.quickPreview', labelKey: 'quick_preview' },
      { actionId: 'view.close', labelKey: 'close_viewer' },
      { actionId: 'file.openNewWindow', labelKey: 'open_new_window' },
      { actionId: 'file.openExternalApp', labelKey: 'open_external_app' },
      { actionId: 'file.editImage', labelKey: 'edit_image' },
      { actionId: 'file.searchSimilar', labelKey: 'search_similar' },
      { actionId: 'meta.info', labelKey: 'show_info' },
    ],
  },
  {
    key: 'viewing',
    items: [
      { actionId: 'view.zoomIn', labelKey: 'zoom_in' },
      { actionId: 'view.zoomOut', labelKey: 'zoom_out' },
      { actionId: 'view.zoomFit', labelKey: 'zoom_fit' },
      { actionId: 'meta.rotate', labelKey: 'rotate' },
      { actionId: 'meta.rotateCounterclockwise', labelKey: 'rotate_counterclockwise' },
      { actionId: 'view.toggleAfAreas', labelKey: 'toggle_af_areas' },
      { actionId: 'view.togglePlayback', labelKey: 'toggle_playback' },
      { actionId: 'view.cycleBackground', labelKey: 'cycle_background' },
      { actionId: 'view.cycleRawPreview', labelKey: 'cycle_raw_preview' },
      { actionId: 'view.toggleFullscreen', labelKey: 'fullscreen' },
    ],
  },
  {
    key: 'file_actions',
    items: [

      { actionId: 'file.rename', labelKey: 'rename_file' },
      { actionId: 'file.moveTo', labelKey: 'move_within_library' },
      { actionId: 'file.copy', labelKey: 'copy_file' },
      { actionId: 'file.copyPath', labelKey: 'copy_file_path' },
      { actionId: 'file.paste', labelKey: 'paste_file' },
      { actionId: 'file.reveal', labelKey: 'reveal_in_file_manager' },
      { actionId: 'file.trash', labelKey: 'move_to_trash' },
      { actionId: 'file.deletePermanently', labelKey: 'delete_permanently' },
    ],
  },
  {
    key: 'selection',
    items: [
      { actionId: 'file.selectAll', labelKey: 'select_all' },
      { actionId: 'file.selectNone', labelKey: 'select_none' },
      { actionId: 'file.invertSelection', labelKey: 'invert_selection' },
    ],
  },
  {
    key: 'metadata',
    items: [
      { actionId: 'meta.favorite', labelKey: 'toggle_favorite', advanceLabelKey: 'toggle_favorite_and_next' },
      { actionId: 'meta.rating.clear', labelKey: 'set_clear_rating', advanceLabelKey: 'set_clear_rating_and_next', keys: ['0 ~ 5'] },
      { actionId: 'meta.culling.pick', labelKey: 'mark_pick', advanceLabelKey: 'mark_pick_and_next' },
      { actionId: 'meta.culling.reject', labelKey: 'mark_rejected', advanceLabelKey: 'mark_rejected_and_next' },
      { actionId: 'meta.culling.unreviewed', labelKey: 'mark_unreviewed', advanceLabelKey: 'mark_unreviewed_and_next' },
      { actionId: 'meta.tag', labelKey: 'edit_tags' },
      { actionId: 'meta.collection', labelKey: 'edit_collections' },
      { actionId: 'meta.edit', labelKey: 'edit_metadata' },
    ],
  },
];

const shortcutSections = computed(() => {
  const shortcutMessages = localeMsg.value.settings.shortcuts;
  const translatedActionLabels: Partial<Record<ShortcutActionId, string>> = {
    'meta.edit': localeMsg.value.file_info.edit_metadata,
    'view.toggleFullscreen': localeMsg.value.image_viewer.toolbar.fullscreen,
  };
  return shortcutDisplaySections.map((section) => {
    const items = section.items
      .map((item, order) => {
        const keys = item.keys ?? getDisplayShortcutKeys(item.actionId);
        const label = item.backgroundValue === undefined
          ? translatedActionLabels[item.actionId] ?? shortcutMessages.actions[getShortcutActionLabelKey(item)]
          : `${localeMsg.value.settings.image_view.view_background}: ${localeMsg.value.settings.image_view.view_background_options[item.backgroundValue]}`;
        const rows = [{ label, keys }];
        if (item.advanceLabelKey) {
          rows.push({
            label: shortcutMessages.actions[item.advanceLabelKey],
            keys: [shortcutPlatform === 'mac' ? '⇧' : 'Shift', ...keys],
          });
        }
        return { actionId: item.actionId, rows, order };
      })
      .filter((item) => item.rows[0].keys.length > 0);
    return {
      key: section.key,
      title: shortcutMessages.sections[section.key],
      items,
      columns: [
        items.filter((_, index) => index % 2 === 0),
        items.filter((_, index) => index % 2 === 1),
      ],
    };
  });
});

function getShortcutActionLabelKey(item: ShortcutDisplayItem): string {
  if (item.actionId === 'file.reveal' && shortcutPlatform === 'mac') {
    return 'reveal_in_finder';
  }
  return item.labelKey;
}

function getDisplayShortcutKeys(actionId: ShortcutActionId): string[] {
  const labels = getShortcutLabels(actionId, shortcutPlatform);
  const label = getPreferredShortcutLabel(actionId, labels);
  return splitShortcutLabel(label);
}

function getPreferredShortcutLabel(actionId: ShortcutActionId, labels: string[]): string {
  if (actionId === 'app.scale.increase') {
    return labels.find((label) => label.includes('+')) || labels[0] || '';
  }
  return labels[0] || '';
}

function splitShortcutLabel(label: string): string[] {
  if (!label) return [];
  if (shortcutPlatform === 'mac') {
    return splitMacShortcutLabel(label);
  }

  let normalized = label
    .replace(/←/g, 'Left')
    .replace(/→/g, 'Right')
    .replace(/↑/g, 'Up')
    .replace(/↓/g, 'Down');

  normalized = normalized
    .replace(/\+\+$/, '+Plus')
    .replace(/\+=$/, '+=')
    .replace(/\+-$/, '+Minus')
    .replace(/\+0$/, '+0')
    .replace(/\+,/g, '+Comma');

  return normalized
    .split('+')
    .filter(Boolean)
    .map((key) => {
      key = key.trim();
      if (key === 'Plus') return '+';
      if (key === 'Minus') return '-';
      if (key === 'Comma') return ',';
      if (key === 'Del') return 'Delete';
      return key;
    });
}

function splitMacShortcutLabel(label: string): string[] {
  const modifierKeys = new Set(['⌘', '⌥', '⇧', '⌃']);
  const keys: string[] = [];
  let remaining = label;

  while (remaining.length > 0 && modifierKeys.has(remaining[0])) {
    keys.push(remaining[0]);
    remaining = remaining.slice(1);
  }

  if (remaining.startsWith('Fn')) {
    keys.push('Fn');
    remaining = remaining.slice(2);
  }

  if (remaining.length > 0) {
    keys.push(remaining);
  }

  return keys;
}

async function saveNetworkProxy() {
  isSavingProxy.value = true;
  try {
    await setNetworkProxy(proxyEnabled.value ? networkProxyUrl.value.trim() : null);
    toast.success(localeMsg.value.settings.network.proxy_saved);
  } catch (error) {
    toast.error(error?.message || String(error));
  } finally {
    isSavingProxy.value = false;
  }
}

async function testNetworkProxyNow() {
  if (!proxyEnabled.value || !networkProxyUrl.value.trim() || isTestingProxy.value) return;
  isTestingProxy.value = true;
  try {
    const status = await testNetworkProxy(networkProxyUrl.value.trim());
    toast.success(`${localeMsg.value.settings.network.proxy_test_success} (HTTP ${status})`);
  } catch (error) {
    toast.error(error?.message || String(error));
  } finally {
    isTestingProxy.value = false;
  }
}

async function downloadResources(kind: 'models' | 'ffmpeg') {
  if (downloadingResource.value) return;
  downloadingResource.value = kind;
  appResourcesProgress.value = 0;
  try {
    await downloadAppResources(kind);
    appResources.value = await getAppResourcesStatus();
    toast.success(localeMsg.value.settings.network.download_complete);
  } catch (error) {
    toast.error(error?.message || String(error));
  } finally {
    downloadingResource.value = '';
    appResourcesProgress.value = 0;
  }
}

onMounted(async () => {
  registerStorageGuard();
  window.addEventListener('keydown', handleKeyDown);
  try {
    const savedProxy = await getNetworkProxy();
    networkProxyUrl.value = savedProxy || '';
    proxyEnabled.value = !!savedProxy;
    appResources.value = await getAppResourcesStatus();
    const stop = await listenAppResourcesDownloadProgress((event: any) => {
      appResourcesProgress.value = Math.max(0, Math.min(100, Number(event?.payload?.progress || 0)));
    });
    if (disposed) stop(); else unlistenAppResourcesProgress = stop;
  } catch (error) {
    console.error('Failed to load network/resource settings:', error);
  }
  if (disposed) return;
  if (!settingsTabs.some(tab => tab.id === config.settings.tabIndex)) {
    config.settings.tabIndex = SETTINGS_TAB.GENERAL;
  }
  unlistenGridHoverInfoTooltip = await listen('settings-gridHoverInfoTooltip-changed', (event) => {
    config.settings.grid.hoverInfoTooltip = Boolean(event.payload);
  });
  applyWindowScale(Number(config.settings.scale || 1));
  const [storageDir, customStorage] = await Promise.all([getDbStorageDir(), isUsingCustomDbStorage()]);
  if (disposed) return;
  dbStorageDir.value = storageDir || '';
  hasCustomDbStorage.value = customStorage;
  try {
    const cacheLocation = await getThumbnailCacheLocation() as any;
    if (disposed) return;
    thumbnailCacheDir.value = cacheLocation.path;
    hasCustomThumbnailCache.value = cacheLocation.custom;
    thumbnailCacheAvailable.value = cacheLocation.available !== false;
  } catch (error) {
    if (!disposed) toast.error(String(error));
  }

  if (disposed) return;
  cleanupLibraryCount.value = (await getAppConfig())?.libraries?.length ?? 0;
  // Show window after mount
  if (!props.embedded) await appWindow.show();

  // Window destruction is coordinated centrally after all pending-change checks
  // (installDesktopCloseProtection destroys the window), so no local listener
  // is registered here.
});

onUnmounted(() => {
  disposed = true;
  thumbnailMigrationPreviewRequest++;
  unregisterStorageGuard();
  if (unlistenAppResourcesProgress) {
    unlistenAppResourcesProgress();
    unlistenAppResourcesProgress = null;
  }
  if (unlistenGridHoverInfoTooltip) {
    unlistenGridHoverInfoTooltip();
    unlistenGridHoverInfoTooltip = null;
  }
  if (!props.embedded) document.documentElement.style.fontSize = '';
  window.removeEventListener('keydown', handleKeyDown);
});

// general settings
watch(() => config.settings.tabIndex, (newValue) => {
  if (!props.embedded) emit('settings-settingsTabIndex-changed', newValue);
});
// Emit one coalesced theme payload so a save that changes the custom theme and
// its selected ID does not apply two different themes across windows.
watch(
  () => [
    config.settings.appearance,
    config.settings.lightThemeId,
    config.settings.darkThemeId,
    config.settings.customThemes,
  ],
  () => {
    if (props.embedded) return;
    emit('settings-theme-changed', {
      appearance: config.settings.appearance,
      lightThemeId: config.settings.lightThemeId,
      darkThemeId: config.settings.darkThemeId,
      customThemes: config.settings.customThemes,
    });
  },
  { deep: true },
);
watch(() => config.settings.scale, (newValue) => {
  applyWindowScale(Number(newValue || 1));
  updateSettingsWindowSize(Number(newValue || 1));
  if (!props.embedded) emit('settings-scale-changed', newValue);
});
function changeLanguage(language: string) {
  // Notify main immediately; waiting for the locale bundle would lose startup races.
  if (!props.embedded) void emit('settings-language-changed', language);
  void config.setLanguage(language, { fromUser: true });
}
watch(() => config.settings.fileDeleteBehavior, (behavior) => {
  void emit('settings-fileDeleteBehavior-changed', behavior);
});
watch(() => config.settings.showToolTip, (newValue) => {
  if (!props.embedded) emit('settings-showToolTip-changed', newValue);
});
watch(() => config.settings.showStatusBar, (newValue) => {
  if (!props.embedded) emit('settings-showStatusBar-changed', newValue);
});
watch(() => config.settings.mediaChat, (newValue) => {
  if (!props.embedded) emit('settings-mediaChat-changed', JSON.parse(JSON.stringify(newValue)));
}, { deep: true });
watch(() => config.settings.autoCheckUpdates, (newValue) => {
  if (!props.embedded) emit('settings-autoCheckUpdates-changed', newValue);
});
// watch(() => config.settings.showComment, (newValue) => {
//   emit('settings-showComment-changed', newValue);
// });
watch(() => config.settings.debugMode, (newValue) => {
  if (!props.embedded) emit('settings-debugMode-changed', newValue);
});
watch(() => config.settings.folderSort, (newValue) => {
  if (!props.embedded) emit('settings-folderSort-changed', newValue);
});
watch(() => config.settings.dateTimeFormat, (newValue) => {
  if (!props.embedded) emit('settings-dateTimeFormat-changed', newValue);
});
watch(() => config.settings.showSubfolderFiles, (newValue) => {
  if (!props.embedded) emit('settings-showSubfolderFiles-changed', newValue);
});
watch(() => config.settings.groupRawJpegPairs, (newValue) => {
  if (!props.embedded) emit('settings-groupRawJpegPairs-changed', newValue);
});


watch(() => config.settings.rawPairDisplaySource, (newValue) => {
  if (!props.embedded) emit('settings-rawPairDisplaySource-changed', newValue);
});
watch(() => config.settings.rawPreviewSource, (newValue) => {
  if (!props.embedded) emit('settings-rawPreviewSource-changed', newValue);
});
watch(() => config.settings.rawRenderBrightness, (newValue) => {
  if (!props.embedded) emit('settings-rawRenderBrightness-changed', newValue);
});

// grid view settings
watch(() => config.settings.thumbnailSize, (newValue) => {
  if (!props.embedded) emit('settings-thumbnailSize-changed', newValue);
});

watch(() => config.settings.mapProvider, (newValue) => {
  if (!props.embedded) emit('settings-mapProvider-changed', newValue);
});
watch(() => config.settings.tiandituToken, (newValue) => {
  if (!props.embedded) emit('settings-tiandituToken-changed', newValue);
});
watch(() => config.settings.grid.style, (newValue) => {
  if (!props.embedded) emit('settings-gridStyle-changed', newValue);
});
watch(() => config.settings.grid.scaling, (newValue) => {
  if (!props.embedded) emit('settings-gridScaling-changed', newValue);
});
watch(() => config.settings.grid.thumbnailCorners, (newValue) => {
  if (!props.embedded) emit('settings-gridThumbnailCorners-changed', newValue);
});
watch(() => config.settings.grid.spacing, (newValue) => {
  emit('settings-gridSpacing-changed', newValue);
});
watch(() => config.settings.grid.labelPrimary, (newValue) => {
  if (!props.embedded) emit('settings-gridLabelPrimary-changed', newValue);
});
watch(() => config.settings.grid.labelSecondary, (newValue) => {
  if (!props.embedded) emit('settings-gridLabelSecondary-changed', newValue);
});
watch(() => config.settings.grid.thumbnailBadge, (newValue) => {
  if (!props.embedded) emit('settings-gridThumbnailBadge-changed', newValue);
});
watch(() => config.settings.grid.hoverInfoTooltip, (newValue) => {
  emit('settings-gridHoverInfoTooltip-changed', newValue);
});
watch(() => config.settings.grid.previewPosition, (newValue) => {
  if (!props.embedded) emit('settings-filmStripViewPreviewPosition-changed', newValue);
});
watch(() => config.settings.mapMarkerSize, (newValue) => {
  if (!props.embedded) emit('settings-mapMarkerSize-changed', newValue);
});
// image viewer settings
watch(() => config.settings.mouseWheelMode, (newValue) => {
  if (!props.embedded) emit('settings-mouseWheelMode-changed', newValue);
});
watch(() => config.settings.navigatorViewMode, (newValue) => {
  if (!props.embedded) emit('settings-navigatorViewMode-changed', newValue);
});
watch(() => config.settings.navigatorViewSize, (newValue) => {
  if (!props.embedded) emit('settings-navigatorViewSize-changed', newValue);
});
watch(() => config.settings.navigatorSharpnessGrid, (newValue) => {
  if (!props.embedded) emit('settings-navigatorSharpnessGrid-changed', newValue);
});
watch(() => config.settings.viewBackground, (newValue) => {
  if (!props.embedded) emit('settings-viewBackground-changed', newValue);
});
watch(() => config.settings.slideShowTransition, (newValue) => {
  if (!props.embedded) emit('settings-slideShowTransition-changed', newValue);
});
watch(() => config.settings.autoPlayVideo, (newValue) => {
  if (!props.embedded) emit('settings-autoPlayVideo-changed', newValue);
});
watch(() => config.settings.loopVideo, (newValue) => {
  if (!props.embedded) emit('settings-loopVideo-changed', newValue);
});

// image search settings
watch(() => config.settings.imageSearch.thresholdIndex, (newValue) => {
  if (!props.embedded) emit('settings-imageSearchThresholdIndex-changed', newValue);
});

// face settings
watch(() => config.settings.face.enabled, (newValue) => {
  if (!props.embedded) emit('settings-faceEnabled-changed', newValue);
});

// Handle keyboard shortcuts
function handleKeyDown(event: KeyboardEvent) {
  if (props.embedded && !uiStore.isInputActive('Settings')) return;
  if (showStatusBarFieldsDialog.value) return;
  if (cleanupOpen.value) {
    if (event.key === 'Escape') {
      event.preventDefault();
      if (!cleanupRunning.value) cleanupOpen.value = false;
    }
    if (event.key === 'Tab' && cleanupRunning.value) event.preventDefault();
    return;
  }
  const navigationKeys = ['Escape'];

  // Disable default behavior for certain keys
  if (navigationKeys.includes(event.key)) {
    event.preventDefault();
  }

  switch (event.key) {
    case 'Tab': {
      // Normal Tab belongs to form controls; only Ctrl+Tab changes settings tabs.
      if (!event.ctrlKey) return;
      event.preventDefault();
      const current = settingsTabs.findIndex(tab => tab.id === config.settings.tabIndex);
      void selectSettingsTab(settingsTabs[(current + (event.shiftKey ? -1 : 1) + settingsTabs.length) % settingsTabs.length].id);
      break;
    }
    case 'Escape':
      event.stopPropagation();
      if (showThumbnailMigrationDialog.value) { void cancelThumbnailMigration(); return; }
      if (isChangingThumbnailCache.value) return;
      // Close the topmost dialog first
      if (showBackupDialog.value) { showBackupDialog.value = false; return; }
      if (showRestoreDialog.value) { showRestoreDialog.value = false; return; }
      if (showChangeDbStorageDialog.value) { showChangeDbStorageDialog.value = false; return; }
      if (showResetDbStorageDialog.value) { showResetDbStorageDialog.value = false; return; }
      requestClose();
      break;
  }
}

async function chooseThumbnailCacheDir() {
  try {
    const result = await openDialog({
      title: t('settings.advanced.thumbnail_cache.current_location'),
      multiple: false,
      directory: true,
    });
    if (typeof result === 'string') prepareThumbnailMigration(result);
  } catch (error) {
    toast.error(String(error));
  }
}

async function prepareThumbnailMigration(newDir: string | null) {
  if (disposed || isChangingThumbnailCache.value || isChangingDbStorage.value) return;
  const request = ++thumbnailMigrationPreviewRequest;
  pendingThumbnailCacheDir.value = newDir;
  thumbnailCacheProgress.value = { phase: 'counting', completed: 0, total: 0 };
  thumbnailMigrationError.value = '';
  thumbnailMigrationCancelling.value = false;
  thumbnailMigrationCancelled.value = false;
  thumbnailMigrationPreview.value = 'counting';
  showThumbnailMigrationDialog.value = true;
  try {
    const total = await getThumbnailCacheMigrationCount();
    if (disposed || request !== thumbnailMigrationPreviewRequest || !showThumbnailMigrationDialog.value) return;
    thumbnailCacheProgress.value = { phase: 'counting', completed: 0, total };
    thumbnailMigrationPreview.value = 'ready';
  } catch (error: any) {
    if (disposed || request !== thumbnailMigrationPreviewRequest || !showThumbnailMigrationDialog.value) return;
    thumbnailMigrationPreview.value = error?.code === 'SOURCE_UNAVAILABLE' ? 'unavailable' : 'error';
    if (thumbnailMigrationPreview.value === 'error') thumbnailMigrationError.value = error?.message || String(error);
  }
}

async function cancelThumbnailMigration() {
  if (!isChangingThumbnailCache.value) {
    showThumbnailMigrationDialog.value = false;
    return;
  }
  if (thumbnailMigrationCancelling.value) return;
  thumbnailMigrationCancelling.value = true;
  const operationId = thumbnailMigrationOperationId;
  try {
    // A click can arrive before the start command is registered in the backend.
    // Retry only this operation; a late cancellation must never affect a retry.
    while (isChangingThumbnailCache.value && thumbnailMigrationOperationId === operationId) {
      if (await cancelThumbnailCacheMigration(operationId)) return;
      await new Promise(resolve => setTimeout(resolve, 100));
    }
  } catch (error: any) {
    if (thumbnailMigrationOperationId === operationId) {
      thumbnailMigrationCancelling.value = false;
      thumbnailMigrationError.value = error?.message || String(error);
    }
  }
}

async function moveThumbnailCache(newDir: string | null) {
  if (disposed || isChangingThumbnailCache.value || isChangingDbStorage.value || thumbnailMigrationPreview.value === 'counting' || thumbnailMigrationPreview.value === 'error') return;
  isChangingThumbnailCache.value = true;
  thumbnailMigrationOperationId = crypto.randomUUID();
  thumbnailMigrationCancelling.value = false;
  thumbnailMigrationCancelled.value = false;
  thumbnailMigrationError.value = '';
  thumbnailCacheProgress.value = { phase: 'counting', completed: 0, total: thumbnailCacheProgress.value.total };
  try {
    const onProgress = (progress: any) => {
      // Keep the preview total visible while the backend verifies the current files.
      thumbnailCacheProgress.value = progress.phase === 'counting'
        ? { ...progress, total: thumbnailCacheProgress.value.total }
        : progress;
      if (progress.phase !== 'counting') thumbnailMigrationPreview.value = 'ready';
    };
    const move = (allowMissingSource = false) =>
      changeThumbnailCacheLocation(newDir, onProgress, allowMissingSource, thumbnailMigrationOperationId);
    let result: any;
    try {
      result = await move();
    } catch (error: any) {
      if (error?.code !== 'SOURCE_UNAVAILABLE') throw error;
      if (thumbnailMigrationCancelling.value) { showThumbnailMigrationDialog.value = false; return; }
      thumbnailCacheAvailable.value = false;
      const confirmed = await ask(t('settings.advanced.thumbnail_cache.rebuild_message'), {
        title: t('settings.advanced.thumbnail_cache.current_location'),
        kind: 'warning',
        okLabel: t('settings.advanced.thumbnail_cache.rebuild_confirm'),
        cancelLabel: t('msgbox.cancel'),
      });
      if (!confirmed || thumbnailMigrationCancelling.value) return;
      result = await move(true);
    }
    thumbnailCacheDir.value = result.path;
    thumbnailCacheAvailable.value = true;
    hasCustomThumbnailCache.value = result.custom;
    showThumbnailMigrationDialog.value = false;
    if (result.cleanupWarnings?.length) {
      toast.warning(`${t('settings.advanced.thumbnail_cache.cleanup_warning')}\n${result.cleanupWarnings.join('\n')}`, { duration: 10000 });
    } else {
      toast.success(t('settings.advanced.thumbnail_cache.success'));
    }
  } catch (error: any) {
    if (error?.code === 'CANCELLED') {
      thumbnailMigrationCancelled.value = true;
      thumbnailCacheProgress.value = { ...thumbnailCacheProgress.value, completed: 0 };
    } else {
      thumbnailMigrationError.value = error?.message || String(error);
    }
  } finally {
    isChangingThumbnailCache.value = false;
    thumbnailMigrationCancelling.value = false;
    thumbnailMigrationOperationId = '';
    void refreshThumbnailCacheSize(true);
  }
}

async function selectDbStorageDir() {
  if (Number(libConfig.index.status || 0) === 1) {
    toast.error(localeMsg.value.settings?.database?.busy_library_indexing || 'Cannot change the data location while library indexing is running.');
    return;
  }

  const faceIndexState = await isFaceIndexing();
  if (Array.isArray(faceIndexState) && faceIndexState[0] === true) {
    toast.error(localeMsg.value.settings?.database?.busy_face_indexing || 'Cannot change the data location while face indexing is running.');
    return;
  }

  showChangeDbStorageDialog.value = true;
}

async function chooseDbStorageDir() {
  showChangeDbStorageDialog.value = false;

  const result = await openDialog({
    title: localeMsg.value.settings?.database?.change_location || 'Move data to another folder',
    multiple: false,
    directory: true,
  });

  if (!result || Array.isArray(result) || isChangingDbStorage.value) return;

  try {
    isChangingDbStorage.value = true;
    const newPath = await changeDbStorageDir(result);
    dbStorageDir.value = String(newPath.path || result);
    hasCustomDbStorage.value = true;
    if (newPath.cleanupWarnings?.length) {
      toast.warning(`${localeMsg.value.settings?.database?.cleanup_warning || 'Library data was moved, but some old files could not be removed:'}\n${newPath.cleanupWarnings.join('\n')}`, { duration: 10000 });
    } else {
      toast.success(localeMsg.value.settings?.database?.change_success || 'Library data has been moved successfully');
    }
  } catch (error: any) {
    toast.error(error?.message || String(error));
  } finally {
    isChangingDbStorage.value = false;
  }
}

async function restoreDefaultDbStorageDir() {
  if (Number(libConfig.index.status || 0) === 1) {
    toast.error(localeMsg.value.settings?.database?.busy_library_indexing || 'Cannot change the data location while library indexing is running.');
    return;
  }

  const faceIndexState = await isFaceIndexing();
  if (Array.isArray(faceIndexState) && faceIndexState[0] === true) {
    toast.error(localeMsg.value.settings?.database?.busy_face_indexing || 'Cannot change the data location while face indexing is running.');
    return;
  }

  showResetDbStorageDialog.value = true;
}

async function confirmResetDbStorageDir() {
  showResetDbStorageDialog.value = false;

  try {
    isChangingDbStorage.value = true;
    const newPath = await resetDbStorageDir();
    dbStorageDir.value = String(newPath.path || '');
    hasCustomDbStorage.value = false;
    if (newPath.cleanupWarnings?.length) {
      toast.warning(`${localeMsg.value.settings?.database?.cleanup_warning || 'Library data was moved, but some old files could not be removed:'}\n${newPath.cleanupWarnings.join('\n')}`, { duration: 10000 });
    } else {
      toast.success(localeMsg.value.settings?.database?.restore_default_success || 'Library data has been moved back to the default location');
    }
  } catch (error: any) {
    toast.error(error?.message || String(error));
  } finally {
    isChangingDbStorage.value = false;
  }
}

function normalizeScale(value: number) {
  return SCALE_VALUES.find((item) => item === Number(value)) ?? 1;
}

function applyWindowScale(scale: number) {
  if (props.embedded) return;
  const normalizedScale = normalizeScale(scale);
  document.documentElement.style.fontSize = `${normalizedScale * 16}px`;
}

async function updateSettingsWindowSize(scale: number) {
  if (props.embedded) return;
  const normalizedScale = normalizeScale(scale);
  const width = Math.round(SETTINGS_BASE_WIDTH * normalizedScale);
  const height = Math.round(SETTINGS_BASE_HEIGHT * normalizedScale);
  const size = new LogicalSize(width, height);

  await appWindow.setMinSize(size);
  await appWindow.setSize(size);
}

defineExpose({ confirmDiscard, openSection });
</script>
