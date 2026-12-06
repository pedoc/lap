//! Explicit, resumable local OCR indexing. Derived text never changes originals.
use super::{adapters::ocr::PaddleOcr, types::Task};
use rusqlite::{Connection, params};
use serde::Serialize;
use std::collections::{BTreeMap, VecDeque};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use tauri::{AppHandle, Emitter, Manager};

static JOBS: Mutex<VecDeque<Arc<Job>>> = Mutex::new(VecDeque::new());
static BACKEND: Mutex<Option<(String, u64, PaddleOcr)>> = Mutex::new(None);
// Callers hold the OCR lane before taking the shared model cache.
pub(crate) fn with_backend<T>(
    model: &super::types::ResolvedModel,
    run: impl FnOnce(&mut PaddleOcr) -> Result<T, String>,
) -> Result<T, String> {
    let mut cache = match BACKEND.lock() {
        Ok(cache) => cache,
        Err(error) => {
            let mut cache = error.into_inner();
            *cache = None;
            BACKEND.clear_poison();
            cache
        }
    };
    let key = model.session_key();
    let generation = super::runtime::generation();
    if !cache
        .as_ref()
        .is_some_and(|(loaded, version, _)| loaded == &key && *version == generation)
    {
        *cache = None;
        *cache = Some((key, generation, PaddleOcr::new(model)?));
    }
    run(&mut cache.as_mut().ok_or("OCR backend is unavailable")?.2)
}
pub(crate) fn release_backend_if_idle() {
    if let Ok(mut cache) = BACKEND.lock() {
        if !is_running() {
            *cache = None;
        }
    }
}
struct Job {
    automatic: bool,
    batch_size: Option<usize>,
    automation_revision: Option<String>,
    cancel: AtomicBool,
    status: Mutex<Status>,
    registration: Option<super::vision_jobs::RequestRegistration>,
    selected_sources: Option<BTreeMap<i64, String>>,
}
#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    pub library_id: String,
    pub job_id: String,
    pub running: bool,
    pub queued: bool,
    pub priority: String,
    pub queued_jobs: usize,
    pub priority_queued_jobs: usize,
    pub stopping: bool,
    pub total: usize,
    pub completed: usize,
    pub succeeded: usize,
    pub failed: usize,
    pub error: Option<String>,
    pub cancelled: bool,
    pub scope: String,
    pub scope_name: Option<String>,
    pub automatic: bool,
    pub automation_revision: Option<String>,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub status: Status,
    pub eligible: i64,
    pub indexed: i64,
    pub failed: i64,
    pub with_text: i64,
    pub without_text: i64,
    pub pending: i64,
    pub automation_has_local_pending: bool,
    pub model_name: String,
    pub model_installed: bool,
    pub profile: String,
    pub sessions: Vec<super::runtime::SessionReport>,
    pub automation: Option<super::ocr_auto::Policy>,
    pub automation_error: Option<String>,
}
pub fn is_running() -> bool {
    super::vision_jobs::running(Task::Ocr)
        || super::ocr_extract::is_running()
        || JOBS
            .lock()
            .map(|jobs| {
                jobs.iter()
                    .any(|j| j.status.lock().is_ok_and(|s| s.running))
            })
            .unwrap_or(true)
}

fn check_automatic(job: &Job, library: &str) -> Result<(), String> {
    if job.automatic
        && super::ocr_auto::authorized(job.automation_revision.as_deref().unwrap_or(""), library)
            .is_err()
    {
        job.cancel.store(true, Ordering::SeqCst);
        return Err("Automatic OCR yielded; completed results are saved".into());
    }
    Ok(())
}
pub fn yield_automatic() {
    let jobs = JOBS
        .lock()
        .map(|jobs| jobs.iter().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    for job in jobs.into_iter().filter(|job| job.automatic) {
        if let Ok(mut status) = job.status.lock() {
            if status.running {
                job.cancel.store(true, Ordering::SeqCst);
                status.stopping = true;
            }
        }
    }
}
pub fn cancel_all(library: &str) {
    if let Ok(jobs) = JOBS.lock() {
        for job in jobs.iter() {
            if let Ok(mut status) = job.status.lock() {
                if status.library_id == library && status.running {
                    job.cancel.store(true, Ordering::SeqCst);
                    status.stopping = true;
                }
            }
        }
    }
    super::ocr_extract::cancel_all(library);
}
pub fn ensure_schema(c: &Connection) -> Result<(), String> {
    c.execute_batch("CREATE TABLE IF NOT EXISTS ocr_index (
        file_id INTEGER NOT NULL REFERENCES afiles(id) ON DELETE CASCADE,
        profile TEXT NOT NULL, modified_at INTEGER, size INTEGER NOT NULL,
        text TEXT NOT NULL DEFAULT '', document TEXT, error TEXT,
        PRIMARY KEY(file_id,profile)
    ); CREATE INDEX IF NOT EXISTS idx_ocr_profile ON ocr_index(profile);
    CREATE TRIGGER IF NOT EXISTS ocr_index_delete AFTER DELETE ON afiles BEGIN DELETE FROM ocr_index WHERE file_id=OLD.id; END;").map_err(|e|e.to_string())?;
    super::ocr_annotations::ensure_schema(c)
}
// EXISTS avoids joins changing counts / grouping. The caller must also enforce normal visibility.
pub fn search_predicate() -> String {
    effective_condition(
        "(SELECT fingerprint FROM ai_index_profiles WHERE task='ocr')",
        "error IS NULL AND text LIKE ? ESCAPE '\\' COLLATE NOCASE",
    )
}
pub(crate) fn effective_condition(profile: &str, condition: &str) -> String {
    format!(
        "EXISTS (SELECT 1 FROM ({}) AS effective_ocr WHERE {condition})",
        super::ocr_annotations::effective_rows(profile)
    )
}
pub fn workspace_condition(state: &str) -> String {
    let profile = "(SELECT fingerprint FROM ai_index_profiles WHERE task='ocr')";
    match state {
        "all" => "1".into(),
        "text" => effective_condition(profile, "error IS NULL AND text<>''"),
        "empty" => effective_condition(profile, "error IS NULL AND text=''"),
        "failed" => effective_condition(profile, "error IS NOT NULL"),
        "pending" => format!("NOT ({})", effective_condition(profile, "1")),
        _ => "0".into(),
    }
}
// Bind the actual global selection, not a possibly stale per-library marker.
// This keeps library switching correct before a new index task has run.
pub fn workspace_query(state: &str, text: &str) -> (String, Vec<Box<dyn rusqlite::ToSql>>) {
    let mut values: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
    let profile = match super::settings::active(Task::Ocr) {
        Ok(model) => model.profile(),
        Err(_) => return ("0".into(), values),
    };
    let mut condition = workspace_condition(state);
    let marker = "(SELECT fingerprint FROM ai_index_profiles WHERE task='ocr')";
    if condition.contains(marker) {
        condition = condition.replace(marker, "?");
        values.push(Box::new(profile.clone()));
    }
    if !text.is_empty() {
        condition.push_str(" AND ");
        condition.push_str(&effective_condition(
            "?",
            "error IS NULL AND text LIKE ? ESCAPE '\\' COLLATE NOCASE",
        ));
        values.push(Box::new(profile));
        let text = text
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        values.push(Box::new(format!("%{text}%")));
    }
    (condition, values)
}
fn visible() -> String {
    super::media::visible()
}
pub(crate) fn base() -> String {
    super::media::base()
}
pub(crate) fn check_library(library: &str) -> Result<(), String> {
    super::media::check_library(library)
}
fn current_status(library: &str) -> Status {
    let active = super::vision_jobs::active_or_next_request(Task::Ocr);
    project_statuses(job_statuses(library), active.as_deref()).unwrap_or(Status {
        library_id: library.into(),
        ..Default::default()
    })
}
fn job_statuses(library: &str) -> Vec<Status> {
    JOBS.lock()
        .map(|jobs| {
            jobs.iter()
                .filter_map(|job| {
                    job.status
                        .lock()
                        .ok()
                        .filter(|s| s.library_id == library)
                        .map(|s| s.clone())
                })
                .collect()
        })
        .unwrap_or_default()
}
fn project_statuses(mut rows: Vec<Status>, active: Option<&str>) -> Option<Status> {
    let owner = active.map(str::to_owned).or_else(|| {
        rows.iter()
            .find(|s| s.running && s.priority == "interactive")
            .or_else(|| rows.iter().find(|s| s.running))
            .map(|s| s.job_id.clone())
    });
    let active = owner.as_deref();
    let queued = rows
        .iter()
        .filter(|s| s.running && Some(s.job_id.as_str()) != active)
        .count();
    let priority_queued = rows
        .iter()
        .filter(|s| s.running && s.priority == "interactive" && Some(s.job_id.as_str()) != active)
        .count();
    for status in &mut rows {
        status.queued = status.running && Some(status.job_id.as_str()) != active;
        status.queued_jobs = queued;
        status.priority_queued_jobs = priority_queued;
    }
    rows.iter()
        .find(|s| s.running && Some(s.job_id.as_str()) == active)
        .or_else(|| {
            rows.iter()
                .find(|s| s.running && s.priority == "interactive")
        })
        .or_else(|| rows.iter().find(|s| s.running))
        .or_else(|| rows.last())
        .cloned()
}
fn receipt(library: &str, id: &str) -> Result<Status, String> {
    let active = super::vision_jobs::active_or_next_request(Task::Ocr);
    let rows = job_statuses(library);
    project_receipt(rows, active.as_deref(), id)
}
fn project_receipt(rows: Vec<Status>, active: Option<&str>, id: &str) -> Result<Status, String> {
    let projection = project_statuses(rows.clone(), active);
    let mut row = rows
        .into_iter()
        .find(|s| s.job_id == id)
        .ok_or("OCR job is unavailable")?;
    row.queued = row.running
        && !projection
            .as_ref()
            .is_some_and(|status| !status.queued && status.job_id == id);
    if let Some(status) = projection {
        row.queued_jobs = status.queued_jobs;
        row.priority_queued_jobs = status.priority_queued_jobs;
    }
    Ok(row)
}
fn publish_progress(app: &AppHandle, library: &str) {
    let _ = app.emit("ocr-index-progress", current_status(library));
}
fn finish_job(job: &Arc<Job>) {
    if let Some(registration) = &job.registration {
        registration.release();
    }
    if let Ok(mut jobs) = JOBS.lock() {
        if let Some(index) = jobs.iter().position(|item| Arc::ptr_eq(item, job)) {
            if let Some(job) = jobs.remove(index) {
                jobs.push_back(job);
            }
        }
        let mut finished = jobs
            .iter()
            .filter(|job| job.status.lock().is_ok_and(|s| !s.running))
            .count();
        jobs.retain(|job| {
            if finished > 32 && job.status.lock().is_ok_and(|s| !s.running) {
                finished -= 1;
                false
            } else {
                true
            }
        });
    }
}
// One aggregate scan per refresh, rather than one whole-library scan per tab.
fn coverage_on(c: &Connection, profile: &str) -> Result<(i64, i64, i64, i64, i64), String> {
    let text = "CASE WHEN ed.file_id IS NOT NULL THEN ed.text ELSE oi.text END";
    let known = "(ed.file_id IS NOT NULL OR (oi.file_id IS NOT NULL AND oi.error IS NULL))";
    let query=format!("SELECT COUNT(*),COALESCE(SUM({known}),0),COALESCE(SUM(ed.file_id IS NULL AND oi.error IS NOT NULL),0),COALESCE(SUM({known} AND {text}<>''),0),COALESCE(SUM({known} AND {text}=''),0)
        FROM afiles a JOIN afolders b ON b.id=a.folder_id LEFT JOIN ocr_index oi ON oi.file_id=a.id AND oi.profile=?1 AND oi.modified_at IS a.modified_at AND oi.size=a.size
        LEFT JOIN ocr_annotations ed ON ed.file_id=a.id AND ed.modified_at IS a.modified_at AND ed.size=a.size
        WHERE a.file_type IN (1,3) AND {}",visible());
    c.query_row(&query, [profile], |r| {
        Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
    })
    .map_err(|e| e.to_string())
}
fn view_on(c: &Connection, library: &str) -> Result<View, String> {
    let model = super::settings::active(Task::Ocr)?;
    let profile = model.profile();
    let (eligible, indexed, failed, with_text, without_text) = coverage_on(c, &profile)?;
    let automation = super::ocr_auto::load();
    let local_pending = (|| -> Result<bool, String> {
        let Ok(policy) = &automation else {
            return Ok(false);
        };
        if !policy.enabled
            || policy
                .scope
                .as_ref()
                .is_some_and(|s| s.library_id != library)
        {
            return Ok(false);
        }
        let folder = policy
            .scope
            .as_ref()
            .map(|s| folder_scope(c, s.folder_id))
            .transpose()?;
        Ok(!target_ids_with_options(
            c,
            &profile,
            false,
            false,
            None,
            folder,
            &AtomicBool::new(false),
            true,
            Some(1),
        )?
        .is_empty())
    })();
    let local_pending_error = local_pending.as_ref().err().cloned();
    let has_local_pending = local_pending.unwrap_or(false);
    Ok(View {
        automation: automation.as_ref().ok().cloned(),
        automation_error: automation.err().or(local_pending_error),
        status: current_status(library),
        eligible,
        indexed,
        failed,
        with_text,
        without_text,
        pending: eligible - indexed - failed,
        automation_has_local_pending: has_local_pending,
        model_name: model.definition.name.clone(),
        model_installed: super::assets::installed(&model.definition),
        profile,
        sessions: super::runtime::reports(&model),
    })
}
#[tauri::command]
pub async fn get_ocr_status(library_id: String) -> Result<View, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = crate::t_cmds::FILE_REFRESH_LIBRARY_LOCK
            .read()
            .map_err(|e| e.to_string())?;
        check_library(&library_id)?;
        let c = crate::t_sqlite::open_conn()?;
        view_on(&c, &library_id)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn cancel_ocr_index(
    app_handle: AppHandle,
    library_id: String,
    job_id: String,
) -> Result<(), String> {
    check_library(&library_id)?;
    let job = JOBS
        .lock()
        .map_err(|e| e.to_string())?
        .iter()
        .find(|job| {
            job.status
                .lock()
                .is_ok_and(|s| s.library_id == library_id && s.job_id == job_id)
        })
        .cloned()
        .ok_or("No OCR job")?;
    let mut status = job.status.lock().map_err(|e| e.to_string())?;
    if status.library_id != library_id || status.job_id != job_id {
        return Err("Stale OCR job".into());
    }
    job.cancel.store(true, Ordering::SeqCst);
    status.stopping = status.running;
    drop(status);
    if job.automatic {
        super::ocr_auto::pause()?;
        let _ = app_handle.emit("ocr-automation-changed", ());
    }
    Ok(())
}
#[tauri::command]
pub async fn start_ocr_index(
    app_handle: AppHandle,
    library_id: String,
    force: bool,
    file_ids: Option<Vec<i64>>,
    retry_failed: Option<bool>,
    folder_id: Option<i64>,
    automation_revision: Option<String>,
) -> Result<Status, String> {
    super::vision_jobs::ensure_admission()?;
    let retry_failed = retry_failed.unwrap_or(false);
    if force && retry_failed {
        return Err("Choose either rebuild or retry failed photos".into());
    }
    if folder_id.is_some() && file_ids.is_some() {
        return Err("Choose one OCR scope".into());
    }
    if let Some(ids) = &file_ids {
        if ids.is_empty() || ids.len() > 10000 || ids.iter().any(|id| *id <= 0) {
            return Err("Select 1 to 10000 valid photos for OCR".into());
        }
    }
    tauri::async_runtime::spawn_blocking(move||{
        super::vision_jobs::ensure_admission()?;
        let _guard=crate::t_cmds::FILE_REFRESH_LIBRARY_LOCK.read().map_err(|e|e.to_string())?;
        check_library(&library_id)?;
        let automatic=automation_revision.is_some();
        let interactive = !automatic && file_ids.is_some();
        let policy=automation_revision.as_ref().map(|revision|super::ocr_auto::authorized(revision,&library_id)).transpose()?;
        if automatic && (force||retry_failed||file_ids.is_some()||folder_id.is_some()){return Err("Automatic OCR may only process its configured pending scope".into());}
        if automatic {
            if !app_handle.state::<crate::t_cmds::IndexCancellation>().0.lock().map_err(|e|e.to_string())?.is_empty()
                || app_handle.state::<crate::t_similar::SimilarState>().status.lock().map_err(|e|e.to_string())?.is_scanning { return Err("Another media task is running".into()); }
        }
        let folder_id=policy.as_ref().and_then(|p|p.scope.as_ref().map(|scope|scope.folder_id)).or(folder_id);
        let model=super::settings::active(Task::Ocr)?;
        if let Err(error)=super::assets::verify(&model.definition) {
            if automatic {let _=super::ocr_auto::pause_with_error(&error);let _=app_handle.emit("ocr-automation-changed",());}return Err(error);
        }
        let folder = match folder_id.map(|id| folder_scope(&*crate::t_sqlite::open_conn()?, id)).transpose() {
            Ok(folder)=>folder,Err(error)=>{if automatic{let _=super::ocr_auto::pause_with_error(&error);let _=app_handle.emit("ocr-automation-changed",());}return Err(error);}
        };
        let scope = if file_ids.is_some() { "selected" } else if folder.is_some() { "folder" } else { "library" };
        let batch_size=policy.as_ref().map(|p|p.batch_size);
        let file_ids=if automatic {
            let ids=target_ids_with_options(&*crate::t_sqlite::open_conn()?,&model.profile(),false,false,None,folder.clone(),&AtomicBool::new(false),true,batch_size)?;
            if ids.is_empty(){return Ok(current_status(&library_id));}
            super::ocr_auto::authorized(automation_revision.as_deref().unwrap_or(""),&library_id)?;
            Some(ids)
        } else {file_ids};
        let selected_sources = if interactive {
            Some(capture_sources(&*crate::t_sqlite::open_conn()?,file_ids.as_deref().unwrap_or_default(),|| {
                super::vision_jobs::ensure_admission()?;
                check_library(&library_id)
            })?)
        } else { None };
        let mut jobs=JOBS.lock().map_err(|e|e.to_string())?;
        let active = jobs.iter().filter_map(|j|j.status.lock().ok().map(|s|s.clone())).filter(|s|s.running).collect::<Vec<_>>();
        if active.len() >= 32 { return Err("Too many queued OCR requests; wait for a task to finish".into()); }
        if !interactive && active.iter().any(|s|s.library_id == library_id && s.priority == "normal") { return Err("An OCR background task is already queued or running".into()); }
        let initial=Status {automatic,automation_revision,scope:scope.into(),scope_name:folder.as_ref().map(|(_,path)|path.clone()),library_id:library_id.clone(),job_id:uuid::Uuid::new_v4().to_string(),running:true,queued:true,priority:if interactive {"interactive"}else{"normal"}.into(),..Default::default()};
        let registration = super::vision_jobs::register_request(Task::Ocr,if interactive {super::vision_jobs::Priority::Interactive} else {super::vision_jobs::Priority::Normal},&initial.job_id)?;
        let job=Arc::new(Job {automatic,batch_size,automation_revision:initial.automation_revision.clone(),cancel:AtomicBool::new(false),status:Mutex::new(initial.clone()),registration:Some(registration),selected_sources});jobs.push_back(job.clone());drop(jobs);
        let initial = receipt(&library_id, &initial.job_id)?;
        publish_progress(&app_handle, &library_id);
        tauri::async_runtime::spawn_blocking(move||{
            let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||run(&app_handle,&library_id,&model,force,retry_failed,file_ids,folder, &job)));
            {
                let mut status=job.status.lock().unwrap_or_else(|error|error.into_inner());
                status.running=false;status.queued=false;status.stopping=false;
                status.cancelled=job.cancel.load(Ordering::SeqCst)||check_library(&library_id).is_err();
                status.error=if status.cancelled { None } else { match result {Ok(Ok(()))=>None,Ok(Err(error))=>Some(error),Err(_)=>Some("OCR worker stopped unexpectedly; completed results are saved. Retry the remaining photos".into())} };
            }
            job.status.clear_poison();
            finish_job(&job);
            release_backend_if_idle();
            publish_progress(&app_handle, &library_id);
            let fatal=if job.automatic {job.status.lock().ok().and_then(|status|status.error.clone())}else{None};
            if let Some(error)=fatal { let _=super::ocr_auto::pause_with_error(&error); let _=app_handle.emit("ocr-automation-changed",()); }
            let _=app_handle.emit("ocr-index-updated",serde_json::json!({"libraryId":library_id,"finished":true}));
        });
        Ok(initial)
    }).await.map_err(|e|e.to_string())?
}
fn capture_sources(
    c: &Connection,
    ids: &[i64],
    check: impl Fn() -> Result<(), String>,
) -> Result<BTreeMap<i64, String>, String> {
    ids.iter()
        .map(|id| {
            check()?;
            let key = super::media::source_optional_on(c, *id)?
                .map(|source| source.stamp_key())
                .transpose()?
                .unwrap_or_default();
            Ok((*id, key))
        })
        .collect()
}
fn source_matches(c: &Connection, id: i64, expected: &str) -> Result<bool, String> {
    Ok(super::media::source_optional_on(c, id)?
        .map(|source| source.stamp_key())
        .transpose()?
        .as_deref()
        == Some(expected))
}
fn run(
    app: &AppHandle,
    library: &str,
    model: &super::types::ResolvedModel,
    force: bool,
    retry_failed: bool,
    ids: Option<Vec<i64>>,
    folder: Option<(i64, String)>,
    job: &Job,
) -> Result<(), String> {
    super::vision_jobs::ensure_admission()?;
    let c = {
        let _guard = crate::t_cmds::FILE_REFRESH_LIBRARY_LOCK
            .read()
            .map_err(|e| e.to_string())?;
        check_library(library)?;
        crate::t_sqlite::open_conn()?
    };
    super::profiles::ensure_on(&c, Task::Ocr, &model.profile())?;
    let profile = model.profile();
    let (job_id, priority) = {
        let status = job.status.lock().map_err(|e| e.to_string())?;
        (
            status.job_id.clone(),
            if status.priority == "interactive" {
                super::vision_jobs::Priority::Interactive
            } else {
                super::vision_jobs::Priority::Normal
            },
        )
    };
    let targets = target_ids_with_options(
        &c,
        &profile,
        force,
        retry_failed,
        ids,
        folder,
        &job.cancel,
        job.automatic,
        job.batch_size,
    )?;
    job.status.lock().map_err(|e| e.to_string())?.total = targets.len();
    if targets.is_empty() {
        return Ok(());
    }
    let check = || {
        check_library(library)?;
        check_automatic(job, library)?;
        if job.cancel.load(Ordering::SeqCst) {
            return Err(
                "OCR stopped; completed results are saved. Resume to process the remainder".into(),
            );
        }
        if super::settings::active(Task::Ocr)?.profile() != profile {
            return Err(
                "OCR model changed while the request was queued; retry with the current model"
                    .into(),
            );
        }
        Ok(())
    };
    let sources = match &job.selected_sources {
        Some(sources) => sources.clone(),
        None => capture_sources(&c, &targets, &check)?,
    };
    for id in targets {
        let _lane = super::vision_jobs::claim_job(Task::Ocr, priority, &job_id, &check)?;
        publish_progress(app, library);
        super::vision_jobs::ensure_admission()?;
        let _guard = crate::t_cmds::FILE_REFRESH_LIBRARY_LOCK
            .read()
            .map_err(|e| e.to_string())?;
        check()?;
        let expected = sources.get(&id).map(String::as_str).unwrap_or_default();
        let source = match super::media::source_optional_on(&c, id)? {
            Some(source) if source.stamp_key()? == expected => source,
            _ => {
                job.status.lock().map_err(|e| e.to_string())?.completed += 1;
                continue;
            }
        };
        if !force
            && target_ids_with_options(
                &c,
                &profile,
                false,
                retry_failed,
                Some(vec![id]),
                None,
                &job.cancel,
                job.automatic,
                None,
            )?
            .is_empty()
        {
            job.status.lock().map_err(|e| e.to_string())?.completed += 1;
            continue;
        }
        let mut process = (|| {
            let image = source.load()?;
            check()?;
            with_backend(model, |backend| {
                super::ocr_orientation::recognize(backend, model, &image, None, &check)
            })
        })();
        let super::media::Source {
            path,
            modified,
            size,
            ..
        } = source;
        match crate::t_utils::FileInfo::new(&path) {
            Ok(after) if after.modified==modified && after.file_size==size => {},
            _ => process=Err("Source changed or became unavailable during OCR; rescan the album and retry this photo".into()),
        }
        check()?; // Cancellation is not an OCR failure; never stamp it as indexed.
        if !source_matches(&c, id, expected)? {
            job.status.lock().map_err(|e| e.to_string())?.completed += 1;
            continue;
        }
        if process.is_err() && super::media::defer_cloud_original(&c, id, &path)? {
            job.status.lock().map_err(|e| e.to_string())?.completed += 1;
            publish_progress(app, library);
            continue;
        }
        let (text, document, error) = match &process {
            Ok(doc) => (
                doc.text.clone(),
                Some(serde_json::to_string(doc).map_err(|e| e.to_string())?),
                None,
            ),
            Err(error) => (
                String::new(),
                None,
                Some(
                    error
                        .replace(&path, "[photo]")
                        .chars()
                        .take(1500)
                        .collect::<String>(),
                ),
            ),
        };
        // The same write transaction verifies the accepted source identity and commits its result.
        let valid = store_result_for_source(
            &c,
            id,
            &profile,
            expected,
            modified,
            size,
            &text,
            document.as_deref(),
            error.as_deref(),
        )?;
        let mut status = job.status.lock().map_err(|e| e.to_string())?;
        status.completed += 1;
        if valid {
            if process.is_ok() {
                status.succeeded += 1;
            } else {
                status.failed += 1;
            }
        }
        drop(status);
        publish_progress(app, library);
        let _ = app.emit(
            "ocr-index-updated",
            serde_json::json!({"libraryId":library,"fileId":id}),
        );
    }
    Ok(())
}
#[allow(clippy::too_many_arguments)]
fn store_result_for_source(
    c: &Connection,
    id: i64,
    profile: &str,
    expected: &str,
    modified: Option<i64>,
    size: i64,
    text: &str,
    document: Option<&str>,
    error: Option<&str>,
) -> Result<bool, String> {
    let tx = rusqlite::Transaction::new_unchecked(c, rusqlite::TransactionBehavior::Immediate)
        .map_err(|e| e.to_string())?;
    if !source_matches(&tx, id, expected)? {
        return Ok(false);
    }
    let written = store_result(&tx, id, profile, modified, size, text, document, error)?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(written)
}
fn store_result(
    c: &Connection,
    id: i64,
    profile: &str,
    modified: Option<i64>,
    size: i64,
    text: &str,
    document: Option<&str>,
    error: Option<&str>,
) -> Result<bool, String> {
    c.execute(&format!("INSERT INTO ocr_index(file_id,profile,modified_at,size,text,document,error)
        SELECT a.id,?2,?3,?4,?5,?6,?7 {} AND a.id=?1 AND a.modified_at IS ?3 AND a.size=?4
        ON CONFLICT(file_id,profile) DO UPDATE SET modified_at=excluded.modified_at,size=excluded.size,text=excluded.text,document=excluded.document,error=excluded.error",base()),params![id,profile,modified,size,text,document,error]).map(|n|n>0).map_err(|e|e.to_string())
}
#[tauri::command]
pub async fn get_photo_ocr(
    library_id: String,
    file_id: i64,
) -> Result<super::ocr_annotations::PhotoText, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = crate::t_cmds::FILE_REFRESH_LIBRARY_LOCK
            .read()
            .map_err(|e| e.to_string())?;
        check_library(&library_id)?;
        let c = crate::t_sqlite::open_conn()?;
        let profile = super::settings::active(Task::Ocr)?.profile();
        super::ocr_annotations::view_on(&c, file_id, &profile)
    })
    .await
    .map_err(|e| e.to_string())?
}
#[cfg(test)]
fn target_ids_on(
    c: &Connection,
    profile: &str,
    force: bool,
    retry_failed: bool,
    ids: Option<Vec<i64>>,
    folder: Option<(i64, String)>,
    cancel: &AtomicBool,
) -> Result<Vec<i64>, String> {
    target_ids_with_options(
        c,
        profile,
        force,
        retry_failed,
        ids,
        folder,
        cancel,
        false,
        None,
    )
}
fn target_ids_with_options(
    c: &Connection,
    profile: &str,
    force: bool,
    retry_failed: bool,
    ids: Option<Vec<i64>>,
    folder: Option<(i64, String)>,
    cancel: &AtomicBool,
    only_pending: bool,
    limit: Option<usize>,
) -> Result<Vec<i64>, String> {
    // Snapshot IDs only. Page source rows lazily, never retain a whole library's paths / decoded pixels.
    let mut query = format!(
        "SELECT a.id {} AND {}",
        base(),
        super::media::local_originals()
    );
    if only_pending {
        query.push_str(" AND ");
        query.push_str(&workspace_condition("pending").replace(
            "(SELECT fingerprint FROM ai_index_profiles WHERE task='ocr')",
            "?1",
        ));
    } else if retry_failed {
        query.push_str(" AND EXISTS (SELECT 1 FROM ocr_index oi WHERE oi.file_id=a.id AND oi.profile=?1 AND oi.modified_at IS a.modified_at AND oi.size=a.size AND oi.error IS NOT NULL)");
    } else if !force {
        query.push_str(" AND NOT EXISTS (SELECT 1 FROM ocr_index oi WHERE oi.file_id=a.id AND oi.profile=?1 AND oi.modified_at IS a.modified_at AND oi.size=a.size AND oi.error IS NULL)");
    }
    // Use bound path values and separator-aware prefixes; /trip must not match /trip2.
    let mut values: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
    if !force || retry_failed {
        values.push(Box::new(profile.to_owned()));
    }
    if let Some(ids) = ids {
        query.push_str(" AND a.id IN (SELECT value FROM json_each(?))");
        values.push(Box::new(
            serde_json::to_string(&ids).map_err(|e| e.to_string())?,
        ));
    }
    if let Some((album_id, path)) = folder {
        query.push_str(" AND b.album_id=? AND (b.path=? OR b.path LIKE ? ESCAPE '\\' OR b.path LIKE ? ESCAPE '\\')");
        let escaped = path
            .trim_end_matches(['/', '\\'])
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        values.extend([
            Box::new(album_id) as Box<dyn rusqlite::ToSql>,
            Box::new(path),
            Box::new(format!("{escaped}/%")),
            Box::new(format!("{escaped}\\\\%")),
        ]);
    }
    query.push_str(" ORDER BY a.id");
    if let Some(limit) = limit {
        query.push_str(" LIMIT ?");
        values.push(Box::new(limit.clamp(1, 100) as i64));
    }
    let mut statement = c.prepare(&query).map_err(|e| e.to_string())?;
    let mut rows = statement
        .query(rusqlite::params_from_iter(values.iter()))
        .map_err(|e| e.to_string())?;
    let mut targets = Vec::new();
    while let Some(row) = rows.next().map_err(|e| e.to_string())? {
        if cancel.load(Ordering::SeqCst) {
            return Err("OCR stopped; resume to process the remainder".into());
        }
        let id: i64 = row.get(0).map_err(|e| e.to_string())?;
        targets.push(id);
    }
    drop(rows);
    drop(statement);
    Ok(targets)
}
fn folder_scope(c: &Connection, id: i64) -> Result<(i64, String), String> {
    c.query_row(
        "SELECT album_id, path FROM afolders WHERE id=?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .map_err(|e| format!("OCR folder is unavailable: {e}"))
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    pub file_id: i64,
    pub state: String,
    pub excerpt: String,
}
fn summaries_on(
    c: &Connection,
    ids: &[i64],
    text: &str,
    profile: &str,
) -> Result<Vec<Summary>, String> {
    let ids = serde_json::to_string(ids).map_err(|e| e.to_string())?;
    let sql = format!(
        "SELECT a.id,CASE WHEN ed.file_id IS NOT NULL THEN ed.text ELSE oi.text END,CASE WHEN ed.file_id IS NOT NULL THEN NULL ELSE oi.error END FROM afiles a JOIN afolders b ON b.id=a.folder_id LEFT JOIN ocr_index oi ON oi.file_id=a.id AND oi.profile=?2 AND oi.modified_at IS a.modified_at AND oi.size=a.size LEFT JOIN ocr_annotations ed ON ed.file_id=a.id AND ed.modified_at IS a.modified_at AND ed.size=a.size WHERE a.file_type IN (1,3) AND {} AND a.id IN (SELECT value FROM json_each(?1))",
        visible()
    );
    let mut statement = c.prepare(&sql).map_err(|e| e.to_string())?;
    statement
        .query_map(params![ids, profile], |r| {
            let value: Option<String> = r.get(1)?;
            let error: Option<String> = r.get(2)?;
            let state = if error.is_some() {
                "failed"
            } else if value.is_none() {
                "pending"
            } else if value.as_deref() == Some("") {
                "empty"
            } else {
                "text"
            };
            // Return one bounded line, not a whole document for every thumbnail.
            let value = error.or(value).unwrap_or_default();
            let line = value
                .lines()
                .find(|line| !text.is_empty() && line.to_lowercase().contains(&text.to_lowercase()))
                .or_else(|| value.lines().next())
                .unwrap_or("");
            let chars: Vec<char> = line.chars().collect();
            let start = if text.is_empty() {
                0
            } else {
                let lower = line.to_lowercase();
                lower
                    .find(&text.to_lowercase())
                    .map(|byte| lower[..byte].chars().count().saturating_sub(24))
                    .unwrap_or(0)
                    .min(chars.len())
            };
            let excerpt = format!(
                "{}{}{}",
                if start > 0 { "…" } else { "" },
                chars.iter().skip(start).take(160).collect::<String>(),
                if chars.len() > start + 160 { "…" } else { "" }
            );
            Ok(Summary {
                file_id: r.get(0)?,
                state: state.into(),
                excerpt,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}
#[tauri::command]
pub async fn get_ocr_summaries(
    library_id: String,
    file_ids: Vec<i64>,
    text: String,
) -> Result<Vec<Summary>, String> {
    if file_ids.len() > 1000 || text.len() > 4096 {
        return Err("OCR summary request is too large".into());
    }
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = crate::t_cmds::FILE_REFRESH_LIBRARY_LOCK
            .read()
            .map_err(|e| e.to_string())?;
        check_library(&library_id)?;
        summaries_on(
            &*crate::t_sqlite::open_conn()?,
            &file_ids,
            &text,
            &super::settings::active(Task::Ocr)?.profile(),
        )
    })
    .await
    .map_err(|e| e.to_string())?
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn queued_ocr_retains_early_path_and_orientation_and_cannot_overwrite_a_reused_id() {
        let c = db();
        let sources = capture_sources(&c, &[1], || Ok(())).unwrap();
        let expected = sources.get(&1).unwrap();
        assert!(source_matches(&c, 1, expected).unwrap());
        store_result(
            &c,
            1,
            "model-a",
            Some(10),
            20,
            "previous result",
            Some("{}"),
            None,
        )
        .unwrap();
        for statement in [
            "UPDATE afiles SET name='replacement.jpg' WHERE id=1",
            "UPDATE afiles SET name='photo.jpg',e_orientation=6 WHERE id=1",
            "UPDATE afiles SET e_orientation=1,modified_at=11 WHERE id=1",
            "UPDATE afiles SET modified_at=10,size=21 WHERE id=1",
        ] {
            c.execute(statement, []).unwrap();
            assert!(!source_matches(&c, 1, expected).unwrap());
            assert!(
                !store_result_for_source(
                    &c,
                    1,
                    "model-a",
                    expected,
                    Some(10),
                    20,
                    "stale queued result",
                    Some("{}"),
                    None
                )
                .unwrap()
            );
            assert_eq!(
                c.query_row("SELECT text FROM ocr_index WHERE file_id=1", [], |row| {
                    row.get::<_, String>(0)
                })
                .unwrap(),
                "previous result"
            );
        }
        c.execute_batch("DELETE FROM afiles WHERE id=1; INSERT INTO afiles(id,folder_id,file_type,width,height,modified_at,size,name) VALUES(1,1,1,100,100,10,20,'reused.jpg');").unwrap();
        assert!(!source_matches(&c, 1, expected).unwrap());
        assert!(
            !store_result_for_source(
                &c,
                1,
                "model-a",
                expected,
                Some(10),
                20,
                "wrong photo",
                None,
                None
            )
            .unwrap()
        );
        assert_eq!(sources.len(), 1);
        assert!(!sources.contains_key(&2));
    }
    #[test]
    fn ocr_source_commit_keeps_unchanged_sources_atomic_and_rejects_late_identity_changes() {
        let c = db();
        let expected = capture_sources(&c, &[1], || Ok(()))
            .unwrap()
            .remove(&1)
            .unwrap();
        assert!(
            store_result_for_source(
                &c,
                1,
                "model-a",
                &expected,
                Some(10),
                20,
                "saved",
                Some("{}"),
                None
            )
            .unwrap()
        );
        c.execute("UPDATE afolders SET path='/new-location' WHERE id=1", [])
            .unwrap();
        assert!(
            !store_result_for_source(
                &c,
                1,
                "model-a",
                &expected,
                Some(10),
                20,
                "stale",
                Some("{}"),
                None
            )
            .unwrap()
        );
        assert_eq!(
            c.query_row("SELECT text FROM ocr_index WHERE file_id=1", [], |row| {
                row.get::<_, String>(0)
            })
            .unwrap(),
            "saved"
        );
    }
    #[test]
    fn idle_receipts_start_immediately_and_only_same_type_owners_queue_them() {
        let selected = Status {
            job_id: "selected".into(),
            running: true,
            queued: true,
            priority: "interactive".into(),
            ..Default::default()
        };
        // An idle OCR lane stays idle even when another task type owns its own lane.
        let idle = project_receipt(vec![selected.clone()], None, "selected").unwrap();
        assert!(!idle.queued);
        assert_eq!((idle.queued_jobs, idle.priority_queued_jobs), (0, 0));
        let region = project_receipt(vec![selected.clone()], Some(""), "selected").unwrap();
        assert!(region.queued);
        assert_eq!((region.queued_jobs, region.priority_queued_jobs), (1, 1));
        assert!(
            project_receipt(vec![selected.clone()], Some("roi:preparing"), "selected")
                .unwrap()
                .queued
        );
        let background = Status {
            job_id: "background".into(),
            running: true,
            priority: "normal".into(),
            ..Default::default()
        };
        let queued =
            project_receipt(vec![background, selected], Some("background"), "selected").unwrap();
        assert!(queued.queued);
        assert_eq!((queued.queued_jobs, queued.priority_queued_jobs), (1, 1));
    }
    #[test]
    fn projection_preserves_the_owner_then_runs_interactive_requests_in_order() {
        let rows = vec![
            Status {
                job_id: "background".into(),
                running: true,
                priority: "normal".into(),
                completed: 7,
                ..Default::default()
            },
            Status {
                job_id: "selected-1".into(),
                running: true,
                priority: "interactive".into(),
                ..Default::default()
            },
            Status {
                job_id: "selected-2".into(),
                running: true,
                priority: "interactive".into(),
                ..Default::default()
            },
        ];
        let current = project_statuses(rows.clone(), Some("background")).unwrap();
        assert_eq!(current.job_id, "background");
        assert_eq!(current.completed, 7);
        assert!(!current.queued);
        assert_eq!((current.queued_jobs, current.priority_queued_jobs), (2, 2));
        let queued = project_statuses(rows.clone(), None).unwrap();
        assert_eq!(queued.job_id, "selected-1");
        assert!(!queued.queued);
        assert_eq!((queued.queued_jobs, queued.priority_queued_jobs), (2, 1));
        let mut restored = rows;
        restored[1].running = false;
        restored[2].running = false;
        assert_eq!(
            project_statuses(restored.clone(), None).unwrap().job_id,
            "background"
        );
        restored[0].running = false;
        let done = project_statuses(restored, None).unwrap();
        assert_eq!(done.job_id, "selected-2");
        assert!(!done.queued);
        assert_eq!(done.queued_jobs, 0);
    }
    #[test]
    fn background_snapshot_skips_a_photo_completed_by_a_selected_request() {
        let c = db();
        let cancel = AtomicBool::new(false);
        assert_eq!(
            target_ids_with_options(
                &c,
                "model-a",
                false,
                false,
                Some(vec![1]),
                None,
                &cancel,
                false,
                None
            )
            .unwrap(),
            vec![1]
        );
        store_result(
            &c,
            1,
            "model-a",
            Some(10),
            20,
            "selected result",
            Some("{}"),
            None,
        )
        .unwrap();
        assert!(
            target_ids_with_options(
                &c,
                "model-a",
                false,
                false,
                Some(vec![1]),
                None,
                &cancel,
                false,
                None
            )
            .unwrap()
            .is_empty()
        );
        assert_eq!(
            target_ids_with_options(
                &c,
                "model-a",
                true,
                false,
                Some(vec![1]),
                None,
                &cancel,
                false,
                None
            )
            .unwrap(),
            vec![1]
        );
        c.execute("UPDATE afiles SET modified_at=11 WHERE id=1", [])
            .unwrap();
        assert_eq!(
            target_ids_with_options(
                &c,
                "model-a",
                false,
                false,
                Some(vec![1]),
                None,
                &cancel,
                false,
                None
            )
            .unwrap(),
            vec![1]
        );
    }
    #[test]
    fn local_metadata_backfills_remain_candidates_but_cloud_and_unknown_dimensions_do_not() {
        let c = db();
        c.execute_batch("UPDATE afiles SET cloud_only=1 WHERE id=1;
            UPDATE afiles SET metadata_pending=1 WHERE id=2;
            INSERT INTO afiles(id,folder_id,file_type,width,height,modified_at,size,metadata_pending)
            VALUES(3,1,1,NULL,100,10,20,1),(4,1,1,100,0,10,20,1);").unwrap();
        let cancel = AtomicBool::new(false);
        assert_eq!(
            target_ids_with_options(&c, "model-a", true, false, None, None, &cancel, false, None)
                .unwrap(),
            vec![2]
        );
        // Availability must not change the existing browse/coverage contract.
        assert_eq!(coverage_on(&c, "model-a").unwrap().0, 4);
        c.execute_batch("UPDATE afiles SET cloud_only=0 WHERE id=1;")
            .unwrap();
        assert_eq!(
            target_ids_with_options(
                &c,
                "model-a",
                false,
                false,
                None,
                None,
                &cancel,
                true,
                Some(1)
            )
            .unwrap(),
            vec![1]
        );
    }
    #[test]
    fn color_metadata_migration_preserves_ocr_resume_and_annotation_semantics() {
        let c = db();
        c.execute_batch("INSERT INTO afiles(id,folder_id,file_type,width,height,modified_at,size)
            VALUES(3,1,1,100,100,10,20),(4,1,1,100,100,10,20);
            CREATE TABLE IF NOT EXISTS atags(id INTEGER PRIMARY KEY,name TEXT NOT NULL,parent_id INTEGER);
            INSERT INTO ocr_annotations(file_id,modified_at,size,base_profile,model_name,source,edits,document,text,revision)
            VALUES(4,10,20,'model-a','Fixture','{}','[]','{}','Manual text','manual-1');
            PRAGMA user_version=23;").unwrap();
        store_result(&c, 1, "model-a", Some(10), 20, "Saved text", Some("{}"), None)
            .unwrap();
        store_result(&c, 3, "model-a", Some(10), 20, "", None, Some("decode failed"))
            .unwrap();
        let cancel = AtomicBool::new(false);
        let resume = || {
            target_ids_on(&c, "model-a", false, false, None, None, &cancel).unwrap()
        };
        assert_eq!(resume(), vec![2, 3, 4]);

        crate::t_migration::check_and_migrate(&c).unwrap();

        assert_eq!(
            c.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            29
        );
        assert_eq!(resume(), vec![2, 3, 4]);
        assert_eq!(
            target_ids_on(&c, "model-a", false, true, None, None, &cancel).unwrap(),
            vec![3]
        );
        assert_eq!(
            target_ids_with_options(&c, "model-a", false, false, None, None, &cancel, true, None)
                .unwrap(),
            vec![2]
        );
        assert_eq!(coverage_on(&c, "model-a").unwrap(), (4, 2, 1, 2, 0));
        assert_eq!(
            c.query_row("SELECT SUM(metadata_pending) FROM afiles", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap(),
            4
        );
    }
    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE albums(id INTEGER PRIMARY KEY,path TEXT,file_types INTEGER,small_image_filter INTEGER,excluded_folders TEXT);
            CREATE TABLE afolders(id INTEGER PRIMARY KEY,album_id INTEGER,path TEXT,is_excluded_from_search INTEGER DEFAULT 0);
            CREATE TABLE afiles(id INTEGER PRIMARY KEY,folder_id INTEGER,file_type INTEGER,width INTEGER,height INTEGER,live_photo_video_id INTEGER,modified_at INTEGER,size INTEGER);
            CREATE TABLE media_states(file_id INTEGER PRIMARY KEY,hidden INTEGER DEFAULT 0,deleted_at INTEGER);
            CREATE TABLE ai_index_profiles(task TEXT PRIMARY KEY,fingerprint TEXT NOT NULL);
            INSERT INTO albums VALUES(1,'/photos',7,0,'[]');INSERT INTO afolders VALUES(1,1,'/photos',0);
            INSERT INTO afiles(id,folder_id,file_type,width,height,live_photo_video_id,modified_at,size) VALUES(1,1,1,100,100,NULL,10,20),(2,1,1,100,100,NULL,10,20);
            INSERT INTO ai_index_profiles VALUES('ocr','model-a');").unwrap();
        ensure_schema(&c).unwrap();
        c.execute_batch("ALTER TABLE afiles ADD COLUMN cloud_only INTEGER NOT NULL DEFAULT 0; ALTER TABLE afiles ADD COLUMN metadata_pending INTEGER NOT NULL DEFAULT 0; ALTER TABLE afiles ADD COLUMN name TEXT NOT NULL DEFAULT 'photo.jpg'; ALTER TABLE afiles ADD COLUMN e_orientation INTEGER NOT NULL DEFAULT 1;").unwrap();
        c
    }
    #[test]
    fn automatic_checkpoints_reject_stale_policy_without_affecting_manual_jobs() {
        let mut job = Job {
            registration: None,
            selected_sources: None,
            automatic: true,
            batch_size: Some(20),
            automation_revision: Some("stale-revision".into()),
            cancel: AtomicBool::new(false),
            status: Mutex::new(Status::default()),
        };
        assert!(check_automatic(&job, "library-a").is_err());
        assert!(job.cancel.load(Ordering::SeqCst));
        job.automatic = false;
        job.cancel.store(false, Ordering::SeqCst);
        assert!(check_automatic(&job, "library-a").is_ok());
        assert!(!job.cancel.load(Ordering::SeqCst));
    }
    #[test]
    fn automation_selects_only_pending_rows_in_bounded_batches() {
        let c = db();
        c.execute_batch(
            "INSERT INTO afiles(id,folder_id,file_type,width,height,live_photo_video_id,modified_at,size) VALUES(3,1,1,100,100,NULL,10,20),(4,1,1,100,100,NULL,10,20);",
        )
        .unwrap();
        store_result(
            &c,
            1,
            "model-a",
            Some(10),
            20,
            "",
            None,
            Some("decode failed"),
        )
        .unwrap();
        store_result(&c, 2, "model-a", Some(10), 20, "", Some("{}"), None).unwrap();
        let ids = target_ids_with_options(
            &c,
            "model-a",
            false,
            false,
            None,
            None,
            &AtomicBool::new(false),
            true,
            Some(1),
        )
        .unwrap();
        assert_eq!(ids, vec![3]);
        let ids = target_ids_with_options(
            &c,
            "model-a",
            false,
            false,
            None,
            None,
            &AtomicBool::new(false),
            true,
            Some(10),
        )
        .unwrap();
        assert_eq!(ids, vec![3, 4]);
    }
    #[test]
    fn workspace_states_are_disjoint_and_scope_current_model_source_and_visibility() {
        let c = db();
        c.execute_batch("INSERT INTO afiles(id,folder_id,file_type,width,height,live_photo_video_id,modified_at,size) VALUES(3,1,1,100,100,NULL,10,20),(4,1,1,100,100,NULL,10,20),(5,1,1,100,100,NULL,10,20);").unwrap();
        store_result(
            &c,
            1,
            "model-a",
            Some(10),
            20,
            "Invoice 中文 100%",
            Some("{}"),
            None,
        )
        .unwrap();
        store_result(&c, 2, "model-a", Some(10), 20, "", Some("{}"), None).unwrap();
        store_result(
            &c,
            3,
            "model-a",
            Some(10),
            20,
            "",
            None,
            Some("decode failed"),
        )
        .unwrap();
        store_result(&c, 4, "model-a", Some(10), 20, "stale", Some("{}"), None).unwrap();
        c.execute("UPDATE afiles SET size=21 WHERE id=4", [])
            .unwrap();
        let count = |state: &str| {
            c.query_row(
                &format!(
                    "SELECT COUNT(*) {} AND {}",
                    base(),
                    workspace_condition(state)
                ),
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap()
        };
        assert_eq!(
            (
                count("all"),
                count("text"),
                count("empty"),
                count("failed"),
                count("pending")
            ),
            (5, 1, 1, 1, 2)
        );
        assert_eq!(count("invalid"), 0);
        assert_eq!(coverage_on(&c, "model-a").unwrap(), (5, 2, 1, 1, 1));
        assert_eq!(coverage_on(&c, "model-b").unwrap(), (5, 0, 0, 0, 0));
        c.execute_batch("INSERT INTO media_states VALUES(1,1,NULL),(2,0,100);")
            .unwrap();
        assert_eq!(count("text"), 0);
        assert_eq!(count("empty"), 0);
        c.execute("UPDATE ai_index_profiles SET fingerprint='model-b'", [])
            .unwrap();
        assert_eq!(count("pending"), 3);
        assert_eq!(count("failed"), 0);
    }
    #[test]
    fn summaries_are_bounded_literal_unicode_and_do_not_leak_hidden_or_stale_text() {
        let c = db();
        let text = format!("<script>\n{}中文 100% _ [a]", "长".repeat(250));
        store_result(&c, 1, "model-a", Some(10), 20, &text, Some("{}"), None).unwrap();
        let values = summaries_on(&c, &[1, 2], "中文", "model-a").unwrap();
        let hit = values.iter().find(|row| row.file_id == 1).unwrap();
        assert_eq!(hit.state, "text");
        assert!(hit.excerpt.contains("中文"));
        assert!(hit.excerpt.chars().count() <= 162);
        assert_eq!(
            values.iter().find(|row| row.file_id == 2).unwrap().state,
            "pending"
        );
        c.execute("INSERT INTO media_states VALUES(1,1,NULL)", [])
            .unwrap();
        assert!(summaries_on(&c, &[1], "", "model-a").unwrap().is_empty());
        c.execute("DELETE FROM media_states", []).unwrap();
        c.execute("UPDATE afiles SET size=21 WHERE id=1", [])
            .unwrap();
        let stale = summaries_on(&c, &[1], "", "model-a").unwrap();
        assert_eq!(stale[0].state, "pending");
        assert!(stale[0].excerpt.is_empty());
    }
    #[test]
    fn retry_failed_is_not_resume_or_rebuild_and_selected_scope_does_not_expand() {
        let c = db();
        let cancel = AtomicBool::new(false);
        c.execute_batch("INSERT INTO afiles(id,folder_id,file_type,width,height,live_photo_video_id,modified_at,size) VALUES(3,1,1,100,100,NULL,10,20);")
            .unwrap();
        store_result(&c, 1, "model-a", Some(10), 20, "", Some("{}"), None).unwrap();
        store_result(&c, 2, "model-a", Some(10), 20, "", None, Some("failed")).unwrap();
        let ids = |force, retry, selected| {
            target_ids_on(&c, "model-a", force, retry, selected, None, &cancel).unwrap()
        };
        assert_eq!(ids(false, false, None), vec![2, 3]);
        assert_eq!(ids(false, true, None), vec![2]);
        assert_eq!(ids(true, false, None), vec![1, 2, 3]);
        assert!(ids(false, true, Some(vec![1, 3])).is_empty());
        assert_eq!(ids(false, false, Some(vec![3])), vec![3]);
        cancel.store(true, Ordering::SeqCst);
        assert!(target_ids_on(&c, "model-a", false, false, None, None, &cancel).is_err());
    }
    #[test]
    fn folder_scope_respects_album_boundaries_subfolders_and_literal_paths() {
        let c = db();
        let cancel = AtomicBool::new(false);
        c.execute_batch("INSERT INTO afolders VALUES(2,1,'/photos/trip_%',0),(3,1,'/photos/trip_%/child',0),(4,1,'/photos/trip_%2',0),(5,1,'/photos/trip_AX',0),(6,2,'/photos/trip_%/child',0);
            INSERT INTO albums VALUES(2,'/photos',7,0,'[]');
            INSERT INTO afiles(id,folder_id,file_type,width,height,live_photo_video_id,modified_at,size) VALUES(3,2,1,100,100,NULL,10,20),(4,3,1,100,100,NULL,10,20),(5,4,1,100,100,NULL,10,20),(6,5,1,100,100,NULL,10,20),(7,6,1,100,100,NULL,10,20);").unwrap();
        let folder = folder_scope(&c, 2).unwrap();
        assert_eq!(
            target_ids_on(&c, "model-a", false, false, None, Some(folder), &cancel).unwrap(),
            vec![3, 4]
        );
        assert!(folder_scope(&c, 999).is_err());
    }
    #[test]
    fn source_fingerprint_visibility_and_literal_search_are_enforced() {
        let c = db();
        assert!(
            store_result(
                &c,
                1,
                "model-a",
                Some(10),
                20,
                "中文 100% text",
                Some("{}"),
                None
            )
            .unwrap()
        );
        let query = format!("SELECT COUNT(*) {} AND {}", base(), search_predicate());
        assert_eq!(
            c.query_row(&query, ["%中文%"], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            c.query_row(&query, ["%100\\%%"], |r| r.get::<_, i64>(0))
                .unwrap(),
            1
        );
        c.execute("UPDATE ai_index_profiles SET fingerprint='model-b'", [])
            .unwrap();
        assert_eq!(
            c.query_row(&query, ["%中文%"], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        c.execute("UPDATE ai_index_profiles SET fingerprint='model-a'", [])
            .unwrap();
        c.execute("INSERT INTO media_states VALUES(1,1,NULL)", [])
            .unwrap();
        assert_eq!(
            c.query_row(&query, ["%中文%"], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert!(
            !store_result(&c, 1, "model-a", Some(10), 20, "private", Some("{}"), None).unwrap()
        );
        c.execute("DELETE FROM media_states", []).unwrap();
        c.execute("UPDATE afiles SET modified_at=11 WHERE id=1", [])
            .unwrap();
        assert_eq!(
            c.query_row(&query, ["%中文%"], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert!(!store_result(&c, 1, "model-a", Some(10), 20, "stale", Some("{}"), None).unwrap());
        c.execute("DELETE FROM afiles WHERE id=1", []).unwrap();
        assert_eq!(
            c.query_row("SELECT COUNT(*) FROM ocr_index", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            0
        );
    }
    #[test]
    fn failures_are_retryable_empty_success_is_indexed_and_profiles_can_be_reused() {
        let c = db();
        store_result(&c, 1, "model-a", Some(10), 20, "", None, Some("offline")).unwrap();
        store_result(
            &c,
            2,
            "model-a",
            Some(10),
            20,
            "",
            Some(r#"{"text":"","lines":[]}"#),
            None,
        )
        .unwrap();
        let pending = format!(
            "SELECT a.id {} AND NOT EXISTS(SELECT 1 FROM ocr_index oi WHERE oi.file_id=a.id AND oi.profile=?1 AND oi.modified_at IS a.modified_at AND oi.size=a.size AND oi.error IS NULL)",
            base()
        );
        let ids = c
            .prepare(&pending)
            .unwrap()
            .query_map(["model-a"], |r| r.get::<_, i64>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(ids, vec![1]);
        super::super::profiles::ensure_on(&c, Task::Ocr, "model-b").unwrap();
        assert_eq!(
            c.query_row(
                "SELECT COUNT(*) FROM ocr_index WHERE profile='model-a'",
                [],
                |r| r.get::<_, i64>(0)
            )
            .unwrap(),
            2
        );
        super::super::profiles::ensure_on(&c, Task::Ocr, "model-a").unwrap();
        assert!(
            store_result(
                &c,
                1,
                "model-a",
                Some(10),
                20,
                "now available",
                Some("{}"),
                None
            )
            .unwrap()
        );
        assert_eq!(
            c.prepare(&pending)
                .unwrap()
                .query_map(["model-a"], |r| r.get::<_, i64>(0))
                .unwrap()
                .count(),
            0
        );
    }
    #[test]
    fn excluded_folders_deleted_and_companions_cannot_be_indexed() {
        let c = db();
        c.execute("UPDATE afolders SET is_excluded_from_search=1", [])
            .unwrap();
        assert!(!store_result(&c, 1, "a", Some(10), 20, "text", Some("{}"), None).unwrap());
        c.execute("UPDATE afolders SET is_excluded_from_search=0", [])
            .unwrap();
        c.execute("INSERT INTO media_states VALUES(1,0,100)", [])
            .unwrap();
        assert!(!store_result(&c, 1, "a", Some(10), 20, "text", Some("{}"), None).unwrap());
        // Companion exclusion applies while its primary remains in the retained library.
        c.execute("DELETE FROM media_states", []).unwrap();
        c.execute("UPDATE afiles SET live_photo_video_id=2 WHERE id=1", [])
            .unwrap();
        assert!(!store_result(&c, 2, "a", Some(10), 20, "text", Some("{}"), None).unwrap());
    }
}
