//! Синхронизация задач с внешними источниками (docs/05-integrations.md).
//! Двусторонняя: fetch → merge → запись страниц; push статусов на сервер.

pub mod config;
pub mod forge;
pub mod generic;
pub mod http;
pub mod jsonpath;
pub mod merge;
pub mod remote;
pub mod secrets;
pub mod state;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::Serialize;
use tauri::{Emitter, Manager};

use crate::core::index::IndexStats;
use crate::core::model::{Graph, PageKind, Status};
use crate::state::AppState;
use config::SourceConfig;
use remote::RemoteTask;
use state::{SourceState, TaskState};

/// FNV-1a хэш в hex — для ключей keyring и отпечатков блоков
pub(crate) fn fnv1a_hex(data: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in data {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{h:016x}")
}

/// Источники, синхронизирующиеся прямо сейчас (гонка кнопка/таймер/старт)
fn running() -> &'static Mutex<Vec<String>> {
    static R: OnceLock<Mutex<Vec<String>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(Vec::new()))
}

/// RAII-гард: снимает id источника из running() при drop. Фоновая задача
/// синка может быть прервана через handle.abort() (graph_load/graph_close) —
/// гард гарантирует освобождение id и в этом случае.
struct RunningGuard(String);

impl Drop for RunningGuard {
    fn drop(&mut self) {
        running().lock().unwrap().retain(|id| id != &self.0);
    }
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncReport {
    pub source: String,
    pub added: usize,
    pub updated: usize,
    pub pushed: usize,
    pub removed: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Dispatch по типу источника
pub async fn fetch_all(
    client: &reqwest::Client,
    cfg: &SourceConfig,
    graph_key: &str,
) -> Result<Vec<RemoteTask>, String> {
    match cfg.kind.as_str() {
        "generic" => generic::fetch(client, cfg, graph_key).await,
        "gitea" => forge::fetch_gitea(client, cfg, graph_key).await,
        "github" => forge::fetch_github(client, cfg, graph_key).await,
        "gitlab" => forge::fetch_gitlab(client, cfg, graph_key).await,
        other => Err(format!("неизвестный тип источника: {other:?}")),
    }
}

/// Dispatch push по типу источника
pub async fn push_status(
    client: &reqwest::Client,
    cfg: &SourceConfig,
    graph_key: &str,
    id: &str,
    status: Status,
) -> Result<(), String> {
    match cfg.kind.as_str() {
        "generic" => generic::push_status(client, cfg, graph_key, id, status).await,
        "gitea" => forge::push_gitea(client, cfg, graph_key, id, status).await,
        "github" => forge::push_github(client, cfg, graph_key, id, status).await,
        "gitlab" => forge::push_gitlab(client, cfg, graph_key, id, status).await,
        other => Err(format!("неизвестный тип источника: {other:?}")),
    }
}

/// Push со свежесозданным клиентом — для write-back при смене статуса в UI
pub async fn push_status_standalone(
    cfg: &SourceConfig,
    graph_key: &str,
    id: &str,
    status: Status,
) -> Result<(), String> {
    let client = http::client()?;
    push_status(&client, cfg, graph_key, id, status).await
}

/// Синхронизирует один источник. Не паникует и не падает целиком:
/// ошибки — в SyncReport.error и в state-файл.
pub async fn sync_source_with_context(
    app: &tauri::AppHandle,
    state: &AppState,
    cfg: &SourceConfig,
    context: GraphContext,
) -> SyncReport {
    {
        let mut r = running().lock().unwrap();
        if r.contains(&cfg.id) {
            return SyncReport {
                source: cfg.id.clone(),
                error: Some("синхронизация уже выполняется".into()),
                ..Default::default()
            };
        }
        r.push(cfg.id.clone());
    }
    let _guard = RunningGuard(cfg.id.clone());
    let _ = app.emit("sync-started", serde_json::json!({ "source": cfg.id }));
    let report = sync_inner(app, state, cfg, context).await;
    let _ = app.emit("sync-finished", &report);
    report
}

#[derive(Debug, Clone)]
pub struct GraphContext {
    pub epoch: u64,
    pub root: PathBuf,
}

pub fn current_context(state: &AppState) -> Option<GraphContext> {
    let epoch = state.graph_epoch.load(std::sync::atomic::Ordering::Acquire);
    let root = state.root.read().clone()?;
    Some(GraphContext { epoch, root })
}

pub fn context_is_current(state: &AppState, context: &GraphContext) -> bool {
    state.graph_epoch.load(std::sync::atomic::Ordering::Acquire) == context.epoch
        && state.root.read().as_ref() == Some(&context.root)
}

fn merge_with_context(
    state: &AppState,
    context: &GraphContext,
    cfg: &SourceConfig,
    remote: &[RemoteTask],
    src_state: &mut SourceState,
    pushes: &mut Vec<(String, Status)>,
    report: &mut SyncReport,
) -> Option<MergeSummary> {
    let mut guard = state.graph.write();
    if !context_is_current(state, context) {
        report.error = Some("граф сменился, синхронизация отменена".into());
        return None;
    }
    let graph = guard.as_mut()?;
    Some(apply_merge(
        graph,
        &context.root,
        cfg,
        remote,
        src_state,
        pushes,
        report,
    ))
}

fn validate_source_context(state: &AppState, context: &GraphContext) -> Result<(), String> {
    if context_is_current(state, context) {
        Ok(())
    } else {
        Err("граф сменился, синхронизация отменена".into())
    }
}

async fn sync_inner(
    app: &tauri::AppHandle,
    state: &AppState,
    cfg: &SourceConfig,
    context: GraphContext,
) -> SyncReport {
    let mut report = SyncReport {
        source: cfg.id.clone(),
        ..Default::default()
    };
    if let Err(e) = validate_source_context(state, &context) {
        report.error = Some(e);
        return report;
    }
    let root = context.root.clone();
    let gkey = secrets::graph_key(&root);
    let client = match http::client() {
        Ok(c) => c,
        Err(e) => {
            report.error = Some(e);
            return report;
        }
    };

    // 1. fetch — без блокировки графа
    let remote = match fetch_all(&client, cfg, &gkey).await {
        Ok(t) => t,
        Err(e) => {
            if let Err(state_error) = state::record_error(&root, &cfg.id, Some(e.clone())) {
                report.error = Some(format!("{e}; state: {state_error}"));
            } else {
                report.error = Some(e);
            }
            return report;
        }
    };

    // 2. merge + запись страниц — под write-блокировкой, без сети
    let mut sync_state = match state::load(&root) {
        Ok(state) => state,
        Err(e) => {
            report.error = Some(e);
            return report;
        }
    };
    let mut pushes: Vec<(String, Status)> = vec![];
    let summary = {
        let src_state = sync_state.sources.entry(cfg.id.clone()).or_default();
        merge_with_context(
            state,
            &context,
            cfg,
            &remote,
            src_state,
            &mut pushes,
            &mut report,
        )
    };
    let Some(summary) = summary else {
        return report;
    };
    if !context_is_current(state, &context) {
        report.error = Some("граф сменился, синхронизация отменена".into());
        return report;
    }

    // 3. push локальных изменений на сервер (успешные — обновят state)
    let mut pushed_ok: HashSet<String> = HashSet::new();
    for (rid, st) in &pushes {
        match push_status(&client, cfg, &gkey, rid, *st).await {
            Ok(()) => {
                pushed_ok.insert(rid.clone());
            }
            Err(e) => report.error = Some(e),
        }
    }
    report.pushed = pushed_ok.len();

    // 4. state перечитывается под общей блокировкой: другие источники не теряются
    let mut completed = summary.completed;
    completed.extend(pushed_ok);
    let source_state = sync_state.sources.remove(&cfg.id).unwrap_or_default();
    let mut cancelled = false;
    let state_result = state::update(&root, &cfg.id, |src_state| {
        if !context_is_current(state, &context) {
            cancelled = true;
            return;
        }
        *src_state = source_state;
        if let Some(graph) = state.graph.read().as_ref() {
            refresh_task_states(graph, cfg, &remote, src_state, &completed);
        }
        if report.error.is_none() {
            src_state.last_sync = Some(chrono::Local::now().to_rfc3339());
        }
        src_state.last_error = report.error.clone();
    });
    if cancelled {
        report.error = Some("граф сменился, синхронизация отменена".into());
        return report;
    }
    if let Err(e) = state_result {
        report.error = Some(format!("сохранение state: {e}"));
    }

    // 5. переиндексация и событие для UI, только если граф не сменился
    crate::watcher::reindex_and_emit_if_current(app, &context);
    report
}

#[derive(Default)]
struct MergeSummary {
    completed: HashSet<String>,
}

/// Применяет merge к графу. Чистая часть синка — тестируется без сети.
fn apply_merge(
    graph: &mut Graph,
    root: &Path,
    cfg: &SourceConfig,
    remote: &[RemoteTask],
    src_state: &mut SourceState,
    pushes: &mut Vec<(String, Status)>,
    report: &mut SyncReport,
) -> MergeSummary {
    let mut summary = MergeSummary::default();
    let mut by_page: HashMap<String, Vec<&RemoteTask>> = HashMap::new();
    for t in remote {
        let local = crate::core::page_names::local_page_name(root, &t.page)
            .unwrap_or_else(|| t.page.clone());
        by_page.entry(local).or_default().push(t);
    }

    let mut pages: Vec<String> = by_page.keys().cloned().collect();
    for name in graph.pages.keys() {
        if !by_page.contains_key(name.as_str())
            && !page_blocks_with_source(graph, name, &cfg.id).is_empty()
        {
            pages.push(name.clone());
        }
    }

    for page in &pages {
        let tasks: &[&RemoteTask] = by_page.get(page.as_str()).map(Vec::as_slice).unwrap_or(&[]);
        if let Err(e) = ensure_page(graph, root, page) {
            report.error = Some(format!("страница {page}: {e}"));
            continue;
        }
        let remote_ids: HashSet<&str> = tasks.iter().map(|t| t.id.as_str()).collect();

        for &t in tasks {
            loop {
                let matches: Vec<uuid::Uuid> = page_blocks_with_source(graph, page, &cfg.id)
                    .into_iter()
                    .filter(|(_, sid)| sid == &t.id)
                    .map(|(u, _)| u)
                    .collect();
                if matches.len() <= 1 {
                    break;
                }
                match graph.delete_block(&matches[1], root) {
                    Ok(Some(_)) => report.removed += 1,
                    Ok(None) => {
                        report.error = Some(format!("{}: дубль не найден", t.id));
                        break;
                    }
                    Err(e) => {
                        report.error = Some(format!("{}: удаление дубля: {e}", t.id));
                        break;
                    }
                }
            }
            let found = page_blocks_with_source(graph, page, &cfg.id)
                .into_iter()
                .find(|(_, sid)| sid == &t.id)
                .map(|(u, _)| u);
            let block = found.and_then(|u| graph.blocks.get(&u));
            let prev = src_state.tasks.get(&t.id);
            match merge::decide(Some(t), block, prev) {
                merge::Action::Add => match add_task(graph, root, page, cfg, t) {
                    Ok(()) => {
                        report.added += 1;
                        summary.completed.insert(t.id.clone());
                    }
                    Err(e) => report.error = Some(format!("{}: добавление: {e}", t.id)),
                },
                merge::Action::Update | merge::Action::Conflict => {
                    if let Some(uuid) = found {
                        match update_task(graph, root, &uuid, cfg, t) {
                            Ok(()) => {
                                report.updated += 1;
                                summary.completed.insert(t.id.clone());
                            }
                            Err(e) => report.error = Some(format!("{}: обновление: {e}", t.id)),
                        }
                    }
                }
                merge::Action::Push => {
                    if let Some(status) = block.and_then(|b| b.status) {
                        pushes.push((t.id.clone(), status));
                    }
                }
                merge::Action::Keep => {
                    summary.completed.insert(t.id.clone());
                }
                _ => {}
            }
        }

        let mut handled: HashSet<String> = HashSet::new();
        while let Some((uuid, sid)) = page_blocks_with_source(graph, page, &cfg.id)
            .into_iter()
            .find(|(_, sid)| !remote_ids.contains(sid.as_str()) && !handled.contains(sid))
        {
            handled.insert(sid.clone());
            let block = graph.blocks.get(&uuid);
            let prev = src_state.tasks.get(&sid);
            match merge::decide(None, block, prev) {
                merge::Action::Remove => match graph.delete_block(&uuid, root) {
                    Ok(Some(_)) => {
                        src_state.tasks.remove(&sid);
                        report.removed += 1;
                    }
                    Ok(None) => report.error = Some(format!("{sid}: блок не найден")),
                    Err(e) => report.error = Some(format!("{sid}: удаление: {e}")),
                },
                merge::Action::MarkMissing => {
                    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
                    if let Err(e) = graph.mutate_block(&uuid, root, |b| {
                        b.set_prop("sync-missing", Some(&today));
                    }) {
                        report.error = Some(format!("{sid}: sync-missing: {e}"));
                    }
                }
                _ => {}
            }
        }
    }
    summary
}

/// Создаёт файл страницы, если её ещё нет (пустой — наполнится задачами)
fn ensure_page(graph: &mut Graph, root: &Path, name: &str) -> std::io::Result<()> {
    let local =
        crate::core::page_names::local_page_name(root, name).unwrap_or_else(|| name.to_string());
    let name = local.as_str();
    if graph.pages.contains_key(name) {
        return Ok(());
    }
    let rel = PathBuf::from(format!("pages/{name}.md"));
    let abs = root.join(&rel);
    if !abs.exists() {
        if let Some(parent) = abs.parent() {
            std::fs::create_dir_all(parent)?;
        }
        crate::core::fswrite::atomic_write(&abs, "")?;
    }
    let mut stats = IndexStats {
        pages: 0,
        journals: 0,
        blocks: 0,
        tasks: 0,
        links: 0,
    };
    graph.index_file_content(name, PageKind::Page, "", None, &mut stats, Some(rel));
    Ok(())
}

/// (uuid, source-id) блоков страницы, импортированных из этого источника
fn page_blocks_with_source(graph: &Graph, page: &str, source: &str) -> Vec<(uuid::Uuid, String)> {
    let Some(p) = graph.pages.get(page) else {
        return vec![];
    };
    p.order
        .iter()
        .filter_map(|id| graph.blocks.get(id).map(|b| (*id, b)))
        .filter(|(_, b)| b.props.get("source").map(|s| s.as_str()) == Some(source))
        .filter_map(|(id, b)| b.props.get("source-id").map(|sid| (id, sid.clone())))
        .collect()
}

/// Однострочное значение: переводы строк из данных сервера сломали бы
/// структуру md-блока (content и строки свойств)
fn sanitize(s: &str) -> String {
    s.replace(['\n', '\r'], " ").trim().to_string()
}

fn task_props(cfg: &SourceConfig, t: &RemoteTask) -> Vec<(String, String)> {
    let mut v = vec![
        ("source".to_string(), cfg.id.clone()),
        ("source-id".to_string(), t.id.clone()),
        ("synced-at".to_string(), chrono::Local::now().to_rfc3339()),
    ];
    if let Some(u) = &t.url {
        v.push(("url".to_string(), sanitize(u)));
    }
    if let Some(a) = &t.assignee {
        v.push(("assignee".to_string(), sanitize(a)));
    }
    if let Some(a) = &t.author {
        v.push(("author".to_string(), sanitize(a)));
    }
    if let Some(c) = &t.created {
        v.push(("created".to_string(), sanitize(c)));
    }
    if let Some(m) = &t.milestone {
        v.push(("milestone".to_string(), sanitize(m)));
    }
    v
}

fn add_task(
    graph: &mut Graph,
    root: &Path,
    page: &str,
    cfg: &SourceConfig,
    t: &RemoteTask,
) -> std::io::Result<()> {
    let priority = t.priority;
    let props = task_props(cfg, t);
    graph
        .append_block_with(page, &sanitize(&t.title), Some(t.status), root, |block| {
            block.set_priority(priority);
            for (key, value) in &props {
                block.set_prop(key, Some(value));
            }
        })?
        .ok_or_else(|| std::io::Error::other("страница не найдена"))?;
    Ok(())
}

/// Обновляет блок по данным сервера; заодно снимает служебные пометки
/// прошлых синков (sync-conflict/sync-missing)
fn update_task(
    graph: &mut Graph,
    root: &Path,
    uuid: &uuid::Uuid,
    cfg: &SourceConfig,
    t: &RemoteTask,
) -> std::io::Result<()> {
    let priority = t.priority;
    let props = task_props(cfg, t);
    let title = sanitize(&t.title);
    let status = t.status;
    graph.mutate_block(uuid, root, |b| {
        b.set_status(status);
        // set_content перепарсивает [#X] и сбрасывает priority — поэтому раньше
        b.set_content(&title);
        b.set_priority(priority);
        for (k, v) in &props {
            b.set_prop(k, Some(v));
        }
        // веха снята на сервере — снимаем и в блоке
        if t.milestone.is_none() {
            b.set_prop("milestone", None);
        }
        b.set_prop("sync-conflict", None);
        b.set_prop("sync-missing", None);
    })?;
    Ok(())
}

/// Пересчитывает TaskState по итоговому графу:
/// - remote_status — статус сервера (для успешно запушенных — запушенный);
/// - fingerprint — отпечаток текущего блока.
///
/// Неуспешные push не обновляются — следующий синк повторит попытку.
fn refresh_task_states(
    graph: &Graph,
    cfg: &SourceConfig,
    remote: &[RemoteTask],
    src_state: &mut SourceState,
    completed: &HashSet<String>,
) {
    for t in remote {
        if !completed.contains(&t.id) {
            continue;
        }
        let uuid = graph.blocks.iter().find_map(|(id, b)| {
            if b.props.get("source").map(|s| s.as_str()) == Some(cfg.id.as_str())
                && b.props.get("source-id").map(|s| s.as_str()) == Some(t.id.as_str())
            {
                Some(*id)
            } else {
                None
            }
        });
        let Some(uuid) = uuid else { continue };
        let Some(block) = graph.blocks.get(&uuid) else {
            continue;
        };
        let was_pushed = completed.contains(&t.id);
        // неуспешный push: оставляем старый state — синк повторит попытку
        let push_failed = block.status.map(|s| s.to_marker()) != Some(t.status.to_marker())
            && !was_pushed
            && src_state.tasks.contains_key(&t.id);
        if push_failed {
            continue;
        }
        src_state.tasks.insert(
            t.id.clone(),
            TaskState {
                remote_status: block
                    .status
                    .map(|s| s.to_marker().to_string())
                    .unwrap_or_else(|| t.status.to_marker().to_string()),
                fingerprint: merge::block_fingerprint(block),
                remote_hash: remote::remote_fingerprint(t),
            },
        );
    }
}

/// Синк всех включённых источников текущего графа (при старте и по кнопке)
pub async fn sync_all(app: &tauri::AppHandle) -> Vec<SyncReport> {
    let state = app.state::<AppState>();
    let Some(context) = current_context(&state) else {
        return vec![];
    };
    let root = context.root.clone();
    let settings = match crate::settings::load(&root) {
        Ok(settings) => settings,
        Err(e) => {
            return vec![SyncReport {
                source: "settings".into(),
                error: Some(e),
                ..Default::default()
            }];
        }
    };
    let mut reports = vec![];
    for cfg in settings.integrations.sources.iter().filter(|s| s.enabled) {
        reports.push(sync_source_with_context(app, &state, cfg, context.clone()).await);
    }
    reports
}

/// Фон: начальный синк при открытии графа + тикер интервалов (раз в минуту
/// проверяет, какие источники «просрочились» по syncIntervalMin)
pub async fn startup_and_ticker(app: tauri::AppHandle) {
    sync_all(&app).await;
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(60)).await;
        let state = app.state::<AppState>();
        let Some(context) = current_context(&state) else {
            continue;
        };
        let root = context.root.clone();
        let settings = match crate::settings::load(&root) {
            Ok(settings) => settings,
            Err(e) => {
                log::warn!("настройки интеграций не загружены: {e}");
                continue;
            }
        };
        let st = match state::load(&root) {
            Ok(state) => state,
            Err(e) => {
                log::warn!("state интеграций не загружен: {e}");
                continue;
            }
        };
        let now = chrono::Local::now();
        for cfg in settings
            .integrations
            .sources
            .iter()
            .filter(|s| s.enabled && s.sync_interval_min > 0)
        {
            let due = st
                .sources
                .get(&cfg.id)
                .and_then(|s| s.last_sync.as_ref())
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .map(|t| {
                    now.signed_duration_since(t.with_timezone(&chrono::Local))
                        .num_seconds()
                        >= (cfg.sync_interval_min * 60) as i64
                })
                .unwrap_or(true);
            if due {
                sync_source_with_context(&app, &state, cfg, context.clone()).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::model::Priority;

    #[test]
    fn ensure_page_accepts_canonical_name_without_duplicate() {
        let root =
            std::env::temp_dir().join(format!("logtask-sync-canonical-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("pages")).unwrap();
        std::fs::write(root.join("pages/PPDB - TODO.md"), "").unwrap();
        let mut graph = Graph::default();
        graph.index_dir(&root).unwrap();
        let canonical = crate::core::page_names::canonical_page_name(&root, "PPDB - TODO").unwrap();

        ensure_page(&mut graph, &root, &canonical).unwrap();

        assert_eq!(graph.pages.len(), 1);
        assert!(graph.pages.contains_key("PPDB - TODO"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn fnv1a_stable() {
        assert_eq!(fnv1a_hex(b"logtask"), fnv1a_hex(b"logtask"));
        assert_ne!(fnv1a_hex(b"a"), fnv1a_hex(b"b"));
        assert_eq!(fnv1a_hex(b"").len(), 16);
    }

    #[test]
    fn running_guard_releases_id_on_drop() {
        let id = format!("guard-test-{}", std::process::id());
        {
            running().lock().unwrap().push(id.clone());
            let _guard = RunningGuard(id.clone());
            assert!(running().lock().unwrap().contains(&id));
        }
        // после drop гарда (в т.ч. при abort задачи) id освобождён
        assert!(!running().lock().unwrap().contains(&id));
    }

    // --- интеграция apply_merge с реальным графом во временной папке ---

    fn temp_graph(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("logtask-sync-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        crate::core::fswrite::scaffold_graph(&dir).unwrap();
        dir
    }

    fn load_graph(root: &Path) -> Graph {
        let mut g = Graph::default();
        g.index_dir(root).unwrap();
        g
    }

    fn test_cfg() -> SourceConfig {
        SourceConfig {
            id: "ppdb".into(),
            kind: "generic".into(),
            name: "PPDB".into(),
            page: "PPDB - TODO".into(),
            ..Default::default()
        }
    }

    fn task(id: &str, title: &str, status: Status) -> RemoteTask {
        RemoteTask {
            id: id.into(),
            title: title.into(),
            status,
            priority: Some(Priority::B),
            assignee: Some("xpamych".into()),
            author: None,
            created: Some("2026-07-15".into()),
            url: Some("https://x/1".into()),
            milestone: Some("1.4.0".into()),
            page: "PPDB - TODO".into(),
        }
    }

    fn run_merge(
        root: &Path,
        cfg: &SourceConfig,
        remote: &[RemoteTask],
        st: &mut SourceState,
    ) -> (SyncReport, Vec<(String, Status)>) {
        let mut graph = load_graph(root);
        let mut pushes = vec![];
        let mut report = SyncReport::default();
        let summary = apply_merge(&mut graph, root, cfg, remote, st, &mut pushes, &mut report);
        // обновляем state как sync_inner
        let mut completed = summary.completed;
        completed.extend(pushes.iter().map(|(id, _)| id.clone()));
        refresh_task_states(&graph, cfg, remote, st, &completed);
        (report, pushes)
    }

    fn page_text(root: &Path, name: &str) -> String {
        std::fs::read_to_string(root.join("pages").join(format!("{name}.md"))).unwrap_or_default()
    }

    #[test]
    fn initial_import_creates_page_and_blocks() {
        let root = temp_graph("import");
        let cfg = test_cfg();
        let mut st = SourceState::default();
        let remote = vec![task("ppdb-1", "Первая задача", Status::Todo)];

        let (report, pushes) = run_merge(&root, &cfg, &remote, &mut st);
        assert_eq!(report.added, 1);
        assert!(pushes.is_empty());

        let text = page_text(&root, "PPDB - TODO");
        assert!(text.contains("- TODO [#B] Первая задача"), "файл:\n{text}");
        assert!(text.contains("source:: ppdb"), "файл:\n{text}");
        assert!(text.contains("source-id:: ppdb-1"), "файл:\n{text}");
        assert!(text.contains("assignee:: xpamych"), "файл:\n{text}");
        assert!(text.contains("milestone:: 1.4.0"), "файл:\n{text}");
        assert!(st.tasks.contains_key("ppdb-1"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn milestone_cleared_when_removed_on_server() {
        let root = temp_graph("milestone-clear");
        let cfg = test_cfg();
        let mut st = SourceState::default();
        run_merge(
            &root,
            &cfg,
            &[task("ppdb-1", "Задача", Status::Todo)],
            &mut st,
        );
        assert!(
            page_text(&root, "PPDB - TODO").contains("milestone:: 1.4.0"),
            "веха должна быть записана при импорте"
        );

        // на сервере веху сняли и сменили статус — блок обновляется
        let mut t = task("ppdb-1", "Задача", Status::Done);
        t.milestone = None;
        let (report, _) = run_merge(&root, &cfg, &[t], &mut st);
        assert_eq!(report.updated, 1);
        let text = page_text(&root, "PPDB - TODO");
        assert!(!text.contains("milestone::"), "файл:\n{text}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn milestone_change_on_server_updates_block() {
        // статус тот же, на сервере перенесли в другую веху — блок обновляется
        let root = temp_graph("milestone-change");
        let cfg = test_cfg();
        let mut st = SourceState::default();
        run_merge(
            &root,
            &cfg,
            &[task("ppdb-1", "Задача", Status::Todo)],
            &mut st,
        );

        let mut t = task("ppdb-1", "Задача", Status::Todo);
        t.milestone = Some("1.5.0".into());
        let (report, _) = run_merge(&root, &cfg, &[t], &mut st);
        assert_eq!(report.updated, 1);
        let text = page_text(&root, "PPDB - TODO");
        assert!(text.contains("milestone:: 1.5.0"), "файл:\n{text}");
        assert!(!text.contains("milestone:: 1.4.0"), "файл:\n{text}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn second_sync_without_changes_is_noop() {
        let root = temp_graph("noop");
        let cfg = test_cfg();
        let mut st = SourceState::default();
        let remote = vec![task("ppdb-1", "Первая задача", Status::Todo)];
        run_merge(&root, &cfg, &remote, &mut st);

        let (report, pushes) = run_merge(&root, &cfg, &remote, &mut st);
        assert_eq!(report.added, 0);
        assert_eq!(report.updated, 0);
        assert_eq!(report.removed, 0);
        assert!(pushes.is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn update_of_one_task_does_not_duplicate_others() {
        // регрессия: запись первой задачи пересоздаёт uuid всех блоков
        // страницы (reload_page); список existing, вычисленный до цикла,
        // протухает → вторая задача добавлялась дублём в конец файла
        let root = temp_graph("dup");
        let cfg = test_cfg();
        let mut st = SourceState::default();
        let remote = vec![
            task("ppdb-1", "Первая", Status::Todo),
            task("ppdb-2", "Вторая", Status::Todo),
        ];
        run_merge(&root, &cfg, &remote, &mut st);

        let remote2 = vec![
            task("ppdb-1", "Первая", Status::Doing),
            task("ppdb-2", "Вторая", Status::Todo),
        ];
        let (report, _) = run_merge(&root, &cfg, &remote2, &mut st);
        assert_eq!(report.added, 0, "не должно быть дублей");
        assert_eq!(report.updated, 1);
        let text = page_text(&root, "PPDB - TODO");
        assert_eq!(
            text.matches("source-id:: ppdb-1").count(),
            1,
            "файл:\n{text}"
        );
        assert_eq!(
            text.matches("source-id:: ppdb-2").count(),
            1,
            "файл:\n{text}"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn duplicate_blocks_are_collapsed() {
        // наследие гонки: в файле два блока с одним source-id — merge
        // оставляет первый, лишний удаляет
        let root = temp_graph("dedup");
        let cfg = test_cfg();
        let mut st = SourceState::default();
        run_merge(
            &root,
            &cfg,
            &[task("ppdb-1", "Задача", Status::Todo)],
            &mut st,
        );
        let p = root.join("pages/PPDB - TODO.md");
        let text = std::fs::read_to_string(&p).unwrap();
        let dup = text.clone();
        std::fs::write(&p, format!("{text}{dup}")).unwrap();

        let (report, _) = run_merge(
            &root,
            &cfg,
            &[task("ppdb-1", "Задача", Status::Todo)],
            &mut st,
        );
        assert_eq!(report.removed, 1);
        let text = page_text(&root, "PPDB - TODO");
        assert_eq!(
            text.matches("source-id:: ppdb-1").count(),
            1,
            "файл:\n{text}"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn remote_status_change_updates_block() {
        let root = temp_graph("update");
        let cfg = test_cfg();
        let mut st = SourceState::default();
        run_merge(
            &root,
            &cfg,
            &[task("ppdb-1", "Задача", Status::Todo)],
            &mut st,
        );

        let (report, _) = run_merge(
            &root,
            &cfg,
            &[task("ppdb-1", "Задача", Status::Done)],
            &mut st,
        );
        assert_eq!(report.updated, 1);
        let text = page_text(&root, "PPDB - TODO");
        assert!(text.contains("- DONE [#B] Задача"), "файл:\n{text}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn local_status_change_is_pushed() {
        let root = temp_graph("push");
        let cfg = test_cfg();
        let mut st = SourceState::default();
        run_merge(
            &root,
            &cfg,
            &[task("ppdb-1", "Задача", Status::Todo)],
            &mut st,
        );

        // локально меняем статус через граф (как из UI)
        let mut graph = load_graph(&root);
        let uuid = *graph.pages["PPDB - TODO"].order.first().unwrap();
        graph.set_block_status(&uuid, Status::Done, &root).unwrap();
        drop(graph);

        let (_, pushes) = run_merge(
            &root,
            &cfg,
            &[task("ppdb-1", "Задача", Status::Todo)],
            &mut st,
        );
        assert_eq!(pushes, vec![("ppdb-1".to_string(), Status::Done)]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn conflict_server_wins_without_marking() {
        // менялись и локально, и на сервере — сервер истина, блок просто
        // приводится к серверному состоянию, без пометок конфликта
        let root = temp_graph("conflict");
        let cfg = test_cfg();
        let mut st = SourceState::default();
        run_merge(
            &root,
            &cfg,
            &[task("ppdb-1", "Задача", Status::Todo)],
            &mut st,
        );

        let mut graph = load_graph(&root);
        let uuid = *graph.pages["PPDB - TODO"].order.first().unwrap();
        graph.set_block_status(&uuid, Status::Doing, &root).unwrap();
        drop(graph);

        let (report, _) = run_merge(
            &root,
            &cfg,
            &[task("ppdb-1", "Задача", Status::Done)],
            &mut st,
        );
        assert_eq!(report.updated, 1);
        let text = page_text(&root, "PPDB - TODO");
        assert!(text.contains("- DONE [#B] Задача"), "файл:\n{text}");
        assert!(!text.contains("sync-conflict::"), "файл:\n{text}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn vanished_untouched_task_is_removed() {
        let root = temp_graph("remove");
        let cfg = test_cfg();
        let mut st = SourceState::default();
        run_merge(
            &root,
            &cfg,
            &[task("ppdb-1", "Задача", Status::Todo)],
            &mut st,
        );

        let (report, _) = run_merge(&root, &cfg, &[], &mut st);
        assert_eq!(report.removed, 1);
        let text = page_text(&root, "PPDB - TODO");
        assert!(!text.contains("ppdb-1"), "файл:\n{text}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn multiline_remote_fields_are_sanitized() {
        let root = temp_graph("sanitize");
        let cfg = test_cfg();
        let mut st = SourceState::default();
        let mut t = task("ppdb-1", "Строка 1\nСтрока 2\r\nСтрока 3", Status::Todo);
        t.assignee = Some("кто-то\nзлой".into());
        let remote = vec![t];

        let (report, _) = run_merge(&root, &cfg, &remote, &mut st);
        assert_eq!(report.added, 1);

        let text = page_text(&root, "PPDB - TODO");
        // блок однострочный: переводы строк заменены на пробелы
        assert!(
            text.contains("- TODO [#B] Строка 1 Строка 2  Строка 3"),
            "файл:\n{text}"
        );
        assert!(!text.contains("\nСтрока 2"), "файл:\n{text}");
        assert!(text.contains("assignee:: кто-то злой"), "файл:\n{text}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn vanished_changed_task_is_marked_missing() {
        let root = temp_graph("missing");
        let cfg = test_cfg();
        let mut st = SourceState::default();
        run_merge(
            &root,
            &cfg,
            &[task("ppdb-1", "Задача", Status::Todo)],
            &mut st,
        );

        let mut graph = load_graph(&root);
        let uuid = *graph.pages["PPDB - TODO"].order.first().unwrap();
        graph.set_block_status(&uuid, Status::Doing, &root).unwrap();
        drop(graph);

        let (report, _) = run_merge(&root, &cfg, &[], &mut st);
        assert_eq!(report.removed, 0);
        let text = page_text(&root, "PPDB - TODO");
        assert!(text.contains("sync-missing::"), "файл:\n{text}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn failed_add_does_not_increment_or_duplicate() {
        let root = temp_graph("failed-add");
        let cfg = test_cfg();
        let path = root.join("pages/PPDB - TODO.md");
        std::fs::write(&path, "- существующий блок\n").unwrap();
        let mut graph = load_graph(&root);
        std::thread::sleep(std::time::Duration::from_millis(10));
        std::fs::write(&path, "- внешняя правка\n").unwrap();
        let mut st = SourceState::default();
        let mut pushes = vec![];
        let mut report = SyncReport::default();

        apply_merge(
            &mut graph,
            &root,
            &cfg,
            &[task("ppdb-1", "Новая", Status::Todo)],
            &mut st,
            &mut pushes,
            &mut report,
        );

        assert_eq!(report.added, 0);
        assert!(report.error.is_some());
        assert!(!page_text(&root, "PPDB - TODO").contains("source-id:: ppdb-1"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn failed_remove_keeps_task_state() {
        let root = temp_graph("failed-remove");
        let cfg = test_cfg();
        let mut st = SourceState::default();
        run_merge(
            &root,
            &cfg,
            &[task("ppdb-1", "Задача", Status::Todo)],
            &mut st,
        );
        let mut graph = load_graph(&root);
        let path = root.join("pages/PPDB - TODO.md");
        std::thread::sleep(std::time::Duration::from_millis(10));
        std::fs::write(&path, "- внешняя правка\n").unwrap();
        let mut pushes = vec![];
        let mut report = SyncReport::default();

        apply_merge(
            &mut graph,
            &root,
            &cfg,
            &[],
            &mut st,
            &mut pushes,
            &mut report,
        );

        assert_eq!(report.removed, 0);
        assert!(report.error.is_some());
        assert!(st.tasks.contains_key("ppdb-1"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn mark_missing_error_sets_report_and_blocks_last_sync() {
        let root = temp_graph("failed-missing");
        let cfg = test_cfg();
        let mut st = SourceState::default();
        run_merge(
            &root,
            &cfg,
            &[task("ppdb-1", "Задача", Status::Todo)],
            &mut st,
        );
        let mut graph = load_graph(&root);
        let uuid = *graph.pages["PPDB - TODO"].order.first().unwrap();
        graph
            .blocks
            .get_mut(&uuid)
            .unwrap()
            .set_content("Локальная правка");
        let path = root.join("pages/PPDB - TODO.md");
        std::thread::sleep(std::time::Duration::from_millis(10));
        std::fs::write(&path, "- TODO внешняя правка\n").unwrap();
        let mut pushes = vec![];
        let mut report = SyncReport::default();

        apply_merge(
            &mut graph,
            &root,
            &cfg,
            &[],
            &mut st,
            &mut pushes,
            &mut report,
        );

        assert!(report.error.is_some());
        assert!(st.tasks.contains_key("ppdb-1"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    fn state_with_graph(root: &Path) -> AppState {
        let state = AppState::default();
        *state.graph.write() = Some(load_graph(root));
        *state.root.write() = Some(root.to_path_buf());
        state
    }

    #[test]
    fn changed_epoch_cancels_after_fetch() {
        let root_a = temp_graph("epoch-a");
        let root_b = temp_graph("epoch-b");
        let state = state_with_graph(&root_a);
        let context = current_context(&state).unwrap();
        state
            .graph_epoch
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        *state.graph.write() = Some(load_graph(&root_b));
        *state.root.write() = Some(root_b.clone());
        let cfg = test_cfg();
        let mut src_state = SourceState::default();
        let mut pushes = vec![];
        let mut report = SyncReport::default();

        let result = merge_with_context(
            &state,
            &context,
            &cfg,
            &[task("ppdb-1", "Не записать", Status::Todo)],
            &mut src_state,
            &mut pushes,
            &mut report,
        );

        assert!(result.is_none());
        assert!(report.error.is_some());
        assert!(!root_b.join("pages/PPDB - TODO.md").exists());
        std::fs::remove_dir_all(&root_a).unwrap();
        std::fs::remove_dir_all(&root_b).unwrap();
    }

    #[test]
    fn close_cancels_before_state_save() {
        let root = temp_graph("epoch-close");
        let state = state_with_graph(&root);
        let context = current_context(&state).unwrap();
        state
            .graph_epoch
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        *state.graph.write() = None;
        *state.root.write() = None;

        assert!(!context_is_current(&state, &context));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn same_epoch_allows_merge() {
        let root = temp_graph("epoch-same");
        let state = state_with_graph(&root);
        let context = current_context(&state).unwrap();
        let cfg = test_cfg();
        let mut src_state = SourceState::default();
        let mut pushes = vec![];
        let mut report = SyncReport::default();

        let result = merge_with_context(
            &state,
            &context,
            &cfg,
            &[task("ppdb-1", "Записать", Status::Todo)],
            &mut src_state,
            &mut pushes,
            &mut report,
        );

        assert!(result.is_some());
        assert!(page_text(&root, "PPDB - TODO").contains("source-id:: ppdb-1"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[tokio::test]
    async fn stale_batch_source_cancels_without_network() {
        let root = temp_graph("epoch-batch-stale");
        let state = state_with_graph(&root);
        let context = current_context(&state).unwrap();
        state
            .graph_epoch
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        *state.root.write() = Some(temp_graph("epoch-batch-other"));

        let error = validate_source_context(&state, &context).unwrap_err();

        assert!(error.contains("граф сменился"));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
