/**
 * App configuration management.
 * Handles app-config.json for multi-library support.
 * project: Lap
 * author:  julyx10
 * date:    2026-01-15
 */
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, RwLock};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use uuid::Uuid;
use crate::t_storage;

static APP_IDENTIFIER: OnceLock<String> = OnceLock::new();
static CONFIG_IO_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static CURRENT_LIBRARY_ID: RwLock<Option<String>> = RwLock::new(None);

pub fn current_library_id() -> Result<String, String> {
    if let Some(id) = CURRENT_LIBRARY_ID.read().map_err(|e| e.to_string())?.clone() {
        return Ok(id);
    }
    Ok(load_app_config()?.current_library_id)
}


pub fn set_app_identifier(identifier: &str) {
    let _ = APP_IDENTIFIER.set(identifier.to_string());
}

fn config_io_lock() -> &'static Mutex<()> {
    CONFIG_IO_LOCK.get_or_init(|| Mutex::new(()))
}

/// Backup restoration commits its database files and catalogue under the same
/// lock as ordinary configuration writes. The current library never changes.
pub(crate) fn with_locked_app_config<T>(
    operation: impl FnOnce(AppConfig, PathBuf) -> Result<T, String>,
) -> Result<T, String> {
    let _guard = config_io_lock()
        .lock()
        .map_err(|_| "Config lock poisoned")?;
    operation(load_app_config_locked()?, get_config_file_path()?)
}

// ============================================================================
// LibraryState sub-structs for per-library config persistence
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AlbumState {
    pub id: i64,
    #[serde(alias = "folder_id")]
    pub folder_id: Option<i64>,
    #[serde(alias = "folder_path")]
    pub folder_path: String,
    pub selected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SmartAlbumState {
    #[serde(default = "default_smart_album_type")]
    pub r#type: String,
    pub id: Option<Value>,
}

fn default_smart_album_type() -> String {
    "system".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SmartAlbumRuleState {
    pub id: String,
    pub field: String,
    pub operator: String,
    pub value: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartAlbumQueryState {
    #[serde(default = "default_smart_album_query_version")]
    pub version: i32,
    #[serde(default = "default_smart_album_match")]
    pub r#match: String,
    #[serde(default)]
    pub rules: Vec<SmartAlbumRuleState>,
    #[serde(default)]
    pub include_file_ids: Vec<i64>,
    #[serde(default)]
    pub exclude_file_ids: Vec<i64>,
}

fn default_smart_album_query_version() -> i32 {
    1
}

fn default_smart_album_match() -> String {
    "all".to_string()
}

impl Default for SmartAlbumQueryState {
    fn default() -> Self {
        Self {
            version: default_smart_album_query_version(),
            r#match: default_smart_album_match(),
            rules: Vec::new(),
            include_file_ids: Vec::new(),
            exclude_file_ids: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartAlbumSortState {
    pub r#type: i64,
    pub order: i64,
}

impl Default for SmartAlbumSortState {
    fn default() -> Self {
        Self {
            r#type: 0,
            order: 1,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SmartAlbumGroupState {
    pub r#type: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CustomSmartAlbumState {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default = "default_smart_folder_expanded")]
    pub expanded: bool,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_smart_album_source")]
    pub source: String,
    #[serde(default)]
    pub theme_pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme_template_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme_name_key: Option<String>,
    #[serde(default)]
    pub query: SmartAlbumQueryState,
    #[serde(default)]
    pub sort: SmartAlbumSortState,
    #[serde(default)]
    pub group: SmartAlbumGroupState,
    #[serde(default)]
    pub cover_file_id: Option<i64>,
    #[serde(default)]
    pub count: Option<i64>,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

fn default_smart_folder_expanded() -> bool { true }

fn default_smart_album_source() -> String {
    "rules".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryPanelState {
    #[serde(default = "default_library_item")]
    pub item: String,
    #[serde(default, alias = "smart_id")]
    pub smart_id: Option<String>,
    #[serde(default = "default_ratings_expanded", alias = "ratings_expanded")]
    pub ratings_expanded: bool,
    #[serde(default = "default_culling_expanded", alias = "culling_expanded")]
    pub culling_expanded: bool,
    #[serde(default = "default_subjects_expanded", alias = "subjects_expanded")]
    pub subjects_expanded: bool,
    #[serde(default)]
    pub theme_defaults_version: u32,
    #[serde(default)]
    pub subject_counts: HashMap<String, i64>,
}

fn default_library_item() -> String {
    "all-files".to_string()
}

fn default_subjects_expanded() -> bool {
    true
}

fn default_culling_expanded() -> bool {
    true
}

fn default_ratings_expanded() -> bool {
    true
}

impl Default for LibraryPanelState {
    fn default() -> Self {
        Self {
            item: default_library_item(),
            smart_id: None,
            ratings_expanded: default_ratings_expanded(),
            culling_expanded: default_culling_expanded(),
            subjects_expanded: default_subjects_expanded(),
            theme_defaults_version: 0,
            subject_counts: HashMap::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RatingState {
    pub item: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CullingState {
    #[serde(default = "default_culling_item")]
    pub item: String,
}

fn default_culling_item() -> String {
    "pick".to_string()
}

impl Default for CullingState {
    fn default() -> Self {
        Self {
            item: default_culling_item(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TagState {
    pub id: Option<i64>,
    #[serde(default)]
    pub multi: bool,
    #[serde(default)]
    pub previous_id: Option<i64>,
    #[serde(default)]
    pub selected_ids: Vec<i64>,
    #[serde(default)]
    pub match_any: bool,
    #[serde(default)]
    pub collapsed_tag_ids: Vec<i64>,
    #[serde(default)]
    pub assign_collapsed_tag_ids: Vec<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CalendarState {
    pub year: Option<i32>,
    pub month: Option<i32>,
    pub date: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CameraState {
    pub make: Option<String>,
    pub model: Option<String>,
    pub lens_make: Option<String>,
    pub lens_model: Option<String>,
}

impl Default for TagState {
    fn default() -> Self {
        Self {
            id: None,
            multi: false,
            previous_id: None,
            selected_ids: Vec::new(),
            match_any: false,
            collapsed_tag_ids: Vec::new(),
            assign_collapsed_tag_ids: Vec::new(),
        }
    }
}

impl Default for CameraState {
    fn default() -> Self {
        Self {
            make: None,
            model: None,
            lens_make: None,
            lens_model: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LocationState {
    pub cc: Option<String>,
    pub admin1: Option<String>,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SearchHistoryEntry {
    Legacy(String),
    Rich(SearchHistoryItem),
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SearchHistoryItem {
    pub text: String,
    pub file_id: Option<i64>,
    #[serde(default)]
    pub count: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct SearchState {
    #[serde(default, alias = "search_type")]
    pub search_type: i32,
    #[serde(alias = "search_text")]
    pub search_text: String,
    #[serde(alias = "search_history")]
    pub search_history: Vec<SearchHistoryEntry>,
    #[serde(alias = "search_history_index")]
    pub search_history_index: i32,
    #[serde(alias = "similar_image_history")]
    pub similar_image_history: Vec<i64>,
    #[serde(alias = "similar_image_history_index")]
    pub similar_image_history_index: i32,
    #[serde(alias = "file_name")]
    pub file_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct CollectionState {
    #[serde(default, alias = "selected_id")]
    pub selected_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct DestFolderState {
    #[serde(alias = "album_id")]
    pub album_id: Option<i64>,
    #[serde(alias = "folder_id")]
    pub folder_id: Option<i64>,
    #[serde(alias = "folder_path")]
    pub folder_path: Option<String>,
    pub selected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct PersonState {
    pub id: Option<i64>,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct OcrPanelState {
    pub state: String,
    pub text: String,
}
impl Default for OcrPanelState {
    fn default() -> Self {
        Self {
            state: "all".into(),
            text: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ObjectPanelState {
    pub state: String,
    pub class_key: String,
    pub class_name: String,
    pub min_count: i64,
}
impl Default for ObjectPanelState {
    fn default() -> Self {
        Self {
            state: "all".into(),
            class_key: String::new(),
            class_name: String::new(),
            min_count: 1,
        }
    }
}

/// Per-library state that persists across sessions
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct LibraryState {
    #[serde(default)]
    pub library: LibraryPanelState,
    pub album: AlbumState,
    #[serde(default)]
    pub smart_album: SmartAlbumState,
    #[serde(default)]
    pub smart_albums: Vec<CustomSmartAlbumState>,
    #[serde(default)]
    pub dedup_preferred_folder_ids: Vec<i64>,
    #[serde(default)]
    pub rating: RatingState,
    #[serde(default)]
    pub culling: CullingState,
    pub tag: TagState,
    pub calendar: CalendarState,
    pub camera: CameraState,
    pub location: LocationState,
    #[serde(default)]
    pub person: PersonState,
    #[serde(default)]
    pub ocr: OcrPanelState,
    #[serde(default)]
    pub objects: ObjectPanelState,
    #[serde(default)]
    pub collection: CollectionState,
    pub search: SearchState,
    #[serde(alias = "dest_folder")]
    pub dest_folder: DestFolderState,
}

// ============================================================================
// Library and AppConfig structs
// ============================================================================

/// Library entry in the config
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Library {
    pub id: String,
    pub name: String,
    pub created_at: i64,
    #[serde(default)]
    pub state: LibraryState,
    #[serde(default)]
    pub hidden: bool,
}

/// App configuration stored in app-config.json
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub debug: bool,
    #[serde(default = "default_last_selected_item_index")]
    pub last_selected_item_index: i64,
    #[serde(default)]
    pub db_storage_dir: Option<String>,
    #[serde(default)]
    pub thumbnail_cache_dir: Option<String>,
    #[serde(default)]
    pub network_proxy_url: Option<String>,
    #[serde(default)]
    pub map_services: Option<crate::t_map::Settings>,
    pub current_library_id: String,
    pub libraries: Vec<Library>,
}

fn default_last_selected_item_index() -> i64 {
    -1
}

impl Default for AppConfig {
    fn default() -> Self {
        let now = chrono::Utc::now().timestamp();
        Self {
            debug: false,
            last_selected_item_index: default_last_selected_item_index(),
            db_storage_dir: None,
            thumbnail_cache_dir: None,
            network_proxy_url: None,
            map_services: None,
            current_library_id: "default".to_string(),
            libraries: vec![Library {
                id: "default".to_string(),
                name: "Default Library".to_string(),
                created_at: now,
                state: LibraryState::default(),
                hidden: false,
            }],
        }
    }
}

/// Get the AppData directory for app
pub fn get_app_data_dir() -> Result<PathBuf, String> {
    #[cfg(debug_assertions)]
    if let Some(path) = std::env::var_os("LAP_TEST_DATA_DIR") {
        let path = PathBuf::from(path);
        if !path.is_absolute() {
            return Err("LAP_TEST_DATA_DIR must be absolute".into());
        }
        return Ok(path);
    }
    let app_dir_name = get_app_data_folder_name();
    dirs::data_local_dir()
        .ok_or_else(|| "Failed to get the local AppData directory".to_string())
        .map(|p| p.join(app_dir_name))
}

fn get_app_data_folder_name() -> String {
    let identifier = APP_IDENTIFIER
        .get()
        .cloned()
        .unwrap_or_else(|| "com.julyx10.lap".to_string());

    if cfg!(debug_assertions) {
        format!("{}.debug", identifier)
    } else {
        identifier
    }
}

/// Get the cache directory for app-managed temporary data.
/// macos: ~/Library/Caches/com.julyx10.lap
/// windows: C:\Users\<username>\AppData\Local\com.julyx10.lap\cache
/// linux: ~/.cache/com.julyx10.lap
pub fn get_app_cache_dir() -> Result<PathBuf, String> {
    #[cfg(debug_assertions)]
    if std::env::var_os("LAP_TEST_DATA_DIR").is_some() {
        return Ok(get_app_data_dir()?.join("cache"));
    }
    let app_dir_name = get_app_data_folder_name();
    dirs::cache_dir()
        .ok_or_else(|| "Failed to get the local cache directory".to_string())
        .map(|p| p.join(app_dir_name))
}

/// Get the libraries directory path
pub fn get_libraries_dir() -> Result<PathBuf, String> {
    let app_dir = get_app_data_dir()?;
    let lib_dir = app_dir.join("libraries");
    fs::create_dir_all(&lib_dir)
        .map_err(|e| format!("Failed to create libraries directory: {}", e))?;
    Ok(lib_dir)
}

/// Get the app-config.json file path
pub fn get_config_file_path() -> Result<PathBuf, String> {
    let app_dir = get_app_data_dir()?;
    fs::create_dir_all(&app_dir)
        .map_err(|e| format!("Failed to create AppData directory: {}", e))?;
    Ok(app_dir.join("app-config.json"))
}

/// Load app config from file, create default if not exists
pub fn load_app_config() -> Result<AppConfig, String> {
    let _guard = config_io_lock()
        .lock()
        .map_err(|_| "Config lock poisoned".to_string())?;
    let config = load_app_config_locked()?;
    {
        let mut active=CURRENT_LIBRARY_ID.write().map_err(|e|e.to_string())?;
        if active.as_deref()!=Some(config.current_library_id.as_str()) {crate::t_private_lock::library_changed();}
        *active=Some(config.current_library_id.clone());
    }
    Ok(config)
}

fn load_app_config_locked() -> Result<AppConfig, String> {
    let config_path = get_config_file_path()?;

    if config_path.exists() {
        // Retry briefly in case another process is atomically replacing the file.
        let mut last_err: Option<String> = None;
        for _ in 0..3 {
            let content = fs::read_to_string(&config_path)
                .map_err(|e| format!("Failed to read config file: {}", e))?;

            match serde_json::from_str::<AppConfig>(&content) {
                Ok(config) => return Ok(config),
                Err(parse_err) => {
                    // Handle rare corruption patterns (e.g. concatenated JSON objects)
                    if let Some(config) = parse_first_json_object::<AppConfig>(&content) {
                        let _ = save_app_config_locked(&config);
                        return Ok(config);
                    }

                    last_err = Some(format!("Failed to parse config file: {}", parse_err));
                    thread::sleep(Duration::from_millis(30));
                }
            }
        }

        // Keep the bad file for diagnosis and recover as much as possible.
        let backup_msg = backup_corrupt_config(&config_path)
            .map(|p| format!(" Backed up to '{}'.", p.display()))
            .unwrap_or_else(|e| format!(" Backup failed: {}.", e));
        let parse_msg = last_err.unwrap_or_else(|| "Failed to parse config file".to_string());

        match recover_app_config_from_library_dbs() {
            Ok(recovered) => {
                eprintln!(
                    "{}{} Recovered app config from existing library database files.",
                    parse_msg, backup_msg
                );
                save_app_config_locked(&recovered)?;
                Ok(recovered)
            }
            Err(recover_err) => {
                eprintln!(
                    "{}{} Failed to recover from library DB files: {}. Falling back to default config.",
                    parse_msg, backup_msg, recover_err
                );
                let config = AppConfig::default();
                save_app_config_locked(&config)?;
                Ok(config)
            }
        }
    } else {
        // Create default config
        let config = AppConfig::default();
        save_app_config_locked(&config)?;
        Ok(config)
    }
}

/// Apply only this operation's changes to the latest configuration under one lock.
pub(crate) fn update_app_config<T>(
    update: impl FnOnce(&mut AppConfig) -> Result<T, String>,
) -> Result<T, String> {
    update_config_with(
        config_io_lock(),
        load_app_config_locked,
        save_app_config_locked,
        update,
    )
}

fn update_config_with<T>(
    lock: &Mutex<()>,
    load: impl FnOnce() -> Result<AppConfig, String>,
    save: impl FnOnce(&AppConfig) -> Result<(), String>,
    update: impl FnOnce(&mut AppConfig) -> Result<T, String>,
) -> Result<T, String> {
    let _guard = lock
        .lock()
        .map_err(|_| "Config lock poisoned".to_string())?;
    let mut config = load()?;
    let result = update(&mut config)?;
    save(&config)?;
    Ok(result)
}

fn save_app_config_locked(config: &AppConfig) -> Result<(), String> {
    let config_path = get_config_file_path()?;
    let content = serde_json::to_string_pretty(config)
        .map_err(|e| format!("Failed to serialize config: {}", e))?;
    write_atomic(&config_path, &content)
        .map_err(|e| format!("Failed to write config file: {}", e))?;
    {
        let mut active=CURRENT_LIBRARY_ID.write().map_err(|e|e.to_string())?;
        if active.as_deref()!=Some(config.current_library_id.as_str()) {crate::t_private_lock::library_changed();}
        *active=Some(config.current_library_id.clone());
    }
    Ok(())
}

pub(crate) fn set_thumbnail_cache_dir(directory: Option<String>) -> Result<(), String> {
    update_app_config(|config| {
        config.thumbnail_cache_dir = directory;
        Ok(())
    })
}

fn parse_first_json_object<T: for<'de> Deserialize<'de>>(content: &str) -> Option<T> {
    let mut stream = serde_json::Deserializer::from_str(content).into_iter::<T>();
    match stream.next() {
        Some(Ok(value)) => Some(value),
        _ => None,
    }
}

pub(crate) fn write_atomic(path: &Path, content: &str) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or_else(|| "Config path has no parent directory".to_string())?;
    fs::create_dir_all(parent).map_err(|e| format!("Failed to create parent directory: {}", e))?;

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| format!("Failed to get timestamp: {}", e))?
        .as_nanos();
    let tmp_path = parent.join(format!(
        ".{}.tmp-{}-{}",
        path.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("app-config.json"),
        std::process::id(),
        stamp
    ));

    let mut tmp_file =
        fs::File::create(&tmp_path).map_err(|e| format!("Failed to create temp file: {}", e))?;
    tmp_file
        .write_all(content.as_bytes())
        .map_err(|e| format!("Failed to write temp file: {}", e))?;
    tmp_file
        .sync_all()
        .map_err(|e| format!("Failed to sync temp config file: {}", e))?;
    drop(tmp_file);

    match fs::rename(&tmp_path, path) {
        Ok(_) => {
            // Best-effort directory sync to persist rename metadata.
            if let Ok(dir_file) = fs::File::open(parent) {
                let _ = dir_file.sync_all();
            }
            Ok(())
        }
        Err(rename_err) => {
            // Windows fallback: rename may fail when target exists.
            if path.exists() {
                let _ = fs::remove_file(path);
                if fs::rename(&tmp_path, path).is_ok() {
                    if let Ok(dir_file) = fs::File::open(parent) {
                        let _ = dir_file.sync_all();
                    }
                    return Ok(());
                }
            }
            let _ = fs::remove_file(&tmp_path);
            Err(format!(
                "Failed to atomically replace config file: {}",
                rename_err
            ))
        }
    }
}

fn backup_corrupt_config(path: &Path) -> Result<PathBuf, String> {
    let parent = path
        .parent()
        .ok_or_else(|| "Config path has no parent directory".to_string())?;
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("app-config");
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| format!("Failed to get timestamp: {}", e))?
        .as_secs();
    let backup_path = parent.join(format!("{}-corrupt-{}.json", stem, stamp));
    fs::rename(path, &backup_path)
        .or_else(|_| fs::copy(path, &backup_path).map(|_| ()))
        .map_err(|e| format!("Failed to backup corrupted config file: {}", e))?;
    Ok(backup_path)
}

fn recover_app_config_from_library_dbs() -> Result<AppConfig, String> {
    let lib_dir = get_libraries_dir()?;
    let read_dir = fs::read_dir(&lib_dir).map_err(|e| {
        format!(
            "Failed to read libraries directory '{}': {}",
            lib_dir.display(),
            e
        )
    })?;

    let mut libraries: Vec<Library> = Vec::new();
    let now = chrono::Utc::now().timestamp();

    for entry in read_dir {
        let entry =
            entry.map_err(|e| format!("Failed to read libraries directory entry: {}", e))?;
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("db") {
            continue;
        }

        let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if id.trim().is_empty() {
            continue;
        }

        let default_name = if id == "default" {
            "Default Library".to_string()
        } else {
            format!("Library {}", &id.chars().take(8).collect::<String>())
        };
        let created_at = fs::metadata(&path)
            .ok()
            .and_then(|m| m.created().or_else(|_| m.modified()).ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(now);

        libraries.push(Library {
            id: id.to_string(),
            name: default_name,
            created_at,
            state: LibraryState::default(),
            hidden: false,
        });
    }

    if libraries.is_empty() {
        return Err("No library database files found".to_string());
    }

    libraries.sort_by(|a, b| a.created_at.cmp(&b.created_at));

    let current_library_id = if libraries.iter().any(|l| l.id == "default") {
        "default".to_string()
    } else {
        libraries[0].id.clone()
    };

    Ok(AppConfig {
        debug: false,
        last_selected_item_index: default_last_selected_item_index(),
        db_storage_dir: None,
        thumbnail_cache_dir: None,
        network_proxy_url: None,
        map_services: None,
        current_library_id,
        libraries,
    })
}

/// Add a new library
pub fn add_library(name: &str) -> Result<Library, String> {
    update_app_config(|config| {
        if config.libraries.iter().any(|l| l.name == name) {
            return Err("Library name already exists".to_string());
        }
        let library = Library {
            id: Uuid::new_v4().to_string(),
            name: name.to_string(),
            created_at: chrono::Utc::now().timestamp(),
            state: LibraryState::default(),
            hidden: false,
        };
        config.libraries.push(library.clone());
        Ok(library)
    })
}

/// Edit library name
pub fn edit_library(id: &str, new_name: &str) -> Result<(), String> {
    update_app_config(|config| {
        if config
            .libraries
            .iter()
            .any(|l| l.name == new_name && l.id != id)
        {
            return Err("Library name already exists".to_string());
        }
        let library = config
            .libraries
            .iter_mut()
            .find(|l| l.id == id)
            .ok_or("Library not found")?;
        library.name = new_name.to_string();
        Ok(())
    })
}

/// Remove a library (also deletes the database file)
pub fn remove_library(id: &str, replacement_id: Option<&str>) -> Result<(), String> {
    crate::t_media_jobs::assert_library_idle(id)?;
    let db_path = update_app_config(|config| {
        if config.libraries.len() <= 1 {
            return Err("Cannot remove the last library".to_string());
        }
        if !config.libraries.iter().any(|library| library.id == id) {
            return Err("Library not found".to_string());
        }
        if config.current_library_id == id {
            let replacement = replacement_id
                .ok_or("Prepare a replacement library before removing the current library")?;
            if replacement == id
                || !config
                    .libraries
                    .iter()
                    .any(|library| library.id == replacement)
            {
                return Err("Replacement library is no longer available".into());
            }
            config.current_library_id = replacement.to_string();
        }
        let path = t_storage::get_library_db_path_from_config(config, id)?;
        config.libraries.retain(|library| library.id != id);
        Ok(path)
    })?;

    // Delete the database file and SQLite WAL/SHM companion files
    let db = std::path::Path::new(&db_path);
    for path in [
        db.to_path_buf(),
        db.with_extension("db-wal"),
        db.with_extension("db-shm"),
    ] {
        if path.exists() {
            let _ = fs::remove_file(&path);
        }
    }

    for warning in crate::t_cache_storage::remove_library_cache(id) {
        eprintln!("Library {id} cache cleanup failed: {warning}");
    }

    Ok(())
}

/// Switch to a different library
pub fn switch_library(id: &str) -> Result<(), String> {
    update_app_config(|config| {
        if !config.libraries.iter().any(|l| l.id == id) {
            return Err("Library not found".to_string());
        }
        config.current_library_id = id.to_string();
        Ok(())
    })
}

/// Get library info
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryInfo {
    pub db_file_size: i64,
    pub db_file_path: String,
    pub file_count: i64,
    pub total_size: i64,
}

pub fn get_library_info(id: &str) -> Result<LibraryInfo, String> {
    let _lease = t_storage::DbConnectionLease::acquire()?;
    let db_path = t_storage::get_library_db_path(id)?;

    // Get db file size
    let db_file_size = if std::path::Path::new(&db_path).exists() {
        fs::metadata(&db_path).map(|m| m.len() as i64).unwrap_or(0)
    } else {
        0
    };

    // Open connection to the library's DB to get file stats
    let conn = rusqlite::Connection::open(&db_path)
        .map_err(|e| format!("Failed to open library DB: {}", e))?;

    let (file_count, total_size): (i64, i64) = conn
        .query_row(
            "SELECT COUNT(id), COALESCE(SUM(size), 0) FROM afiles",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap_or((0, 0));

    drop(conn);
    drop(_lease);

    Ok(LibraryInfo {
        db_file_size,
        db_file_path: db_path,
        file_count,
        total_size,
    })
}

pub fn get_thumbnail_cache_size() -> Result<u64, String> {
    let _cache_access = crate::t_cache_storage::access()?;
    let cache_root = crate::t_cache_storage::root()?;
    if !cache_root.is_dir() {
        return Err(format!(
            "Thumbnail cache directory is unavailable: {}",
            cache_root.display()
        ));
    }
    let mut total: u64 = 0;
    for entry in walkdir::WalkDir::new(&cache_root) {
        // Cache cleanup is best-effort: permission errors or files disappearing
        // mid-walk should not prevent reporting the size of the readable cache.
        let Ok(entry) = entry else { continue };
        if !entry.file_type().is_file() {
            continue;
        }
        let is_thumb = matches!(
            entry.path().extension().and_then(|ext| ext.to_str()),
            Some("jpg" | "png")
        );
        if !is_thumb {
            continue;
        }
        let Ok(metadata) = entry.metadata() else { continue };
        total = total.saturating_add(metadata.len());
    }
    Ok(total)
}

/// Save library state
pub fn save_library_state(id: &str, state: LibraryState) -> Result<(), String> {
    update_app_config(|config| {
        let library = config
            .libraries
            .iter_mut()
            .find(|library| library.id == id)
            .ok_or("Library not found")?;
        library.state = state;
        Ok(())
    })
}

/// Get library state
pub fn get_library_state(id: &str) -> Result<LibraryState, String> {
    let config = load_app_config()?;

    if let Some(lib) = config.libraries.iter().find(|l| l.id == id) {
        Ok(lib.state.clone())
    } else {
        Err("Library not found".to_string())
    }
}

/// Get current library state
pub fn get_current_library_state() -> Result<LibraryState, String> {
    let config = load_app_config()?;
    config
        .libraries
        .iter()
        .find(|lib| lib.id == config.current_library_id)
        .map(|lib| lib.state.clone())
        .ok_or_else(|| "Library not found".to_string())
}

/// Hide/Show a library
pub fn hide_library(id: &str, hidden: bool) -> Result<(), String> {
    update_app_config(|config| {
        let library = config
            .libraries
            .iter_mut()
            .find(|library| library.id == id)
            .ok_or("Library not found")?;
        library.hidden = hidden;
        Ok(())
    })
}

/// Reorder libraries
pub fn reorder_libraries(ids: Vec<String>) -> Result<(), String> {
    update_app_config(|config| {
        let mut lib_map: std::collections::HashMap<String, Library> = config
            .libraries
            .drain(..)
            .map(|library| (library.id.clone(), library))
            .collect();
        let mut new_libraries = Vec::new();
        for id in ids {
            if let Some(library) = lib_map.remove(&id) {
                new_libraries.push(library);
            }
        }
        new_libraries.extend(lib_map.into_values());
        config.libraries = new_libraries;
        Ok(())
    })
}

#[cfg(test)]
mod atomic_update_tests {
    use super::*;
    use std::sync::{Arc, mpsc};

    #[test]
    fn tag_state_preserves_tree_folding_and_accepts_legacy_groups() {
        let legacy: TagState = serde_json::from_value(serde_json::json!({
            "id": 10, "groupId": 2, "collapsedGroupIds": [2]
        }))
        .unwrap();
        assert_eq!(legacy.id, Some(10));
        assert!(legacy.collapsed_tag_ids.is_empty());
        let state = TagState {
            id: Some(10),
            collapsed_tag_ids: vec![10, 20],
            ..TagState::default()
        };
        let saved = serde_json::to_value(&state).unwrap();
        assert_eq!(
            saved,
            serde_json::json!({"id": 10, "collapsedTagIds": [10, 20], "assignCollapsedTagIds": [], "multi":false,"previousId":null,"selectedIds":[],"matchAny":false})
        );
        let restored: TagState = serde_json::from_value(saved).unwrap();
        assert_eq!(restored.collapsed_tag_ids, state.collapsed_tag_ids);
        assert!(TagState::default().collapsed_tag_ids.is_empty());
    }

    struct Fixture(PathBuf);
    impl Fixture {
        fn new() -> Self {
            let root = std::env::temp_dir().join(format!("lap-config-atomic-{}", Uuid::new_v4()));
            fs::create_dir(&root).unwrap();
            let fixture = Self(root);
            fixture.save(&AppConfig::default()).unwrap();
            fixture
        }
        fn load(&self) -> Result<AppConfig, String> {
            serde_json::from_slice(
                &fs::read(self.0.join("config.json")).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())
        }
        fn save(&self, config: &AppConfig) -> Result<(), String> {
            write_atomic(
                &self.0.join("config.json"),
                &serde_json::to_string(config).unwrap(),
            )
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn automatic_state_save_and_restore_publish_share_the_entire_transaction() {
        let fixture = Arc::new(Fixture::new());
        let lock = Arc::new(Mutex::new(()));
        let (loaded, received) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let saver_fixture = fixture.clone();
        let saver_lock = lock.clone();
        let saver = thread::spawn(move || {
            update_config_with(
                &saver_lock,
                || saver_fixture.load(),
                |config| saver_fixture.save(config),
                |config| {
                    loaded.send(()).unwrap();
                    released.recv().unwrap();
                    config.libraries[0].state.album.id = 7;
                    Ok(())
                },
            )
            .unwrap()
        });
        received.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(
            lock.try_lock().is_err(),
            "the lock must cover the gap between reading and saving"
        );
        let restored_fixture = fixture.clone();
        let restored_lock = lock.clone();
        let restore = thread::spawn(move || {
            update_config_with(
                &restored_lock,
                || restored_fixture.load(),
                |config| restored_fixture.save(config),
                |config| {
                    let mut library = config.libraries[0].clone();
                    library.id = "restored".into();
                    library.name = "Restored".into();
                    config.libraries.push(library);
                    config.network_proxy_url = Some("http://127.0.0.1:1234".into());
                    Ok(())
                },
            )
            .unwrap()
        });
        release.send(()).unwrap();
        saver.join().unwrap();
        restore.join().unwrap();
        // A later autosave must also merge into the catalogue published by restore.
        update_config_with(
            &lock,
            || fixture.load(),
            |config| fixture.save(config),
            |config| {
                config.libraries[0].state.album.id = 8;
                Ok(())
            },
        )
        .unwrap();
        let config = fixture.load().unwrap();
        assert_eq!(config.libraries.len(), 2);
        assert_eq!(config.libraries[1].id, "restored");
        assert_eq!(config.libraries[0].state.album.id, 8);
        assert_eq!(
            config.network_proxy_url.as_deref(),
            Some("http://127.0.0.1:1234")
        );
    }

    #[test]
    fn concurrent_config_updates_preserve_unrelated_fields_and_failed_updates_do_not_publish() {
        let fixture = Arc::new(Fixture::new());
        let mut initial = fixture.load().unwrap();
        initial.thumbnail_cache_dir = Some("local-thumbnails".into());
        fixture.save(&initial).unwrap();
        let lock = Arc::new(Mutex::new(()));
        let workers: Vec<_> = (0..8)
            .map(|_| {
                let fixture = fixture.clone();
                let lock = lock.clone();
                thread::spawn(move || {
                    for _ in 0..10 {
                        update_config_with(
                            &lock,
                            || fixture.load(),
                            |config| fixture.save(config),
                            |config| {
                                config.last_selected_item_index += 1;
                                Ok(())
                            },
                        )
                        .unwrap();
                    }
                })
            })
            .collect();
        for worker in workers {
            worker.join().unwrap();
        }
        let saved = fixture.load().unwrap();
        assert_eq!(saved.last_selected_item_index, 79);
        assert_eq!(saved.thumbnail_cache_dir.as_deref(), Some("local-thumbnails"));
        let before = fs::read(fixture.0.join("config.json")).unwrap();
        let result: Result<(), String> = update_config_with(
            &lock,
            || fixture.load(),
            |config| fixture.save(config),
            |config| {
                config.libraries.clear();
                Err("cancelled before publication".into())
            },
        );
        assert!(result.is_err());
        assert_eq!(fs::read(fixture.0.join("config.json")).unwrap(), before);
    }

    #[cfg(debug_assertions)]
    #[test]
    fn replacement_preparation_and_real_library_removal_are_isolated_and_failure_safe() {
        const CHILD: &str = "LAP_LIBRARY_REMOVAL_TEST_CHILD";
        if let Ok(nonce) = std::env::var(CHILD) {
            let root = PathBuf::from(std::env::var_os("LAP_TEST_DATA_DIR").unwrap());
            assert!(
                root.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with("lap-config-atomic-")
            );
            assert_eq!(fs::read_to_string(root.join("test-marker")).unwrap(), nonce);

            let original = add_library("Original").unwrap();
            switch_library(&original.id).unwrap();
            crate::t_sqlite::create_db().unwrap();
            let original_path = t_storage::get_library_db_path(&original.id).unwrap();
            let photo = root.join("original.jpg");
            fs::write(&photo, b"original media must survive library removal").unwrap();
            {
                let conn = crate::t_sqlite::open_conn().unwrap();
                conn.execute_batch("CREATE TABLE original_marker(value TEXT); INSERT INTO original_marker VALUES('A');").unwrap();
            }
            let replacement = add_library("Replacement").unwrap();
            let replacement_path = t_storage::get_library_db_path(&replacement.id).unwrap();
            fs::write(&replacement_path, b"not a sqlite database").unwrap();
            assert!(crate::t_sqlite::prepare_library_database(&replacement.id).is_err());
            assert_eq!(current_library_id().unwrap(), original.id);
            assert!(Path::new(&original_path).exists());
            fs::remove_file(&replacement_path).unwrap();
            crate::t_sqlite::prepare_library_database(&replacement.id).unwrap();
            assert_eq!(
                current_library_id().unwrap(),
                original.id,
                "preparation must not publish identity"
            );
            {
                let conn = rusqlite::Connection::open(&replacement_path).unwrap();
                assert_eq!(
                    conn.query_row("SELECT COUNT(*) FROM ai_index_profiles", [], |row| row
                        .get::<_, i64>(0))
                        .unwrap(),
                    4
                );
            }
            {
                let _connections = t_storage::DbMigrationGuard::acquire().unwrap();
                remove_library(&original.id, Some(&replacement.id)).unwrap();
            }
            let config = load_app_config().unwrap();
            assert_eq!(config.current_library_id, replacement.id);
            assert!(
                !config
                    .libraries
                    .iter()
                    .any(|library| library.id == original.id)
            );
            assert!(!Path::new(&original_path).exists());
            assert!(Path::new(&replacement_path).exists());
            assert_eq!(
                fs::read(photo).unwrap(),
                b"original media must survive library removal"
            );
            return;
        }
        // Run real global configuration/SQLite APIs in a separate process, never the user's AppData.
        let fixture = Fixture::new();
        let nonce = Uuid::new_v4().to_string();
        fs::write(fixture.0.join("test-marker"), &nonce).unwrap();
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "t_config::atomic_update_tests::replacement_preparation_and_real_library_removal_are_isolated_and_failure_safe", "--nocapture"])
            .env("LAP_TEST_DATA_DIR", &fixture.0)
            .env(CHILD, nonce)
            .output().unwrap();
        assert!(
            result.status.success(),
            "child test failed:\n{}\n{}",
            String::from_utf8_lossy(&result.stdout),
            String::from_utf8_lossy(&result.stderr)
        );
    }
}

#[cfg(test)]
mod ocr_panel_tests {
    use super::*;
    #[test]
    fn ocr_navigation_round_trips_without_changing_global_model_selection() {
        let mut state = serde_json::to_value(LibraryState::default()).unwrap();
        state["ocr"] = serde_json::json!({"state":"failed","text":"中文"});
        let restored: LibraryState = serde_json::from_value(state).unwrap();
        assert_eq!(restored.ocr.state, "failed");
        assert_eq!(restored.ocr.text, "中文");
        let defaults: OcrPanelState = serde_json::from_str("{}").unwrap();
        assert_eq!(defaults.state, "all");
        assert!(defaults.text.is_empty());
    }
}

#[cfg(test)]
mod theme_state_tests {
    use super::*;

    #[test]
    fn theme_metadata_survives_the_library_state_ipc_round_trip() {
        let mut payload = serde_json::to_value(LibraryState::default()).unwrap();
        payload["library"]["themeDefaultsVersion"] = serde_json::json!(1);
        payload["library"]["item"] = serde_json::json!("subjects");
        payload["library"]["smartId"] = serde_json::json!("theme:family");
        payload["smartAlbums"] = serde_json::json!([{
            "id": "theme:family", "name": "Family", "kind": "album", "source": "rules",
            "themePinned": true, "themeTemplateId": "family",
            "themeNameKey": "subject.items.family", "parentId": "my-folder",
            "query": {
                "version": 2, "match": "all", "includeFileIds": [42], "excludeFileIds": [12],
                "rules": [{"id":"family-rule","field":"semantic","operator":"matches",
                    "value":{"prompt":"family gathering","threshold":0.43,"modelProfile":"weights-v2"}}]
            }
        }]);
        let state: LibraryState = serde_json::from_value(payload).unwrap();
        assert_eq!(state.library.theme_defaults_version, 1);
        assert_eq!(state.library.smart_id.as_deref(), Some("theme:family"));
        assert!(state.smart_albums[0].theme_pinned);
        assert_eq!(
            state.smart_albums[0].theme_template_id.as_deref(),
            Some("family")
        );
        let saved = serde_json::to_value(&state).unwrap();
        assert_eq!(saved["library"]["themeDefaultsVersion"], 1);
        assert_eq!(saved["smartAlbums"][0]["themePinned"], true);
        assert_eq!(saved["smartAlbums"][0]["themeTemplateId"], "family");
        assert_eq!(
            saved["smartAlbums"][0]["themeNameKey"],
            "subject.items.family"
        );
        assert_eq!(saved["smartAlbums"][0]["parentId"], "my-folder");
        assert_eq!(
            saved["smartAlbums"][0]["query"]["includeFileIds"],
            serde_json::json!([42])
        );
        assert_eq!(
            saved["smartAlbums"][0]["query"]["rules"][0]["value"]["modelProfile"],
            "weights-v2"
        );
    }

    #[test]
    fn old_albums_default_to_unpinned_and_empty_saved_themes_remain_migrated() {
        let mut payload = serde_json::to_value(LibraryState::default()).unwrap();
        payload["library"] = serde_json::json!({});
        payload["smartAlbums"] = serde_json::json!([{"id":"custom","name":"Existing"}]);
        let old: LibraryState = serde_json::from_value(payload.clone()).unwrap();
        assert_eq!(old.library.theme_defaults_version, 0);
        assert!(!old.smart_albums[0].theme_pinned);
        assert!(old.smart_albums[0].theme_template_id.is_none());
        assert!(old.smart_albums[0].theme_name_key.is_none());
        payload["library"]["themeDefaultsVersion"] = serde_json::json!(1);
        payload["smartAlbums"] = serde_json::json!([]);
        let saved: LibraryState = serde_json::from_value(payload).unwrap();
        let reloaded: LibraryState =
            serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
        assert_eq!(reloaded.library.theme_defaults_version, 1);
        assert!(reloaded.smart_albums.is_empty());
    }

    #[test]
    fn unpinned_and_renamed_theme_keeps_its_template_identity_without_default_name() {
        let node: CustomSmartAlbumState = serde_json::from_value(serde_json::json!({
            "id":"theme:family","name":"我的亲友","kind":"album", "themePinned":false,
            "themeTemplateId":"family"
        }))
        .unwrap();
        let saved = serde_json::to_value(&node).unwrap();
        assert_eq!(saved["themePinned"], false);
        assert_eq!(saved["name"], "我的亲友");
        assert_eq!(saved["themeTemplateId"], "family");
        assert!(saved.get("themeNameKey").is_none());
    }
}
