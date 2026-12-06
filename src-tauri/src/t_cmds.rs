/**
 * Tauri commands for frontend-backend communication.
 * project: Lap
 * author:  julyx10
 * date:    2024-08-08
 */
use crate::t_config::{self, AppConfig, Library, LibraryInfo, LibraryState};
use crate::t_face;
use crate::t_image;
use crate::t_montage;
use crate::metadata::apple_sidecar::{
    apple_aae_sidecar_paths, build_apple_sidecar_rename_plan,
    collect_original_rename_db_names, collect_replaced_file_ids_for_targets,
    delete_apple_aae_sidecars, preflight_rename_plan, resolve_group_primary_target,
    rollback_copied_transfers, rollback_rename_changes, rollback_renamed_sidecars,
};
use crate::t_similar;
use crate::t_sqlite::{
    ACamera, ACollection, ACollectionOrder, ACollectionSelectionCount, AFile, AFileCollection, AFolder, ALens, ALocation, ATag, ATagFileState,
    ATagSelectionCount, AThumb, ATimeLine, Album, AlbumDisplayOrder, GroupedQueryResult, ImageSearchParams, Person,
    PersonPage, PersonPageRequest, QueryParams, SmartQueryParams,
};
use crate::t_storage;
use crate::t_utils;
use crate::{t_ai, t_common, t_sqlite};
use crate::t_raw_display::RawDisplayOptions;

use serde::{Deserialize, Serialize};
use rusqlite::OptionalExtension;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, RwLock};
use tauri::{AppHandle, Emitter, State};

// Scoped refreshes and RAW thumbnail requests can open several connections.
// Keep their library stable until all reads and writes have completed.
pub(crate) static FILE_REFRESH_LIBRARY_LOCK: RwLock<()> = RwLock::new(());

// Linux serves clipboard data from its owner; keep it alive between commands.
// Serialize writes from the main window and separate viewer windows.
static FILE_PATH_CLIPBOARD: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);

fn with_library_context<T>(
    lock: &RwLock<()>,
    library_id: &str,
    current_library: impl FnOnce() -> Result<String, String>,
    operation: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    let _guard = lock.read().map_err(|e| e.to_string())?;
    if current_library()? != library_id {
        return Err("Library changed".to_string());
    }
    operation()
}

pub(crate) fn with_current_library<T>(
    library_id: &str,
    operation: impl FnOnce() -> Result<T, String>,
) -> Result<T, String> {
    with_library_context(&FILE_REFRESH_LIBRARY_LOCK, library_id,
        t_config::current_library_id, operation)
}

// cancellation token for indexing
pub struct IndexCancellation(pub Arc<Mutex<HashMap<i64, bool>>>);
pub struct ImportCancellation(pub Arc<Mutex<ImportState>>);

pub struct ImportState {
    cancelled: bool,
    running: bool,
}

impl Default for ImportState {
    fn default() -> Self {
        Self { cancelled: false, running: false }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ImportOrganizeFinished {
    result: Option<crate::t_utils::ImportOrganizeResult>,
    error: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThumbRequest {
    pub file_id: i64,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtensionOption {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SupportedFormatExtensions {
    pub image: Vec<String>,
    pub raw: Vec<String>,
    pub video: Vec<String>,
    pub options: Vec<ExtensionOption>,
}

// build info
include!(concat!(env!("OUT_DIR"), "/build_info.rs"));

// system region

/// Read the region used for dates and times, independently of UI language.
#[tauri::command]
pub fn get_system_region_locale() -> Result<Option<String>, String> {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::Globalization::GetUserDefaultLocaleName;

        // LOCALE_NAME_MAX_LENGTH includes the terminating null character.
        let mut name = [0u16; 85];
        // SAFETY: the API receives a writable slice and its exact capacity.
        let length = unsafe { GetUserDefaultLocaleName(&mut name) };
        if length == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        String::from_utf16(&name[..length as usize - 1])
            .map(Some)
            .map_err(|error| error.to_string())
    }
    #[cfg(target_os = "macos")]
    {
        use objc2_foundation::NSLocale;

        // currentLocale includes the user's region; preferredLanguages does not.
        let identifier = NSLocale::currentLocale().localeIdentifier().to_string();
        Ok(normalize_locale_identifier(&identifier))
    }
    #[cfg(target_os = "linux")]
    {
        Ok(time_locale_from_env(|key| std::env::var(key).ok()))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
    {
        Ok(None)
    }
}

#[cfg(any(target_os = "macos", target_os = "linux", test))]
fn normalize_locale_identifier(identifier: &str) -> Option<String> {
    let identifier = identifier.trim();
    if identifier.is_empty() {
        return None;
    }
    // POSIX encoding suffixes and legacy locale modifiers are not BCP-47 tags.
    let base = identifier.split(['.', '@']).next()?;
    if base == "C" || base == "POSIX" {
        // Intl has no C locale; use English as its formatting approximation.
        return Some("en-US".to_string());
    }
    if base.is_empty() {
        return None;
    }
    Some(base.replace('_', "-"))
}

#[cfg(any(target_os = "linux", test))]
fn time_locale_from_env(mut get: impl FnMut(&str) -> Option<String>) -> Option<String> {
    // LANGUAGE and LC_MESSAGES affect translations, not date/time formatting.
    ["LC_ALL", "LC_TIME", "LANG"]
        .into_iter()
        .find_map(|key| get(key).filter(|value| !value.trim().is_empty()))
        .and_then(|value| normalize_locale_identifier(&value))
}

// library

/// get app config (libraries list and current library)
#[tauri::command]
pub fn get_app_config() -> Result<AppConfig, String> {
    t_config::load_app_config()
}

fn extension_option(ext: &str) -> ExtensionOption {
    ExtensionOption {
        value: ext.to_string(),
        label: format!(
            "{} ({})",
            ext.to_ascii_uppercase(),
            t_common::extension_description(ext)
        ),
    }
}

/// get supported file format extensions for smart album filters
#[tauri::command]
pub fn get_supported_format_extensions() -> SupportedFormatExtensions {
    let image: Vec<String> = t_common::NORMAL_IMGS
        .iter()
        .chain(t_common::FFMPEG_BACKED_IMGS.iter())
        .chain(t_common::AFFINITY_IMGS.iter())
        .map(|ext| ext.to_string())
        .collect();
    let raw: Vec<String> = t_common::RAW_IMGS
        .iter()
        .map(|ext| ext.to_string())
        .collect();
    let video: Vec<String> = t_common::VIDEOS.iter().map(|ext| ext.to_string()).collect();
    let mut options: Vec<ExtensionOption> = image
        .iter()
        .chain(raw.iter())
        .chain(video.iter())
        .map(|ext| extension_option(ext))
        .collect();
    options.sort_by(|a, b| a.value.cmp(&b.value));

    SupportedFormatExtensions {
        image,
        raw,
        video,
        options,
    }
}

/// Return formats whose preview pixels are generated through the bundled
/// FFmpeg sidecar, so the frontend can avoid racing the preview with a
/// thumbnail placeholder.
#[tauri::command]
pub fn get_ffmpeg_backed_image_extensions() -> Vec<String> {
    t_common::FFMPEG_BACKED_IMGS
        .iter()
        .map(|ext| (*ext).to_string())
        .collect()
}

/// Whether the host GStreamer stack can create `autoaudiosink`, which WebKitGTK
/// needs for in-webview video playback (#313). The Linux AppImage ships no
/// GStreamer of its own, so when the host lacks the element WebKitGTK crashes
/// its WebProcess on a NULL element instead of degrading gracefully. Report
/// "unavailable" only when the probe positively confirms the element is
/// missing; if the probe tool itself is absent, keep current behavior.
#[tauri::command]
pub fn check_gstreamer_available() -> bool {
    use std::sync::OnceLock;
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(probe_gstreamer_available)
}

fn probe_gstreamer_available() -> bool {
    if !cfg!(target_os = "linux") {
        return true;
    }
    match Command::new("gst-inspect-1.0")
        .args(["autoaudiosink"])
        .env("LC_ALL", "C")
        .stdout(std::process::Stdio::null())
        .output()
    {
        Ok(output) => !gstreamer_element_missing(output.status.code(), &output.stderr),
        Err(_) => true,
    }
}

fn gstreamer_element_missing(exit_code: Option<i32>, stderr: &[u8]) -> bool {
    exit_code.is_some_and(|code| code != 0)
        && String::from_utf8_lossy(stderr).lines().any(|line|
            line.trim() == "No such element or plugin 'autoaudiosink'")
}

/// set last selected item index
#[tauri::command]
pub fn set_last_selected_item_index(index: i64) -> Result<(), String> {
    t_config::update_app_config(|config| {
        config.last_selected_item_index = index;
        Ok(())
    })
}

#[tauri::command]
pub fn get_thumbnail_cache_location() -> Result<crate::t_cache_storage::CacheLocation, String> {
    crate::t_cache_storage::location()
}

#[tauri::command]
pub async fn get_thumbnail_cache_migration_count() -> Result<u64, crate::t_cache_storage::CacheChangeError> {
    tauri::async_runtime::spawn_blocking(crate::t_cache_storage::migration_file_count)
        .await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn change_thumbnail_cache_location(
    new_dir: Option<String>,
    operation_id: String,
    allow_missing_source: Option<bool>,
    on_progress: tauri::ipc::Channel<crate::t_cache_storage::CacheProgress>,
    status_state: State<'_, t_face::FaceIndexingStatus>,
) -> Result<crate::t_cache_storage::CacheChangeResult, crate::t_cache_storage::CacheChangeError> {
    ensure_db_storage_change_allowed(&status_state)?;
    let operation = crate::t_cache_storage::MigrationOperation::begin(operation_id)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = cache_migration_library_guard(&operation.cancellation)?;
        crate::t_cache_storage::change(new_dir, allow_missing_source.unwrap_or(false), &operation.cancellation, |progress| { let _ = on_progress.send(progress); })
    }).await.map_err(|e| e.to_string())?
}

fn cache_migration_library_guard(
    cancellation: &crate::t_cache_storage::MigrationCancellation,
) -> Result<std::sync::RwLockWriteGuard<'static, ()>, crate::t_cache_storage::CacheChangeError> {
    loop {
        cancellation.check()?;
        match FILE_REFRESH_LIBRARY_LOCK.try_write() {
            Ok(guard) => return Ok(guard),
            Err(std::sync::TryLockError::WouldBlock) => std::thread::sleep(std::time::Duration::from_millis(50)),
            Err(error) => return Err(error.to_string().into()),
        }
    }
}

#[tauri::command]
pub fn cancel_thumbnail_cache_migration(operation_id: String) -> Result<bool, String> {
    crate::t_cache_storage::cancel_migration(&operation_id)
}

#[tauri::command]
pub fn get_db_storage_dir() -> Result<String, String> {
    t_storage::get_db_storage_dir()
}

#[tauri::command]
pub fn is_using_custom_db_storage() -> Result<bool, String> {
    t_storage::is_using_custom_db_storage()
}

fn ensure_db_storage_change_allowed(
    status_state: &State<t_face::FaceIndexingStatus>,
) -> Result<(), String> {
    if t_storage::is_db_migration_in_progress() {
        return Err("Database storage migration is already in progress.".to_string());
    }

    if t_utils::has_active_album_scans() {
        return Err(
            "Cannot change database storage while library indexing is running.".to_string(),
        );
    }

    if *status_state.0.lock().unwrap() {
        return Err("Cannot change database storage while face indexing is running.".to_string());
    }

    if t_sqlite::has_active_thumb_background_tasks() {
        return Err(
            "Cannot change database storage while thumbnails are still being generated."
                .to_string(),
        );
    }

    Ok(())
}

#[tauri::command]
pub async fn change_db_storage_dir(
    new_dir: String,
    status_state: State<'_, t_face::FaceIndexingStatus>,
) -> Result<t_storage::DbStorageChangeResult, String> {
    ensure_db_storage_change_allowed(&status_state)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = FILE_REFRESH_LIBRARY_LOCK.write().map_err(|e| e.to_string())?;
        let result = t_storage::change_db_storage_dir(&new_dir);
        if result.is_ok() {
            revalidate_db_after_path_change();
        }
        result
    }).await.map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn reset_db_storage_dir(
    status_state: State<'_, t_face::FaceIndexingStatus>,
) -> Result<t_storage::DbStorageChangeResult, String> {
    ensure_db_storage_change_allowed(&status_state)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = FILE_REFRESH_LIBRARY_LOCK.write().map_err(|e| e.to_string())?;
        let result = t_storage::reset_db_storage_dir();
        if result.is_ok() {
            revalidate_db_after_path_change();
        }
        result
    }).await.map_err(|e| e.to_string())?
}

/// The db file moved to a new path without going through switch_library, so drop stale pooled
/// connections and re-evaluate the corruption mark for the new current path (create_db clears or
/// re-sets it and re-runs migrations). Errors are logged, not propagated: the move already
/// succeeded and the command's contract returns the new directory.
fn revalidate_db_after_path_change() {
    t_sqlite::clear_conn_pool();
    if let Err(e) = t_sqlite::create_db() {
        eprintln!("db storage dir changed: post-move create_db failed: {}", e);
    }
}

#[tauri::command]
pub fn add_library(name: &str) -> Result<Library, String> {
    t_config::add_library(name)
}

/// hide a library
#[tauri::command]
pub fn hide_library(id: &str, hidden: bool) -> Result<(), String> {
    t_config::hide_library(id, hidden)
}

/// reorder libraries
#[tauri::command]
pub fn reorder_libraries(ids: Vec<String>) -> Result<(), String> {
    t_config::reorder_libraries(ids)
}

/// edit library name
#[tauri::command]
pub fn edit_library(id: &str, name: &str) -> Result<(), String> {
    t_config::edit_library(id, name)
}

/// remove a library (also deletes the database file)
#[tauri::command]
pub async fn remove_library(app_handle: tauri::AppHandle, id: String) -> Result<(), String> {
    let config = t_config::load_app_config()?;
    if config.libraries.len() <= 1 || !config.libraries.iter().any(|library| library.id == id) {
        return Err("Library is unavailable or is the last remaining library".into());
    }
    let expected_current = config.current_library_id;
    let _admission = if expected_current == id {
        Some(drain_library_tasks(&app_handle).await?)
    } else {
        None
    };
    let worker_app = app_handle.clone();
    let changed = tauri::async_runtime::spawn_blocking(move || {
        let _guard = library_change_writer()?;
        let config = t_config::load_app_config()?;
        if config.current_library_id != expected_current {
            return Err("Current library changed while removal was pending; retry".into());
        }
        if expected_current == id { ensure_foreground_tasks_idle(&worker_app)?; }
        if config.libraries.len() <= 1 || !config.libraries.iter().any(|library| library.id == id) {
            return Err("Library is unavailable or is the last remaining library".to_string());
        }
        let path=crate::t_storage::get_library_db_path(&id)?;
        if Path::new(&path).exists(){let conn=rusqlite::Connection::open_with_flags(&path,rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|e|e.to_string())?;
            let exists:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='media_trash_groups')",[],|r|r.get(0)).map_err(|e|e.to_string())?;
            if exists && conn.query_row("SELECT COUNT(*) FROM media_trash_groups",[],|r|r.get::<_,i64>(0)).map_err(|e|e.to_string())?>0 {return Err("Restore or clear Recently Deleted before removing this library".into());}}
        let replacement = (config.current_library_id == id).then(|| {
            config.libraries.iter().find(|library| library.id != id).map(|library| library.id.clone())
        }).flatten();
        if let Some(replacement) = &replacement {
            // Prepare the successor while all old-library work is drained and identity is unchanged.
            t_sqlite::prepare_library_database(replacement)
                .map_err(|error| format!("Cannot prepare the replacement library; original library was retained: {error}"))?;
        }
        // Also drain ordinary readers before unlinking SQLite files on Windows.
        let _connections = t_storage::DbMigrationGuard::acquire()?;
        t_config::remove_library(&id, replacement.as_deref())?;
        if replacement.is_some() {
            t_utils::clear_album_accessibility();
        }
        Ok(replacement.is_some())
    }).await.map_err(|e| e.to_string())??;
    if changed {
        if let Err(error) = refresh_library_runtime(app_handle).await {
            eprintln!(
                "Library removal committed; runtime refresh will retry on the next load: {error}"
            );
        }
    }
    Ok(())
}

fn cancel_library_recognition() -> Result<(), String> {
    let library = t_config::current_library_id()?;
    crate::ai::ocr::cancel_all(&library);
    crate::ai::objects_jobs::cancel_all(&library);
    t_face::cancel_all(&library);
    Ok(())
}

fn foreground_task_admission(
    library_id: Option<&str>,
) -> Result<std::sync::RwLockReadGuard<'static, ()>, String> {
    crate::ai::vision_jobs::ensure_admission()?;
    let guard = FILE_REFRESH_LIBRARY_LOCK
        .try_read()
        .map_err(|_| "Library is changing; retry after it finishes")?;
    crate::ai::vision_jobs::ensure_admission()?;
    if let Some(library) = library_id {
        if t_config::current_library_id()? != library {
            return Err("Library changed; reopen the task in the current library".into());
        }
    }
    Ok(guard)
}

fn ensure_foreground_tasks_idle(app_handle: &tauri::AppHandle) -> Result<(), String> {
    use tauri::Manager;
    if app_handle
        .state::<ImportCancellation>()
        .0
        .lock()
        .map_err(|_| "Import state is unavailable")?
        .running
        || app_handle
            .state::<crate::t_dedup::DedupState>()
            .is_scanning
            .load(std::sync::atomic::Ordering::SeqCst)
        || app_handle
            .state::<t_similar::SimilarState>()
            .is_scanning
            .load(std::sync::atomic::Ordering::SeqCst)
    {
        return Err("Finish or stop import, duplicate or similarity tasks before changing the current library".into());
    }
    Ok(())
}

async fn drain_library_scans(
    cancellation: std::sync::Arc<std::sync::Mutex<HashMap<i64, bool>>>,
) -> Result<t_utils::ScanAdmissionBlock, String> {
    let admission = t_utils::block_album_scans();
    {
        let mut flags = cancellation.lock().map_err(|error| error.to_string())?;
        for flag in flags.values_mut() {
            *flag = true;
        }
    }
    for album_id in &admission.album_ids {
        if let Some(session) = crate::t_scan::active_session(*album_id) {
            session.pause_requested();
        }
        t_utils::wait_for_album_scan_end(*album_id).await?;
    }
    Ok(admission)
}

async fn drain_library_tasks(
    app_handle: &tauri::AppHandle,
) -> Result<
    (
        crate::ai::vision_jobs::AdmissionPause,
        t_utils::ScanAdmissionBlock,
    ),
    String,
> {
    use tauri::Manager;
    let recognition = crate::ai::vision_jobs::pause_admission();
    ensure_foreground_tasks_idle(app_handle)?;
    cancel_library_recognition()?;
    let scans = drain_library_scans(app_handle.state::<IndexCancellation>().0.clone()).await?;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        cancel_library_recognition()?;
        if !crate::ai::ocr::is_running()
            && !crate::ai::objects_jobs::is_running()
            && !t_face::indexing_snapshot()?.0
            && !crate::ai::vision_jobs::running(crate::ai::types::Task::Semantic)
        {
            return Ok((recognition, scans));
        }
        if tokio::time::Instant::now() >= deadline {
            return Err("Timed out waiting for recognition to stop; library was retained".into());
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
}

fn library_change_writer() -> Result<std::sync::RwLockWriteGuard<'static, ()>, String> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        match FILE_REFRESH_LIBRARY_LOCK.try_write() {
            Ok(guard) => return Ok(guard),
            Err(std::sync::TryLockError::WouldBlock) if std::time::Instant::now() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(error) => {
                return Err(format!(
                    "Library is busy; retry after current operations finish: {error}"
                ));
            }
        }
    }
}

/// Startup integrity check result for the selected library.
#[tauri::command]
pub fn is_database_corrupted() -> bool {
    t_sqlite::is_database_corrupted()
}

/// switch to a different library
#[tauri::command]
pub async fn switch_library(app_handle: tauri::AppHandle, id: String) -> Result<(), String> {
    let (_recognition_admission, _scan_admission) = drain_library_tasks(&app_handle).await?;
    // The blocking task reports whether the target library turned out to be corrupt, deciding from
    // create_db's returned error itself rather than re-reading the process-global flag afterwards
    // (which a concurrent switch could resolve against a different library).
    let worker_app = app_handle.clone();
    let corrupted = tauri::async_runtime::spawn_blocking(move || -> Result<bool, String> {
        let _guard = library_change_writer()?;
        ensure_foreground_tasks_idle(&worker_app)?;
        if !t_config::load_app_config()?
            .libraries
            .iter()
            .any(|library| library.id == id)
        {
            return Err("Library not found".into());
        }
        let corrupted = match t_sqlite::prepare_library_database(&id) {
            Ok(()) => false,
            Err(error) if error == t_sqlite::DB_CORRUPTED_MSG => true,
            Err(error) => {
                return Err(format!(
                    "Cannot prepare the target library; current library was retained: {error}"
                ));
            }
        };
        t_config::switch_library(&id)?;
        t_utils::clear_album_accessibility();
        t_sqlite::clear_conn_pool();
        Ok(corrupted)
    })
    .await
    .map_err(|e| format!("Failed to join switch library task: {}", e))??;

    if corrupted {
        return Ok(());
    }
    if let Err(error) = refresh_library_runtime(app_handle).await {
        eprintln!("Library switch committed; runtime refresh will retry on the next load: {error}");
    }
    Ok(())
}

#[tauri::command]
pub async fn get_thumbnail_cache_size() -> Result<u64, String> {
    tauri::async_runtime::spawn_blocking(t_config::get_thumbnail_cache_size)
        .await
        .map_err(|error| format!("Failed to join thumbnail cache size task: {error}"))?
}

async fn refresh_library_runtime(app_handle: tauri::AppHandle) -> Result<(), String> {
    t_utils::restore_album_scopes(&app_handle)?;
    tauri::async_runtime::spawn_blocking(|| -> Result<(), String> {
        let mut albums = Album::get_all_albums()
            .map_err(|e| format!("Error while checking albums after switching library: {}", e))?;
        t_utils::refresh_all_album_accessibility(&mut albums);
        Ok(())
    })
    .await
    .map_err(|e| format!("Failed to join album accessibility check: {}", e))??;
    t_utils::start_folder_mtime_sync(app_handle);
    Ok(())
}

/// get library statistics
#[tauri::command]
pub async fn get_library_info(id: String) -> Result<LibraryInfo, String> {
    tauri::async_runtime::spawn_blocking(move || t_config::get_library_info(&id))
        .await
        .map_err(|e| format!("Failed to join library info task: {}", e))?
}

/// save library state
#[tauri::command]
pub fn save_library_state(id: &str, state: LibraryState) -> Result<(), String> {
    t_config::save_library_state(id, state)
}

/// get library state
#[tauri::command]
pub fn get_library_state(id: &str) -> Result<LibraryState, String> {
    t_config::get_library_state(id)
}

/// get current library state
#[tauri::command]
pub fn get_current_library_state() -> Result<LibraryState, String> {
    t_config::get_current_library_state()
}

// album

/// get all albums
#[tauri::command]
pub fn get_all_albums(refresh_accessibility: bool) -> Result<Vec<Album>, String> {
    // Best-effort: repair stale covers so the album list never renders a
    // broken thumbnail.
    let albums = Album::get_all_albums()
        .map_err(|e| format!("Error while getting all albums: {}", e))?;
    for album in &albums {
        if let Some(album_id) = album.id {
            let _ = Album::auto_set_cover(album_id);
        }
    }

    // Reload to reflect any repaired covers.
    let mut albums = Album::get_all_albums()
        .map_err(|e| format!("Error while getting all albums: {}", e))?;
    if refresh_accessibility {
        t_utils::refresh_all_album_accessibility(&mut albums);
    } else {
        for album in &mut albums {
            t_utils::apply_album_accessibility(album);
        }
    }
    Ok(albums)
}

/// Get the indexed folder records used by the album sidebar search.
#[tauri::command]
pub fn get_all_album_folders(include_excluded: Option<bool>) -> Result<Vec<AFolder>, String> {
    if include_excluded == Some(true) {
        return AFolder::get_all();
    }
    let albums = Album::get_all_albums()?;
    Ok(AFolder::get_all()?.into_iter().filter(|folder| albums.iter()
        .find(|album| album.id == Some(folder.album_id))
        .is_some_and(|album| !album.excludes_path(std::path::Path::new(&folder.path)))).collect())
}

/// batch-generate thumbnails for a directory into an output folder
#[tauri::command]
pub fn generate_directory_thumbnails(
    dir_path: &str,
    output_dir: &str,
    thumbnail_size: u32,
) -> Result<t_image::BatchThumbnailStats, String> {
    t_image::generate_directory_thumbnails(dir_path, output_dir, thumbnail_size)
}

/// get one album
#[tauri::command]
pub fn get_album(album_id: i64) -> Result<Album, String> {
    let mut album = Album::get_album_by_id(album_id)
        .map_err(|e| format!("Error while getting one album: {}", e))?;
    t_utils::apply_album_accessibility(&mut album);
    Ok(album)
}

/// Recheck one album root when the user selects that album or one of its folders.
#[tauri::command]
pub async fn check_album_accessibility(album_id: i64) -> Result<bool, String> {
    let library_id = t_config::current_library_id()?;
    tauri::async_runtime::spawn_blocking(move || {
        let (mut album, generation) = with_current_library(&library_id, || {
            let album = Album::get_album_by_id(album_id)
                .map_err(|e| format!("Error while checking album accessibility: {}", e))?;
            Ok((album, t_utils::album_accessibility_generation()))
        })?;
        // Network I/O must not hold the library-switch lock. Ignore stale probes.
        t_utils::refresh_album_accessibility_if_current(&mut album, generation);
        if generation != t_utils::album_accessibility_generation() {
            return Err("Library changed".to_string());
        }
        Ok(album.is_accessible)
    }).await.map_err(|e| format!("Album accessibility check failed: {e}"))?
}

/// recount files for an album and return updated album
#[tauri::command]
pub fn recount_album(album_id: i64) -> Result<Album, String> {
    Album::recount_album(album_id).map_err(|e| format!("Error while recounting album: {}", e))
}

#[tauri::command]
pub fn get_album_visible_counts() -> Result<HashMap<i64, i64>, String> {
    Album::get_visible_counts()
        .map_err(|e| format!("Error while getting album visible counts: {}", e))
}

/// add an album
#[tauri::command]
pub fn add_album(app_handle: tauri::AppHandle, folder_path: &str, name: String, description: String,
    file_types: i64, small_image_filter: i64, excluded_folders: Vec<String>) -> Result<Album, String> {
    t_utils::authorize_directory_scope(&app_handle, folder_path).map_err(|e| {
        format!(
            "Error while authorizing album folder '{}': {}",
            folder_path, e
        )
    })?;

    let album = Album::add_album_to_db(folder_path)?;
    let id = album.id.ok_or("New album has no id")?;
    if let Err(error) = Album::edit(id, &name, &description, file_types, small_image_filter, &excluded_folders) {
        let _ = Album::delete_from_db(id);
        return Err(error);
    }
    Album::get_album_by_id(id)
}

/// edit an album
#[tauri::command]
pub async fn edit_album(state: State<'_, IndexCancellation>, id: i64, name: String, description: String,
    file_types: i64, small_image_filter: i64, excluded_folders: Vec<String>) -> Result<usize, String> {
    // Block new scans/syncs, then finish cancellation before changing the scope
    // used by the running scan's sweep.
    let old = Album::get_album_by_id(id)?;
    let scope_changed = old.file_types != file_types || old.excluded_folders != excluded_folders
        || old.small_image_filter != small_image_filter;
    let _scope_guard = scope_changed.then(|| t_utils::AlbumRemovalGuard::acquire(id));
    if scope_changed {
        if let Some(flag)=state.0.lock().unwrap().get_mut(&id){*flag=true;}
        t_utils::wait_for_album_scan_end(id).await?;
    }
    let lock = t_utils::album_sync_lock(id);
    let _guard = lock.lock().map_err(|_| "Album sync lock poisoned".to_string())?;
    Album::edit(id, &name, &description, file_types, small_image_filter, &excluded_folders)
}

#[tauri::command]
pub async fn list_album_subfolders(path: String) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut names = Vec::new();
        for entry in std::fs::read_dir(path).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if entry.file_type().map_err(|e| e.to_string())?.is_dir() {
                names.push(entry.file_name().to_string_lossy().to_string());
            }
        }
        names.sort_by_key(|name| name.to_lowercase());
        Ok(names)
    }).await.map_err(|e| e.to_string())?
}

/// remove an album
#[tauri::command]
pub async fn remove_album(state: State<'_, IndexCancellation>, id: i64) -> Result<usize, String> {
    if crate::t_media_lifecycle::has_deleted_in_album(&*crate::t_sqlite::open_conn()?,id)? {return Err("Restore or clear Recently Deleted before removing this album".into());}
    let _removal_guard = t_utils::AlbumRemovalGuard::acquire(id);
    if let Some(flag)=state.0.lock().unwrap().get_mut(&id){*flag=true;}
    t_utils::wait_for_album_scan_end(id).await?;

    let result = {
        let album_sync_lock = t_utils::album_sync_lock(id);
        let _album_sync_guard = album_sync_lock
            .lock()
            .map_err(|_| format!("Album sync lock poisoned: {}", id))?;
        Album::delete_from_db(id)
            .map_err(|e| format!("Error while removing album with id {}: {}", id, e))?
    };
    t_utils::release_album_sync_lock(id);

    let library_id = crate::t_config::load_app_config()
        .map(|c| c.current_library_id)
        .unwrap_or_else(|_| "default".to_string());
    if let Err(error) = crate::t_cache_storage::remove_album_cache(&library_id, id) {
        eprintln!("Album {id} was removed, but its thumbnail cache could not be cleaned: {error}");
    }

    Ok(result)
}

#[tauri::command]
pub fn reorder_albums(items: Vec<AlbumDisplayOrder>) -> Result<usize, String> {
    Album::reorder_display_order(items).map_err(|e| format!("Error while reordering albums: {}", e))
}

/// set album cover
#[tauri::command]
pub fn set_album_cover(id: i64, file_id: i64) -> Result<usize, String> {
    Album::update_column(id, "cover_file_id", &file_id)
        .map_err(|e| format!("Error while setting album cover: {}", e))
}

/// Start a full album scan with a stable identity before any filesystem work begins.
#[tauri::command]
pub fn index_album(app_handle:tauri::AppHandle,state:State<IndexCancellation>,album_id:i64,thumbnail_size:u32,raw_display_options:RawDisplayOptions,skip_file_path:Option<String>,group_raw_jpeg_pairs:bool,library_id:Option<String>,run_id:Option<String>)->Result<crate::t_scan::Run,String>{
    let library=library_id.unwrap_or(t_config::current_library_id()?);let token=state.0.clone();
    let session=with_current_library(&library,||{
        let lease=std::sync::Arc::new(t_utils::AlbumScanGuard::acquire(album_id,token.clone())?);
        let album=Album::get_album_by_id(album_id)?;
        crate::t_scan::Session::begin(&app_handle,&library,&album,run_id.unwrap_or_else(||uuid::Uuid::new_v4().to_string()),lease)
    })?;
    let initial=session.snapshot();let worker_session=session.clone();let worker_app=app_handle.clone();let worker_library=library.clone();
    let worker=tauri::async_runtime::spawn(async move{t_utils::index_album_worker(&worker_app,token,worker_library,album_id,thumbnail_size,raw_display_options,skip_file_path,group_raw_jpeg_pairs,worker_session).await});
    tauri::async_runtime::spawn(async move{
        let result=worker.await.map_err(|e|format!("Scan worker failed: {e}")).and_then(|v|v);
        let status=match &result {Ok(finished)=>finished.status.as_str(),Err(_)=>"failed"};
        if let Err(error)=&result{session.error(&session.snapshot().root_path,"directory",error);}
        if std::sync::Arc::strong_count(&session)>1 {
            session.phase("draining");
            while std::sync::Arc::strong_count(&session)>1 {tokio::time::sleep(std::time::Duration::from_millis(10)).await;}
        }
        let report=session.finish(status).unwrap_or_else(|error|{eprintln!("Cannot save scan report: {error}");let mut run=session.snapshot();run.status="failed".into();run.error_count+=1;run.last_error=Some(error);let _=app_handle.emit("scan-status-changed",crate::t_scan::Event{run:run.clone(),folders:vec![]});run});
        let mut finished=result.unwrap_or_else(|_|t_utils::FinishedPayload::from_report(&report,"failed"));
        finished.status=report.status;finished.library_id=report.library_id;finished.run_id=report.id;
        drop(session); // Safe to advance the queue only after all blocking work releases the scan lease.
        let _=app_handle.emit("index_finished",finished);
    });
    Ok(initial)
}

#[tauri::command]
pub async fn cancel_indexing(state:State<'_,IndexCancellation>,album_id:i64,library_id:Option<String>)->Result<Option<crate::t_scan::Run>,String>{
    let library=library_id.unwrap_or(t_config::current_library_id()?);
    let run_id=with_current_library(&library,||{
        if let Some(flag)=state.0.lock().map_err(|e|e.to_string())?.get_mut(&album_id){*flag=true;}
        Ok(crate::t_scan::active_session(album_id).map(|session|{session.pause_requested();session.snapshot().id}))
    })?;
    match std::fs::remove_file(t_utils::index_marker_path(&library, album_id)?) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.to_string()),
    }
    t_utils::wait_for_album_scan_end(album_id).await?;
    with_current_library(&library,||Ok(crate::t_scan::history_on(&*t_sqlite::open_conn()?,&library,album_id,None)?.into_iter().find(|r|Some(&r.id)==run_id.as_ref())))
}

#[tauri::command]
pub fn get_index_recovery_info(album_id: i64, library_id: Option<String>) -> Result<Option<String>, String> {
    let library = library_id.unwrap_or(t_config::current_library_id()?);
    match std::fs::read_to_string(t_utils::index_marker_path(&library, album_id)?) {
        Ok(path) => Ok(Some(path)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

// folder

fn find_renamed_sibling_folder(
    album_id: i64,
    folder_path: &str,
) -> Result<Option<String>, String> {
    let Some(inode) = AFolder::get_inode(album_id, folder_path)? else {
        return Ok(None);
    };
    if inode == 0 {
        return Ok(None);
    }
    let Some(parent) = Path::new(folder_path).parent() else {
        return Ok(None);
    };
    let entries = match fs::read_dir(parent) {
        Ok(entries) => entries,
        Err(_) => return Ok(None),
    };

    for entry in entries.flatten() {
        if t_utils::is_fs_entry_hidden(&entry) || !entry.file_type().is_ok_and(|file_type| file_type.is_dir()) {
            continue;
        }
        let path = entry.path().to_string_lossy().to_string();
        if t_utils::FileInfo::new(&path)
            .ok()
            .is_some_and(|info| info.inode as i64 == inode)
        {
            return Ok(Some(path));
        }
    }

    Ok(None)
}

// click to select a sub-folder under an album
#[tauri::command]
pub fn select_folder(
    app_handle: tauri::AppHandle,
    album_id: i64,
    folder_path: &str,
) -> Result<AFolder, String> {
    if !t_utils::directory_accessible(folder_path) {
        if let Some(renamed_path) = find_renamed_sibling_folder(album_id, folder_path)? {
            t_utils::authorize_directory_scope(&app_handle, &renamed_path).map_err(|e| {
                format!("Error while authorizing folder '{}': {}", renamed_path, e)
            })?;
            let inode = t_utils::FileInfo::new(&renamed_path)
                .ok()
                .map(|info| info.inode as i64)
                .filter(|inode| *inode != 0);
            AFolder::migrate_path_by_inode(album_id, &renamed_path, inode)?;
            return AFolder::fetch(&renamed_path)?.ok_or_else(|| {
                format!("Renamed folder missing from DB: {}", renamed_path)
            });
        }

        if let Some(folder) = AFolder::fetch(folder_path)? {
            if folder.album_id == album_id {
                return Ok(folder);
            }
        }
    }

    t_utils::authorize_directory_scope(&app_handle, folder_path)
        .map_err(|e| format!("Error while authorizing folder '{}': {}", folder_path, e))?;

    AFolder::add_to_db(album_id, folder_path)
        .map_err(|e| format!("Error while adding folder to DB: {}", e))
}

/// fetch folder and build a FileNode
#[tauri::command]
pub async fn fetch_folder(
    path: String,
    is_recursive: bool,
    sort: i64,
) -> Result<t_utils::FileNode, String> {
    tauri::async_runtime::spawn_blocking(move || {
        t_utils::FileNode::build_nodes(&path, is_recursive, sort)
    })
    .await
    .map_err(|e| format!("Failed to fetch folder: {}", e))?
}

/// count all files in a folder (include all sub-folders)
#[tauri::command]
pub async fn count_folder(path: String, file_types: Option<i64>, excluded_folders: Option<Vec<String>>, small_image_filter: Option<i64>) -> Result<(u64, u64, u64, u64, u64, u64, u64), String> {
    tauri::async_runtime::spawn_blocking(move || {
        if !t_utils::directory_accessible(&path) {
            return Err("Folder is unavailable".to_string());
        }
        Ok(if file_types.is_none() && excluded_folders.is_none() && small_image_filter.is_none() {
            t_utils::count_folder_files(&path)
        } else {
            t_utils::count_folder_files_filtered(&path, file_types.unwrap_or(7), &excluded_folders.unwrap_or_default(), small_image_filter.unwrap_or(0))
        })
    })
        .await
        .map_err(|e| format!("Failed to count folder: {}", e))?
}

/// create a new folder
#[tauri::command]
pub fn create_folder(path: &str, folder_name: &str) -> Option<String> {
    let folder_path = t_utils::get_file_path(path, folder_name);
    t_utils::create_new_folder(&folder_path)
}

/// rename a folder
#[tauri::command]
pub fn rename_folder(folder_path: &str, new_folder_name: &str) -> Result<String, String> {
    let _library_scope = FILE_REFRESH_LIBRARY_LOCK
        .try_read()
        .map_err(|_| "Library is changing; retry this folder operation")?;
    let _media_mutation = crate::t_media_lifecycle::try_mutation_guard()?;
    crate::t_media_lifecycle::validate_folder_operation(
        &*crate::t_sqlite::open_conn()?,
        folder_path,
    )?;
    let new_folder_path = t_utils::rename_folder(folder_path, new_folder_name);

    match new_folder_path {
        Some(new_path) => {
            if let Err(e) = Album::rename_root_folder(folder_path, &new_path) {
                eprintln!("Error while renaming root folder in DB: {}", e);
                return Err(format!("Error while renaming root folder in DB: {e}"));
            }
            Ok(new_path)
        }
        None => Err("Could not rename this folder".into()),
    }
}

/// move a folder
#[tauri::command]
pub fn move_folder(
    folder_path: &str,
    new_album_id: i64,
    new_folder_path: &str,
    conflict_policy: &str,
) -> Result<String, String> {
    let _library_scope = FILE_REFRESH_LIBRARY_LOCK
        .try_read()
        .map_err(|_| "Library is changing; retry this folder operation")?;
    let _media_mutation = crate::t_media_lifecycle::try_mutation_guard()?;
    crate::t_media_lifecycle::validate_folder_transfer(
        &*crate::t_sqlite::open_conn()?,
        folder_path,
        new_folder_path,
        conflict_policy == "replace",
    )?;

    let old_album_id = AFolder::fetch(folder_path)?.map(|folder| folder.album_id);
    let moved_thumb_keys = if old_album_id.is_some_and(|album_id| album_id != new_album_id) {
        AThumb::get_thumb_keys_in_subtree(folder_path)?
    } else {
        Vec::new()
    };
    let transfer = t_utils::move_folder_with_policy(
        folder_path,
        new_folder_path,
        t_utils::FileConflictPolicy::from_str(conflict_policy),
    )?;
    let new_path = transfer.path.clone();
    let db_result = if conflict_policy == "replace" {
        AFolder::replace_moved_folder(folder_path, new_album_id, &new_path)
    } else {
        AFolder::move_folder(folder_path, new_album_id, &new_path)
    };
    if let Err(error) = db_result {
        let rollback_error = transfer.rollback_move(Path::new(folder_path)).err();
        return Err(match rollback_error {
            Some(rollback_error) => format!(
                "Error while moving folder in DB: {}; rollback also failed: {}",
                error, rollback_error
            ),
            None => format!("Error while moving folder in DB: {}", error),
        });
    }
    if let Some(old_album_id) = old_album_id {
        AThumb::relocate_for_thumb_keys(&moved_thumb_keys, old_album_id, new_album_id);
    }
    transfer.finalize()
}

/// move a folder outside the library and remove its database records
#[tauri::command]
pub fn move_folder_outside_library(
    folder_path: &str,
    new_folder_path: &str,
    conflict_policy: &str,
) -> Result<String, String> {
    let _library_scope = FILE_REFRESH_LIBRARY_LOCK
        .try_read()
        .map_err(|_| "Library is changing; retry this folder operation")?;
    let _media_mutation = crate::t_media_lifecycle::try_mutation_guard()?;
    crate::t_media_lifecycle::validate_folder_transfer(
        &*crate::t_sqlite::open_conn()?,
        folder_path,
        new_folder_path,
        conflict_policy == "replace",
    )?;

    let transfer = t_utils::move_folder_with_policy(
        folder_path,
        new_folder_path,
        t_utils::FileConflictPolicy::from_str(conflict_policy),
    )?;

    if let Err(error) = AFolder::delete_folder(folder_path) {
        let rollback_error = transfer.rollback_move(Path::new(folder_path)).err();
        return Err(match rollback_error {
            Some(rollback_error) => format!(
                "Error while removing folder from DB: {}; rollback also failed: {}",
                error, rollback_error
            ),
            None => format!("Error while removing folder from DB: {}", error),
        });
    }

    transfer.finalize()
}

/// copy a folder
#[tauri::command]
pub fn copy_folder(
    folder_path: &str,
    new_folder_path: &str,
    new_album_id: i64,
    conflict_policy: &str,
) -> Result<String, String> {
    let _library_scope = FILE_REFRESH_LIBRARY_LOCK
        .try_read()
        .map_err(|_| "Library is changing; retry this folder operation")?;
    let _media_mutation = crate::t_media_lifecycle::try_mutation_guard()?;
    crate::t_media_lifecycle::validate_folder_transfer(
        &*crate::t_sqlite::open_conn()?,
        folder_path,
        new_folder_path,
        conflict_policy == "replace",
    )?;

    let transfer = t_utils::copy_folder_with_policy(
        folder_path,
        new_folder_path,
        t_utils::FileConflictPolicy::from_str(conflict_policy),
    )?;
    let new_path = transfer.path.clone();
    if new_album_id > 0 {
        let db_result = if conflict_policy == "replace" {
            AFolder::replace_copied_folder(new_album_id, &new_path)
        } else {
            AFolder::add_to_db(new_album_id, &new_path)
        };
        if let Err(error) = db_result {
            let rollback_error = transfer.rollback_copy().err();
            return Err(match rollback_error {
                Some(rollback_error) => format!(
                    "Error while adding copied folder to DB: {}; rollback also failed: {}",
                    error, rollback_error
                ),
                None => format!("Error while adding copied folder to DB: {}", error),
            });
        }
    }
    transfer.finalize()
}

// Resolve the recorded folder's owning album before any filesystem mutation.
// Never allow deleting an album root (or a directory containing another root).
fn validate_folder_delete(folder_path: &str, library_id: &str) -> Result<(), String> {
    let path = Path::new(folder_path);
    if !path.is_absolute() || path.components().any(|part| matches!(part, std::path::Component::ParentDir)) {
        return Err("Invalid folder deletion path".into());
    }
    let metadata = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err("Folder deletion requires a regular directory".into());
    }
    let target = fs::canonicalize(path).map_err(|e| e.to_string())?;
    let folder = AFolder::fetch(folder_path)?.ok_or("Folder is not in the current library")?;
    let albums = Album::get_all_albums()?;
    let album = albums.iter().find(|album| album.id == Some(folder.album_id))
        .ok_or("Folder has no owning album")?;
    let root = fs::canonicalize(&album.path).map_err(|e| e.to_string())?;
    if target == root || !target.starts_with(&root) {
        return Err("Cannot delete an album root or a folder outside its album".into());
    }
    // Check recorded roots without probing unrelated disks or offline NAS mounts.
    for album in &albums {
        if folder_delete_contains(path, Path::new(&album.path))
            || folder_delete_contains(&target, Path::new(&album.path)) {
            return Err("Cannot delete a directory containing an album root".into());
        }
    }
    let db_path = t_storage::get_library_db_path(library_id)?;
    let db_path = fs::canonicalize(db_path).map_err(|e| e.to_string())?;
    if db_path.starts_with(&target) {
        return Err("Cannot delete a directory containing the library database".into());
    }
    Ok(())
}

fn folder_delete_contains(parent: &Path, child: &Path) -> bool {
    #[cfg(windows)]
    {
        let normalize = |path: &Path| {
            let path = path.to_string_lossy().replace('/', "\\").to_lowercase();
            PathBuf::from(path.strip_prefix("\\\\?\\unc\\").map(|rest| format!("\\\\{rest}"))
                .unwrap_or_else(|| path.strip_prefix("\\\\?\\").unwrap_or(&path).to_string()))
        };
        normalize(child).starts_with(normalize(parent))
    }
    #[cfg(not(windows))]
    child.starts_with(parent)
}

#[cfg(test)]
mod folder_delete_path_tests {
    use super::folder_delete_contains;
    use std::path::Path;

    #[test]
    fn protects_roots_and_nested_roots_without_matching_sibling_prefixes() {
        assert!(folder_delete_contains(Path::new("/album/folder"), Path::new("/album/folder")));
        assert!(folder_delete_contains(Path::new("/album/folder"), Path::new("/album/folder/nested")));
        assert!(!folder_delete_contains(Path::new("/album/folder"), Path::new("/album/folder-other")));
        assert!(!folder_delete_contains(Path::new("/album/folder"), Path::new("/offline-nas/album")));
    }

    #[cfg(windows)]
    #[test]
    fn matches_windows_case_separators_and_extended_paths() {
        assert!(folder_delete_contains(Path::new(r"C:\Photos\Child"), Path::new("c:/photos/child/Album")));
        assert!(folder_delete_contains(Path::new(r"\\?\C:\Photos\Child"), Path::new(r"C:\Photos\Child\Album")));
        assert!(folder_delete_contains(Path::new(r"\\?\UNC\NAS\Photos"), Path::new(r"\\nas\photos\Album")));
    }
}

/// delete a folder (move to trash)
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderTrashResult {
    deleted_count: usize,
    can_delete_permanently: bool,
    may_have_partially_completed: bool,
    error: Option<String>,
}

#[cfg(windows)]
fn folder_is_on_network_drive(path: &str) -> Result<bool, String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::{core::PCWSTR, Win32::Storage::FileSystem::{GetDriveTypeW, GetVolumePathNameW}};
    let path: Vec<u16> = std::ffi::OsStr::new(path).encode_wide().chain(Some(0)).collect();
    let mut root = vec![0u16; 32768];
    unsafe {
        GetVolumePathNameW(PCWSTR(path.as_ptr()), &mut root).map_err(|e| e.to_string())?;
        // DRIVE_REMOTE (4): a network volume, including mapped drive letters.
        Ok(GetDriveTypeW(PCWSTR(root.as_ptr())) == 4)
    }
}

fn folder_trash_allows_permanent_delete(error: &trash::Error) -> bool {
    // Unknown errors may offer a separate, explicit confirmation, provided
    // the caller can revalidate the unchanged, accessible original target.
    if matches!(error, trash::Error::Unknown { .. }) {
        return true;
    }
    #[cfg(windows)]
    if let trash::Error::Os { code, .. } = error {
        use windows::Win32::UI::Shell::{COPYENGINE_E_RECYCLE_BIN_NOT_FOUND,
            COPYENGINE_E_RECYCLE_FORCE_NUKE, COPYENGINE_E_RECYCLE_PATH_TOO_LONG,
            COPYENGINE_E_RECYCLE_SIZE_TOO_BIG};
        return [COPYENGINE_E_RECYCLE_BIN_NOT_FOUND.0, COPYENGINE_E_RECYCLE_FORCE_NUKE.0,
            COPYENGINE_E_RECYCLE_PATH_TOO_LONG.0, COPYENGINE_E_RECYCLE_SIZE_TOO_BIG.0].contains(code);
    }
    let _ = error;
    false
}

fn folder_delete_identity(path: &str) -> Result<String, String> {
    let path = Path::new(path);
    let canonical = fs::canonicalize(path).map_err(|e| e.to_string())?;
    let metadata = fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err("Folder deletion requires a regular directory".into());
    }
    let (volume, id) = t_utils::file_identity(path).ok_or("Cannot identify deletion target")?;
    Ok(format!("{canonical:?}:{volume}:{id}:{:?}", metadata.created().ok()))
}

fn verify_folder_delete_identity(path: &str, expected_identity: &str) -> Result<(), String> {
    if folder_delete_identity(path)? != expected_identity {
        return Err("Deletion target changed; cancel and select the folder again".into());
    }
    Ok(())
}

#[tauri::command]
pub fn prepare_folder_delete(folder_path: &str, library_id: &str) -> Result<String, String> {
    with_current_library(library_id, || {
        validate_folder_delete(folder_path, library_id)?;
        folder_delete_identity(folder_path)
    })
}

#[cfg(test)]
mod folder_trash_failure_tests {
    use super::{folder_trash_allows_permanent_delete, folder_delete_identity, verify_folder_delete_identity};

    #[test]
    fn access_connection_and_uncertain_os_errors_never_offer_permanent_deletion() {
        for error in [
            trash::Error::CouldNotAccess { target: "unavailable".into() },
            trash::Error::Os { code: 5, description: "Access denied".into() },
            trash::Error::Os { code: 32, description: "Sharing violation".into() },
            trash::Error::Os { code: 53, description: "Network path not found".into() },
            trash::Error::Os { code: 0x80270035u32 as i32, description: "Recycle unknown error".into() },
        ] {
            assert!(!folder_trash_allows_permanent_delete(&error));
        }
    }

    #[test]
    fn unknown_error_can_offer_confirmation_after_target_revalidation() {
        assert!(folder_trash_allows_permanent_delete(&trash::Error::Unknown {
            description: "Unspecified failure".into(),
        }));
    }

    #[test]
    fn contents_may_change_but_replaced_target_cannot_be_confirmed() {
        let root = std::env::temp_dir().join(format!("lap-trash-retry-{}-{}",
            std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&root).unwrap();
        let path = root.to_str().unwrap();
        let expected = folder_delete_identity(path).unwrap();
        std::fs::write(root.join("child"), "content").unwrap();
        assert_eq!(folder_delete_identity(path).unwrap(), expected);
        assert!(verify_folder_delete_identity(path, &expected).is_ok());
        let moved = root.with_extension("moved");
        std::fs::rename(&root, &moved).unwrap();
        std::fs::create_dir(&root).unwrap();
        assert!(verify_folder_delete_identity(path, &expected).is_err());
        std::fs::remove_file(moved.join("child")).unwrap();
        std::fs::remove_dir(&root).unwrap();
        std::fs::remove_dir(&moved).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn only_explicit_recycle_limits_enable_confirmation() {
        for code in [0x8027003Au32, 0x80270036, 0x80270038, 0x80270037] {
            assert!(folder_trash_allows_permanent_delete(&trash::Error::Os {
                code: code as i32, description: "Recycle restriction".into(),
            }));
        }
    }
}

#[tauri::command]
pub fn delete_folder(folder_path: &str, library_id: &str, expected_identity: &str) -> Result<FolderTrashResult, String> {
    let _library_scope = FILE_REFRESH_LIBRARY_LOCK
        .try_read()
        .map_err(|_| "Library is changing; retry this folder operation")?;
    let _media_mutation = crate::t_media_lifecycle::try_mutation_guard()?;
    crate::t_media_lifecycle::validate_folder_operation(
        &*crate::t_sqlite::open_conn()?,
        folder_path,
    )?;
    with_current_library(library_id, || {
        validate_folder_delete(folder_path, library_id)?;
        verify_folder_delete_identity(folder_path, expected_identity)?;
        #[cfg(windows)]
        if folder_is_on_network_drive(folder_path)? {
            return Ok(FolderTrashResult {
                deleted_count: 0, can_delete_permanently: true, may_have_partially_completed: false,
                error: Some("This network location does not support the Windows Recycle Bin".into()),
            });
        }
        if let Err(error) = t_utils::move_folder_to_trash(folder_path) {
            eprintln!("Failed to move folder to trash: {folder_path}: {error}");
            let can_delete_permanently = folder_trash_allows_permanent_delete(&error)
                && validate_folder_delete(folder_path, library_id).is_ok()
                && t_utils::directory_accessible(folder_path)
                && verify_folder_delete_identity(folder_path, expected_identity).is_ok();
            return Ok(FolderTrashResult { deleted_count: 0, can_delete_permanently, may_have_partially_completed: true, error: Some(error.to_string()) });
        }
        match fs::symlink_metadata(folder_path) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            result => {
                let error = match result {
                    Ok(_) => "The folder still exists after the trash operation".to_string(),
                    Err(error) => error.to_string(),
                };
                eprintln!("Uncertain folder trash result: {folder_path}: {error}");
                return Ok(FolderTrashResult { deleted_count: 0, can_delete_permanently: false, may_have_partially_completed: true, error: Some(error) });
            }
        }
        let deleted_count = AFolder::delete_folder(folder_path)
            .map_err(|e| format!("Error while deleting folder from DB: {}", e))?;
        Ok(FolderTrashResult { deleted_count, can_delete_permanently: false, may_have_partially_completed: false, error: None })
    })
}

/// permanently delete a folder (skip trash)
#[tauri::command]
pub fn delete_folder_permanently(folder_path: &str, library_id: &str, expected_identity: &str) -> Result<usize, String> {
    let _library_scope = FILE_REFRESH_LIBRARY_LOCK
        .try_read()
        .map_err(|_| "Library is changing; retry this folder operation")?;
    let _media_mutation = crate::t_media_lifecycle::try_mutation_guard()?;
    crate::t_media_lifecycle::validate_folder_operation(
        &*crate::t_sqlite::open_conn()?,
        folder_path,
    )?;
    with_current_library(library_id, || {
        validate_folder_delete(folder_path, library_id)?;
        verify_folder_delete_identity(folder_path, expected_identity)?;
        t_utils::delete_folder_permanently(folder_path)?;

        AFolder::delete_folder(folder_path)
            .map_err(|e| format!("Error while deleting folder from DB: {}", e))
    })
}

/// reveal a file or folder in the file explorer (or finder)
#[tauri::command]
pub fn reveal_path(path: &str) -> Result<(), String> {
    t_utils::reveal_path(path)
}

/// open an external URL or app-specific deep link
#[tauri::command]
pub fn open_external_url(url: &str) -> Result<(), String> {
    opener::open(url).map_err(|e| e.to_string())
}

/// Set a displayable photo as the desktop wallpaper using the operating
/// system's default layout. A RAW+JPEG pair supplies its JPEG/HEIC companion.
#[tauri::command]
pub async fn set_desktop_wallpaper(
    _app_handle: AppHandle,
    file_path: &str,
    companion_path: Option<String>,
) -> Result<(), String> {
    let source_path = companion_path
        .filter(|path| !path.trim().is_empty() && Path::new(path).is_file())
        .unwrap_or_else(|| file_path.to_string());
    if !Path::new(&source_path).is_file() {
        return Err("Wallpaper source file does not exist".to_string());
    }
    t_utils::require_local_content(Path::new(&source_path)).map_err(|error| error.to_string())?;

    #[cfg(target_os = "macos")]
    {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        _app_handle
            .run_on_main_thread(move || {
                use objc2::MainThreadMarker;
                use objc2::runtime::AnyObject;
                use objc2_app_kit::{NSScreen, NSWorkspace, NSWorkspaceDesktopImageOptionKey};
                use objc2_foundation::{NSDictionary, NSString, NSURL};

                let result = (|| {
                    let main_thread = MainThreadMarker::new().ok_or_else(|| {
                        "macOS wallpaper updates must run on the main thread".to_string()
                    })?;
                    let screen = NSScreen::mainScreen(main_thread)
                        .ok_or_else(|| "macOS could not find the primary display".to_string())?;
                    let path = NSString::from_str(&source_path);
                    let url = NSURL::fileURLWithPath(&path);
                    let options: objc2::rc::Retained<
                        NSDictionary<NSWorkspaceDesktopImageOptionKey, AnyObject>,
                    > = NSDictionary::new();
                    unsafe {
                        NSWorkspace::sharedWorkspace()
                            .setDesktopImageURL_forScreen_options_error(&url, &screen, &options)
                    }
                    .map_err(|error| {
                        format!(
                            "macOS could not set the desktop wallpaper: {}",
                            error.localizedDescription()
                        )
                    })
                })();
                let _ = sender.send(result);
            })
            .map_err(|error| format!("Failed to schedule macOS wallpaper update: {error}"))?;
        receiver
            .await
            .map_err(|_| "macOS wallpaper update was cancelled".to_string())??;
    }

    #[cfg(target_os = "windows")]
    {
        use windows::core::HSTRING;
        use windows::Win32::System::Com::{
            CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoTaskMemFree, CoUninitialize,
        };
        use windows::Win32::UI::Shell::{DesktopWallpaper, IDesktopWallpaper};

        let (sender, receiver) = tokio::sync::oneshot::channel();
        std::thread::spawn(move || {
            let result = (|| unsafe {
                // `CoInitializeEx` returns an HRESULT (rather than a Result) in
                // windows 0.61, so convert it before attaching application context.
                CoInitializeEx(None, COINIT_APARTMENTTHREADED)
                    .ok()
                    .map_err(|error| format!("Failed to initialize Windows COM: {error}"))?;
                let update = (|| {
                    let wallpaper: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL)
                        .map_err(|error| format!("Windows desktop wallpaper service is unavailable: {error}"))?;
                    let monitor_count = wallpaper.GetMonitorDevicePathCount()
                        .map_err(|error| format!("Failed to enumerate Windows displays: {error}"))?;
                    let primary_monitor = (0..monitor_count)
                        .find_map(|index| {
                            let monitor = wallpaper.GetMonitorDevicePathAt(index).ok()?;
                            let monitor_id = monitor.to_hstring();
                            CoTaskMemFree(Some(monitor.0 as *const std::ffi::c_void));
                            let rect = wallpaper.GetMonitorRECT(&monitor_id).ok()?;
                            (rect.left <= 0 && rect.right > 0 && rect.top <= 0 && rect.bottom > 0)
                                .then_some(monitor_id)
                        })
                        .ok_or_else(|| "Windows could not find the primary display".to_string())?;
                    let path = HSTRING::from(source_path);
                    wallpaper.SetWallpaper(&primary_monitor, &path)
                        .map_err(|error| format!("Windows could not set the desktop wallpaper: {error}"))
                })();
                CoUninitialize();
                update
            })();
            let _ = sender.send(result);
        });
        receiver.await.map_err(|_| "Windows wallpaper update was cancelled".to_string())??;
    }

    #[cfg(target_os = "linux")]
    {
        use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};

        const URI_PATH_ENCODE_SET: &AsciiSet = &CONTROLS
            .add(b' ')
            .add(b'"')
            .add(b'#')
            .add(b'%')
            .add(b'<')
            .add(b'>')
            .add(b'?')
            .add(b'[')
            .add(b'\\')
            .add(b']')
            .add(b'^')
            .add(b'`')
            .add(b'{')
            .add(b'|')
            .add(b'}');

        let file_uri = format!("file://{}", utf8_percent_encode(&source_path, URI_PATH_ENCODE_SET));
        let set_key = |key: &str| Command::new("gsettings")
            .args(["set", "org.gnome.desktop.background", key, &file_uri])
            .output();
        let output = set_key("picture-uri")
            .map_err(|error| format!("Failed to start GNOME wallpaper service: {error}"))?;
        if !output.status.success() {
            return Err(
                "This Linux desktop environment does not support setting wallpapers from Lap"
                    .to_string(),
            );
        }
        // GNOME 42+ can use a separate dark wallpaper. Older schemas simply
        // reject this key, which is safe to ignore after picture-uri succeeds.
        let _ = set_key("picture-uri-dark");
    }

    Ok(())
}

#[tauri::command]
pub fn get_external_app_display_name(app_path: &str) -> Result<String, String> {
    t_utils::get_external_app_display_name(app_path)
}

/// open a file with a specific external application
#[tauri::command]
pub fn open_file_with_app(file_path: &str, app_path: &str) -> Result<(), String> {
    open_files_with_app(vec![file_path.to_string()], app_path)
}

/// open one or more files with a specific external application
#[tauri::command]
pub fn open_files_with_app(file_paths: Vec<String>, app_path: &str) -> Result<(), String> {
    let file_paths: Vec<String> = file_paths.into_iter().filter(|p| !p.is_empty()).collect();

    if file_paths.is_empty() || app_path.is_empty() {
        return Err("Missing file path or app path".to_string());
    }

    for path in &file_paths {
        t_utils::require_local_content(Path::new(path)).map_err(|error| error.to_string())?;
    }

    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg("-a")
            .arg(app_path)
            .args(&file_paths)
            .spawn()
            .map_err(|e| e.to_string())?;
    }

    #[cfg(not(target_os = "macos"))]
    {
        let mut command = Command::new(app_path);
        command.args(&file_paths);

        // An AppImage exports its own library paths. Passing those to a system
        // application makes the dynamic loader mix Lap's bundled libraries
        // with the system's, which can fail before the external app starts.
        #[cfg(target_os = "linux")]
        sanitize_linux_external_app_env(&mut command);

        command.spawn().map_err(|e| e.to_string())?;
    }

    Ok(())
}

#[cfg(target_os = "linux")]
fn sanitize_linux_external_app_env(command: &mut Command) {
    let app_dir = std::env::var_os("APPDIR").map(PathBuf::from);

    for key in ["APPIMAGE", "APPDIR", "ARGV0", "OWD"] {
        command.env_remove(key);
    }

    for key in ["LD_LIBRARY_PATH", "LD_PRELOAD", "GIO_EXTRA_MODULES"] {
        let Some(value) = std::env::var_os(key) else { continue };
        let filtered = filter_external_app_paths(&value, app_dir.as_deref(), key == "LD_PRELOAD", key == "LD_LIBRARY_PATH");

        if let Some(filtered) = filtered {
            command.env(key, filtered);
        } else {
            command.env_remove(key);
        }
    }
}

// Work on Unix bytes so valid non-UTF-8 paths survive unchanged. LD_PRELOAD
// accepts spaces as separators. preserve_empty selects LD_LIBRARY_PATH
// semantics, including current-directory entries.
#[cfg(any(target_os = "linux", all(test, unix)))]
fn filter_external_app_paths(
    value: &std::ffi::OsStr,
    app_dir: Option<&Path>,
    preload: bool,
    preserve_empty: bool,
) -> Option<std::ffi::OsString> {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let mut filtered = Vec::new();
    let mut retained = false;
    for entry in value.as_bytes().split(|byte| *byte == b':' || (preload && *byte == b' ')) {
        if entry.is_empty() && !preserve_empty {
            continue;
        }
        let path = Path::new(std::ffi::OsStr::from_bytes(entry));
        if app_dir.is_some_and(|dir| path == dir || path.starts_with(dir))
            || entry.windows(b"/.mount_".len()).any(|part| part == b"/.mount_")
        {
            continue;
        }
        if retained {
            filtered.push(b':');
        }
        retained = true;
        filtered.extend_from_slice(entry);
    }
    retained.then(|| std::ffi::OsString::from_vec(filtered))
}

#[cfg(all(test, unix))]
mod external_app_env_tests {
    use super::filter_external_app_paths;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    #[test]
    fn preserves_spaces_and_non_utf8_search_paths() {
        let value = OsStr::from_bytes(b"/tmp/.mount_Lap_123/usr/lib:/opt/Photo Tools/lib:/opt/\xff/lib");
        let filtered = filter_external_app_paths(value, None, false, false).unwrap();
        assert_eq!(filtered.as_bytes(), b"/opt/Photo Tools/lib:/opt/\xff/lib");
    }

    #[test]
    fn removes_only_bundle_paths_and_respects_path_boundaries() {
        let value = OsStr::new("/opt/Lap/usr/lib:/opt/Lap-tools/lib:/usr/lib");
        assert_eq!(filter_external_app_paths(value, Some(Path::new("/opt/Lap")), false, false).unwrap(),
            OsStr::new("/opt/Lap-tools/lib:/usr/lib"));
        assert!(filter_external_app_paths(OsStr::new("/opt/Lap/lib"), Some(Path::new("/opt/Lap")), false, false).is_none());
    }

    #[test]
    fn library_search_preserves_empty_entries_and_order() {
        for (input, expected) in [
            (":/opt/custom/lib", ":/opt/custom/lib"),
            ("/opt/Lap/lib:/usr/local/lib", "/usr/local/lib"),
            (":/opt/Lap/lib::/usr/lib:", "::/usr/lib:"),
            ("/usr/lib::/opt/custom/lib:", "/usr/lib::/opt/custom/lib:"),
            ("/opt/Lap/lib:", ""),
            ("", ""),
        ] {
            assert_eq!(filter_external_app_paths(OsStr::new(input), Some(Path::new("/opt/Lap")), false, true),
                Some(OsStr::new(expected).to_os_string()));
        }
        assert_eq!(filter_external_app_paths(OsStr::new("/opt/Lap/lib"), Some(Path::new("/opt/Lap")), false, true), None);
    }

    #[test]
    fn semicolons_are_literal_in_external_app_paths() {
        let value = OsStr::new("/opt/custom;name/lib");
        assert_eq!(filter_external_app_paths(value, None, false, false), Some(value.to_os_string()));
        assert_eq!(filter_external_app_paths(value, None, true, false), Some(value.to_os_string()));
        assert_eq!(filter_external_app_paths(value, None, false, true), Some(value.to_os_string()));
    }

    #[test]
    fn preload_accepts_both_space_and_colon_separators() {
        let value = OsStr::new("/tmp/.mount_Lap_123/lib/hook.so /usr/lib/a.so:/usr/lib/b.so");
        assert_eq!(filter_external_app_paths(value, None, true, false).unwrap(), OsStr::new("/usr/lib/a.so:/usr/lib/b.so"));
    }
}

// file

/// get query count and sum
#[tauri::command]
pub async fn get_query_count_and_sum(params: QueryParams) -> Result<(i64, i64), String> {
    AFile::get_query_count_and_sum(&params)
        .map_err(|e| format!("Error while getting query files count: {}", e))
}

/// get query time line
#[tauri::command]
pub async fn get_query_time_line(params: QueryParams) -> Result<Vec<ATimeLine>, String> {
    AFile::get_query_time_line(&params)
        .map_err(|e| format!("Error while getting query timeline: {}", e))
}

/// get query file
#[tauri::command]
pub async fn get_query_files(
    params: QueryParams,
    offset: i64,
    limit: i64,
) -> Result<Vec<AFile>, String> {
    AFile::get_query_files(&params, offset, limit)
        .map_err(|e| format!("Error while getting query files: {}", e))
}

/// Get file metadata for a bounded set of IDs without traversing a virtualized query.
#[tauri::command]
pub async fn get_files_by_ids(file_ids: Vec<i64>) -> Result<Vec<AFile>, String> {
    AFile::get_files_by_ids(&file_ids)
        .map_err(|e| format!("Error while getting files by IDs: {}", e))
}

/// Get grouped render rows for a normal query.
/// The result includes group header rows, file item rows, group metadata, and row counts for virtual scrolling.
#[tauri::command]
pub async fn get_grouped_query_rows(
    params: QueryParams,
    offset: i64,
    limit: i64,
) -> Result<GroupedQueryResult, String> {
    AFile::get_grouped_query_rows(&params, offset, limit)
        .map_err(|e| format!("Error while getting grouped query rows: {}", e))
}

/// Get all file ids in one group for a normal query.
/// Used by the group header checkbox so selecting a group is not limited to loaded rows.
#[tauri::command]
pub async fn get_group_file_ids(params: QueryParams, group_id: String) -> Result<Vec<i64>, String> {
    AFile::get_group_file_ids(&params, &group_id)
        .map_err(|e| format!("Error while getting group file ids: {}", e))
}

/// Get a file's index in the flattened grouped query result.
#[tauri::command]
pub async fn get_grouped_file_position(
    params: QueryParams,
    file_id: i64,
) -> Result<Option<i64>, String> {
    AFile::get_grouped_file_position(&params, file_id)
        .map_err(|e| format!("Error while getting grouped file position: {}", e))
}

/// Get all file ids in the current normal query.
/// Used by Select All to support large virtualized result sets without loading every file object.
#[tauri::command]
pub async fn get_query_file_ids(params: QueryParams) -> Result<Vec<i64>, String> {
    AFile::get_query_file_ids(&params)
        .map_err(|e| format!("Error while getting query file ids: {}", e))
}

#[tauri::command]
pub async fn get_library_visible_counts(id: Option<String>) -> Result<t_sqlite::LibraryVisibleCounts, String> {
    tauri::async_runtime::spawn_blocking(move || AFile::get_library_visible_counts(id.as_deref()))
        .await
        .map_err(|e| format!("Failed to join library count task: {}", e))?
        .map_err(|e| format!("Error while getting library visible counts: {}", e))
}

#[tauri::command]
pub async fn get_query_file_position(
    params: QueryParams,
    file_id: i64,
) -> Result<Option<i64>, String> {
    AFile::get_query_file_position(&params, file_id)
        .map_err(|e| format!("Error while getting query file position: {}", e))
}

// collection

#[tauri::command]
pub fn list_collections() -> Result<Vec<ACollection>, String> {
    ACollection::list().map_err(|e| format!("Error while listing collections: {}", e))
}

#[tauri::command]
pub fn get_collection_counts() -> Result<HashMap<i64, i64>, String> {
    ACollection::get_counts()
        .map_err(|e| format!("Error while getting collection counts: {}", e))
}

#[tauri::command]
pub fn create_collection(name: &str) -> Result<ACollection, String> {
    ACollection::create(name).map_err(|e| format!("Error while creating collection: {}", e))
}

#[tauri::command]
pub fn rename_collection(id: i64, name: &str) -> Result<usize, String> {
    ACollection::rename(id, name).map_err(|e| format!("Error while renaming collection: {}", e))
}

#[tauri::command]
pub fn delete_collection(id: i64) -> Result<usize, String> {
    ACollection::delete(id).map_err(|e| format!("Error while deleting collection: {}", e))
}

#[tauri::command]
pub fn reorder_collections(items: Vec<ACollectionOrder>) -> Result<usize, String> {
    ACollection::reorder(items).map_err(|e| format!("Error while reordering collections: {}", e))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CollectionAddResult {
    pub added: usize,
    pub skipped: usize,
    pub added_file_ids: Vec<i64>,
    pub skipped_file_ids: Vec<i64>,
}

#[tauri::command]
pub fn add_files_to_collection(
    collection_id: i64,
    file_ids: Vec<i64>,
) -> Result<CollectionAddResult, String> {
    ACollection::add_files(collection_id, file_ids)
        .map(|(added_file_ids, skipped_file_ids)| CollectionAddResult {
            added: added_file_ids.len(),
            skipped: skipped_file_ids.len(),
            added_file_ids,
            skipped_file_ids,
        })
        .map_err(|e| format!("Error while adding files to collection: {}", e))
}

#[tauri::command]
pub fn remove_files_from_collection(
    collection_id: i64,
    file_ids: Vec<i64>,
) -> Result<usize, String> {
    ACollection::remove_files(collection_id, file_ids)
        .map_err(|e| format!("Error while removing files from collection: {}", e))
}

#[tauri::command]
pub fn get_collection_selection_counts(
    file_ids: Vec<i64>,
) -> Result<Vec<ACollectionSelectionCount>, String> {
    ACollection::get_selection_counts(&file_ids)
        .map_err(|e| format!("Error while getting collection selection counts: {}", e))
}

#[tauri::command]
pub fn clear_collection(collection_id: i64) -> Result<usize, String> {
    ACollection::clear(collection_id).map_err(|e| format!("Error while clearing collection: {}", e))
}

#[tauri::command]
pub fn get_collection_file_ids(collection_id: i64) -> Result<Vec<i64>, String> {
    ACollection::file_ids(collection_id)
        .map_err(|e| format!("Error while getting collection file ids: {}", e))
}

#[tauri::command]
pub fn get_file_collections(file_id: i64) -> Result<Vec<AFileCollection>, String> {
    ACollection::for_file(file_id)
        .map_err(|e| format!("Error while getting file collections: {}", e))
}

#[tauri::command]
pub fn get_collection_count_and_sum(
    collection_id: i64,
    params: QueryParams,
) -> Result<(i64, i64), String> {
    AFile::get_collection_count_and_sum(collection_id, &params)
        .map_err(|e| format!("Error while getting collection count: {}", e))
}

#[tauri::command]
pub fn get_collection_files(
    collection_id: i64,
    params: QueryParams,
    offset: i64,
    limit: i64,
) -> Result<Vec<AFile>, String> {
    AFile::get_collection_files(collection_id, &params, offset, limit)
        .map_err(|e| format!("Error while getting collection files: {}", e))
}

#[tauri::command]
pub fn get_collection_grouped_query_rows(
    collection_id: i64,
    params: QueryParams,
    offset: i64,
    limit: i64,
) -> Result<GroupedQueryResult, String> {
    AFile::get_collection_grouped_query_rows(collection_id, &params, offset, limit)
        .map_err(|e| format!("Error while getting grouped collection rows: {}", e))
}

#[tauri::command]
pub fn get_collection_group_file_ids(
    collection_id: i64,
    params: QueryParams,
    group_id: String,
) -> Result<Vec<i64>, String> {
    AFile::get_collection_group_file_ids(collection_id, &params, &group_id)
        .map_err(|e| format!("Error while getting collection group file ids: {}", e))
}

#[tauri::command]
pub fn get_collection_query_file_ids(
    collection_id: i64,
    params: QueryParams,
) -> Result<Vec<i64>, String> {
    AFile::get_collection_query_file_ids(collection_id, &params)
        .map_err(|e| format!("Error while getting collection query file ids: {}", e))
}

#[tauri::command]
pub async fn get_smart_album_status(
    params: SmartQueryParams,
) -> Result<crate::t_smart_album::SmartStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _library = FILE_REFRESH_LIBRARY_LOCK
            .read()
            .map_err(|e| e.to_string())?;
        crate::t_smart_album::status(&params)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn start_smart_album_index(
    state: State<'_, t_ai::AiState>,
    app: tauri::AppHandle,
    library_id: String,
) -> Result<crate::t_smart_album::IndexJob, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        crate::t_smart_album::start_index(state, app, library_id)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub fn stop_smart_album_index(library_id: String, job_id: String) -> Result<(), String> {
    crate::t_smart_album::stop_index(&library_id, &job_id)
}

#[tauri::command]
pub async fn get_smart_query_count_and_sum(
    state: State<'_, t_ai::AiState>,
    mut params: SmartQueryParams,
) -> Result<(i64, i64), String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _library = FILE_REFRESH_LIBRARY_LOCK
            .read()
            .map_err(|e| e.to_string())?;
        crate::t_smart_album::prepare(&state, &mut params)?;
        AFile::get_smart_query_count_and_sum(&params)
            .map_err(|e| format!("Error while getting smart query files count: {}", e))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn get_smart_query_time_line(
    state: State<'_, t_ai::AiState>,
    mut params: SmartQueryParams,
) -> Result<Vec<ATimeLine>, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _library = FILE_REFRESH_LIBRARY_LOCK
            .read()
            .map_err(|e| e.to_string())?;
        crate::t_smart_album::prepare(&state, &mut params)?;
        AFile::get_smart_query_time_line(&params)
            .map_err(|e| format!("Error while getting smart query timeline: {}", e))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn get_smart_query_files(
    state: State<'_, t_ai::AiState>,
    mut params: SmartQueryParams,
    offset: i64,
    limit: i64,
) -> Result<Vec<AFile>, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _library = FILE_REFRESH_LIBRARY_LOCK
            .read()
            .map_err(|e| e.to_string())?;
        crate::t_smart_album::prepare(&state, &mut params)?;
        AFile::get_smart_query_files(&params, offset, limit)
            .map_err(|e| format!("Error while getting smart query files: {}", e))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Get grouped render rows for a smart query.
/// The result includes group header rows, file item rows, group metadata, and row counts for virtual scrolling.
#[tauri::command]
pub async fn get_smart_grouped_query_rows(
    state: State<'_, t_ai::AiState>,
    mut params: SmartQueryParams,
    offset: i64,
    limit: i64,
) -> Result<GroupedQueryResult, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _library = FILE_REFRESH_LIBRARY_LOCK
            .read()
            .map_err(|e| e.to_string())?;
        crate::t_smart_album::prepare(&state, &mut params)?;
        AFile::get_smart_grouped_query_rows(&params, offset, limit)
            .map_err(|e| format!("Error while getting smart grouped query rows: {}", e))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Get all file ids in one group for a smart query.
/// Used by the group header checkbox so selecting a group is not limited to loaded rows.
#[tauri::command]
pub async fn get_smart_group_file_ids(
    state: State<'_, t_ai::AiState>,
    mut params: SmartQueryParams,
    group_id: String,
) -> Result<Vec<i64>, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _library = FILE_REFRESH_LIBRARY_LOCK
            .read()
            .map_err(|e| e.to_string())?;
        crate::t_smart_album::prepare(&state, &mut params)?;
        AFile::get_smart_group_file_ids(&params, &group_id)
            .map_err(|e| format!("Error while getting smart group file ids: {}", e))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Get all file ids in the current smart query.
/// Used by Select All to support large virtualized result sets without loading every file object.
#[tauri::command]
pub async fn get_smart_query_file_ids(
    state: State<'_, t_ai::AiState>,
    mut params: SmartQueryParams,
) -> Result<Vec<i64>, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _library = FILE_REFRESH_LIBRARY_LOCK
            .read()
            .map_err(|e| e.to_string())?;
        crate::t_smart_album::prepare(&state, &mut params)?;
        AFile::get_smart_query_file_ids(&params)
            .map_err(|e| format!("Error while getting smart query file ids: {}", e))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn get_smart_query_file_position(
    state: State<'_, t_ai::AiState>,
    mut params: SmartQueryParams,
    file_id: i64,
) -> Result<Option<i64>, String> {
    let state = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let _library = FILE_REFRESH_LIBRARY_LOCK
            .read()
            .map_err(|e| e.to_string())?;
        crate::t_smart_album::prepare(&state, &mut params)?;
        AFile::get_smart_query_file_position(&params, file_id)
            .map_err(|e| format!("Error while getting smart query file position: {}", e))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// get all files from the folder
#[tauri::command]
pub fn get_folder_files(
    file_type: i64,
    sort_type: i64,
    sort_order: i64,
    folder_id: i64,
    folder_path: &str,
    from_db_only: Option<bool>,
) -> (Vec<AFile>, u32, u32) {
    t_utils::get_folder_files(
        file_type,
        sort_type,
        sort_order,
        folder_id,
        folder_path,
        from_db_only.unwrap_or(false),
    )
}

/// sync a single folder's mtime and DB records with the filesystem
#[tauri::command]
pub async fn sync_album_folder_mtimes(
    app_handle: tauri::AppHandle,
    album_id: i64,
    folder_id: i64,
    folder_path: String,
    group_raw_jpeg_pairs: bool,
) -> Result<crate::t_utils::FolderMtimeSyncResult, String> {
    let sync_app_handle = app_handle.clone();
    let result = tauri::async_runtime::spawn_blocking(move || {
        crate::t_utils::sync_single_folder(
            &sync_app_handle,
            album_id,
            Some(folder_id),
            &folder_path,
            group_raw_jpeg_pairs,
        )
    })
    .await
    .map_err(|e| format!("folder sync task failed: {}", e))??;
    if !result.folder_path_migrations.is_empty() {
        let _ = app_handle.emit(
            "album-folder-paths-migrated",
            &result.folder_path_migrations,
        );
    }
    Ok(result)
}

/// Reconcile RAW pairs from files already indexed in the current library.
#[tauri::command]
pub async fn reconcile_raw_jpeg_pairs(library_id: String, enabled: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        with_current_library(&library_id, || t_utils::reconcile_raw_pair_grouping(enabled))
    })
    .await
    .map_err(|error| format!("RAW pair update task failed ({error})"))?
}

/// Refresh the subfolder tree and synchronize the files directly in the folder.
#[tauri::command]
pub async fn refresh_album_folders(
    app_handle: tauri::AppHandle,
    album_id: i64,
    folder_path: String,
    library_id: String,
    group_raw_jpeg_pairs: bool,
) -> Result<t_utils::FolderMtimeSyncResult, String> {
    let sync_app_handle = app_handle.clone();
    let sync = tauri::async_runtime::spawn_blocking(move || {
        with_current_library(&library_id, || {
            t_utils::sync_single_folder(
                &sync_app_handle, album_id, None, &folder_path, group_raw_jpeg_pairs,
            )
        })
    })
    .await
    .map_err(|error| format!("Folder refresh task failed: {error}"))??;
    if !sync.folder_path_migrations.is_empty() {
        let _ = app_handle.emit("album-folder-paths-migrated", &sync.folder_path_migrations);
    }
    Ok(sync)
}

#[tauri::command]
pub fn is_directory_accessible(path: &str) -> bool {
    t_utils::directory_accessible(path)
}

/// get the thumbnail count of the folder
#[tauri::command]
pub fn get_folder_thumb_count(file_type: i64, folder_id: i64) -> i64 {
    AThumb::get_folder_thumb_count(file_type, folder_id).unwrap_or_default()
}

/// edit an image
#[tauri::command]
pub async fn edit_image(params: t_image::EditParams) -> Result<bool, String> {
    Ok(t_image::edit_image(params).await)
}

/// render a photo montage and save it
#[tauri::command]
pub async fn render_montage(params: t_montage::MontageParams) -> Result<Option<String>, String> {
    t_montage::render_montage(params).await
}

/// copy an edited image to clipboard
#[tauri::command]
pub async fn copy_edited_image(params: t_image::EditParams) -> Result<bool, String> {
    Ok(t_image::copy_edited_image_to_clipboard(params).await)
}

/// Copy up to 10 content items to the clipboard (a paired item has two files).
#[tauri::command]
pub async fn copy_images(
    app_handle: tauri::AppHandle,
    file_paths: Vec<String>,
    files_only: bool,
) -> Result<usize, String> {
    t_image::copy_files_to_clipboard(&app_handle, file_paths, files_only).await
}

/// Copy recorded paths as plain text, including paths to offline originals.
#[tauri::command]
pub fn copy_file_paths(file_paths: Vec<String>) -> Result<(), String> {
    let text = file_paths
        .into_iter()
        .filter(|path| !path.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    if text.is_empty() {
        return Err("No file paths selected".into());
    }
    let mut clipboard = FILE_PATH_CLIPBOARD.lock().map_err(|error| error.to_string())?;
    if clipboard.is_none() {
        *clipboard = Some(arboard::Clipboard::new().map_err(|error| error.to_string())?);
    }
    clipboard
        .as_mut()
        .ok_or_else(|| "Clipboard is unavailable".to_string())?
        .set_text(text)
        .map_err(|error| error.to_string())
}

/// rename a file
#[tauri::command]
pub fn rename_file(file_id: i64, file_path: &str, new_name: &str) -> Result<Option<String>, String> {
    let _media_mutation = crate::t_media_lifecycle::try_mutation_guard()?;
    let _library_scope = FILE_REFRESH_LIBRARY_LOCK.read().map_err(|e| e.to_string())?;
    crate::t_media_lifecycle::validate_original(file_id, file_path, false)?;
    let sidecar_rename_plan = build_apple_sidecar_rename_plan(file_id, file_path, new_name)?;
    if !preflight_rename_plan(file_path, new_name, &sidecar_rename_plan) {
        return Ok(None);
    }
    let primary_target = Path::new(file_path).with_file_name(new_name);
    let xmp = crate::metadata::files::Guard::new(
        std::iter::once((Path::new(file_path), primary_target.as_path()))
            .chain(sidecar_rename_plan.iter().map(|p| (p.old_path.as_path(), p.new_path.as_path()))),
        crate::metadata::files::Operation::Move,
    )?;
    let original_db_names = collect_original_rename_db_names(file_id, &sidecar_rename_plan);

    let mut renamed_sidecars: Vec<(PathBuf, PathBuf)> = Vec::new();
    for plan in &sidecar_rename_plan {
        if let Err(error) = fs::rename(&plan.old_path, &plan.new_path) {
            eprintln!(
                "Failed to rename sidecar '{}' to '{}': {}",
                plan.old_path.display(),
                plan.new_path.display(),
                error
            );
            rollback_renamed_sidecars(renamed_sidecars);
            return Ok(None);
        }
        renamed_sidecars.push((plan.old_path.clone(), plan.new_path.clone()));
    }

    match t_utils::rename_file(file_path, new_name) {
        Some(new_file_path) => {
            let mut db_updates = vec![(
                file_id,
                new_name.to_string(),
                Some(t_utils::natural_sort_key(&new_name.to_lowercase())),
            )];
            for plan in &sidecar_rename_plan {
                if let Some(sidecar_file_id) = plan.file_id {
                    db_updates.push((
                        sidecar_file_id,
                        plan.new_name.clone(),
                        Some(t_utils::natural_sort_key(&plan.new_name.to_lowercase())),
                    ));
                }
            }
            if let Err(e) = AFile::batch_update_names(&db_updates) {
                eprintln!("Error while renaming file group in DB: {}", e);
                rollback_rename_changes(
                    file_path,
                    Some(&new_file_path),
                    renamed_sidecars,
                    &original_db_names,
                );
                return Ok(None);
            }
            xmp.commit();
            Ok(Some(new_file_path))
        }
        None => {
            rollback_renamed_sidecars(renamed_sidecars);
            Ok(None)
        }
    }
}

/// move a file to dest folder
#[tauri::command]
pub fn move_file(
    file_id: i64,
    file_path: &str,
    new_folder_id: i64,
    new_folder_path: &str,
    conflict_policy: &str,
    batch_id: Option<u64>,
    group_raw_pairs: bool,
) -> Result<String, String> {
    crate::metadata::files::with_transfer_cache(batch_id, |xmp_cache| {
        move_file_with_cache(file_id, file_path, new_folder_id, new_folder_path, conflict_policy, group_raw_pairs, xmp_cache)
    })
}

type MovedComponent = (Option<i64>, PathBuf, t_utils::TransferResult);

fn rollback_moved_components(components: Vec<MovedComponent>) {
    for (_, original_path, transfer) in components {
        let _ = transfer.rollback_move(&original_path);
    }
}

fn move_file_group(
    file_path: &str,
    primary_target: &Path,
    sidecar_plans: &[crate::metadata::apple_sidecar::SidecarTransferPlan],
    policy: t_utils::FileConflictPolicy,
) -> Result<(t_utils::TransferResult, Vec<MovedComponent>), String> {
    let mut component_transfers = Vec::new();
    for plan in sidecar_plans {
        let source_path = plan.old_path.to_string_lossy().into_owned();
        match t_utils::move_file_to_path_with_policy(&source_path, &plan.new_path, policy) {
            Ok(transfer) => {
                component_transfers.push((plan.file_id, plan.old_path.clone(), transfer))
            }
            Err(error) => {
                rollback_moved_components(component_transfers);
                return Err(error);
            }
        }
    }

    let transfer = match t_utils::move_file_to_path_with_policy(file_path, primary_target, policy)
    {
        Ok(transfer) => transfer,
        Err(error) => {
            rollback_moved_components(component_transfers);
            return Err(error);
        }
    };
    Ok((transfer, component_transfers))
}

fn move_file_with_cache(
    file_id: i64,
    file_path: &str,
    new_folder_id: i64,
    new_folder_path: &str,
    conflict_policy: &str,
    group_raw_pairs: bool,
    xmp_cache: &mut crate::metadata::files::Cache,
) -> Result<String, String> {
    let _media_mutation = crate::t_media_lifecycle::try_mutation_guard()?;
    let _library_scope = FILE_REFRESH_LIBRARY_LOCK
        .read()
        .map_err(|e| e.to_string())?;
    crate::t_media_lifecycle::validate_original(file_id, file_path, false)?;
    let old_file_info = AFile::get_file_info(file_id).ok().flatten();
    let old_album_id = old_file_info.as_ref().and_then(|file| file.album_id);
    let new_album_id = Some(crate::t_media_lifecycle::validate_destination_folder(
        &*crate::t_sqlite::open_conn()?,
        new_folder_id,
        new_folder_path,
    )?);
    let policy = t_utils::FileConflictPolicy::from_str(conflict_policy);
    let (primary_target, sidecar_plans) =
        resolve_group_primary_target(Some(file_id), file_path, new_folder_path, policy, group_raw_pairs, xmp_cache)?;
    let xmp = crate::metadata::files::Guard::with_cache(
        std::iter::once((Path::new(file_path), primary_target.as_path()))
            .chain(sidecar_plans.iter().map(|p| (p.old_path.as_path(), p.new_path.as_path()))),
        crate::metadata::files::Operation::Move, xmp_cache,
    )?;
    let mut replaced_file_ids = Vec::new();
    let mut source_file_ids = HashSet::from([file_id]);
    for plan in &sidecar_plans {
        if let Some(component_id) = plan.file_id {
            source_file_ids.insert(component_id);
        }
    }
    if policy == t_utils::FileConflictPolicy::Replace {
        collect_replaced_file_ids_for_targets(
            std::iter::once(&primary_target).chain(sidecar_plans.iter().map(|plan| &plan.new_path)),
            &source_file_ids,
            &mut replaced_file_ids,
            group_raw_pairs,
        )?;
    }

    let (transfer, component_transfers) =
        move_file_group(file_path, &primary_target, &sidecar_plans, policy)?;

    let moved_files = std::iter::once((file_id, transfer.path.as_str()))
        .chain(component_transfers.iter().filter_map(|(id, _, transfer)| {
            Some(((*id)?, transfer.path.as_str()))
        }))
        .collect::<Vec<_>>();
    if let Err(error) = AFile::update_moved_file_group(
        &moved_files,
        &replaced_file_ids,
        new_folder_id,
    ) {
        let rollback_error = transfer.rollback_move(Path::new(file_path)).err();
        rollback_moved_components(component_transfers);
        return Err(match rollback_error {
            Some(rollback_error) => format!(
                "Error while moving file group in DB: {}; rollback also failed: {}",
                error, rollback_error
            ),
            None => format!("Error while moving file group in DB: {}", error),
        });
    }

    if let (Some(old_album_id), Some(new_album_id)) = (old_album_id, new_album_id) {
        let _ = AThumb::relocate_for_file(file_id, old_album_id, new_album_id)
            .map_err(|e| format!("Error while relocating thumbnail cache: {}", e));
    }
    for (component_id, _, transfer) in component_transfers {
        if let Some(component_id) = component_id {
            if let (Some(old_album_id), Some(new_album_id)) = (old_album_id, new_album_id) {
                let _ = AThumb::relocate_for_file(component_id, old_album_id, new_album_id)
                    .map_err(|e| {
                        format!("Error while relocating Live Photo thumbnail cache: {}", e)
                    });
            }
        }
        transfer.finalize()?;
    }
    xmp.commit_with_cache(xmp_cache);
    transfer.finalize()
}

#[tauri::command]
pub fn begin_file_transfer_batch() -> Result<u64, String> {
    crate::metadata::files::begin_transfer_batch()
}
#[tauri::command]
pub fn end_file_transfer_batch(batch_id: u64) {
    crate::metadata::files::end_transfer_batch(batch_id);
}

/// move a file outside the library and remove its database record
#[tauri::command]
pub fn move_file_outside_library(
    file_id: i64,
    file_path: &str,
    new_folder_path: &str,
    conflict_policy: &str,
    batch_id: Option<u64>,
    group_raw_pairs: bool,
) -> Result<String, String> {
    crate::metadata::files::with_transfer_cache(batch_id, |xmp_cache| {
        move_file_outside_library_with_cache(file_id, file_path, new_folder_path, conflict_policy, group_raw_pairs, xmp_cache)
    })
}

fn move_file_outside_library_with_cache(
    file_id: i64,
    file_path: &str,
    new_folder_path: &str,
    conflict_policy: &str,
    group_raw_pairs: bool,
    xmp_cache: &mut crate::metadata::files::Cache,
) -> Result<String, String> {
    let _media_mutation = crate::t_media_lifecycle::try_mutation_guard()?;
    let _library_scope = FILE_REFRESH_LIBRARY_LOCK
        .read()
        .map_err(|e| e.to_string())?;
    crate::t_media_lifecycle::validate_original(file_id, file_path, false)?;
    let policy = t_utils::FileConflictPolicy::from_str(conflict_policy);
    let (primary_target, sidecar_plans) =
        resolve_group_primary_target(Some(file_id), file_path, new_folder_path, policy, group_raw_pairs, xmp_cache)?;
    let xmp = crate::metadata::files::Guard::with_cache(
        std::iter::once((Path::new(file_path), primary_target.as_path()))
            .chain(sidecar_plans.iter().map(|p| (p.old_path.as_path(), p.new_path.as_path()))),
        crate::metadata::files::Operation::Move, xmp_cache,
    )?;
    let (transfer, component_transfers) =
        move_file_group(file_path, &primary_target, &sidecar_plans, policy)?;

    let mut delete_ids = vec![file_id];
    for (component_id, _, _) in &component_transfers {
        if let Some(component_id) = component_id {
            delete_ids.push(*component_id);
        }
    }

    if let Err(error) = AFile::batch_delete(&delete_ids) {
        let rollback_error = transfer.rollback_move(Path::new(file_path)).err();
        rollback_moved_components(component_transfers);
        return Err(match rollback_error {
            Some(rollback_error) => format!(
                "Error while removing file from DB: {}; rollback also failed: {}",
                error, rollback_error
            ),
            None => format!("Error while removing file from DB: {}", error),
        });
    }

    for (_, _, transfer) in component_transfers {
        transfer.finalize()?;
    }
    xmp.commit_with_cache(xmp_cache);
    transfer.finalize()
}

/// copy a file to dest folder
#[tauri::command]
pub fn copy_file(
    file_path: &str,
    new_folder_path: &str,
    conflict_policy: &str,
    batch_id: Option<u64>,
    group_raw_pairs: bool,
) -> Result<String, String> {
    crate::metadata::files::with_transfer_cache(batch_id, |xmp_cache| {
        copy_file_with_cache(file_path, new_folder_path, conflict_policy, group_raw_pairs, xmp_cache)
    })
}

fn copy_file_with_cache(
    file_path: &str,
    new_folder_path: &str,
    conflict_policy: &str,
    group_raw_pairs: bool,
    xmp_cache: &mut crate::metadata::files::Cache,
) -> Result<String, String> {
    let _library_scope = FILE_REFRESH_LIBRARY_LOCK
        .try_read()
        .map_err(|_| "Library is changing; retry this file operation")?;
    let _media_mutation = crate::t_media_lifecycle::try_mutation_guard()?;
    let policy = t_utils::FileConflictPolicy::from_str(conflict_policy);
    let (primary_target, sidecar_plans) =
        resolve_group_primary_target(None, file_path, new_folder_path, policy, group_raw_pairs, xmp_cache)?;
    let xmp = crate::metadata::files::Guard::with_cache(
        std::iter::once((Path::new(file_path), primary_target.as_path()))
            .chain(sidecar_plans.iter().map(|p| (p.old_path.as_path(), p.new_path.as_path()))),
        crate::metadata::files::Operation::Copy, xmp_cache,
    )?;
    let mut sidecar_transfers = Vec::new();
    for plan in &sidecar_plans {
        let source_path = plan.old_path.to_string_lossy().into_owned();
        match t_utils::copy_file_to_path_with_policy(&source_path, &plan.new_path, policy) {
            Ok(transfer) => sidecar_transfers.push(transfer),
            Err(error) => {
                rollback_copied_transfers(sidecar_transfers);
                return Err(error);
            }
        }
    }

    let transfer = match t_utils::copy_file_to_path_with_policy(file_path, &primary_target, policy)
    {
        Ok(transfer) => transfer,
        Err(error) => {
            rollback_copied_transfers(sidecar_transfers);
            return Err(error);
        }
    };

    let copied_file_path = match transfer.finalize() {
        Ok(path) => path,
        Err(error) => {
            rollback_copied_transfers(sidecar_transfers);
            return Err(error);
        }
    };
    for transfer in sidecar_transfers {
        transfer.finalize()?;
    }
    xmp.commit_with_cache(xmp_cache);
    Ok(copied_file_path)
}

/// import a file into a folder preserving the original file name
#[tauri::command]
pub async fn import_file(
    file_path: String,
    folder_id: i64,
    folder_path: String,
    library_id: Option<String>,
) -> Result<Option<AFile>, String> {
    let library_id = library_id.unwrap_or(t_config::current_library_id()?);
    tauri::async_runtime::spawn_blocking(move || {
        with_current_library(&library_id, || {
            import_single_file(&file_path, folder_id, &folder_path).map(Some)
        })
    })
    .await
    .map_err(|error| format!("Failed to import file: {error}"))?
}

fn import_single_file(file_path: &str, folder_id: i64, folder_path: &str) -> Result<AFile, String> {
    t_utils::require_local_content(Path::new(file_path)).map_err(|error| error.to_string())?;
    // Validate the source is a supported type *before* copying.
    t_utils::get_file_type(file_path)
        .ok_or_else(|| format!("Unsupported file type: {}", file_path))?;

    let source = Path::new(file_path);
    let base = Path::new(folder_path).join(source.file_name().ok_or("Missing import file name")?);
    let mut cache = crate::metadata::files::Cache::default();
    for index in 0..10_000 {
        let destination = crate::metadata::apple_sidecar::sibling_candidate_path(&base, index);
        let new_path = destination.to_str().ok_or("Invalid import destination path")?;
        let mappings = [(source, destination.as_path())];
        if !cache.conflicts(mappings)?.is_empty() {
            continue;
        }
        match t_utils::copy_import_file_to(source, &destination) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(format!("Failed to copy file: {error}")),
        }
        cache.record(&destination, &[]);
        let xmp = match crate::metadata::files::Guard::with_cache(
            mappings, crate::metadata::files::Operation::Copy, &mut cache,
        ) {
            Ok(guard) => guard,
            Err(error) => {
                let _ = fs::remove_file(&destination);
                return Err(error);
            }
        };
        let file = index_clipboard_file(new_path, folder_id)?;
        xmp.commit();
        return Ok(file);
    }
    Err(format!("No available destination for {file_path}"))
}

#[tauri::command]
pub async fn import_files(
    library_id: String,
    file_paths: Vec<String>,
    folder_id: i64,
    folder_path: String,
    group_raw_jpeg_pairs: bool,
    on_progress: tauri::ipc::Channel<usize>,
) -> Result<Vec<(String, String)>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        with_current_library(&library_id, || {
            let paths = file_paths.iter().map(Path::new).collect::<Vec<_>>();
            // Small selections can afford content-ID verification; large batches
            // use the same filename pairing as folder imports to stay linear.
            let trust_unique_name = paths.len() > 32;
            let groups = group_media_paths(&paths, group_raw_jpeg_pairs, trust_unique_name)
                .collect::<Vec<_>>();
            let mut occupied_stems = if groups.len() == paths.len() {
                HashSet::new()
            } else {
                media_destination_stems(Path::new(&folder_path))?
            };
            let mut pending = Vec::new();
            let mut imported_files = Vec::new();
            let mut errors = Vec::new();
            let mut processed = 0;
            for (primary, companion) in groups {
                if let Some(companion) = companion {
                    let sources = [primary, companion];
                    match import_media_pair(primary, companion, folder_id, &folder_path, &mut occupied_stems) {
                        Ok(pair) => pending.push((sources, pair)),
                        Err(error) => record_import_errors(&mut errors, sources, &error),
                    }
                    processed += 2;
                } else {
                    match import_single_file(&primary.to_string_lossy(), folder_id, &folder_path) {
                        Ok(file) => {
                            remember_destination_stem(&file, &mut occupied_stems);
                            imported_files.push(file);
                        }
                        Err(error) => record_import_errors(&mut errors, [primary], &error),
                    }
                    processed += 1;
                }
                let _ = on_progress.send(processed);
            }
            if !pending.is_empty() || !imported_files.is_empty() {
                let pairing = reconcile_imported_media_pairs(
                    folder_id,
                    imported_files.iter().chain(pending.iter().flat_map(|(_, pair)| pair.files.iter())),
                    group_raw_jpeg_pairs,
                );
                for (sources, pair) in pending {
                    match &pairing {
                        Ok(()) => { pair.commit(); }
                        Err(error) => {
                            pair.rollback();
                            record_import_errors(&mut errors, sources, error);
                        }
                    }
                }
            }
            Ok(errors)
        })
    })
    .await
    .map_err(|error| format!("Failed to import files: {error}"))?
}

fn record_import_errors<'a>(
    errors: &mut Vec<(String, String)>,
    sources: impl IntoIterator<Item = &'a Path>,
    error: &str,
) {
    errors.extend(sources.into_iter().map(|source| (source.to_string_lossy().into_owned(), error.to_owned())));
}

/// Import media from a folder and organize it below the album root by date.
#[tauri::command]
pub fn import_and_organize(
    app_handle: AppHandle,
    state: State<ImportCancellation>,
    album_id: i64,
    source_path: String,
    destination_path: String,
    layout: String,
    completed_paths: Vec<String>,
    library_id: Option<String>,
    group_raw_jpeg_pairs: bool,
) -> Result<(), String> {
    let _admission = foreground_task_admission(library_id.as_deref())?;
    {
        let mut import = state
            .0
            .lock()
            .map_err(|_| "Import cancellation state is unavailable")?;
        if import.running {
            return Err("An import is already in progress".to_string());
        }
        import.cancelled = false;
        import.running = true;
    }
    let cancellation = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let result = t_utils::import_and_organize(
            album_id,
            &source_path,
            &destination_path,
            &layout,
            completed_paths.into_iter().collect(),
            group_raw_jpeg_pairs,
            |progress| {
                let _ = app_handle.emit("import-organize-progress", progress);
            },
            || {
                cancellation
                    .lock()
                    .map(|import| import.cancelled)
                    .unwrap_or(true)
            },
        );
        if let Ok(mut import) = cancellation.lock() {
            import.running = false;
        }
        let payload = match result {
            Ok(result) => ImportOrganizeFinished {
                result: Some(result),
                error: None,
            },
            Err(error) => ImportOrganizeFinished {
                result: None,
                error: Some(error),
            },
        };
        let _ = app_handle.emit("import-organize-finished", payload);
    });
    Ok(())
}

#[tauri::command]
pub fn cancel_import_and_organize(state: State<ImportCancellation>) -> Result<(), String> {
    state.0.lock().map_err(|_| "Import cancellation state is unavailable")?.cancelled = true;
    Ok(())
}

/// import an image from a URL into a folder preserving the original file name when possible
#[tauri::command]
pub async fn import_url(
    url: &str,
    folder_id: i64,
    folder_path: String,
) -> Result<Option<AFile>, String> {
    import_url_inner(url, folder_id, folder_path).await
}

/// Import an image from the macOS drag pasteboard (for browser-sourced drags
/// where Tauri cannot provide file paths).
#[tauri::command]
pub async fn import_from_drag(
    folder_id: i64,
    folder_path: String,
) -> Result<Option<AFile>, String> {
    let url = crate::t_pasteboard::get_drag_image_url()
        .ok_or_else(|| "No image URL found in drag pasteboard".to_string())?;
    import_url_inner(&url, folder_id, folder_path).await
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DragPayload {
    pub file_paths: Vec<String>,
    pub url: Option<String>,
}

#[tauri::command]
pub fn get_drag_payload() -> DragPayload {
    DragPayload {
        file_paths: crate::t_pasteboard::get_drag_file_paths(),
        url: crate::t_pasteboard::get_drag_image_url(),
    }
}

async fn import_url_inner(
    url: &str,
    folder_id: i64,
    folder_path: String,
) -> Result<Option<AFile>, String> {
    let response = crate::t_network::client()?
        .get(url)
        .send()
        .await
        .map_err(|e| format!("Failed to download image: {}", e))?;

    // Reject HTTP error statuses
    let status = response.status();
    if !status.is_success() {
        return Err(format!(
            "Server returned {} {}",
            status.as_u16(),
            status.canonical_reason().unwrap_or("")
        ));
    }

    // Require a supported image content type — validate via the shared
    // MIME→extension table so the response form the importer can name.
    let mime = {
        let ct = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| "Response missing Content-Type header".to_string())?;
        let m = ct.split(';').next().unwrap_or(ct).trim().to_string();
        t_utils::image_mime_to_ext(&m).ok_or_else(|| format!("Unsupported image format: {}", m))?;
        m
    };
    let original_name = response
        .headers()
        .get("content-disposition")
        .and_then(|value| value.to_str().ok())
        .and_then(filename_from_content_disposition)
        .or_else(|| filename_from_url(response.url().as_str()))
        .or_else(|| filename_from_url(url));

    let bytes = response
        .bytes()
        .await
        .map_err(|e| format!("Failed to read response: {}", e))?;

    let dest_folder = folder_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let new_path = original_name
            .and_then(|name| {
                t_utils::save_downloaded_bytes_with_name(&bytes, &mime, &name, &dest_folder)
            })
            .or_else(|| t_utils::save_bytes_to_folder(&bytes, &mime, &dest_folder))
            .ok_or_else(|| "Failed to save downloaded image".to_string())?;
        let file_type = t_utils::get_file_type(&new_path)
            .ok_or_else(|| format!("Unsupported file type: {}", new_path))?;
        let now = chrono::Utc::now().timestamp_millis();
        let (file, _) = AFile::add_to_db(folder_id, &new_path, file_type, now)?;
        Ok(Some(file))
    })
    .await
    .map_err(|e| format!("Failed to save file: {}", e))?
}

fn filename_from_content_disposition(value: &str) -> Option<String> {
    for part in value.split(';') {
        if let Some((key, raw_value)) = part.trim().split_once('=') {
            if key.trim().eq_ignore_ascii_case("filename*") {
                let raw_value = raw_value.trim().trim_matches('"');
                let encoded = raw_value
                    .split_once("''")
                    .map_or(raw_value, |(_, value)| value);
                return clean_import_filename(&percent_decode_utf8(encoded));
            }
        }
    }

    for part in value.split(';') {
        if let Some((key, raw_value)) = part.trim().split_once('=') {
            if key.trim().eq_ignore_ascii_case("filename") {
                return clean_import_filename(raw_value.trim().trim_matches('"'));
            }
        }
    }

    None
}

fn filename_from_url(url: &str) -> Option<String> {
    let without_query = url.split('?').next().unwrap_or(url);
    let without_fragment = without_query.split('#').next().unwrap_or(without_query);
    let last_segment = without_fragment.trim_end_matches('/').rsplit('/').next()?;
    clean_import_filename(&percent_decode_utf8(last_segment))
}

fn clean_import_filename(name: &str) -> Option<String> {
    let normalized = name.replace('\\', "/");
    let filename = Path::new(&normalized)
        .file_name()
        .and_then(|item| item.to_str())?
        .trim();
    if filename.is_empty() || filename.contains('\0') {
        None
    } else {
        Some(filename.to_string())
    }
}

fn percent_decode_utf8(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;

    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let Ok(hex) = u8::from_str_radix(&value[index + 1..index + 3], 16) {
                decoded.push(hex);
                index += 3;
                continue;
            }
        }

        decoded.push(bytes[index]);
        index += 1;
    }

    String::from_utf8(decoded).unwrap_or_else(|_| value.to_string())
}

/// Import a file from raw bytes (used by DOM-based drag-drop on Windows
/// where Tauri native file paths are unavailable).
#[tauri::command]
pub async fn import_file_bytes(
    bytes: Vec<u8>,
    name: String,
    folder_id: i64,
    folder_path: String,
) -> Result<Option<AFile>, String> {
    if bytes.is_empty() {
        return Err("Dropped file is empty".to_string());
    }
    let dest_folder = folder_path.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let new_path = t_utils::save_bytes_with_name(&bytes, &name, &dest_folder)
            .ok_or_else(|| "Failed to save dropped file".to_string())?;
        let file_type = t_utils::get_file_type(&new_path).ok_or_else(|| {
            let _ = std::fs::remove_file(&new_path);
            format!("Unsupported file type: {}", new_path)
        })?;
        let now = chrono::Utc::now().timestamp_millis();
        let (file, _) = AFile::add_to_db(folder_id, &new_path, file_type, now)?;
        Ok(Some(file))
    })
    .await
    .map_err(|e| format!("Failed to save file: {}", e))?
}

fn index_clipboard_file(new_path: &str, folder_id: i64) -> Result<AFile, String> {
    let file_type = t_utils::get_file_type(new_path).ok_or_else(|| {
        let _ = std::fs::remove_file(new_path);
        format!("Unsupported file type after copy: {}", new_path)
    })?;
    let now = chrono::Utc::now().timestamp_millis();
    match AFile::add_to_db(folder_id, new_path, file_type, now) {
        Ok((file, _)) => Ok(file),
        Err(error) => {
            let _ = std::fs::remove_file(new_path);
            Err(error)
        }
    }
}

fn detect_media_pairs(
    paths: &[&Path],
    group_raw_jpeg_pairs: bool,
    trust_unique_name: bool,
) -> HashMap<usize, usize> {
    use crate::metadata::apple_sidecar::{
        file_record_for_path, live_photo_video_stem_rank, scan_apple_content_identifiers,
    };
    if paths.len() < 2 {
        return HashMap::new();
    }
    let extension = |path: &Path| path.extension().and_then(|ext| ext.to_str())
        .unwrap_or_default().to_ascii_lowercase();
    let stem = |path: &Path| path.file_stem().and_then(|value| value.to_str())
        .unwrap_or_default().to_ascii_lowercase();
    let is_still = |path: &Path| matches!(extension(path).as_str(), "jpg" | "jpeg" | "heic" | "heif" | "hif");
    let is_raw = |path: &Path| path.to_str().and_then(t_utils::get_file_type) == Some(3);

    let mut pairs = HashMap::new();
    let mut used = HashSet::new();

    // Bulk folder imports can contain thousands of files; use filename pairing
    // there and reserve catalog lookups for small selections/clipboard imports.
    if !trust_unique_name {
        let mut path_indices = HashMap::with_capacity(paths.len());
        for (index, path) in paths.iter().enumerate() {
            path_indices.insert(path.to_path_buf(), index);
        }
        for (index, path) in paths.iter().enumerate() {
            if used.contains(&index) {
                continue;
            }
            let Some(file) = path.to_str().and_then(|path| file_record_for_path(path).ok().flatten()) else {
                continue;
            };
            let grouped = match file.media_subtype.as_deref() {
                Some("live_photo") => true,
                Some("raw_jpeg_pair") => group_raw_jpeg_pairs,
                _ => false,
            };
            if !grouped {
                continue;
            }
            let Some(companion) = file.live_photo_video_path else { continue };
            let Some(&other) = path_indices.get(Path::new(&companion)) else { continue };
            if other == index || used.contains(&other) {
                continue;
            }
            pairs.insert(index, other);
            used.extend([index, other]);
        }
    }

    type PairKey = (PathBuf, String);
    let mut videos = HashMap::<PairKey, Vec<usize>>::new();
    let mut stills = HashMap::<PairKey, Vec<usize>>::new();
    let mut raws = HashMap::<PairKey, Vec<usize>>::new();
    for (index, path) in paths.iter().enumerate() {
        if used.contains(&index) {
            continue;
        }
        let key = (path.parent().unwrap_or(Path::new("")).to_path_buf(), stem(path));
        let ext = extension(path);
        if ext == "mov" {
            videos.entry(key).or_default().push(index);
        } else if is_still(path) {
            stills.entry(key).or_default().push(index);
        } else if is_raw(path) {
            raws.entry(key).or_default().push(index);
        }
    }

    for (key, still_indices) in &stills {
        let mut candidates = videos.get(key).cloned().unwrap_or_default();
        let hevc_key = (key.0.clone(), format!("{}_hevc", key.1));
        if let Some(extra) = videos.get(&hevc_key) {
            candidates.extend(extra);
        }
        candidates.retain(|index| !used.contains(index));
        for &still in still_indices {
            if used.contains(&still) {
                continue;
            }
            let mut available = candidates.iter().copied().filter(|index| !used.contains(index));
            let Some(first) = available.next() else { continue };
            let other = if trust_unique_name && available.next().is_none() && still_indices.len() == 1 {
                // A unique `<stem>.MOV` (or `<stem>_HEVC.MOV`) is enough for the
                // common case; avoid reading the HEIC payload just to compare IDs.
                first
            } else {
                let identifiers = scan_apple_content_identifiers(&paths[still].to_string_lossy());
                if identifiers.is_empty() {
                    continue;
                }
                let matching = candidates.iter().copied()
                    .filter(|index| !used.contains(index))
                    .filter_map(|index| {
                        let candidate = paths[index];
                        let rank = live_photo_video_stem_rank(paths[still], candidate)?;
                        let identifier = crate::t_video::get_video_metadata(candidate.to_str()?)
                            .ok()?.content_identifier?;
                        identifiers.iter().any(|value| value.eq_ignore_ascii_case(&identifier))
                            .then_some((rank, index))
                    })
                    .min();
                let Some((_, index)) = matching else { continue };
                index
            };
            pairs.insert(still, other);
            used.extend([still, other]);
        }
    }

    if group_raw_jpeg_pairs {
        for (key, raw_indices) in &raws {
            if raw_indices.len() != 1 {
                continue;
            }
            let Some(still_indices) = stills.get(key) else { continue };
            if still_indices.len() != 1 {
                continue;
            }
            let (raw, still) = (raw_indices[0], still_indices[0]);
            if used.contains(&raw) || used.contains(&still) {
                continue;
            }
            pairs.insert(raw, still);
            used.extend([raw, still]);
        }
    }

    pairs
}

pub(crate) fn group_media_paths<'a>(
    paths: &'a [&'a Path],
    group_raw_jpeg_pairs: bool,
    trust_unique_name: bool,
) -> impl Iterator<Item = (&'a Path, Option<&'a Path>)> + 'a {
    let mut by_folder = HashMap::<_, Vec<_>>::new();
    for (index, path) in paths.iter().enumerate() {
        by_folder.entry(path.parent()).or_default().push((index, *path));
    }
    let mut pairs = HashMap::new();
    for folder in by_folder.values().filter(|folder| folder.len() > 1) {
        let local_paths = folder.iter().map(|(_, path)| *path).collect::<Vec<_>>();
        pairs.extend(detect_media_pairs(&local_paths, group_raw_jpeg_pairs, trust_unique_name)
            .into_iter().map(|(primary, companion)| (folder[primary].0, folder[companion].0)));
    }
    let companions = pairs.values().copied().collect::<HashSet<_>>();
    paths.iter().enumerate().filter_map(move |(index, &primary)| {
        (!companions.contains(&index))
            .then(|| (primary, pairs.get(&index).map(|&other| paths[other])))
    })
}

pub(crate) fn media_destination_stems(folder: &Path) -> Result<HashSet<String>, String> {
    fs::read_dir(folder).map_err(|error| error.to_string())?
        .map(|entry| entry.map(|entry| entry.path().file_stem()
            .map(|stem| stem.to_string_lossy().to_ascii_lowercase())))
        .collect::<std::io::Result<Vec<_>>>().map(|stems| stems.into_iter().flatten().collect())
        .map_err(|error| error.to_string())
}

fn copy_media_pair(
    primary: &Path,
    companion: &Path,
    folder: &Path,
    occupied_stems: &mut HashSet<String>,
    xmp_cache: &mut crate::metadata::files::Cache,
) -> Result<[PathBuf; 2], String> {
    use crate::metadata::apple_sidecar::sibling_candidate_path;
    let base = folder.join(primary.file_name().ok_or("Invalid clipboard file name")?);
    let companion_extension = companion.extension().ok_or("Invalid clipboard companion extension")?;
    for index in 0..10_000 {
        let target = sibling_candidate_path(&base, index);
        let stem = target.file_stem().ok_or("Invalid clipboard target name")?
            .to_string_lossy().to_ascii_lowercase();
        if occupied_stems.contains(&stem) { continue; }
        let companion_target = target.with_extension(companion_extension);
        if !xmp_cache.conflicts([
            (primary, target.as_path()),
            (companion, companion_target.as_path()),
        ])?.is_empty() {
            continue;
        }
        match t_utils::copy_import_file_to(primary, &target) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.to_string()),
        }
        match t_utils::copy_import_file_to(companion, &companion_target) {
            Ok(()) => {
                xmp_cache.record(&target, &[]);
                xmp_cache.record(&companion_target, &[]);
                occupied_stems.insert(stem);
                return Ok([target, companion_target]);
            }

            Err(error) => {
                fs::remove_file(&target).map_err(|cleanup| format!("{error}. Cleanup failed ({cleanup})"))?;
                if error.kind() != std::io::ErrorKind::AlreadyExists {
                    return Err(error.to_string());
                }
            }
        }
    }
    Err("Failed to reserve a shared filename for the clipboard pair".into())
}

pub(crate) struct ImportedMediaPair {
    pub(crate) paths: [PathBuf; 2],
    pub(crate) files: Vec<AFile>,
    xmp: Option<crate::metadata::files::Guard>,
}

impl ImportedMediaPair {
    pub(crate) fn commit(self) -> Vec<AFile> {
        if let Some(xmp) = self.xmp {
            xmp.commit();
        }
        self.files
    }

    pub(crate) fn rollback(self) {
        let ids = self.files.iter().filter_map(|file| file.id).collect::<Vec<_>>();
        if let Err(error) = AFile::batch_delete(&ids) {
            eprintln!("Failed to roll back imported media records: {error}");
        }
        for path in &self.paths {
            if let Err(error) = fs::remove_file(path)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                eprintln!("Failed to roll back imported media {}: {error}", path.display());
            }
        }
    }
}

fn remember_destination_stem(file: &AFile, occupied_stems: &mut HashSet<String>) {
    if let Some(stem) = Path::new(&file.name).file_stem() {
        occupied_stems.insert(stem.to_string_lossy().to_ascii_lowercase());
    }
}

pub(crate) fn import_media_pair(
    primary: &Path,
    companion: &Path,
    folder_id: i64,
    folder_path: &str,
    occupied_stems: &mut HashSet<String>,
) -> Result<ImportedMediaPair, String> {
    let mut xmp_cache = crate::metadata::files::Cache::default();
    let paths = copy_media_pair(primary, companion, Path::new(folder_path), occupied_stems, &mut xmp_cache)?;
    let xmp = match crate::metadata::files::Guard::with_cache(
        [primary, companion].into_iter().zip(paths.iter().map(PathBuf::as_path)),
        crate::metadata::files::Operation::Copy,
        &mut xmp_cache,
    ) {
        Ok(guard) => Some(guard),
        Err(error) => {
            for path in &paths {
                let _ = fs::remove_file(path);
            }
            return Err(error);
        }
    };
    let mut pair = ImportedMediaPair { paths, files: Vec::with_capacity(2), xmp };
    for path in &pair.paths {
        match index_clipboard_file(&path.to_string_lossy(), folder_id) {
            Ok(file) => pair.files.push(file),
            Err(error) => {
                pair.rollback();
                return Err(error);
            }
        }
    }
    Ok(pair)
}

pub(crate) fn import_clipboard_paths(
    paths: impl IntoIterator<Item = impl AsRef<Path>>,
    folder_id: i64,
    folder_path: &str,
    group_raw_jpeg_pairs: bool,
) -> Result<Vec<AFile>, String> {
    let mut seen = HashSet::new();
    let paths = paths.into_iter().filter_map(|path| {
        let path = path.as_ref();
        path.to_str().and_then(t_utils::get_file_type)?;
        seen.insert(path.to_path_buf()).then(|| path.to_path_buf())
    }).collect::<Vec<_>>();
    let paths = paths.iter().map(PathBuf::as_path).collect::<Vec<_>>();
    let groups = group_media_paths(&paths, group_raw_jpeg_pairs, false).collect::<Vec<_>>();
    let mut occupied_stems = if groups.len() == paths.len() {
        HashSet::new()
    } else {
        media_destination_stems(Path::new(folder_path))?
    };
    let mut imported = Vec::new();
    let mut file_error = None;
    let mut pair_error = None;
    for (path, companion) in groups {
        if let Some(companion) = companion {
            match import_media_pair(path, companion, folder_id, folder_path, &mut occupied_stems) {
                Ok(pair) => imported.extend(pair.commit()),
                Err(error) => { pair_error.get_or_insert(error); }
            }
        } else if path.is_file() {
            match import_single_file(&path.to_string_lossy(), folder_id, folder_path) {
                Ok(file) => {
                    remember_destination_stem(&file, &mut occupied_stems);
                    imported.push(file);
                }
                Err(error) => { file_error.get_or_insert(error); }
            }
        }
    }
    if !imported.is_empty() {
        reconcile_imported_media_pairs(folder_id, &imported, group_raw_jpeg_pairs)?;
    }
    if let Some(error) = pair_error {
        return Err(format!("clipboard_pair_failed: {error}"));
    }
    if imported.is_empty() {
        return file_error.map_or_else(|| Ok(Vec::new()), Err);
    }
    Ok(imported)
}

pub(crate) fn reconcile_imported_media_pairs<'a>(
    folder_id: i64,
    files: impl IntoIterator<Item = &'a AFile>,
    group_raw_jpeg_pairs: bool,
) -> Result<(), String> {
    let affected_names = files.into_iter().map(|file| file.name.clone()).collect();
    AFile::pair_live_photos_in_folder(folder_id, &affected_names, false)?;
    t_utils::reconcile_raw_pairs_in_folder(folder_id, group_raw_jpeg_pairs)?;
    Ok(())
}

#[cfg(test)]
mod clipboard_pair_tests {
    use super::*;

    #[derive(Deserialize)]
    struct MediaPairCase {
        name: String,
        files: Vec<String>,
        group_raw_pairs: bool,
        groups: Vec<Vec<usize>>,
    }

    #[test]
    #[ignore = "run with the external media pair sample suite"]
    fn external_media_pair_samples() {
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let _runtime = runtime.enter();
        let cases = std::env::var_os("LAP_MEDIA_PAIR_CASES").expect("missing media pair cases");
        let samples = std::env::var_os("LAP_MEDIA_PAIR_SAMPLES").expect("missing media pair samples");
        let cases: Vec<MediaPairCase> = serde_json::from_slice(&fs::read(cases).unwrap()).unwrap();
        assert!(!cases.is_empty());

        for case in cases {
            let paths = case.files.iter().map(|file| Path::new(&samples).join(file)).collect::<Vec<_>>();
            let paths = paths.iter().map(PathBuf::as_path).collect::<Vec<_>>();
            let expected = case.groups.iter().map(|group| {
                (paths[group[0]], group.get(1).map(|&index| paths[index]))
            }).collect::<Vec<_>>();
            let actual = group_media_paths(&paths, case.group_raw_pairs, false).collect::<Vec<_>>();
            assert_eq!(actual, expected, "{}", case.name);

            for (primary, companion) in actual {
                let Some(companion) = companion else { continue; };
                let target = std::env::temp_dir().join(format!("lap-media-pair-{}", uuid::Uuid::new_v4()));
                fs::create_dir(&target).unwrap();
                let conflict = target.join(primary.file_name().unwrap())
                    .with_extension(companion.extension().unwrap());
                fs::write(&conflict, b"existing file").unwrap();
                let mut stems = media_destination_stems(&target).unwrap();
                let mut xmp_cache = crate::metadata::files::Cache::default();
                let [copied_primary, copied_companion] =
                    copy_media_pair(primary, companion, &target, &mut stems, &mut xmp_cache).unwrap();
                assert_eq!(copied_primary.file_stem(), copied_companion.file_stem(), "{}", case.name);
                assert_eq!(fs::read(&conflict).unwrap(), b"existing file", "{}", case.name);
                assert_eq!(fs::read(copied_primary).unwrap(), fs::read(primary).unwrap(), "{}", case.name);
                assert_eq!(fs::read(copied_companion).unwrap(), fs::read(companion).unwrap(), "{}", case.name);
                if companion.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("mov")) {
                    let image = target.join(primary.file_name().unwrap());
                    let matching = target.join(format!("{}_HEVC.MOV", primary.file_stem().unwrap().to_string_lossy()));
                    fs::copy(primary, &image).unwrap();
                    fs::copy(companion, &matching).unwrap();
                    assert_eq!(
                        group_media_paths(&[&image, &conflict, &matching], false, false).collect::<Vec<_>>(),
                        [(image.as_path(), Some(matching.as_path())), (conflict.as_path(), None)],
                        "{} with a competing MOV", case.name,
                    );
                }
                fs::remove_dir_all(target).unwrap();
            }
        }
    }

    #[test]
    fn clipboard_pair_detection_handles_order_ambiguity_and_disabled_grouping() {
        let root = std::env::temp_dir().join(format!("lap-clipboard-detect-{}", uuid::Uuid::new_v4()));
        let first = root.join("first");
        let second = root.join("second");
        fs::create_dir_all(&first).unwrap();
        fs::create_dir_all(&second).unwrap();
        let raw = first.join("A.NEF");
        let jpeg = first.join("A.JPG");
        fs::write(&raw, b"raw").unwrap();
        fs::write(&jpeg, b"jpeg").unwrap();

        let forward = [raw.as_path(), jpeg.as_path()];
        let backward = [jpeg.as_path(), raw.as_path()];
        assert_eq!(detect_media_pairs(&forward, true, false), HashMap::from([(0, 1)]));
        assert_eq!(detect_media_pairs(&backward, true, false), HashMap::from([(1, 0)]));
        assert!(detect_media_pairs(&forward, false, false).is_empty());

        let ambiguous_raw = first.join("B.NEF");
        let ambiguous_dng = first.join("B.DNG");
        let ambiguous_jpeg = first.join("B.JPG");
        for path in [&ambiguous_raw, &ambiguous_dng, &ambiguous_jpeg] {
            fs::write(path, b"file").unwrap();
        }
        assert!(detect_media_pairs(
            &[ambiguous_raw.as_path(), ambiguous_dng.as_path(), ambiguous_jpeg.as_path()],
            true,
            false,
        ).is_empty());

        let other_jpeg = second.join("A.JPG");
        fs::write(&other_jpeg, b"jpeg").unwrap();
        assert!(detect_media_pairs(&[raw.as_path(), other_jpeg.as_path()], true, false).is_empty());

        let live_image = first.join("C.HEIC");
        let live_movie = first.join("C.MOV");
        fs::write(&live_image, b"heic").unwrap();
        fs::write(&live_movie, b"mov").unwrap();
        assert!(detect_media_pairs(&[live_image.as_path(), live_movie.as_path()], true, false).is_empty());
        assert_eq!(
            detect_media_pairs(&[live_image.as_path(), live_movie.as_path()], true, true),
            HashMap::from([(0, 1)]),
        );

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn group_media_paths_pairs_same_stem_in_the_same_folder() {
        let root = std::env::temp_dir().join(format!("lap-group-media-{}", uuid::Uuid::new_v4()));
        let folder = root.join("photos");
        let other = root.join("other");
        fs::create_dir_all(&folder).unwrap();
        fs::create_dir_all(&other).unwrap();
        let raw = folder.join("A.NEF");
        let jpeg = folder.join("A.JPG");
        let standalone = folder.join("B.JPG");
        let other_jpeg = other.join("A.JPG");
        for path in [&raw, &jpeg, &standalone, &other_jpeg] {
            fs::write(path, b"file").unwrap();
        }

        let paths = [raw.as_path(), jpeg.as_path(), standalone.as_path(), other_jpeg.as_path()];
        assert_eq!(
            group_media_paths(&paths, true, false).collect::<Vec<_>>(),
            [
                (raw.as_path(), Some(jpeg.as_path())),
                (standalone.as_path(), None),
                (other_jpeg.as_path(), None),
            ]
        );
        assert_eq!(
            group_media_paths(&paths, false, false).collect::<Vec<_>>(),
            [
                (raw.as_path(), None),
                (jpeg.as_path(), None),
                (standalone.as_path(), None),
                (other_jpeg.as_path(), None),
            ]
        );

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rolling_back_an_imported_pair_removes_both_destination_files() {
        let root = std::env::temp_dir().join(format!("lap-pair-rollback-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let paths = [root.join("A.HEIC"), root.join("A.MOV")];
        for path in &paths {
            fs::write(path, b"media").unwrap();
        }
        ImportedMediaPair { paths: paths.clone(), files: Vec::new(), xmp: None }.rollback();
        assert!(paths.iter().all(|path| !path.exists()));
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn clipboard_pair_keeps_a_shared_stem_and_rolls_back_a_failed_copy() {
        let root = std::env::temp_dir().join(format!("lap-clipboard-pair-{}", uuid::Uuid::new_v4()));
        let target = root.join("target");
        fs::create_dir_all(&target).unwrap();
        let primary = root.join("A.NEF");
        let companion = root.join("A.JPG");
        fs::write(&primary, b"raw").unwrap();
        fs::write(&companion, b"jpeg").unwrap();
        fs::write(target.join("A.NEF.xmp"), b"existing XMP").unwrap();

        let mut occupied_stems = media_destination_stems(&target).unwrap();
        let mut xmp_cache = crate::metadata::files::Cache::default();
        let [raw, jpeg] = copy_media_pair(&primary, &companion, &target, &mut occupied_stems, &mut xmp_cache).unwrap();
        assert_eq!(raw, target.join("A(1).NEF"));
        assert_eq!(jpeg, target.join("A(1).JPG"));
        assert_eq!(fs::read(target.join("A.NEF.xmp")).unwrap(), b"existing XMP");
        assert_eq!(fs::read(jpeg).unwrap(), b"jpeg");

        fs::remove_file(&companion).unwrap();
        assert!(copy_media_pair(&primary, &companion, &target, &mut occupied_stems, &mut xmp_cache).is_err());
        assert_eq!(fs::read_dir(&target).unwrap().count(), 3);
        fs::remove_dir_all(root).unwrap();
    }
}

#[tauri::command]
pub async fn has_importable_clipboard(_app_handle: tauri::AppHandle) -> bool {
    #[cfg(target_os = "linux")]
    {
        let Ok(clipboard_data) = crate::t_pasteboard::get_clipboard_import_data(&_app_handle).await
        else {
            return false;
        };

        if clipboard_data.file_paths.iter().any(|path| {
            std::path::Path::new(path).is_file() && t_utils::get_file_type(path).is_some()
        }) {
            return true;
        }

        if clipboard_data.png.is_some() {
            return true;
        }
    }

    let Ok(mut clipboard) = arboard::Clipboard::new() else {
        return false;
    };

    if let Ok(file_paths) = clipboard.get().file_list() {
        if file_paths
            .iter()
            .any(|path| path.is_file() && path.to_str().and_then(t_utils::get_file_type).is_some())
        {
            return true;
        }
    }

    clipboard.get_image().is_ok()
}

/// Import copied image files while preserving their original format and
/// metadata. Fall back to a PNG only when the clipboard contains pixels
/// without a backing file, such as a screenshot.
#[tauri::command]
pub async fn import_clipboard(
    _app_handle: tauri::AppHandle,
    folder_id: i64,
    folder_path: &str,
    group_raw_jpeg_pairs: bool,
) -> Result<Vec<AFile>, String> {
    #[cfg(target_os = "linux")]
    {
        let clipboard_data = crate::t_pasteboard::get_clipboard_import_data(&_app_handle).await?;
        if !clipboard_data.file_paths.is_empty() {
            match import_clipboard_paths(
                &clipboard_data.file_paths, folder_id, folder_path, group_raw_jpeg_pairs,
            ) {
                Ok(files) if !files.is_empty() || clipboard_data.png.is_none() => return Ok(files),
                Err(error) if clipboard_data.png.is_none() || error.starts_with("clipboard_pair_failed:") => {
                    return Err(error);
                }
                _ => {}
            }
        }

        if let Some(png) = clipboard_data.png {
            let new_path = t_utils::save_bytes_to_folder(&png, "image/png", folder_path)
                .ok_or_else(|| "Failed to save clipboard image".to_string())?;
            let file_type = t_utils::get_file_type(&new_path).ok_or_else(|| {
                let _ = std::fs::remove_file(&new_path);
                format!("Unsupported file type: {}", new_path)
            })?;
            let now = chrono::Utc::now().timestamp_millis();
            return match AFile::add_to_db(folder_id, &new_path, file_type, now) {
                Ok((file, _)) => Ok(vec![file]),
                Err(error) => {
                    let _ = std::fs::remove_file(&new_path);
                    Err(error)
                }
            };
        }

    }

    let mut clipboard =
        arboard::Clipboard::new().map_err(|e| format!("Failed to open clipboard: {}", e))?;
    if let Ok(file_paths) = clipboard.get().file_list() {
        if !file_paths.is_empty() {
            return import_clipboard_paths(file_paths, folder_id, folder_path, group_raw_jpeg_pairs);
        }
    }

    let clipboard_image = match clipboard.get_image() {
        Ok(image) => image,
        Err(arboard::Error::ContentNotAvailable) => return Ok(Vec::new()),
        Err(error) => return Err(format!("Failed to read clipboard image: {}", error)),
    };
    let width = u32::try_from(clipboard_image.width)
        .map_err(|_| "Clipboard image width is too large".to_string())?;
    let height = u32::try_from(clipboard_image.height)
        .map_err(|_| "Clipboard image height is too large".to_string())?;
    let rgba = image::RgbaImage::from_raw(width, height, clipboard_image.bytes.into_owned())
        .ok_or_else(|| "Clipboard image data is invalid".to_string())?;

    let mut bytes = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(rgba)
        .write_to(&mut bytes, image::ImageFormat::Png)
        .map_err(|e| format!("Failed to encode clipboard image: {}", e))?;
    let new_path = t_utils::save_bytes_to_folder(bytes.get_ref(), "image/png", folder_path)
        .ok_or_else(|| "Failed to save clipboard image".to_string())?;
    let file_type = t_utils::get_file_type(&new_path).ok_or_else(|| {
        let _ = std::fs::remove_file(&new_path);
        format!("Unsupported file type: {}", new_path)
    })?;
    let now = chrono::Utc::now().timestamp_millis();
    match AFile::add_to_db(folder_id, &new_path, file_type, now) {
        Ok((file, _)) => Ok(vec![file]),
        Err(error) => {
            let _ = std::fs::remove_file(&new_path);
            Err(error)
        }
    }
}

/// delete a file
#[tauri::command]
pub async fn delete_file(library_id:String,file_id:i64,file_path:String,group_raw_pairs:bool)->Result<BatchDeleteResult,String>{
    let _ = group_raw_pairs;
    tauri::async_runtime::spawn_blocking(move||crate::t_media_lifecycle::move_to_recently_deleted(vec![BatchDeleteFile{file_id,file_path}],Some(&library_id),false)).await.map_err(|e|e.to_string())?
}

/// Delete an active original permanently, only after explicit frontend confirmation.
#[tauri::command]
pub async fn delete_file_permanently(library_id:String,file_id:i64,file_path:String,group_raw_pairs:bool)->Result<BatchDeleteResult,String>{
    tauri::async_runtime::spawn_blocking(move||{
        let _library=FILE_REFRESH_LIBRARY_LOCK.write().map_err(|e|e.to_string())?;
        if t_config::current_library_id()?!=library_id{return Err("Library changed; deletion stopped".into());}
        crate::t_media_lifecycle::validate_original(file_id,&file_path,false)?;
        delete_file_group(file_id,&file_path,true,group_raw_pairs)
    }).await.map_err(|e|e.to_string())?
}

fn delete_file_group(
    file_id: i64,
    file_path: &str,
    permanently: bool,
    group_raw_pairs: bool,
) -> Result<BatchDeleteResult, String> {
    let _media_mutation = crate::t_media_lifecycle::try_mutation_guard()?;
    let delete = if permanently { t_utils::delete_file_permanently } else { t_utils::trash_path };
    delete_file_group_with(file_id, file_path, permanently, group_raw_pairs, delete)
}

pub(crate) fn delete_file_group_with(
    file_id: i64,
    file_path: &str,
    permanently: bool,
    group_raw_pairs: bool,
    delete: impl Fn(&str) -> Result<(), String>,
) -> Result<BatchDeleteResult, String> {
    // Fork lifecycle validation: never delete a file whose original is managed
    // by the private area or the recovery area. Existing component grouping
    // already includes RAW/JPEG and Live Photo companions.
    let _ = group_raw_pairs;
    let component_files = AFile::live_photo_component_files(file_id)?;
    for component in &component_files {
        if let Some(path) = component.file_path.as_deref()
            && !t_utils::file_accessible(path)
        {
            return Err(format!("original_unavailable: {path}"));
        }
    }
    let mut deleted_file_ids = Vec::with_capacity(component_files.len() + 1);
    let mut delete_errors = Vec::new();

    if let Err(error) = delete(file_path) {
        if permanently {
            return Err(error);
        }
        return Ok(BatchDeleteResult {
            failed_count: 1,
            deleted_file_ids: Vec::new(),
            trash_failed_file_ids: vec![file_id],
        });
    }
    deleted_file_ids.push(file_id);

    for component in &component_files {
        if let Some(path) = component.file_path.as_deref() {
            match delete(path) {
                Ok(_) => {
                    if let Some(id) = component.id {
                        deleted_file_ids.push(id);
                    }
                }
                Err(error) => delete_errors.push(format!(
                    "Failed to delete paired media '{}': {}",
                    path, error
                )),
            }
        }
    }

    if let Err(error) = delete_apple_aae_sidecars(file_path, permanently) {
        delete_errors.push(format!("Failed to delete Apple sidecar: {}", error));
    }

    if let Err(error) = crate::metadata::files::delete_orphans(
        std::iter::once(Path::new(file_path))
            .chain(component_files.iter()
                .filter(|file| file.id.is_some_and(|id| deleted_file_ids.contains(&id)))
                .filter_map(|file| file.file_path.as_deref().map(Path::new))), permanently,
    ) { delete_errors.push(error); }

    AFile::batch_delete(&deleted_file_ids)
        .map_err(|e| format!("Error while deleting removed files from DB: {}", e))?;

    let failed_count = usize::from(!delete_errors.is_empty());
    for error in delete_errors {
        eprintln!("{}", error);
    }
    Ok(BatchDeleteResult {
        failed_count,
        deleted_file_ids,
        trash_failed_file_ids: Vec::new(),
    })
}

/// delete a file from db
#[tauri::command]
pub fn delete_db_file(file_id: i64) -> Result<usize, String> {
    let _media_mutation = crate::t_media_lifecycle::try_mutation_guard()?;
    // delete the file from db
    AFile::delete(file_id).map_err(|e| format!("Error while deleting file from DB: {}", e))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchDeleteFile {
    pub file_id: i64,
    pub file_path: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchDeleteResult {
    pub deleted_file_ids: Vec<i64>,
    pub failed_count: usize,
    pub trash_failed_file_ids: Vec<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RawPairDeleteScope {
    Both,
    Raw,
    Companion,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileDeleteSelection {
    library_id: String,
    scope: RawPairDeleteScope,
    companions: Vec<Option<BatchDeleteFile>>,
}

#[tauri::command]
pub async fn batch_delete_files(
    library_id:String,
    files: Vec<BatchDeleteFile>,
    permanently: bool,
    group_raw_pairs: bool,
    selection: Option<FileDeleteSelection>,
) -> Result<BatchDeleteResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if let Some(selection) = selection {
            return with_current_library(&selection.library_id, || {
                delete_selected_files(files, permanently, &selection, group_raw_pairs)
            });
        }
        if !permanently{return crate::t_media_lifecycle::move_to_recently_deleted(files,Some(&library_id),false);}
        let _library=FILE_REFRESH_LIBRARY_LOCK.write().map_err(|e|e.to_string())?;
        if t_config::current_library_id()?!=library_id{return Err("Library changed; deletion stopped".into());}
        delete_files_grouped(files, permanently, group_raw_pairs)
    })
        .await
        .map_err(|e| format!("Failed to run batch delete: {}", e))?
}

fn delete_selected_files(
    files: Vec<BatchDeleteFile>,
    permanently: bool,
    selection: &FileDeleteSelection,
    group_raw_pairs: bool,
) -> Result<BatchDeleteResult, String> {
    if files.len() != selection.companions.len() {
        return Err("RAW pair selection changed".into());
    }
    let ids = files.iter().map(|file| file.file_id)
        .chain(selection.companions.iter().flatten().map(|file| file.file_id))
        .collect::<Vec<_>>();
    if ids.iter().copied().collect::<HashSet<_>>().len() != ids.len() {
        return Err("RAW pair selection changed".into());
    }
    let catalog = AFile::get_files_by_ids(&ids)?.into_iter()
        .filter_map(|file| Some((file.id?, file)))
        .collect::<HashMap<_, _>>();
    delete_selected_file_targets(files, permanently, selection, &catalog, group_raw_pairs)
}

fn has_other_media_owner(sidecar: &Path) -> bool {
    let Some(parent) = sidecar.parent() else { return false };
    let Some(stem) = sidecar.file_stem().and_then(|value| value.to_str()) else { return false };
    let Ok(entries) = fs::read_dir(parent) else { return false };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            continue;
        }
        if path.extension().is_some_and(|extension| {
            extension.eq_ignore_ascii_case("aae") || extension.eq_ignore_ascii_case("xmp")
        }) {
            continue;
        }
        let name_matches = path.file_name().and_then(|value| value.to_str())
            .is_some_and(|value| value.eq_ignore_ascii_case(stem));
        let stem_matches = path.file_stem().and_then(|value| value.to_str())
            .is_some_and(|value| value.eq_ignore_ascii_case(stem));
        if name_matches || stem_matches {
            return true;
        }
    }
    parent.to_str().is_some_and(|folder| {
        AFile::has_other_media_owner(folder, stem).unwrap_or(true)
    })
}

fn delete_unowned_aae<'a>(
    removed: impl IntoIterator<Item = &'a str>,
    protected: &[PathBuf],
    permanently: bool,
) -> usize {
    let protected: HashSet<_> = protected.iter().filter_map(|path| path.to_str())
        .flat_map(apple_aae_sidecar_paths).collect();
    let delete = if permanently { t_utils::delete_file_permanently } else { t_utils::trash_path };
    let mut seen = HashSet::new();
    let mut failed = 0;
    for sidecar in removed.into_iter().flat_map(apple_aae_sidecar_paths) {
        let Some(path) = sidecar.to_str() else { continue };
        if protected.contains(&sidecar) || !seen.insert(path.to_ascii_lowercase())
            || has_other_media_owner(&sidecar)
        {
            continue;
        }
        if let Err(error) = delete(path) {
            failed += 1;
            eprintln!("Failed to delete Apple sidecar: {error}");
        }
    }
    failed
}

fn delete_selected_file_targets(
    files: Vec<BatchDeleteFile>,
    permanently: bool,
    selection: &FileDeleteSelection,
    catalog: &HashMap<i64, AFile>,
    group_raw_pairs: bool,
) -> Result<BatchDeleteResult, String> {
    let mut targets = Vec::new();
    let mut owners = Vec::new();
    let mut raw_pairs = Vec::new();
    let mut protected_media = Vec::new();
    for (file, paired_file) in files.into_iter().zip(&selection.companions) {
        let Some(primary) = catalog.get(&file.file_id) else {
            return Err("File deletion selection changed".into());
        };
        if primary.file_path.as_deref() != Some(file.file_path.as_str()) {
            return Err("File deletion selection changed".into());
        }
        let primary_id = file.file_id;
        let primary_path = file.file_path.clone();
        owners.push((primary_id, primary_path.clone()));
        let Some(companion) = paired_file else {
            targets.push(file);
            continue;
        };
        let raw_pair = primary.media_subtype.as_deref() == Some("raw_jpeg_pair");
        let Some(related) = catalog.get(&companion.file_id) else {
            return Err("File deletion selection changed".into());
        };
        if primary.live_photo_video_id != Some(companion.file_id)
            || !(if raw_pair { group_raw_pairs } else { primary.media_subtype.as_deref() == Some("live_photo") })
            || related.file_path.as_deref() != Some(companion.file_path.as_str())
            || (raw_pair && related.media_subtype.as_deref() == Some("live_photo"))
        {
            return Err("File deletion selection changed".into());
        }
        owners.push((companion.file_id, companion.file_path.clone()));
        if !raw_pair || !matches!(selection.scope, RawPairDeleteScope::Companion) {
            targets.push(file);
        }
        if !raw_pair || !matches!(selection.scope, RawPairDeleteScope::Raw) {
            targets.push(BatchDeleteFile { file_id: companion.file_id, file_path: companion.file_path.clone() });
        }
        if raw_pair {
            raw_pairs.push((primary_id, companion.file_id));
            match selection.scope {
                RawPairDeleteScope::Raw => protected_media.push(PathBuf::from(&companion.file_path)),
                RawPairDeleteScope::Companion => protected_media.push(PathBuf::from(primary_path)),
                RawPairDeleteScope::Both => {}
            }
        }
    }

    let target_ids: HashSet<i64> = targets.iter().map(|target| target.file_id).collect();
    for (primary_id, primary_path, companion_id) in AFile::primary_files_for_companions(
        &target_ids.iter().copied().collect::<Vec<_>>(),
    )? {
        if !target_ids.contains(&primary_id) {
            protected_media.push(PathBuf::from(primary_path));
            raw_pairs.push((primary_id, companion_id));
        }
    }
    let mut result = delete_resolved_files(
        targets, permanently, false, Some(HashMap::new()), false,
    )?;
    let deleted = result.deleted_file_ids.iter().copied().collect::<HashSet<_>>();
    let mut retained = protected_media;
    let mut removed = Vec::new();
    for (id, path) in &owners {
        if deleted.contains(id) {
            removed.push(path.as_str());
        } else {
            retained.push(PathBuf::from(path));
        }
    }
    if let Err(error) = crate::metadata::files::delete_orphans_protected(
        removed.iter().copied().map(Path::new), &retained, permanently,
    ) {
        result.failed_count += 1;
        eprintln!("Failed to delete XMP sidecars: {error}");
    }
    for (raw_id, companion_id) in raw_pairs {
        if deleted.contains(&companion_id) && !deleted.contains(&raw_id) {
            if let Err(error) = AThumb::delete(raw_id) {
                eprintln!("Failed to invalidate RAW thumbnail: {error}");
            }
        }
    }
    result.failed_count += delete_unowned_aae(removed, &retained, permanently);
    Ok(result)
}

#[cfg(test)]
mod raw_pair_delete_tests {
    use super::*;

    // The delete preflight loads catalog rows through the shared base query, so the
    // fixture needs the columns that query reads (including the location subquery).
    const FIXTURE_SCHEMA: &str = "
        CREATE TABLE albums(id INTEGER PRIMARY KEY, name TEXT, path TEXT, file_types INTEGER, small_image_filter INTEGER, excluded_folders TEXT);
        INSERT INTO albums VALUES(1,'Fixtures','/fixtures',7,0,'[]');
        CREATE TABLE afolders(id INTEGER PRIMARY KEY, album_id INTEGER, path TEXT);
        INSERT INTO afolders VALUES(1,1,'/fixtures');
        CREATE TABLE afiles(
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            folder_id INTEGER NOT NULL,
            name TEXT NOT NULL,
            title TEXT,
            title_sort_key TEXT,
            view_count INTEGER NOT NULL DEFAULT 0,
            last_viewed_at INTEGER,
            name_pinyin TEXT,
            size INTEGER NOT NULL,
            file_type INTEGER,
            format_label TEXT,
            created_at INTEGER,
            modified_at INTEGER,
            inode INTEGER,
            taken_date INTEGER,
            width INTEGER,
            height INTEGER,
            duration INTEGER,
            icc_profile TEXT,
            color_space TEXT,
            bit_depth INTEGER,
            is_favorite INTEGER,
            rating INTEGER NOT NULL DEFAULT 0,
            culling_flag INTEGER NOT NULL DEFAULT 0,
            rotate INTEGER,
            comments TEXT,
            has_tags INTEGER,
            has_faces INTEGER DEFAULT 0,
            e_make TEXT,
            e_model TEXT,
            e_lens_make TEXT,
            e_lens_model TEXT,
            e_date_time TEXT,
            e_exposure_bias TEXT,
            e_exposure_time TEXT,
            e_f_number TEXT,
            e_focal_length TEXT,
            e_iso_speed TEXT,
            e_flash TEXT,
            e_orientation INTEGER,
            e_title TEXT,
            e_headline TEXT,
            e_description TEXT,
            e_artist TEXT,
            e_copyright TEXT,
            e_software TEXT,
            gps_latitude REAL,
            gps_longitude REAL,
            gps_altitude REAL,
            geo_name TEXT,
            geo_admin1 TEXT,
            geo_admin2 TEXT,
            geo_cc TEXT,
            embeds BLOB,
            last_scan_time INTEGER DEFAULT 0,
            content_identifier TEXT,
            media_subtype TEXT,
            live_photo_video_id INTEGER,
            motion_photo_offset INTEGER,
            cloud_only INTEGER NOT NULL DEFAULT 0,
            metadata_pending INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE athumbs(file_id INTEGER PRIMARY KEY);
        CREATE TABLE media_states(file_id INTEGER PRIMARY KEY, hidden INTEGER NOT NULL DEFAULT 0, deleted_at INTEGER, trash_group TEXT, original_name TEXT, visibility_group TEXT);
        CREATE TABLE acollections_files(collection_id INTEGER, file_id INTEGER);
        CREATE TABLE file_locations(file_id INTEGER PRIMARY KEY, latitude REAL, longitude REAL, address_json TEXT);
    ";

    #[test]
    fn raw_pair_scope_only_removes_selected_files_and_orphaned_sidecars() {
        for (scope, expected) in [
            (RawPairDeleteScope::Raw, &[1, 3][..]),
            (RawPairDeleteScope::Companion, &[2, 3][..]),
            (RawPairDeleteScope::Both, &[1, 2, 3][..]),
        ] {
            assert_pair_deletion(scope, expected);
        }
    }

    fn assert_pair_deletion(scope: RawPairDeleteScope, expected: &[i64]) {
        struct TestLibrary(std::path::PathBuf);
        impl Drop for TestLibrary {
            fn drop(&mut self) {
                crate::t_sqlite::TEST_DB_PATH.with(|path| path.replace(None));
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let library = TestLibrary(std::env::temp_dir().join(format!("lap-raw-pair-delete-{unique}")));
        std::fs::create_dir(&library.0).unwrap();
        let write = |name: &str| {
            let path = library.0.join(name);
            std::fs::write(&path, b"fixture").unwrap();
            path.to_str().unwrap().to_owned()
        };
        crate::t_sqlite::TEST_DB_PATH.with(|path| path.replace(Some(library.0.join("catalog.db").to_str().unwrap().into())));
        let conn = crate::t_sqlite::open_conn().unwrap();
        conn.execute_batch(FIXTURE_SCHEMA).unwrap();
        conn.execute(
            "INSERT INTO afiles(id,name,folder_id,size,media_subtype,live_photo_video_id)
             VALUES(1,'image.nef',1,5,'raw_jpeg_pair',2),(2,'image.jpg',1,5,NULL,NULL),(3,'single.jpg',1,5,NULL,NULL)",
            [],
        ).unwrap();
        let raw = write("image.nef");
        let companion = write("image.jpg");
        let single = write("single.jpg");
        let single_xmp = write("single.xmp");
        let single_aae = write("single.aae");
        let xmp = write("image.xmp");
        let aae = write("image.aae");
        let library_path = library.0.to_str().unwrap();
        conn.execute("UPDATE afolders SET path=?1", [library_path]).unwrap();
        conn.execute("UPDATE albums SET path=?1", [library_path]).unwrap();
        let catalog = HashMap::from([
            (1, AFile {
                media_subtype: Some("raw_jpeg_pair".into()),
                live_photo_video_id: Some(2),
                file_path: Some(raw.clone()),
                ..Default::default()
            }),
            (2, AFile { file_path: Some(companion.clone()), ..Default::default() }),
            (3, AFile { file_path: Some(single.clone()), ..Default::default() }),
        ]);
        let result = delete_selected_file_targets(
            vec![
                BatchDeleteFile { file_id: 1, file_path: raw.clone() },
                BatchDeleteFile { file_id: 3, file_path: single.clone() },
            ],
            true,
            &FileDeleteSelection {
                library_id: String::new(),
                scope,
                companions: vec![Some(BatchDeleteFile { file_id: 2, file_path: companion.clone() }), None],
            },
            &catalog,
            true,
        ).unwrap();
        assert_eq!(result.failed_count, 0);
        assert_eq!(result.deleted_file_ids, expected);
        assert_eq!(Path::new(&raw).is_file(), !expected.contains(&1));
        assert_eq!(Path::new(&companion).is_file(), !expected.contains(&2));
        assert!(!Path::new(&single).exists());
        assert!(!Path::new(&single_xmp).exists());
        assert!(!Path::new(&single_aae).exists());
        for path in [xmp, aae] {
            assert_eq!(Path::new(&path).is_file(), expected.len() == 2, "{path}");
        }
        let remaining: Vec<(i64, Option<String>, Option<i64>)> = conn.prepare(
            "SELECT id, media_subtype, live_photo_video_id FROM afiles ORDER BY id",
        ).unwrap().query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).unwrap()
            .collect::<Result<_, _>>().unwrap();
        assert_eq!(remaining, (1..=2).filter(|id| !expected.contains(id))
            .map(|id| (id, None, None)).collect::<Vec<_>>());
    }


    #[test]
    fn shared_aae_is_kept_for_an_unselected_cloud_only_owner() {
        struct TestLibrary(std::path::PathBuf);
        impl Drop for TestLibrary {
            fn drop(&mut self) {
                crate::t_sqlite::TEST_DB_PATH.with(|path| path.replace(None));
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }

        let unique = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let library = TestLibrary(std::env::temp_dir().join(format!("lap-aae-owner-{unique}")));
        std::fs::create_dir(&library.0).unwrap();
        let write = |name: &str| {
            let path = library.0.join(name);
            std::fs::write(&path, b"fixture").unwrap();
            path.to_str().unwrap().to_owned()
        };
        crate::t_sqlite::TEST_DB_PATH.with(|path| path.replace(Some(library.0.join("catalog.db").to_str().unwrap().into())));
        let conn = crate::t_sqlite::open_conn().unwrap();
        conn.execute_batch(FIXTURE_SCHEMA).unwrap();
        conn.execute(
            "INSERT INTO afiles(id,name,folder_id,size,media_subtype,live_photo_video_id)
             VALUES(1,'image.nef',1,5,'raw_jpeg_pair',2),(2,'image.jpg',1,5,NULL,NULL),(4,'image.heic',1,5,NULL,NULL)",
            [],
        ).unwrap();
        conn.execute("UPDATE afolders SET path=?1", [library.0.to_str().unwrap()]).unwrap();
        conn.execute("UPDATE albums SET path=?1", [library.0.to_str().unwrap()]).unwrap();
        let raw = write("image.nef");
        let companion = write("image.jpg");
        // The HEIC row is intentionally cloud-only: no file exists on disk.
        let _other = library.0.join("image.heic");
        let aae = write("image.aae");
        let catalog = HashMap::from([
            (1, AFile { media_subtype: Some("raw_jpeg_pair".into()), live_photo_video_id: Some(2), file_path: Some(raw.clone()), ..Default::default() }),
            (2, AFile { file_path: Some(companion.clone()), ..Default::default() }),
        ]);
        let result = delete_selected_file_targets(
            vec![BatchDeleteFile { file_id: 1, file_path: raw }],
            true,
            &FileDeleteSelection {
                library_id: String::new(),
                scope: RawPairDeleteScope::Both,
                companions: vec![Some(BatchDeleteFile { file_id: 2, file_path: companion })],
            },
            &catalog,
            true,
        ).unwrap();
        assert_eq!(result.deleted_file_ids, vec![1, 2]);
        assert!(Path::new(&aae).is_file());
    }
}

/// Delete files together with their Live Photo and Apple sidecar components.
/// Kept synchronous so other backend workflows can share the same semantics.
pub(crate) fn delete_files_grouped(
    files: Vec<BatchDeleteFile>,
    permanently: bool,
    group_raw_pairs: bool,
) -> Result<BatchDeleteResult, String> {
    delete_files_with_components(files, permanently, group_raw_pairs, None)
}

pub(crate) fn delete_files_with_components(
    files: Vec<BatchDeleteFile>,
    permanently: bool,
    group_raw_pairs: bool,
    resolved_components: Option<HashMap<i64, Vec<(i64, String)>>>,
) -> Result<BatchDeleteResult, String> {
    delete_resolved_files(files, permanently, group_raw_pairs, resolved_components, true)
}

fn delete_resolved_files(
    files: Vec<BatchDeleteFile>,
    permanently: bool,
    group_raw_pairs: bool,
    mut resolved_components: Option<HashMap<i64, Vec<(i64, String)>>>,
    cleanup_sidecars: bool,
) -> Result<BatchDeleteResult, String> {
    if !permanently {
        return crate::t_media_lifecycle::move_to_recently_deleted(files, None, false);
    }
    let _media_mutation = crate::t_media_lifecycle::try_mutation_guard()?;

    struct DeleteGroup {
        primary_id: i64,
        primary_path: String,
        components: Vec<(i64, String)>,
    }

    // Preflight the entire selection before changing disk or catalog entries.
    for file in &files {
        crate::t_media_lifecycle::validate_original(file.file_id, &file.file_path, false)?;
        if !t_utils::file_accessible(&file.file_path) {
            return Err(format!("original_unavailable: {}", file.file_path));
        }
        for component in AFile::live_photo_component_files(file.file_id)? {
            if let Some(path) = component.file_path {
                if !t_utils::file_accessible(&path) {
                    return Err(format!("original_unavailable: {}", path));
                }
            }
        }
    }
    let mut delete_groups = Vec::with_capacity(files.len());
    let mut seen_ids = HashSet::new();
    for file in &files {
        if !seen_ids.insert(file.file_id) {
            continue;
        }
        if !t_utils::file_accessible(&file.file_path) {
            return Err(format!("original_unavailable: {}", file.file_path));
        }
        let components = if let Some(resolved) = &mut resolved_components {
            resolved.remove(&file.file_id).unwrap_or_default()
        } else {
            AFile::grouped_component_files(file.file_id, group_raw_pairs)?
                .into_iter()
                .filter_map(|component| Some((component.id?, component.file_path?)))
                .collect()
        };
        let mut component_targets = Vec::new();
        for (id, path) in components {
            if !t_utils::file_accessible(&path) {
                return Err(format!("original_unavailable: {}", path));
            }
            if seen_ids.insert(id) {
                component_targets.push((id, path));
            }
        }
        delete_groups.push(DeleteGroup {
            primary_id: file.file_id,
            primary_path: file.file_path.clone(),
            components: component_targets,
        });
    }

    let mut deleted_file_ids = Vec::new();
    let mut failed_count = 0usize;
    let mut trash_failed_file_ids = Vec::new();
    for group in &delete_groups {
        let result = if permanently {
            t_utils::delete_file_permanently(&group.primary_path)
        } else {
            t_utils::trash_path(&group.primary_path)
        };
        if result.is_err() {
            failed_count += 1;
            if !permanently {
                trash_failed_file_ids.push(group.primary_id);
            }
            continue;
        }
        deleted_file_ids.push(group.primary_id);
        let mut group_failed = false;

        for (file_id, file_path) in &group.components {
            let result = if permanently {
                t_utils::delete_file_permanently(file_path)
            } else {
                t_utils::trash_path(file_path)
            };
            if result.is_ok() {
                deleted_file_ids.push(*file_id);
            } else {
                group_failed = true;
                eprintln!("Failed to delete paired file: {}", file_path);
            }
        }

        if group_failed {
            failed_count += 1;
        }
    }

    if cleanup_sidecars {
        if let Err(error) = crate::metadata::files::delete_orphans(
            delete_groups.iter().flat_map(|group| std::iter::once(Path::new(&group.primary_path))
                .chain(group.components.iter().map(|(_, path)| Path::new(path)))),
            permanently,
        ) { failed_count += 1; eprintln!("Failed to delete XMP sidecars: {error}"); }
    }

    AFile::batch_delete(&deleted_file_ids)
        .map_err(|e| format!("Error while deleting files from DB: {}", e))?;
    if cleanup_sidecars {
        let deleted_ids: HashSet<_> = deleted_file_ids.iter().copied().collect();
        let removed = delete_groups.iter()
            .flat_map(|group| std::iter::once((group.primary_id, &group.primary_path))
                .chain(group.components.iter().map(|(id, path)| (*id, path))))
            .filter_map(|(id, path)| deleted_ids.contains(&id).then_some(path.as_str()));
        failed_count += delete_unowned_aae(removed, &[], permanently);
    }
    Ok(BatchDeleteResult {
        failed_count,
        deleted_file_ids,
        trash_failed_file_ids,
    })
}

#[tauri::command]
pub fn edit_file_metadata(
    library_id: String,
    file_ids: Vec<i64>,
    changes: std::collections::HashMap<String, String>,
) -> Result<(), String> {
    for field in changes.keys() {
        if !matches!(field.as_str(), "e_title" | "e_headline" | "comments" | "e_artist" | "e_copyright") {
            return Err(format!("Invalid metadata field: {field}"));
        }
    }
    with_current_library(&library_id, || {
        let mut conn = crate::t_sqlite::open_conn()?;
        let tx = conn.transaction().map_err(|e| e.to_string())?;
        for (field, value) in &changes {
            let mut stmt = tx.prepare(&format!("UPDATE afiles SET {field} = ?1 WHERE id = ?2"))
                .map_err(|e| e.to_string())?;
            for id in &file_ids {
                if stmt.execute(rusqlite::params![value, id]).map_err(|e| e.to_string())? != 1 {
                    return Err(format!("File {id} no longer exists"));
                }
            }
        }
        let mask = crate::metadata::schema::EDITABLE_XMP_TEXT.iter()
            .filter(|(column, _, _)| changes.contains_key(*column))
            .fold(0, |mask, (_, _, bit)| mask | bit);
        if mask != 0 {
            let mut stmt = tx.prepare("INSERT INTO axmp_imports(file_id, dirty) VALUES(?1, ?2)
                ON CONFLICT(file_id) DO UPDATE SET dirty=dirty | excluded.dirty")
                .map_err(|e| e.to_string())?;
            for id in &file_ids {
                stmt.execute(rusqlite::params![id, mask]).map_err(|e| e.to_string())?;
            }
        }
        tx.commit().map_err(|e| e.to_string())
    })
}

/// Remove unreferenced thumbnail cache files. When `library_id` is provided,
/// cleans that library's cache; otherwise falls back to the current library.
/// Runs on a blocking thread because it walks the cache directory and issues
/// many small `remove_file` calls — heavy IO must not block the main thread
/// (see project convention: async + spawn_blocking for heavy IO commands).
#[tauri::command]
pub async fn clean_unused_thumbnail_cache(library_id: Option<String>) -> Result<t_sqlite::ThumbnailCacheCleanupResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        AThumb::clean_unused_cache(library_id.as_deref())
    })
    .await
    .map_err(|e| format!("Failed to join clean thumbnail cache task: {}", e))?
}

/// get a file's thumb image, if not exist, create a new one
#[tauri::command]
pub async fn get_file_thumb(
    app_handle: tauri::AppHandle,
    file_id: i64,
    file_path: &str,
    file_type: i64,
    orientation: i32,
    thumbnail_size: u32,
    raw_display_options: RawDisplayOptions,
    force_regenerate: bool,
    thumbnail_seek_percent: Option<u8>,
    album_id: Option<i64>,
) -> Result<Option<AThumb>, String> {
    let album_id = match album_id.filter(|id| *id > 0) {
        Some(id) => id,
        None => AFile::get_file_info(file_id)
            .map_err(|e| format!("Error while getting file info for thumbnail: {}", e))?
            .and_then(|file| file.album_id)
            .unwrap_or(0),
    };
    if let Some(thumb) = AThumb::get_thumb_if_available(
        file_id,
        file_path,
        force_regenerate,
        t_utils::album_accessible(album_id),
    )
    .map_err(|e| format!("Error while getting thumbnail: {}", e))?
    {
        return Ok(Some(thumb));
    }

    AThumb::schedule_background_generation_for_library(
        app_handle,
        file_id,
        file_path.to_string(),
        file_type,
        orientation,
        thumbnail_size,
        raw_display_options,
        album_id,
        force_regenerate,
        thumbnail_seek_percent,
    );

    Ok(None)
}

/// get a file's thumb image by id, if not exist, create a new one in background
#[tauri::command]
pub async fn get_file_thumb_by_id(
    app_handle: tauri::AppHandle,
    file_id: i64,
    thumbnail_size: u32,
    raw_display_options: RawDisplayOptions,
    force_regenerate: bool,
) -> Result<Option<AThumb>, String> {
    let Some(file) = AFile::get_file_info(file_id)
        .map_err(|e| format!("Error while getting file info for thumbnail: {}", e))?
    else {
        return Ok(None);
    };

    let Some(file_path) = file.file_path.clone() else {
        return Ok(None);
    };

    let file_type = file.file_type.unwrap_or(0);
    let orientation = file.e_orientation.unwrap_or(1) as i32;

    if let Some(thumb) = AThumb::get_thumb_if_available(
        file_id,
        &file_path,
        force_regenerate,
        file.album_accessible,
    )
    .map_err(|e| format!("Error while getting thumbnail: {}", e))?
    {
        return Ok(Some(thumb));
    }

    AThumb::schedule_background_generation_for_library(
        app_handle,
        file_id,
        file_path,
        file_type,
        orientation,
        thumbnail_size,
        raw_display_options,
        file.album_id.unwrap_or(0),
        force_regenerate,
        None,
    );

    Ok(None)
}

#[tauri::command]
pub async fn regenerate_thumbnails(app_handle: AppHandle, request: crate::t_thumbnail_rebuild::Request) -> Result<crate::t_thumbnail_rebuild::Progress,String> {
    tauri::async_runtime::spawn_blocking(move || crate::t_thumbnail_rebuild::run(request,app_handle)).await.map_err(|e|e.to_string())?
}
#[tauri::command]
pub fn cancel_thumbnail_regeneration(library_id:String,job_id:String)->Result<(),String> {
    crate::t_thumbnail_rebuild::cancel(&library_id,&job_id)
}

/// get multiple thumbnails in one IPC call; missing thumbnails are generated in background
#[tauri::command]
pub async fn get_file_thumbs(
    app_handle: tauri::AppHandle,
    files: Vec<ThumbRequest>,
    thumbnail_size: u32,
    raw_display_options: RawDisplayOptions,
    force_regenerate: bool,
) -> Result<Vec<Option<AThumb>>, String> {
    let library = t_config::current_library_id()?;
    tauri::async_runtime::spawn_blocking(move || {
        with_current_library(&library, || {
            let ids: Vec<_> = files
                .iter()
                .map(|f| f.file_id)
                .filter(|id| *id > 0)
                .collect();
            let mut catalog: HashMap<_, _> = AFile::get_files_by_ids(&ids)?
                .into_iter()
                .filter_map(|f| f.id.map(|id| (id, f)))
                .collect();
            let mut cached = AThumb::fetch_many(&ids)?;
            let mut thumbs = Vec::with_capacity(files.len());
            for request in files {
                let Some(file) = catalog.remove(&request.file_id) else {
                    thumbs.push(None);
                    continue;
                };
                let Some(path) = file.file_path.as_deref() else {
                    thumbs.push(None);
                    continue;
                };
                let album_id = file.album_id.unwrap_or(0);
                if !file.album_accessible {
                    thumbs.push(cached.remove(&request.file_id));
                    continue;
                }
                if !force_regenerate
                    && !AThumb::auto_repair_allowed(&file, thumbnail_size, raw_display_options)
                {
                    thumbs.push(cached.remove(&request.file_id));
                    continue;
                }
                if let Some(thumb) = cached.remove(&request.file_id) {
                    if let Some(thumb) = AThumb::resolve_fetched_thumb_if_available(
                        thumb,
                        path,
                        force_regenerate,
                        file.album_accessible,
                    )? {
                        thumbs.push(Some(thumb));
                        continue;
                    }
                }
                if t_utils::content_readable(path) {
                    AThumb::schedule_background_generation_for_library(
                        app_handle.clone(),
                        request.file_id,
                        path.to_string(),
                        file.file_type.unwrap_or(0),
                        file.e_orientation.unwrap_or(1) as i32,
                        thumbnail_size,
                        raw_display_options,
                        album_id,
                        force_regenerate,
                        None,
                    );
                }
                thumbs.push(None);
            }
            Ok(thumbs)
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// get a file's info
#[tauri::command]
pub fn get_file_info(file_id: i64) -> Result<Option<AFile>, String> {
    AFile::get_file_info(file_id).map_err(|e| format!("Error while getting file info: {}", e))
}

/// Detail inspection never writes catalog organization metadata or downloads cloud files.
#[tauri::command]
pub async fn get_file_metadata_details(
    file_id: i64,
    section: String,
    request_id: String,
    force: Option<bool>,
    refresh_key: Option<String>,
) -> Result<crate::metadata::embedded::Details, String> {
    let cancelled = crate::metadata::embedded::begin_detail_request(&request_id)?;
    let _request = crate::metadata::embedded::DetailRequestGuard(request_id);
    if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
        return Err("Metadata request cancelled".into());
    }
    let file = AFile::get_file_info(file_id)?.ok_or("File not found")?;
    if !file.album_accessible || file.cloud_only {
        return Ok(Default::default());
    }
    let path = file.file_path.ok_or("File has no path")?;
    let library_id = t_config::current_library_id()?;
    static READS: std::sync::OnceLock<tokio::sync::Semaphore> = std::sync::OnceLock::new();
    let _permit = READS
        .get_or_init(|| tokio::sync::Semaphore::new(2))
        .acquire()
        .await
        .map_err(|e| e.to_string())?;
    if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
        return Err("Metadata request cancelled".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("Metadata request cancelled".into());
        }
        with_current_library(&library_id, || {
            crate::t_media_lifecycle::validate_original(file_id, &path, false)?;
            crate::metadata::embedded::read_details(
            std::path::Path::new(&path),
            force.unwrap_or(false),
            &section,
            refresh_key.as_deref(),
            Some(&cancelled),
            )
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn cancel_file_metadata_requests(request_ids: Vec<String>) -> Result<(), String> {
    crate::metadata::embedded::cancel_detail_requests(&request_ids)
}

/// Extract the embedded MP4 from an Android Motion Photo into the cache and
/// return its path so the frontend can play it through the normal video
/// pipeline (`prepare_video`). Cached by file size + mtime so an edited file
/// invalidates its extracted copy.
#[tauri::command]
pub fn prepare_motion_photo_video(file_id: i64) -> Result<String, String> {
    let file = AFile::get_file_info(file_id)
        .map_err(|e| format!("Error while looking up file: {}", e))?
        .ok_or_else(|| "File not found in catalog".to_string())?;
    let file_path = file
        .file_path
        .as_deref()
        .filter(|p| !p.is_empty())
        .ok_or_else(|| "File has no cataloged path".to_string())?;
    let stored_offset = file
        .motion_photo_offset
        .filter(|o| *o > 0)
        .ok_or_else(|| "File is not a Motion Photo".to_string())?;
    t_utils::require_local_content(Path::new(file_path)).map_err(|error| error.to_string())?;

    let metadata = fs::metadata(file_path).map_err(|e| format!("Failed to stat file: {}", e))?;
    let mtime_secs = metadata
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let library_id = t_config::load_app_config()?.current_library_id;
    let cache_dir = t_config::get_app_cache_dir()?
        .join(library_id)
        .join("motion");
    fs::create_dir_all(&cache_dir).map_err(|e| format!("Failed to create cache dir: {}", e))?;

    let version_prefix = format!("{}-{}-{}-", file_id, metadata.len(), mtime_secs);
    // Fast path: if the stored offset's cache entry already exists, return it
    // without re-detecting (which would read the whole file).
    let stored_cache = cache_dir.join(format!("{}{}.mp4", version_prefix, stored_offset));
    if stored_cache.exists() {
        return Ok(stored_cache.to_string_lossy().into_owned());
    }

    t_utils::require_local_content(Path::new(file_path)).map_err(|error| error.to_string())?;

    // Cache miss: re-evaluate at playback time so files indexed before an
    // improved detector use the authoritative XMP offset without a rescan.
    let offset = crate::t_motion_photo::detect_motion_photo(Path::new(file_path))
        .map(|offset| offset as i64)
        .unwrap_or(stored_offset);
    let offset_u64 = offset as u64;
    // Validate the offset still points at an MP4 box. An edited/replaced file is
    // no longer a motion photo, and extracting from a stale offset would produce
    // a bogus video.
    if offset_u64 >= metadata.len()
        || !crate::t_motion_photo::is_mp4_at_offset(Path::new(file_path), offset_u64)
    {
        return Err("File is not a Motion Photo".to_string());
    }
    if offset != stored_offset {
        AFile::update_column(file_id, "motion_photo_offset", &offset)
            .map_err(|e| format!("Failed to update Motion Photo offset: {}", e))?;
    }

    let cache_path = cache_dir.join(format!("{}{}.mp4", version_prefix, offset));
    if cache_path.exists() {
        return Ok(cache_path.to_string_lossy().into_owned());
    }
    extract_embedded_mp4(file_path, offset_u64, &cache_path)?;
    evict_stale_motion_videos(&cache_dir, file_id, &cache_path);
    Ok(cache_path.to_string_lossy().into_owned())
}

/// Drop cache entries superseded by `keep` (an updated offset or an earlier
/// version of the same file) so the cache does not grow unbounded.
fn evict_stale_motion_videos(cache_dir: &Path, file_id: i64, keep: &Path) {
    let file_prefix = format!("{}-", file_id);
    let Ok(entries) = fs::read_dir(cache_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let stale = path != keep
            && path.file_name().is_some_and(|n| {
                let n = n.to_string_lossy();
                // Never touch in-progress `.part` temp files of concurrent
                // extractions.
                n.starts_with(&file_prefix) && n.ends_with(".mp4")
            });
        if stale {
            let _ = fs::remove_file(path);
        }
    }
}

fn extract_embedded_mp4(source: &str, offset: u64, dest: &Path) -> Result<(), String> {
    use std::io::{Read, Seek, SeekFrom, Write};
    t_utils::require_local_content(Path::new(source)).map_err(|error| error.to_string())?;
    let mut src = fs::File::open(source).map_err(|e| format!("Failed to open source: {}", e))?;
    src.seek(SeekFrom::Start(offset))
        .map_err(|e| format!("Failed to seek to video offset: {}", e))?;
    let temp_path = dest.with_extension(format!("mp4-{}.part", uuid::Uuid::new_v4()));
    let result = (|| {
        let mut dst = fs::File::create(&temp_path)
            .map_err(|e| format!("Failed to create cache file: {}", e))?;
        let mut buf = vec![0u8; 1024 * 1024];
        loop {
            let n = src.read(&mut buf).map_err(|e| format!("Failed to read source: {}", e))?;
            if n == 0 {
                break;
            }
            dst.write_all(&buf[..n])
                .map_err(|e| format!("Failed to write cache file: {}", e))?;
        }
        dst.sync_all()
            .map_err(|e| format!("Failed to finalize cache file: {}", e))?;
        match fs::rename(&temp_path, dest) {
            Ok(()) => Ok(()),
            // Another request may have completed the same cache entry first.
            Err(_) if dest.exists() => {
                let _ = fs::remove_file(&temp_path);
                Ok(())
            }
            Err(e) => Err(format!("Failed to publish cache file: {}", e)),
        }
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }
    result
}

/// update a file's info
#[tauri::command]
pub fn update_file_info(file_id: i64, file_path: &str) -> Result<Option<AFile>, String> {
    let now = chrono::Utc::now().timestamp_millis();
    AFile::update_file_info(file_id, file_path, now)
        .map_err(|e| format!("Error while updating file info: {}", e))
}

#[derive(Default, serde::Serialize)]
pub struct FileRefreshResult {
    file: AFile,
    size_delta: i64,
    /// True when a cloud-only original was left unread without explicit download consent.
    skipped: bool,
    /// Organization metadata could not be imported; the file metadata is retained.
    warning: Option<String>,
    /// A later stage failed after metadata was already updated.
    error: Option<String>,
}

/// Re-read local metadata without implicitly hydrating a cloud placeholder.
fn refresh_file(file_id: i64) -> Result<Option<FileRefreshResult>, String> {
    let old = AFile::get_file_info(file_id)?.ok_or("File not found")?;
    let path = old.file_path.as_deref().ok_or("File path missing")?;
    crate::t_media_lifecycle::validate_original(file_id, path, false)?;
    // Cloud metadata may be refreshed from a sidecar without reading the original.
    if t_utils::is_cloud_only_path(path) {
        let checked_at = chrono::Utc::now().timestamp_millis();
        let import_error = if crate::metadata::xmp::is_xmp_import_enabled() {
            crate::t_sqlite::open_conn()
                .and_then(|conn| crate::metadata::xmp::import_with_system(
                    file_id, path, &conn, crate::metadata::xmp::XmpImportMode::RefreshNonDestructive,
                    None, None, None,
                ))
                .err().map(|error| format!("XMP import failed: {error}"))
        } else { None };
        // Keep the original's pending state. Report sidecar errors, but advance
        // the check time so an unchanged broken sidecar is not offered forever.
        AFile::update_column(file_id, "last_scan_time", &checked_at)?;
        let file = AFile::get_file_info(file_id)?.unwrap_or(old);
        return Ok(Some(FileRefreshResult { file, size_delta: 0, skipped: true, error: import_error, ..Default::default() }));
    }
    let (updated, import_error) = AFile::update_file_info_with_xmp_error(
        file_id, path, chrono::Utc::now().timestamp_millis(),
    )?;
    if updated.is_none() {
        return Err("Metadata could not be indexed; original retained and pending state preserved".into());
    }
    if let Some(ref file) = updated {
        let content_changed = AFile::pending_source_content_changed(&old, file.size, file.modified_at);
        if content_changed || old.width != file.width || old.height != file.height
            || old.e_orientation != file.e_orientation {
            AThumb::delete(file_id)?;
        }
        if content_changed {
            crate::ai::profiles::invalidate_file(file_id)?;
        }
    }
    AFile::update_column(file_id, "cloud_only", &false)?;
    if import_error.is_none() { AFile::update_column(file_id, "metadata_pending", &false)?; }
    Ok(AFile::get_file_info(file_id)?.map(|file| FileRefreshResult {
        size_delta: file.size - old.size,
        file,
        skipped: false,
        error: import_error,
        ..Default::default()
    }))
}
#[tauri::command]
pub fn begin_file_refresh_batch(library_id: String) -> Result<u64, String> {
    let _guard = FILE_REFRESH_LIBRARY_LOCK.read().map_err(|e| e.to_string())?;
    if t_config::current_library_id()? != library_id { return Err("Library changed".into()); }
    crate::metadata::xmp::begin_refresh_batch(library_id)
}

#[tauri::command]
pub fn end_file_refresh_batch(batch_id: u64) {
    crate::metadata::xmp::end_refresh_batch(batch_id);
}

/// Check whether a selected file needs a metadata refresh.
#[tauri::command]
pub async fn check_selected_file_info(library_id: String, file_id: i64, batch_id: u64) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = FILE_REFRESH_LIBRARY_LOCK.read().map_err(|e| e.to_string())?;
        if t_config::current_library_id()? != library_id { return Err("Library changed".into()); }
        let _index = crate::metadata::xmp::refresh_index_scope(Some(batch_id), &library_id)?;
        AFile::needs_file_info_refresh(file_id)
    }).await.map_err(|e| format!("File check task failed: {e}"))?
}

/// Force a selected file refresh without accepting a stale frontend file path.
#[tauri::command]
pub async fn refresh_selected_file_info(
    library_id: String,
    file_id: i64,
    batch_id: Option<u64>,
    rebuild_previews: Option<bool>,
    thumbnail_size: Option<u32>,
    raw_display_options: Option<RawDisplayOptions>,
) -> Result<Option<FileRefreshResult>, String> {
    let _permit = crate::t_sqlite::thumb_background_generation_permits()
        .acquire_owned()
        .await
        .map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = FILE_REFRESH_LIBRARY_LOCK.read().map_err(|e| e.to_string())?;
        if t_config::current_library_id()? != library_id {
            return Err("Library changed".to_string());
        }
        with_current_library(&library_id, || {
            let _index = crate::metadata::xmp::refresh_index_scope(batch_id, &library_id)?;
            let size = thumbnail_size.unwrap_or(512).clamp(64, 2048);
            let options = raw_display_options.unwrap_or_default();
            let (refresh, error) =
                AThumb::refresh_file_and_thumbnail(file_id, size, options, true)?;
            let mut result = FileRefreshResult {
                file: refresh.file,
                size_delta: refresh.size_delta,
                skipped: refresh.skipped,
                warning: refresh.warning,
                error,
                ..Default::default()
            };
            if rebuild_previews.unwrap_or(false) && !result.skipped {
                match AThumb::delete(file_id) {
                    Ok(_) => result.file.has_thumbnail = Some(false),
                    Err(error) => result.error = Some(match result.error.take() {
                        Some(previous) => format!("{previous}; Preview rebuild failed: {error}"),
                        None => format!("Preview rebuild failed: {error}"),
                    }),
                }
            }
            Ok(Some(result))
        })
    })
    .await
    .map_err(|e| format!("File refresh task failed: {e}"))?
}

/// Explicitly replace a video thumbnail without refreshing metadata.
#[tauri::command]
pub async fn change_video_thumbnail(
    library_id: String,
    file_id: i64,
    thumbnail_size: u32,
    seek_percent: u8,
) -> Result<Option<AThumb>, String> {
    let _permit = crate::t_sqlite::thumb_background_generation_permits()
        .acquire_owned().await.map_err(|e| e.to_string())?;
    tauri::async_runtime::spawn_blocking(move || {
        with_current_library(&library_id, || {
            let file = AFile::get_file_info(file_id)?.ok_or("File not found")?;
            if file.file_type != Some(2) { return Err("Not a video".into()); }
            AThumb::get_or_create_thumb(
                file_id, file.file_path.as_deref().unwrap_or_default(), 2,
                file.e_orientation.unwrap_or(1) as i32, thumbnail_size.clamp(64, 2048),
                RawDisplayOptions::default(), true, file.duration.map(|d| d as u64), Some(seek_percent), false,
            )
        })
    }).await.map_err(|e| format!("Thumbnail task failed: {e}"))?}

/// add or refresh a file in db and return the indexed file info
#[tauri::command]
pub fn add_file_to_db(folder_id: i64, file_path: &str) -> Result<Option<AFile>, String> {
    let file_type = t_utils::get_file_type(file_path)
        .ok_or_else(|| format!("Unsupported file type: {}", file_path))?;
    let now = chrono::Utc::now().timestamp_millis();
    let (file, _) = AFile::add_to_db(folder_id, file_path, file_type, now)?;
    Ok(Some(file))
}

/// check if file exists
#[tauri::command]
pub fn check_file_exists(file_path: &str) -> bool {
    Path::new(file_path).exists()
}

/// Live cloud-only check (the catalog's flag can be stale); reads attributes only.
#[tauri::command]
pub async fn is_cloud_only_file(file_path: String) -> bool {
    tauri::async_runtime::spawn_blocking(move || t_utils::is_cloud_only_path(&file_path))
        .await
        .unwrap_or(false)
}

/// Check readability without decoding or modifying the original.
#[tauri::command]
pub async fn check_file_accessibility(file_path: String) -> bool {
    tauri::async_runtime::spawn_blocking(move || t_utils::file_accessible(&file_path))
        .await
        .unwrap_or(false)
}

/// set a file's rotate status
#[tauri::command]
pub fn set_file_rotate(file_id: i64, rotate: i32) -> Result<usize, String> {
    AFile::update_column(file_id, "rotate", &rotate)
        .map_err(|e| format!("Error while setting file rotate: {}", e))
}

/// get a file's has_tags status (true or false)
#[tauri::command]
pub fn get_file_has_tags(file_id: i64) -> Result<bool, String> {
    AFile::get_has_tags(file_id)
        .map_err(|e| format!("Error while getting file has_tags status: {}", e))
}

// favorite

/// get all favorite folders
#[tauri::command]
pub fn get_favorite_folders() -> Result<Vec<AFolder>, String> {
    AFolder::get_favorite_folders()
        .map_err(|e| format!("Error while getting favorite folders: {}", e))
}

/// get a folder's favorite status (true or false)
#[tauri::command]
pub fn get_folder_favorite(folder_path: &str) -> Result<bool, String> {
    let is_favorite_opt = AFolder::get_is_favorite(folder_path)
        .map_err(|e| format!("Error while getting folder favorite: {}", e))?;

    match is_favorite_opt {
        Some(val) => Ok(val),
        None => Ok(false), // Default to false if not found
    }
}

/// set a folder's favorite status (true or false)
#[tauri::command]
pub fn set_folder_favorite(folder_id: i64, is_favorite: bool) -> Result<usize, String> {
    AFolder::update_column(folder_id, "is_favorite", &is_favorite)
        .map_err(|e| format!("Error while setting folder favorite: {}", e))
}

/// get a folder's search exclusion status (true or false)
#[tauri::command]
pub fn get_folder_search_excluded(folder_path: &str) -> Result<bool, String> {
    let is_excluded_opt = AFolder::get_is_excluded_from_search(folder_path)
        .map_err(|e| format!("Error while getting folder search exclusion: {}", e))?;

    match is_excluded_opt {
        Some(is_excluded) => Ok(is_excluded),
        None => Ok(false),
    }
}

/// set a folder's search exclusion status (true or false)
#[tauri::command]
pub fn set_folder_search_excluded(
    album_id: i64,
    folder_path: &str,
    is_excluded: bool,
) -> Result<usize, String> {
    let folder = AFolder::add_to_db(album_id, folder_path)
        .map_err(|e| format!("Error while ensuring folder in DB: {}", e))?;
    let folder_id = folder
        .id
        .ok_or_else(|| "Folder was saved without an id".to_string())?;
    AFolder::update_column(folder_id, "is_excluded_from_search", &is_excluded)
        .map_err(|e| format!("Error while setting folder search exclusion: {}", e))
}

fn update_file_metadata_column(
    file_id: i64,
    column: &str,
    value: &dyn rusqlite::ToSql,
) -> Result<usize, String> {
    let updated = AFile::update_column(file_id, column, value)?;
    if updated == 0 {
        return Err(format!("No file record found for id {}", file_id));
    }
    Ok(updated)
}

/// set a file's favorite status (true or false)
#[tauri::command]
pub fn set_file_favorite(file_id: i64, is_favorite: bool) -> Result<usize, String> {
    update_file_metadata_column(file_id, "is_favorite", &is_favorite)
        .map_err(|e| format!("Error while setting file favorite: {}", e))
}

/// set a file's rating (0-5)
#[tauri::command]
pub fn set_file_rating(file_id: i64, rating: i32) -> Result<usize, String> {
    let clamped = rating.clamp(0, 5);
    update_file_metadata_column(file_id, "rating", &clamped)
        .map_err(|e| format!("Error while setting file rating: {}", e))
}

/// Set a file's culling status (0: unreviewed, 1: pick, 2: reject).
#[tauri::command]
pub fn set_file_culling_flag(file_id: i64, culling_flag: i32) -> Result<usize, String> {
    let clamped = culling_flag.clamp(0, 2);
    update_file_metadata_column(file_id, "culling_flag", &clamped)
        .map_err(|e| format!("Error while setting file culling flag: {}", e))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchFileMetadataUpdate {
    pub file_ids: Vec<i64>,
    pub is_favorite: Option<bool>,
    pub rating: Option<i32>,
    pub culling_flag: Option<i32>,
    pub rotate_delta: Option<i32>,
    pub comment: Option<String>,
}

#[tauri::command]
pub fn batch_update_file_metadata(params: BatchFileMetadataUpdate) -> Result<usize, String> {
    AFile::batch_update_metadata(
        &params.file_ids,
        params.is_favorite,
        params.rating,
        params.culling_flag,
        params.rotate_delta,
        params.comment.as_deref(),
    )
    .map_err(|e| format!("Error while updating file metadata: {}", e))
}

// xmp

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct XmpImportSettings {
    pub import_xmp_sidecars: bool,
}

#[tauri::command]
pub fn get_xmp_import_settings() -> XmpImportSettings {
    XmpImportSettings {
        import_xmp_sidecars: crate::metadata::xmp::is_xmp_import_enabled(),
    }
}

#[tauri::command]
pub fn set_xmp_import_settings(import_xmp_sidecars: bool) {
    crate::metadata::xmp::set_xmp_import_enabled(import_xmp_sidecars);
}

#[tauri::command]
pub async fn save_xmp_metadata(
    library_id: String,
    file_ids: Vec<i64>,
) -> Result<crate::metadata::xmp::BatchResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _media_mutation = crate::t_media_lifecycle::try_mutation_guard()?;
        let _guard = FILE_REFRESH_LIBRARY_LOCK
            .read()
            .map_err(|e| e.to_string())?;
        if t_config::current_library_id()? != library_id {
            return Err("Library changed".into());
        }
        let conn = crate::t_sqlite::open_conn()?;
        Ok(crate::metadata::xmp::save_batch(&conn, &file_ids))
    })
    .await
    .map_err(|e| format!("Task join error: {}", e))?
}

// tag

#[tauri::command]
pub fn get_tag_subtree_info(tag_id: i64) -> Result<crate::t_tags::SubtreeInfo,String> {
    crate::t_tags::subtree_info(&*crate::t_sqlite::open_conn()?,tag_id)
}

#[tauri::command]
pub fn move_tag(tag_id: i64, parent_id: Option<i64>) -> Result<(), String> {
    ATag::move_tag(tag_id, parent_id)
}

/// get all tags
#[tauri::command]
pub fn get_all_tags(sort: i64) -> Result<Vec<ATag>, String> {
    ATag::get_all(sort)
        .map_err(|e| format!("Error while getting all tags: {}", e))
}

#[tauri::command]
pub fn get_tag_counts() -> Result<HashMap<i64, i64>, String> {
    ATag::get_counts()
        .map_err(|e| format!("Error while getting tag counts: {}", e))
}

/// get tag name by id
#[tauri::command]
pub fn get_tag_name(tag_id: i64) -> Result<String, String> {
    ATag::get_name(tag_id).map_err(|e| format!("Error while getting tag name: {}", e))
}

/// create a new tag
#[tauri::command]
pub fn create_tag(name: &str, parent_id: Option<i64>) -> Result<ATag, String> {
    ATag::add(name, parent_id).map_err(|e| format!("Error while creating tag: {}", e))
}

/// rename a tag
#[tauri::command]
pub fn rename_tag(tag_id: i64, new_name: &str) -> Result<usize, String> {
    ATag::rename(tag_id, new_name).map_err(|e| format!("Error while renaming tag: {}", e))
}

/// delete a tag
#[tauri::command]
pub fn delete_tag(tag_id: i64) -> Result<usize, String> {
    ATag::delete(tag_id).map_err(|e| format!("Error while deleting tag: {}", e))
}

/// get all tags for a specific file
#[tauri::command]
pub fn get_tags_for_file(file_id: i64) -> Result<Vec<ATag>, String> {
    ATag::get_tags_for_file(file_id)
        .map_err(|e| format!("Error while getting tags for file: {}", e))
}

/// add a tag to a file
#[tauri::command]
pub fn add_tag_to_file(file_id: i64, tag_id: i64) -> Result<(), String> {
    ATag::add_tag_to_file(file_id, tag_id)
        .map_err(|e| format!("Error while adding tag to file: {}", e))
}

/// remove a tag from a file
#[tauri::command]
pub fn remove_tag_from_file(file_id: i64, tag_id: i64) -> Result<usize, String> {
    ATag::remove_tag_from_file(file_id, tag_id)
        .map_err(|e| format!("Error while removing tag from file: {}", e))
}

#[tauri::command]
pub fn get_tag_selection_counts(file_ids: Vec<i64>) -> Result<Vec<ATagSelectionCount>, String> {
    ATag::get_selection_counts(&file_ids)
        .map_err(|e| format!("Error while getting tag selection counts: {}", e))
}

#[tauri::command]
pub fn apply_tags_to_files(
    file_ids: Vec<i64>,
    add_tag_ids: Vec<i64>,
    remove_tag_ids: Vec<i64>,
) -> Result<Vec<ATagFileState>, String> {
    ATag::apply_to_files(&file_ids, &add_tag_ids, &remove_tag_ids)
        .map_err(|e| format!("Error while applying tags to files: {}", e))
}

// calendar

/// get camera's taken dates
#[tauri::command]
pub fn get_taken_dates(sort: i64) -> Result<Vec<(String, i64)>, String> {
    AFile::get_taken_dates(sort)
        .map_err(|e| format!("Error while getting taken dates: {}", e))
}

// camera

/// get a file's camera make and model info
#[tauri::command]
pub fn get_camera_info(sort: i64) -> Result<Vec<ACamera>, String> {
    ACamera::get_from_db(sort).map_err(|e| format!("Error while getting camera info: {}", e))
}

/// get a file's lens make and model info
#[tauri::command]
pub fn get_lens_info(sort: i64) -> Result<Vec<ALens>, String> {
    ALens::get_from_db(sort).map_err(|e| format!("Error while getting lens info: {}", e))
}

// location

/// get a file's location info
#[tauri::command]
pub async fn get_location_info(
    sort: i64,
    library_id: Option<String>,
) -> Result<Vec<ALocation>, String> {
    let expected_library = match library_id {
        Some(id) => id,
        None => t_config::current_library_id()?,
    };
    // Aggregating large libraries must not block the WebView event thread.
    tauri::async_runtime::spawn_blocking(move || {
        let _library = FILE_REFRESH_LIBRARY_LOCK.read().map_err(|_| "Library unavailable".to_string())?;
        if t_config::current_library_id()? != expected_library {
            return Err("Library changed; location query was discarded".into());
        }
        let locations = ALocation::get_from_db(sort)
            .map_err(|e| format!("Error while getting location info: {}", e))?;
        if t_config::current_library_id()? != expected_library {
            return Err("Library changed; location query was discarded".into());
        }
        Ok(locations)
    })
    .await
    .map_err(|_| "Location query worker failed".to_string())?
}

#[tauri::command]
pub fn get_gps_map_points(
    params: t_sqlite::QueryParams,
) -> Result<Vec<t_sqlite::AGpsMapPoint>, String> {
    t_sqlite::AGpsMapPoint::get_map_points_from_db(&params)
        .map_err(|e| format!("Error while getting GPS map points: {}", e))
}

// settings

/// get package info
#[tauri::command]
pub fn get_package_info() -> t_utils::PackageInfo {
    t_utils::PackageInfo::new(GIT_COMMIT_HASH)
}

/// get the build time
#[tauri::command]
pub fn get_build_time() -> u64 {
    BUILD_UNIX_TIME
}

/// get db file info
#[tauri::command]
pub fn get_storage_file_info() -> Result<t_utils::FileInfo, String> {
    // Get the database file path
    let db_file_path = t_storage::get_current_db_path()
        .map_err(|e| format!("Failed to get the database file path: {}", e))?;

    match t_utils::FileInfo::new(&db_file_path) {
        Ok(info) => Ok(info),
        Err(e) => Err(format!("Failed to get the database file size: {}", e)),
    }
}

#[tauri::command]
pub fn get_network_proxy() -> Result<Option<String>, String> {
    crate::t_network::configured_proxy()
}

#[tauri::command]
pub fn set_network_proxy(app_handle: AppHandle, proxy_url: Option<String>) -> Result<(), String> {
    crate::t_network::configure(proxy_url)?;
    let _=app_handle.emit("sdk-browser-proxy-changed",());
    Ok(())
}

#[tauri::command]
pub async fn test_network_proxy(proxy_url: String) -> Result<u16, String> {
    let proxy_url = proxy_url.trim();
    if proxy_url.is_empty() {
        return Err("Enter a proxy URL before testing".to_string());
    }
    let client = crate::t_network::client_with_proxy(Some(proxy_url))?;
    let response = client
        .get("https://www.google.com/generate_204")
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .map_err(|error| format!("Could not reach Google through this proxy: {error}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("Google proxy test returned HTTP {status}"));
    }
    Ok(status.as_u16())
}

#[tauri::command]
pub fn get_app_resources_status(app_handle: AppHandle) -> crate::t_resources::ResourceStatus {
    crate::t_resources::status(&app_handle)
}

#[tauri::command]
pub async fn download_app_resources(app_handle: AppHandle, kind: String) -> Result<(), String> {
    crate::t_resources::download(app_handle, kind).await
}

// image search

/// check ai status
#[tauri::command]
pub fn check_ai_status(state: State<t_ai::AiState>) -> String {
    AFile::check_ai_status(&state)
}

/// generate embedding for a file
#[tauri::command]
pub async fn generate_embedding(
    state: State<'_, t_ai::AiState>, app_handle: AppHandle, file_id: i64, library_id: Option<String>,
) -> Result<String, String> {
    let state = (*state).clone();
    let library_id = library_id.unwrap_or(t_config::current_library_id()?);
    tauri::async_runtime::spawn_blocking(move || with_current_library(&library_id, || {
        let result = AFile::generate_embedding_for_request(&state, file_id, true);
        if result.is_ok() { let _ = app_handle.emit("semantic-index-changed", serde_json::json!({"library_id": library_id, "file_id": file_id})); }
        result
    })).await.map_err(|e|e.to_string())?
}

#[tauri::command]
pub async fn search_similar_images(
    state: State<'_, t_ai::AiState>, params: ImageSearchParams, library_id: Option<String>,
) -> Result<Vec<AFile>, String> {
    let state = (*state).clone();
    let library_id = library_id.unwrap_or(t_config::current_library_id()?);
    tauri::async_runtime::spawn_blocking(move || with_current_library(&library_id, || {
        AFile::search_similar_images(&state, params)
    })).await.map_err(|e|e.to_string())?
        .map_err(|e| format!("Error while searching similar images: {}", e))
}

#[tauri::command]
pub fn similar_start_scan(
    app_handle: tauri::AppHandle,
    state: State<t_similar::SimilarState>,
    scope_key: String,
    source_version: i64,
    similarity_threshold: f32,
    params: Option<QueryParams>,
    collection_id: Option<i64>,
    file_ids: Option<Vec<i64>>,
    library_id: Option<String>,
    group_raw_pairs: bool,
    keep_rules: Option<crate::t_dedup::KeepRules>,
) -> Result<(), String> {
    let _admission = foreground_task_admission(library_id.as_deref())?;
    t_similar::start_scan(
        app_handle,
        state,
        scope_key,
        source_version,
        similarity_threshold,
        params,
        collection_id,
        file_ids,
        group_raw_pairs,
        keep_rules,
    )
}

#[tauri::command]
pub fn similar_get_scan_status(
    state: State<t_similar::SimilarState>,
) -> t_similar::SimilarScanStatus {
    t_similar::get_status(state)
}

#[tauri::command]
pub fn similar_cancel_scan(state: State<t_similar::SimilarState>) {
    t_similar::cancel_scan(state)
}

#[tauri::command]
pub fn similar_get_eligible_count(
    params: Option<QueryParams>,
    collection_id: Option<i64>,
    file_ids: Option<Vec<i64>>,
    group_raw_pairs: bool,
) -> Result<u64, String> {
    t_similar::eligible_count(params, collection_id, file_ids, group_raw_pairs)
}

#[tauri::command]
pub fn similar_list_groups(scope_key: String, limit: i64, offset: i64) -> Result<serde_json::Value, String> {
    t_similar::list_groups(&scope_key, limit, offset)
}

#[tauri::command]
pub fn similar_get_overview(scope_key: String, group_raw_pairs: bool) -> Result<serde_json::Value, String> {
    t_similar::get_overview(&scope_key, group_raw_pairs)
}

#[tauri::command]
pub fn similar_get_group(group_id: i64, scope_key: String, group_raw_pairs: bool) -> Result<serde_json::Value, String> {
    t_similar::get_group(group_id, &scope_key, group_raw_pairs)
}

#[tauri::command]
pub fn similar_set_keep(group_id: i64, file_id: i64, scope_key: String) -> Result<(), String> {
    t_similar::set_keep(group_id, file_id, &scope_key)
}

#[tauri::command]
pub fn similar_has_scan(scope_key: String) -> Result<bool, String> {
    t_similar::has_scan(&scope_key)
}

// face recognition

/// index faces for all images in the current library
#[tauri::command]
pub fn index_faces(
    app_handle: tauri::AppHandle,
    state: State<t_face::FaceState>,
    cancel_state: State<t_face::FaceIndexCancellation>,
    status_state: State<t_face::FaceIndexingStatus>,
    progress_state: State<t_face::FaceIndexProgressState>,
    cluster_epsilon: Option<f32>,
    file_ids: Option<Vec<i64>>,
    force: Option<bool>,
    library_id: Option<String>,
) -> Result<t_face::FaceIndexProgress, String> {
    crate::ai::vision_jobs::ensure_admission()?;
    let _configuration = FILE_REFRESH_LIBRARY_LOCK
        .try_read()
        .map_err(|_| "AI configuration or library is changing; retry after it finishes")?;
    if library_id
        .as_deref()
        .is_some_and(|id| crate::t_config::current_library_id().ok().as_deref() != Some(id))
    {
        return Err("Library changed; reload the image selection".into());
    }
    let scope = crate::ai::face_jobs::FaceScope::new(file_ids, force.unwrap_or(false))?;
    t_face::run_face_indexing(
        app_handle,
        (*state).clone(),
        (*cancel_state).clone(),
        (*status_state).clone(),
        (*progress_state).clone(),
        cluster_epsilon,
        scope,
    )
}

/// get face indexing stats
#[tauri::command]
pub fn get_face_stats() -> Result<t_face::FaceStats, String> {
    let (total, processed, unprocessed, faces) = t_sqlite::Face::get_stats_full()
        .map_err(|e| format!("Error while getting face stats: {}", e))?;

    Ok(t_face::FaceStats {
        total,
        processed,
        unprocessed,
        faces,
    })
}

/// cancel face indexing
#[tauri::command]
pub fn cancel_face_index(
    state: State<t_face::FaceIndexCancellation>,
    job_id: Option<String>,
    library_id: Option<String>,
) -> Result<(), String> {
    t_face::cancel_jobs(job_id.as_deref(), library_id.as_deref())?;
    if job_id.is_none() {
        *state.0.lock().map_err(|e| e.to_string())? = true;
    }
    Ok(())
}

/// reset all faces (delete all faces and persons)
#[tauri::command]
pub fn reset_faces() -> Result<(), String> {
    let _guard = FILE_REFRESH_LIBRARY_LOCK.try_write().map_err(|_| "Stop running inference/library operations before changing face data")?;
    t_sqlite::Face::reset_all().map_err(|e| format!("Error while resetting faces: {}", e))
}

/// check if face indexing is running, return (is_running, progress)
#[tauri::command]
pub fn is_face_indexing() -> Result<(bool, Option<t_face::FaceIndexProgress>), String> {
    t_face::indexing_snapshot()
}

/// get all persons with face counts
#[tauri::command]
pub fn get_persons(sort: i64) -> Result<Vec<Person>, String> {
    Person::get_all(sort).map_err(|e| format!("Error while getting persons: {}", e))
}

/// Get a page of persons with face counts.
#[tauri::command]
pub fn get_persons_page(request: PersonPageRequest, library_id: Option<String>) -> Result<PersonPage, String> {
    let _guard=FILE_REFRESH_LIBRARY_LOCK.try_read().map_err(|_|"Library or AI configuration is changing; retry shortly")?;
    if library_id.as_deref().is_some_and(|id|t_config::current_library_id().ok().as_deref()!=Some(id)) {return Err("Library changed; reload the people list".into());}
    Person::get_page(&request)
        .map_err(|e| format!("Error while getting persons page: {}", e))
}

/// rename a person
#[tauri::command]
pub fn rename_person(
    app_handle: AppHandle,
    person_id: i64,
    name: String,
    library_id: Option<String>,
) -> Result<usize, String> {
    let _guard = FILE_REFRESH_LIBRARY_LOCK
        .try_write()
        .map_err(|_| "Finish or stop running inference before editing people")?;
    let current = t_config::current_library_id()?;
    if library_id.as_deref().is_some_and(|id| id != current) {
        return Err("Library changed; reload the person".into());
    }
    let conn = t_sqlite::open_conn()?;
    let result = crate::ai::face_names::rename_person(&conn, person_id, &name)?;
    let name = crate::ai::face_names::valid_name(&name)?;
    let face: Option<(i64, i64, Option<i64>)> = conn
        .query_row(
            "SELECT id,file_id,annotation_id FROM faces WHERE person_id=?1 ORDER BY id LIMIT 1",
            [person_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()
        .map_err(|e| e.to_string())?;
    let _=app_handle.emit("face-person-changed",serde_json::json!({"library_id":current,"personId":person_id,"name":name,"mode":"rename","faceId":face.as_ref().map(|f|f.0),"fileId":face.as_ref().map(|f|f.1),"annotationId":face.and_then(|f|f.2),"reviewState":"confirmed"}));
    Ok(result)
}
#[tauri::command]
pub async fn edit_face_name(
    app_handle: AppHandle,
    request: crate::ai::face_names::FaceNameRequest,
) -> Result<crate::ai::face_names::FaceNameChange, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = FILE_REFRESH_LIBRARY_LOCK
            .try_write()
            .map_err(|_| "Finish or stop running inference before editing face labels")?;
        if t_config::current_library_id()? != request.library_id {
            return Err("Library changed; reopen the face editor".into());
        }
        if crate::ai::settings::active(crate::ai::types::Task::Face)?.profile() != request.profile {
            return Err("Face model changed; reload the face labels".into());
        }
        let conn = t_sqlite::open_conn()?;
        let result = crate::ai::face_names::edit(&conn, &request)?;
        // Thumbnail generation is best-effort; a failed preview must not undo a committed name.
        if result.mode != crate::ai::face_names::EditMode::Rename {
            for person in [result.previous_person_id, result.person_id]
                .into_iter()
                .flatten()
                .collect::<HashSet<_>>()
            {
                let _ = Person::update_thumbnail(person);
            }
        }
        if result.mode != crate::ai::face_names::EditMode::Rename {
            let _ = app_handle.emit(
                "face-data-changed",
                serde_json::json!({"library_id":request.library_id,"file_id":request.file_id}),
            );
        }
        let mut payload = serde_json::to_value(&result).map_err(|e| e.to_string())?;
        payload["library_id"] = serde_json::json!(request.library_id);
        let _ = app_handle.emit("face-person-changed", payload);
        Ok(result)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Explicit confirmation bypasses quality only, never the detector or manual exclusions.
#[tauri::command]
pub async fn confirm_face_detection(
    app_handle: AppHandle,
    state: State<'_, t_face::FaceState>,
    request: crate::ai::face_confirmation::Request,
) -> Result<crate::ai::face_confirmation::ResultView, String> {
    let engine = state.0.clone();
    tauri::async_runtime::spawn_blocking(move||{
        use crate::ai::capabilities::{FaceDetector,FaceEmbedder};
        crate::ai::face_confirmation::validate(&request)?;
        let _lane=crate::ai::vision_jobs::claim_priority(crate::ai::types::Task::Face,crate::ai::vision_jobs::Priority::Interactive,||{
            if t_config::current_library_id()?!=request.library_id {return Err("FACE_CONFIRM_STALE: Library changed; reopen the report".into());}
            if crate::ai::settings::active(crate::ai::types::Task::Face)?.profile()!=request.profile {return Err("FACE_CONFIRM_STALE: Face model changed; reopen the report".into());}
            Ok(())
        })?;
        let _guard=FILE_REFRESH_LIBRARY_LOCK.try_write().map_err(|_|"FACE_CONFIRM_BUSY: Finish running inference or library operations before confirming a face")?;
        if t_config::current_library_id()?!=request.library_id {return Err("FACE_CONFIRM_STALE: Library changed; reopen the report".into());}
        let model=crate::ai::settings::active(crate::ai::types::Task::Face)?;
        if model.profile()!=request.profile {return Err("FACE_CONFIRM_STALE: Face model or parameters changed; re-detect first".into());}
        let scope=crate::ai::face_jobs::FaceScope::new(Some(vec![request.file_id]),true)?;
        let conn=t_sqlite::open_conn()?;
        let (sources,_)=crate::ai::face_jobs::selected_images(&conn,&scope)?;
        let source=sources.into_iter().next().ok_or("Source image no longer exists")?;
        if request.source_size!=[source.width,source.height] {return Err("FACE_CONFIRM_STALE: Source dimensions changed; re-detect first".into());}
        let metadata=std::fs::metadata(&source.path).map_err(|_|"FACE_CONFIRM_STALE: Original image is unavailable; re-detect after restoring it")?;
        let revision=crate::ai::face_confirmation::source_revision(source.id,metadata.len(),metadata.modified().ok());
        if revision.as_deref()!=Some(request.source_revision.as_str()) || metadata.len()!=source.size as u64 {return Err("FACE_CONFIRM_STALE: Original image changed; re-detect first".into());}
        let bytes=tauri::async_runtime::block_on(crate::t_image::get_file_image_bytes_cached(&source.path,crate::t_raw_display::RawDisplayOptions::rendered_bright())).map_err(|error|error.replace(&source.path,"source image"))?;
        let image=crate::ai::face_jobs::decode_image(&bytes)?;
        if [image.width(),image.height()]!=request.decoded_size {return Err("FACE_CONFIRM_STALE: Decoded image dimensions changed; re-detect first".into());}
        let mut engine=engine.lock().map_err(|_|"Face engine is unavailable")?;
        engine.load_models(&app_handle)?;
        // Reproduce a real, threshold-qualified detector candidate. Do NOT run the blur gate or replace all faces.
        let detections=FaceDetector::detect(&mut *engine,&image)?;
        let bbox=crate::ai::face_confirmation::matching_detection(detections,&request.region,request.decoded_size,model.number("detection_threshold") as f32)?;
        let vector=FaceEmbedder::embed_face(&mut *engine,&image,&bbox)?;
        let vector=crate::ai::capabilities::validate_vector(vector,model.definition.dimension)?;
        drop(engine);
        let after=std::fs::metadata(&source.path).map_err(|_|"FACE_CONFIRM_STALE: Original image disappeared")?;
        if crate::ai::face_confirmation::source_revision(source.id,after.len(),after.modified().ok())!=revision {return Err("FACE_CONFIRM_STALE: Original image changed during confirmation; result discarded".into());}
        let bbox=crate::ai::face_confirmation::source_box(bbox,request.decoded_size,request.source_size);
        if t_config::current_library_id()?!=request.library_id || crate::ai::settings::active(crate::ai::types::Task::Face)?.profile()!=request.profile {return Err("FACE_CONFIRM_STALE: Library or model changed; result discarded".into());}
        let result=crate::ai::face_confirmation::commit(&conn,&source,&bbox,&vector)?;
        drop(conn);
        if let Some(person)=result.person_id {let _=Person::update_thumbnail(person);}
        let _=app_handle.emit("face-data-changed",serde_json::json!({"library_id":request.library_id,"file_id":request.file_id}));
        let _=app_handle.emit("face-person-changed",serde_json::json!({"library_id":request.library_id,"mode":"incremental","file_ids":[request.file_id],"person_ids":result.person_id.into_iter().collect::<Vec<_>>()}));
        Ok(result)
    }).await.map_err(|_|"Face confirmation worker failed".to_string())?
}

/// Review is library-scoped and includes ignored annotations even after changing models.
#[tauri::command]
pub async fn get_face_review_page(
    request: crate::ai::face_review::PageRequest,
) -> Result<crate::ai::face_review::ReviewPage, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = FILE_REFRESH_LIBRARY_LOCK
            .try_read()
            .map_err(|_| "Library is changing; refresh the workspace")?;
        if t_config::current_library_id()? != request.library_id {
            return Err("Library changed; reopen face review".into());
        }
        let conn = t_sqlite::open_conn()?;
        crate::ai::face_review::page(&conn, &request)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn review_faces(
    app_handle: AppHandle,
    request: crate::ai::face_review::ActionRequest,
) -> Result<crate::ai::face_review::ReviewResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = FILE_REFRESH_LIBRARY_LOCK
            .try_write()
            .map_err(|_| "Finish or stop inference before reviewing faces")?;
        if t_config::current_library_id()? != request.library_id {
            return Err("Library changed; reopen face review".into());
        }
        if crate::ai::settings::active(crate::ai::types::Task::Face)?.profile() != request.profile {
            return Err("Face model changed; refresh the workspace".into());
        }
        let conn = t_sqlite::open_conn()?;
        let result = crate::ai::face_review::apply(&conn, &request)?;
        for person in request
            .items
            .iter()
            .filter_map(|item| item.person_id)
            .collect::<HashSet<_>>()
        {
            let _ = Person::update_thumbnail(person);
        }
        if let Some(person)=result.person_id { let _=Person::update_thumbnail(person); }
        let mut payload=serde_json::to_value(&result).map_err(|e|e.to_string())?;
        payload["library_id"]=serde_json::json!(request.library_id);
        payload["mode"]=serde_json::to_value(request.action).map_err(|e|e.to_string())?;
        let _ = app_handle.emit("face-data-changed", payload.clone());
        let _ = app_handle.emit("face-person-changed", payload);
        Ok(result)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn get_face_review_thumbnail(
    library_id: String,
    item: crate::ai::face_review::ReviewItem,
) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = FILE_REFRESH_LIBRARY_LOCK
            .try_read()
            .map_err(|_| "Library is changing")?;
        if t_config::current_library_id()? != library_id {
            return Err("Library changed".into());
        }
        let conn = t_sqlite::open_conn()?;
        crate::ai::face_review::thumbnail(&conn, &item)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn get_face_people(
    library_id: String,
    search: String,
) -> Result<Vec<serde_json::Value>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = FILE_REFRESH_LIBRARY_LOCK
            .try_read()
            .map_err(|_| "Library is changing")?;
        if t_config::current_library_id()? != library_id {
            return Err("Library changed".into());
        }
        let conn = t_sqlite::open_conn()?;
        crate::ai::face_review::people(&conn, &search)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn get_person_merge_preview(
    request: crate::ai::persons::PreviewRequest,
) -> Result<crate::ai::persons::MergePreview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = FILE_REFRESH_LIBRARY_LOCK
            .try_read()
            .map_err(|_| "Library is changing; retry shortly")?;
        if t_config::current_library_id()? != request.library_id {
            return Err("Library changed; reopen person management".into());
        }
        if crate::ai::settings::active(crate::ai::types::Task::Face)?.profile() != request.profile {
            return Err("Face model changed; reopen person management".into());
        }
        let conn = t_sqlite::open_conn()?;
        crate::ai::persons::preview(&conn, request.target_person_id, &request.source_person_ids)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn merge_persons(
    app_handle: AppHandle,
    request: crate::ai::persons::MergeRequest,
) -> Result<crate::ai::persons::MergeResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = FILE_REFRESH_LIBRARY_LOCK
            .try_write()
            .map_err(|_| "Finish or stop inference before merging people")?;
        if t_config::current_library_id()? != request.library_id {
            return Err("Library changed; reopen person management".into());
        }
        if crate::ai::settings::active(crate::ai::types::Task::Face)?.profile() != request.profile {
            return Err("Face model changed; reload the merge preview".into());
        }
        let conn = t_sqlite::open_conn()?;
        let result = crate::ai::persons::merge(&conn, &request.preview)?;
        let _ = Person::update_thumbnail(result.person_id);
        let mut payload = serde_json::to_value(&result).map_err(|e| e.to_string())?;
        payload["library_id"] = serde_json::json!(request.library_id);
        payload["mode"] = serde_json::json!("merge");
        let _ = app_handle.emit("face-data-changed", payload.clone());
        let _ = app_handle.emit("face-person-changed", payload);
        Ok(result)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn set_person_hidden(
    app_handle: AppHandle,
    library_id: String,
    person_id: i64,
    hidden: bool,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = FILE_REFRESH_LIBRARY_LOCK.try_write().map_err(|_| "Finish or stop inference before editing people")?;
        if t_config::current_library_id()? != library_id { return Err("Library changed; refresh people".into()); }
        let conn = t_sqlite::open_conn()?;
        crate::ai::persons::set_hidden(&conn,person_id,hidden)?;
        let _ = app_handle.emit("face-person-changed",serde_json::json!({"library_id":library_id,"personId":person_id,"hidden":hidden,"mode":"visibility","membershipChanged":false}));
        Ok(())
    }).await.map_err(|e|e.to_string())?
}

#[tauri::command]
pub async fn set_person_cover(
    app_handle: AppHandle,
    library_id: String,
    profile: String,
    person_id: i64,
    item: crate::ai::face_review::ReviewItem,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = FILE_REFRESH_LIBRARY_LOCK.try_write().map_err(|_| "Finish or stop inference before choosing a cover")?;
        if t_config::current_library_id()? != library_id { return Err("Library changed; reopen person management".into()); }
        if crate::ai::settings::active(crate::ai::types::Task::Face)?.profile() != profile { return Err("Face model changed; refresh people".into()); }
        let conn = t_sqlite::open_conn()?;
        crate::ai::persons::set_cover(&conn,person_id,&item)?;
        let thumbnail = Person::get_thumbnail(person_id)?;
        let _ = app_handle.emit("face-data-changed",serde_json::json!({"library_id":library_id,"file_id":item.file_id}));
        let _ = app_handle.emit("face-person-changed",serde_json::json!({"library_id":library_id,"personId":person_id,"thumbnail":thumbnail,"mode":"cover","membershipChanged":false}));
        Ok(())
    }).await.map_err(|e|e.to_string())?
}

/// delete a person
#[tauri::command]
pub fn delete_person(person_id: i64) -> Result<usize, String> {
    let _guard = FILE_REFRESH_LIBRARY_LOCK.try_write().map_err(|_| "Stop running inference/library operations before changing face data")?;
    Person::delete(person_id).map_err(|e| format!("Error while deleting person: {}", e))
}

/// get faces for a file
#[tauri::command]
pub fn get_faces_for_file(file_id: i64) -> Result<Vec<t_sqlite::Face>, String> {
    t_sqlite::Face::get_for_file(file_id)
        .map_err(|e| format!("Error while getting faces for file: {}", e))
}

/// Get a single person's face thumbnail (Base64 encoded).
#[tauri::command]
pub fn get_person_thumbnail(person_id: i64) -> Result<Option<String>, String> {
    t_sqlite::Person::get_thumbnail(person_id)
        .map_err(|e| format!("Error while getting person thumbnail: {}", e))
}

// ----------------------------------------------------------------------------
// Deduplication Commands
// ----------------------------------------------------------------------------

#[tauri::command]
pub fn dedup_start_scan(
    app_handle: tauri::AppHandle,
    state: tauri::State<'_, crate::t_dedup::DedupState>,
    params: Option<crate::t_sqlite::QueryParams>,
    collection_id: Option<i64>,
    file_ids: Option<Vec<i64>>,
    library_id: Option<String>,
    keep_rules: Option<crate::t_dedup::KeepRules>,
    group_raw_pairs: Option<bool>,
) -> Result<(), String> {
    let _admission = foreground_task_admission(library_id.as_deref())?;
    crate::t_dedup::start_scan(app_handle, state, params, collection_id, file_ids, keep_rules, group_raw_pairs.unwrap_or(false))
}

#[tauri::command]
pub fn dedup_get_scan_status(
    state: tauri::State<'_, crate::t_dedup::DedupState>,
) -> Result<crate::t_dedup::DedupScanStatus, String> {
    let mut status = state.status.lock().unwrap().clone();
    status.is_scanning = state.is_scanning.load(std::sync::atomic::Ordering::SeqCst);
    Ok(status.clone())
}

#[tauri::command]
pub fn dedup_cancel_scan(
    state: tauri::State<'_, crate::t_dedup::DedupState>,
) -> Result<(), String> {
    state
        .cancel_flag
        .store(true, std::sync::atomic::Ordering::SeqCst);
    Ok(())
}

#[tauri::command]
pub fn dedup_list_groups(
    page: u32,
    page_size: u32,
    sort_by: String, // E.g., "size_desc", "count_desc"
    filter: String,  // E.g., "all", "unreviewed"
    group_raw_pairs: bool,
) -> Result<Vec<crate::t_dedup::DedupGroup>, String> {
    crate::t_dedup::list_groups(page, page_size, &sort_by, &filter, group_raw_pairs)
}

#[tauri::command]
pub async fn dedup_get_overview(library_id: String, group_raw_pairs: bool) -> Result<crate::t_dedup::DedupOverview, String> {
    tauri::async_runtime::spawn_blocking(move || {
        with_current_library(&library_id, || crate::t_dedup::get_overview(group_raw_pairs))
    })
    .await
    .map_err(|error| format!("Failed to load dedup overview ({error})"))?
}

#[tauri::command]
pub fn dedup_set_keep(group_id: i64, file_id: i64, group_raw_pairs: Option<bool>) -> Result<(), String> {
    crate::t_dedup::set_keep(group_id, file_id, group_raw_pairs.unwrap_or(false))
}

#[tauri::command]
pub fn dedup_get_group_items(
    group_id: i64,
    group_raw_pairs: bool,
) -> Result<Vec<crate::t_dedup::DedupGroupItem>, String> {
    crate::t_dedup::group_items(group_id, group_raw_pairs)
}

#[tauri::command]
pub async fn dedup_delete(
    request: crate::t_dedup::DedupDeleteRequest,
) -> Result<crate::t_dedup::DedupDeleteResult, String> {
    tauri::async_runtime::spawn_blocking(move || crate::t_dedup::delete(request))
        .await
        .map_err(|e| format!("Failed to run dedup delete: {}", e))?
}

// ----------------------------------------------------------------------------
// Backup / Restore Commands
// ----------------------------------------------------------------------------

#[tauri::command]
pub fn get_db_storage_info() -> Result<Vec<t_storage::DbStorageInfo>, String> {
    t_storage::get_db_storage_info()
}

#[tauri::command]
pub async fn backup_databases(
    library_ids: Vec<String>,
    dest_path: String,
    preferences: Option<serde_json::Value>,
) -> Result<t_storage::BackupResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        t_storage::backup_databases(&library_ids, &dest_path, preferences)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn parse_backup_file(path: String) -> Result<t_storage::BackupMetaData, String> {
    tauri::async_runtime::spawn_blocking(move || t_storage::parse_backup_file(&path))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn restore_databases(
    backup_path: String,
    selections: Vec<t_storage::RestoreSelection>,
    restore_settings: Option<bool>,
) -> Result<t_storage::RestoreResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        t_storage::restore_databases(&backup_path, &selections, restore_settings.unwrap_or(false))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn get_restored_ui_preferences() -> Result<Option<serde_json::Value>, String> {
    t_storage::restored_ui_preferences()
}

#[cfg(all(test, debug_assertions))]
mod metadata_refresh_tests {
    use super::*;

    #[test]
    fn manual_refresh_invalidates_changed_cloud_content_but_preserves_color_backfill_and_edits() {
        const CHILD: &str = "LAP_METADATA_REFRESH_TEST_CHILD";
        if let Ok(nonce) = std::env::var(CHILD) {
            let root = PathBuf::from(std::env::var_os("LAP_TEST_DATA_DIR").unwrap());
            assert!(root.is_absolute());
            assert!(root.file_name().unwrap().to_string_lossy().starts_with("lap-metadata-refresh-"));
            assert_eq!(fs::read_to_string(root.join("test-marker")).unwrap(), nonce);
            assert_eq!(t_config::get_app_data_dir().unwrap(), root);
            t_config::load_app_config().unwrap();
            t_sqlite::create_db().unwrap();
            crate::metadata::xmp::set_xmp_import_enabled(false);
            {
                let conn = t_sqlite::open_conn().unwrap();
                conn.execute("INSERT INTO albums(id,name,path) VALUES(1,'Fixture',?1)",
                    [root.to_str().unwrap()]).unwrap();
                conn.execute("INSERT INTO afolders(id,album_id,name,path) VALUES(1,1,'Fixture',?1)",
                    [root.to_str().unwrap()]).unwrap();
                crate::ai::face_annotations::ensure_schema(&conn).unwrap();
                conn.execute("INSERT INTO persons(id,name,manual) VALUES(1,'Keep person',1)", []).unwrap();
            }
            for (id, changed_content) in [(1, true), (2, false)] {
                let name = format!("photo-{id}.png");
                let path = root.join(&name);
                image::RgbImage::new(320, 240).save(&path).unwrap();
                let original = fs::read(&path).unwrap();
                let info = t_utils::FileInfo::new(path.to_str().unwrap()).unwrap();
                {
                    let conn = t_sqlite::open_conn().unwrap();
                    // A cloud stat update clears geometry; a color-only backfill retains it.
                    let width = (!changed_content).then_some(320);
                    let height = (!changed_content).then_some(240);
                    conn.execute("INSERT INTO afiles(id,folder_id,name,file_type,size,modified_at,width,height,
                            cloud_only,metadata_pending,title,comments,rating,is_favorite,culling_flag,rotate,embeds,has_faces)
                        VALUES(?1,1,?2,1,?3,?4,?5,?6,0,1,'Keep title','Keep comment',4,1,1,90,X'01020304',1)",
                        rusqlite::params![id, name, info.file_size, info.modified, width, height]).unwrap();
                    conn.execute(r#"INSERT INTO face_annotations(id,file_id,person_id,kind,region,source_modified_at,
                            source_size,created_at,updated_at)
                        VALUES(?1,?1,1,'confirmed','{"x":0.1,"y":0.1,"width":0.2,"height":0.2}',?2,?3,1,1)"#,
                        rusqlite::params![id, info.modified, info.file_size]).unwrap();
                    conn.execute("INSERT INTO faces(file_id,bbox,embedding,person_id,annotation_id) VALUES
                        (?1,NULL,X'01020304',NULL,NULL),(?1,NULL,NULL,1,?1)", [id]).unwrap();
                }

                let result = refresh_file(id).unwrap().unwrap();
                assert!(!result.skipped && result.error.is_none());
                assert_eq!(result.size_delta, 0, "stat was already synchronized before refresh");
                assert_eq!((result.file.width, result.file.height), (Some(320), Some(240)));
                assert!(!result.file.cloud_only && !result.file.metadata_pending);
                assert_eq!((result.file.title.as_deref(), result.file.comments.as_deref(), result.file.rating,
                    result.file.is_favorite, result.file.culling_flag, result.file.rotate),
                    (Some("Keep title"), Some("Keep comment"), Some(4), Some(true), Some(1), Some(90)));
                let conn = t_sqlite::open_conn().unwrap();
                let (embedding, has_faces, faces): (Option<Vec<u8>>, i64, i64) = conn.query_row(
                    "SELECT embeds,has_faces,(SELECT COUNT(*) FROM faces WHERE file_id=?1) FROM afiles WHERE id=?1",
                    [id], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?))).unwrap();
                if changed_content {
                    assert_eq!((embedding, has_faces, faces), (None, 0, 0),
                        "unknown geometry must invalidate old vectors and automatic face results");
                } else {
                    assert_eq!((embedding, has_faces, faces), (Some(vec![1, 2, 3, 4]), 1, 2),
                        "color backfill must preserve recognition even without EXIF orientation");
                }
                assert_eq!(conn.query_row(
                    "SELECT person_id,kind,region FROM face_annotations WHERE file_id=?1", [id],
                    |row| Ok((row.get::<_,i64>(0)?, row.get::<_,String>(1)?, row.get::<_,String>(2)?))).unwrap(),
                    (1, "confirmed".into(), "{\"x\":0.1,\"y\":0.1,\"width\":0.2,\"height\":0.2}".into()),
                    "manual face annotations must survive derived-result invalidation");
                assert_eq!(fs::read(&path).unwrap(), original);
            }
            return;
        }
        // Keep all real global config/SQLite calls in a child process with a disposable data root.
        let root = std::env::temp_dir().join(format!("lap-metadata-refresh-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        let nonce = uuid::Uuid::new_v4().to_string();
        fs::write(root.join("test-marker"), &nonce).unwrap();
        let result = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "t_cmds::metadata_refresh_tests::manual_refresh_invalidates_changed_cloud_content_but_preserves_color_backfill_and_edits", "--nocapture"])
            .env("LAP_TEST_DATA_DIR", &root).env(CHILD, nonce).output();
        fs::remove_dir_all(&root).unwrap();
        let result = result.unwrap();
        assert!(result.status.success(), "child test failed:\n{}\n{}",
            String::from_utf8_lossy(&result.stdout), String::from_utf8_lossy(&result.stderr));
    }
}

#[cfg(test)]
mod system_locale_tests {
    use super::*;

    #[test]
    fn regional_identifiers_are_valid_for_intl() {
        assert_eq!(normalize_locale_identifier("en_CH"), Some("en-CH".into()));
        assert_eq!(
            normalize_locale_identifier("fr_CH.UTF-8"),
            Some("fr-CH".into())
        );
        assert_eq!(
            normalize_locale_identifier("de_DE@euro"),
            Some("de-DE".into())
        );
        assert_eq!(normalize_locale_identifier("C.UTF-8"), Some("en-US".into()));
        assert_eq!(normalize_locale_identifier("POSIX"), Some("en-US".into()));
        assert_eq!(normalize_locale_identifier(""), None);
    }

    #[test]
    fn linux_uses_time_category_and_ignores_translation_preferences() {
        let get = |key: &str| match key {
            "LANGUAGE" | "LC_MESSAGES" | "LANG" => Some("en_US.UTF-8".into()),
            "LC_TIME" => Some("fr_CH.UTF-8".into()),
            _ => None,
        };
        assert_eq!(time_locale_from_env(get), Some("fr-CH".into()));
        assert_eq!(
            time_locale_from_env(|key| {
                if key == "LC_ALL" {
                    Some("de_DE.UTF-8".into())
                } else {
                    get(key)
                }
            }),
            Some("de-DE".into())
        );
        assert_eq!(
            time_locale_from_env(|key| {
                if key == "LC_TIME" || key == "LC_ALL" {
                    Some(String::new())
                } else {
                    get(key)
                }
            }),
            Some("en-US".into())
        );
        assert_eq!(time_locale_from_env(|_| None), None);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_region_matches_current_locale() {
        let identifier = objc2_foundation::NSLocale::currentLocale()
            .localeIdentifier()
            .to_string();
        assert_eq!(
            get_system_region_locale().unwrap(),
            normalize_locale_identifier(&identifier)
        );
        assert!(get_system_region_locale().unwrap().is_some());
    }
}

#[cfg(test)]
mod gstreamer_probe_tests {
    use super::gstreamer_element_missing;

    #[test]
    fn only_explicit_missing_element_disables_preview() {
        let missing = b"No such element or plugin 'autoaudiosink'\n";
        assert!(gstreamer_element_missing(Some(255), missing));
        assert!(!gstreamer_element_missing(Some(0), missing));
        assert!(!gstreamer_element_missing(None, missing));
        assert!(!gstreamer_element_missing(Some(127), b"error while loading shared libraries"));
        assert!(!gstreamer_element_missing(Some(1), b"unknown failure"));
    }
}

#[cfg(test)]
mod raw_display_library_tests {
    use super::{drain_library_scans, foreground_task_admission, with_library_context};
    use std::sync::{Arc, Mutex, RwLock, TryLockError, mpsc};

    #[test]
    fn raw_display_rejects_queued_work_after_library_switch() {
        let lock = RwLock::new(());
        let mut ran = false;
        let result = with_library_context(&lock, "library-a", || Ok("library-b".into()), || {
            ran = true;
            Ok(())
        });
        assert_eq!(result.unwrap_err(), "Library changed");
        assert!(!ran, "stale requests must not read or write the new database");
    }

    #[test]
    fn raw_display_allows_concurrent_readers_while_blocking_switches() {
        let lock = Arc::new(RwLock::new(()));
        let (started_tx, started_rx) = mpsc::channel();
        let mut releases = Vec::new();
        let mut workers = Vec::new();
        for _ in 0..4 {
            let lock = lock.clone();
            let started = started_tx.clone();
            let (release_tx, release_rx) = mpsc::channel();
            releases.push(release_tx);
            workers.push(std::thread::spawn(move || {
                with_library_context(&lock, "library-a", || Ok("library-a".into()), || {
                    started.send(()).unwrap();
                    release_rx.recv().unwrap();
                    Ok(())
                })
            }));
        }
        let concurrent = (0..4).all(|_| started_rx.recv_timeout(std::time::Duration::from_secs(2)).is_ok());
        let switch_blocked = matches!(lock.try_write(), Err(TryLockError::WouldBlock));
        for release in releases { release.send(()).unwrap(); }
        for worker in workers { worker.join().unwrap().unwrap(); }
        assert!(concurrent, "all four readers must enter before decoding completes");
        assert!(switch_blocked, "switches must wait until cache writes complete");
        assert!(lock.try_write().is_ok());
    }

    #[test]
    fn raw_display_keeps_library_locked_through_cache_write() {
        let lock = Arc::new(RwLock::new(()));
        let current = Arc::new(Mutex::new("library-a".to_string()));
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let worker_lock = lock.clone();
        let worker_current = current.clone();
        let worker = std::thread::spawn(move || {
            with_library_context(&worker_lock, "library-a", || Ok(worker_current.lock().unwrap().clone()), || {
                started_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                assert_eq!(*worker_current.lock().unwrap(), "library-a");
                Ok(())
            })
        });
        started_rx.recv().unwrap();
        assert!(matches!(lock.try_write(), Err(TryLockError::WouldBlock)));
        release_tx.send(()).unwrap();
        worker.join().unwrap().unwrap();
        let guard = lock.write().unwrap();
        *current.lock().unwrap() = "library-b".into();
        drop(guard);
        assert!(with_library_context(&lock, "library-a", || Ok(current.lock().unwrap().clone()), || Ok(())).is_err());
    }

    #[test]
    fn deleting_or_switching_a_library_drains_scans_before_reopening_admission() {
        let cancellation = Arc::new(Mutex::new(std::collections::HashMap::new()));
        let album = 9_000_000_001;
        let active = crate::t_utils::AlbumScanGuard::acquire(album, cancellation.clone()).unwrap();
        let worker_cancel = cancellation.clone();
        let worker = std::thread::spawn(move || {
            tauri::async_runtime::block_on(drain_library_scans(worker_cancel)).unwrap()
        });
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !cancellation
            .lock()
            .unwrap()
            .get(&album)
            .copied()
            .unwrap_or(false)
        {
            assert!(std::time::Instant::now() < deadline);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(
            !worker.is_finished(),
            "the library must stay selected until blocking scan work exits"
        );
        assert!(crate::t_utils::AlbumScanGuard::acquire(album + 1, cancellation.clone()).is_err());
        drop(active);
        let admission = worker.join().unwrap();
        assert!(crate::t_utils::AlbumScanGuard::acquire(album + 1, cancellation.clone()).is_err());
        drop(admission);
        assert!(crate::t_utils::AlbumScanGuard::acquire(album + 1, cancellation).is_ok());
    }

    #[test]
    fn foreground_task_acceptance_cannot_slip_past_a_library_transition() {
        let accepted = foreground_task_admission(None).unwrap();
        let paused = crate::ai::vision_jobs::pause_admission();
        assert!(foreground_task_admission(None).is_err());
        assert!(
            super::FILE_REFRESH_LIBRARY_LOCK.try_write().is_err(),
            "a task must finish reserving its running state before the transition can check it"
        );
        drop(accepted);
        let writer = super::FILE_REFRESH_LIBRARY_LOCK.try_write().unwrap();
        assert!(foreground_task_admission(None).is_err());
        drop(writer);
        drop(paused);
        assert!(foreground_task_admission(None).is_ok());
    }
}

#[cfg(test)]
mod culling_persistence_tests {
    use super::{set_file_culling_flag, set_file_rating, set_file_favorite};
    use crate::t_sqlite::{TEST_DB_PATH, clear_conn_pool, open_conn};

    struct TestDbDir(std::path::PathBuf);
    impl Drop for TestDbDir {
        fn drop(&mut self) {
            clear_conn_pool();
            TEST_DB_PATH.with(|path| path.replace(None));
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn set_file_culling_flag_rejects_missing_id_and_persists_valid_updates() {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = TestDbDir(std::env::temp_dir().join(format!("lap-culling-test-{unique}")));
        std::fs::create_dir(&dir.0).unwrap();
        let db_path = dir.0.join("catalog.db");
        TEST_DB_PATH.with(|path| path.replace(Some(db_path.to_str().unwrap().into())));

        {
            let conn = open_conn().unwrap();
            conn.execute_batch(
                "CREATE TABLE afiles(id INTEGER PRIMARY KEY, culling_flag INTEGER NOT NULL DEFAULT 0, rating INTEGER NOT NULL DEFAULT 0, is_favorite INTEGER NOT NULL DEFAULT 0);
                 INSERT INTO afiles(id, culling_flag) VALUES (42, 0);",
            )
            .unwrap();
        }

        assert!(set_file_culling_flag(999, 2).is_err());
        assert!(set_file_rating(999, 5).is_err());
        assert!(set_file_favorite(999, true).is_err());
        assert_eq!(set_file_rating(42, 99).unwrap(), 1);
        assert_eq!(set_file_favorite(42, true).unwrap(), 1);
        assert_eq!(set_file_culling_flag(42, 2).unwrap(), 1);
        assert_eq!(set_file_culling_flag(42, 99).unwrap(), 1);

        let verify_conn = rusqlite::Connection::open(&db_path).unwrap();
        let persisted: i32 = verify_conn
            .query_row("SELECT culling_flag FROM afiles WHERE id = 42", [], |row| row.get(0))
            .unwrap();
        assert_eq!(persisted, 2);
        let (rating, favorite): (i32, bool) = verify_conn
            .query_row("SELECT rating, is_favorite FROM afiles WHERE id = 42", [], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap();
        assert_eq!(rating, 5);
        assert!(favorite);
    }
}
