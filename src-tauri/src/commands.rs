use serde::Serialize;
use tauri::Manager;

use crate::core::index::IndexStats;
use crate::core::model::{Block, Graph, PageKind, Status};
use crate::state::AppState;

#[derive(Debug, Clone, Serialize)]
pub struct GraphSummary {
    pub pages: usize,
    pub journals: usize,
    pub blocks: usize,
    pub tasks: usize,
    pub backlinks: usize,
    pub root: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockDto {
    pub uuid: String,
    pub status: Option<String>,
    pub status_label: Option<String>,
    pub priority: Option<String>,
    pub content: String,
    pub indent: u8,
    pub task: bool,
    pub urgency: Option<String>,
    pub importance: Option<String>,
    pub links: Vec<String>,
    pub clock_running: bool,
    pub clock_total: Option<String>,
    pub deadline: Option<String>,
    pub scheduled: Option<String>,
    /// строки-продолжения блока без маркера (параграфы, код, списки) —
    /// для отображения; в файле живут в raw.trailing
    pub extra: Vec<String>,
    /// полный редактируемый текст блока (как в Logseq): [#X] + контент +
    /// все строки-продолжения без базового отступа
    pub source: String,
    /// блоки, содержащие ((block-ref)) на постоянный id:: этого блока
    pub ref_backlinks: Vec<BacklinkDto>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PageDto {
    pub name: String,
    pub kind: String,
    pub blocks: Vec<BlockDto>,
    /// преамбула страницы без page-props (заголовки/параграфы до первого блока)
    pub preamble: Vec<String>,
}

fn block_extra(b: &Block) -> Vec<String> {
    b.raw
        .trailing
        .iter()
        .filter_map(|t| match t {
            crate::core::model::Trailing::Raw { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

impl From<&Block> for BlockDto {
    fn from(b: &Block) -> Self {
        // суммарная длительность по всем CLOCK
        let clock_total = total_clock_duration(b);
        BlockDto {
            uuid: b.id.map(|u| u.to_string()).unwrap_or_default(),
            status: b.status.map(|s| s.to_marker().to_string()),
            status_label: b.status.map(|s| s.label().to_string()),
            priority: b.priority.map(|p| format!("[#{p:?}]").replace('"', "")),
            content: b.content.clone(),
            indent: b.indent,
            task: b.is_task(),
            urgency: b.urgency.map(|l| format!("{l:?}").to_lowercase()),
            importance: b.importance.map(|l| format!("{l:?}").to_lowercase()),
            links: b
                .links
                .iter()
                .map(|l| match l {
                    crate::core::model::LinkTarget::Page(n)
                    | crate::core::model::LinkTarget::Tag(n) => n.clone(),
                    crate::core::model::LinkTarget::Block(n) => format!("(({n}))"),
                    crate::core::model::LinkTarget::Asset(n) => n.clone(),
                })
                .collect(),
            clock_running: b.clock_running(),
            clock_total,
            deadline: b.props.get("deadline").cloned(),
            scheduled: b.props.get("scheduled").cloned(),
            extra: block_extra(b),
            source: b.edit_source(),
            ref_backlinks: Vec::new(),
        }
    }
}

/// Суммарная длительность CLOCK блока в формате Logseq ("118:30:48")
fn total_clock_duration(b: &Block) -> Option<String> {
    let mut total = 0i64;
    let mut any = false;
    for c in &b.logbook {
        if let Some(end) = &c.end {
            if let Some(dur) = clock_seconds(&c.start, end) {
                total += dur;
                any = true;
            }
        }
    }
    if !any {
        return None;
    }
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    Some(format!("{h}:{m:02}:{s:02}"))
}

/// Секунды между двумя Org timestamp
fn clock_seconds(start: &str, end: &str) -> Option<i64> {
    let a = org_time_to_seconds(start)?;
    let b = org_time_to_seconds(end)?;
    (b - a).into()
}

fn org_time_to_seconds(s: &str) -> Option<i64> {
    use crate::core::model::ymd_to_days;
    let s = s.trim();
    let date = s.get(..10)?;
    let y: i64 = date.get(..4)?.parse().ok()?;
    let mo: u32 = date.get(5..7)?.parse().ok()?;
    let d: u32 = date.get(8..10)?.parse().ok()?;
    let rest = s[10..].trim();
    let time = rest.split_whitespace().nth(1).unwrap_or("00:00:00");
    let mut tp = time.split(':');
    let h: i64 = tp.next()?.parse().ok()?;
    let m: i64 = tp.next().unwrap_or("0").parse().ok()?;
    let sec: i64 = tp.next().unwrap_or("0").parse().ok()?;
    Some(ymd_to_days(y, mo, d) * 86400 + h * 3600 + m * 60 + sec)
}

/// Индексирует граф и возвращает сводку. Если path не задан — берёт
/// LOGTASK_GRAPH или последний недавний граф; иначе просит выбрать
#[tauri::command]
pub async fn graph_load(
    path: Option<String>,
    state: tauri::State<'_, AppState>,
    app: tauri::AppHandle,
) -> Result<GraphSummary, String> {
    let Some(root) = path.or_else(default_graph_path) else {
        return Err("граф не выбран — откройте его через диалог выбора графа".into());
    };
    if !std::path::Path::new(&root).is_dir() {
        return Err(format!("граф не найден: {root}"));
    }

    let mut graph = Graph::default();
    state.edit_history.lock().clear();
    state.edit_redo.lock().clear();
    let root_path = std::path::Path::new(&root);
    let mut stats: IndexStats = graph
        .index_dir(root_path)
        .map_err(|e| format!("ошибка индексации: {e}"))?;

    if cleanup_empty_journals(root_path, &graph) {
        stats = graph
            .index_dir(root_path)
            .map_err(|e| format!("ошибка индексации: {e}"))?;
    }

    // создаём сегодняшнюю страницу журнала, если её ещё нет
    ensure_today_journal(root_path, &mut graph);

    log::info!(
        "граф загружен: {root}: {} журналов, {} страниц, {} блоков, {} задач, {} обратных ссылок",
        stats.journals,
        stats.pages,
        stats.blocks,
        stats.tasks,
        graph.backlinks.len()
    );

    // запоминаем граф в недавних
    crate::recent::touch(&root);

    let summary = GraphSummary {
        pages: stats.pages,
        journals: stats.journals,
        blocks: stats.blocks,
        tasks: stats.tasks,
        backlinks: graph.backlinks.len(),
        root: Some(root.clone()),
    };
    state
        .graph_epoch
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    *state.graph.write() = Some(graph);
    *state.root.write() = Some(std::path::PathBuf::from(root));

    // перезапускаем наблюдатель под новый граф: старый дропаем
    // (поток коалесцирования завершится сам при закрытии канала)
    {
        let mut w = state.watcher.write();
        *w = None;
    }
    if let Err(e) = crate::watcher::spawn_for_current(&app) {
        log::warn!("watcher не запущен: {e}");
    }

    // раз в минуту проверяем смену суток: работает и после пробуждения ОС
    if let Some(handle) = state.journal_task.lock().take() {
        handle.abort();
    }
    let app_journal = app.clone();
    *state.journal_task.lock() = Some(tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            ensure_journal_after_rollover(&app_journal);
        }
    }));

    // фоновая синхронизация интеграций: стартовый прогон + тикер интервалов
    if let Some(handle) = state.sync_task.lock().take() {
        handle.abort();
    }
    let app_bg = app.clone();
    *state.sync_task.lock() = Some(tauri::async_runtime::spawn(async move {
        crate::sync::startup_and_ticker(app_bg).await;
    }));
    Ok(summary)
}

/// Сводка по уже загруженному графу (без переиндексации и без старта
/// watcher'а) — для обновления UI по событию graph-changed
#[tauri::command]
pub fn graph_summary(state: tauri::State<'_, AppState>) -> Result<GraphSummary, String> {
    let graph = state.graph.read();
    let graph = graph.as_ref().ok_or("граф не загружен")?;
    Ok(GraphSummary {
        pages: graph
            .pages
            .values()
            .filter(|p| p.kind == PageKind::Page)
            .count(),
        journals: graph
            .pages
            .values()
            .filter(|p| p.kind == PageKind::Journal)
            .count(),
        blocks: graph.blocks.len(),
        tasks: graph.all_tasks().len(),
        backlinks: graph.backlinks.len(),
        root: state.root.read().as_ref().map(|p| p.display().to_string()),
    })
}

/// Выгружает текущий граф из памяти и останавливает watcher.
/// Файлы графа не трогаем — только «закрыть» в приложении.
#[tauri::command]
pub fn graph_close(state: tauri::State<'_, AppState>) {
    state
        .graph_epoch
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    if let Some(handle) = state.journal_task.lock().take() {
        handle.abort();
    }
    if let Some(handle) = state.sync_task.lock().take() {
        handle.abort();
    }
    *state.watcher.write() = None;
    state.edit_history.lock().clear();
    state.edit_redo.lock().clear();
    *state.graph.write() = None;
    *state.root.write() = None;
}

/// Список журналов (имена), последние n
#[tauri::command]
pub async fn journal_list(state: tauri::State<'_, AppState>) -> Result<Vec<String>, String> {
    let graph = state.graph.read();
    let graph = graph.as_ref().ok_or("граф не загружен")?;
    Ok(sorted_journals(graph))
}

/// N журналов, идущих перед указанной датой (для ленты при скролле вниз).
/// sorted_journals отсортирован от новых к старым, поэтому «перед датой»
/// (более старые) — это элементы ПОСЛЕ позиции before.
#[tauri::command]
pub async fn journal_prev(
    before: String,
    n: usize,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<String>, String> {
    let graph = state.graph.read();
    let graph = graph.as_ref().ok_or("граф не загружен")?;
    let journals = sorted_journals(graph);
    Ok(prev_journals_slice(&journals, &before, n))
}

/// Срез журналов старше даты before (journals отсортированы от новых к старым)
fn prev_journals_slice(journals: &[String], before: &str, n: usize) -> Vec<String> {
    let pos = journals
        .iter()
        .position(|j| j == before)
        .unwrap_or(journals.len());
    let start = (pos + 1).min(journals.len());
    let end = (start + n).min(journals.len());
    journals[start..end].to_vec()
}

/// Возвращает страницу (журнал или обычную) с блоками
#[tauri::command]
pub async fn page_get(name: String, state: tauri::State<'_, AppState>) -> Result<PageDto, String> {
    let root = state.root.read().clone().ok_or("граф не загружен")?;
    let graph = state.graph.read();
    let graph = graph.as_ref().ok_or("граф не загружен")?;
    let local = crate::core::page_names::local_page_name(&root, &name)
        .ok_or_else(|| "не удалось определить имя графа".to_string())?;
    page_get_impl(graph, &root, &local)
}

/// Резолвит [[ссылку]] / #тег / путь — возвращает страницу-цель если существует
#[tauri::command]
pub fn follow_link(
    target: String,
    state: tauri::State<'_, AppState>,
) -> Result<Option<PageDto>, String> {
    let root = state.root.read().clone().ok_or("граф не загружен")?;
    let graph = state.graph.read();
    let graph = graph.as_ref().ok_or("граф не загружен")?;
    Ok(
        crate::core::page_names::resolve_local_page_name(graph, &root, &target)
            .and_then(|local| page_get_impl(graph, &root, &local).ok()),
    )
}

/// Поиск по блокам и страницам
#[tauri::command]
pub async fn search(
    query: String,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<SearchHit>, String> {
    let root = state.root.read().clone().ok_or("граф не загружен")?;
    let graph = state.graph.read();
    let graph = graph.as_ref().ok_or("граф не загружен")?;
    let query = query.trim();
    if query.is_empty() {
        return Ok(vec![]);
    }
    let mut pages: Vec<SearchHit> = graph
        .pages
        .keys()
        .filter(|n| n.to_lowercase().contains(&query.to_lowercase()))
        .map(|n| SearchHit {
            kind: "page".into(),
            page: external_page_name(graph, &root, n),
            text: external_page_name(graph, &root, n),
        })
        .take(20)
        .collect();
    let mut blocks: Vec<SearchHit> = graph
        .search(query, 30)
        .into_iter()
        .map(|(id, text)| SearchHit {
            kind: "block".into(),
            page: external_page_name(graph, &root, &graph.page_of_block(&id)),
            text,
        })
        .collect();
    pages.append(&mut blocks);
    Ok(pages)
}

#[derive(Debug, Clone, Serialize)]
pub struct SearchHit {
    pub kind: String,
    pub page: String,
    pub text: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockRefDto {
    pub uuid: String,
    pub block_uuid: String,
    pub page: String,
    pub text: String,
    pub found: bool,
}

/// Пакетно разрешает постоянные Logseq ID в текущие блоки графа.
#[tauri::command]
pub fn block_refs_resolve(
    uuids: Vec<String>,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<BlockRefDto>, String> {
    let graph = state.graph.read();
    let graph = graph.as_ref().ok_or("граф не загружен")?;
    Ok(graph
        .resolve_block_refs(&uuids)
        .into_iter()
        .zip(uuids)
        .map(|(target, uuid)| match target {
            Some(target) => BlockRefDto {
                uuid,
                block_uuid: target.block_id.to_string(),
                page: target.page,
                text: target.text,
                found: true,
            },
            None => BlockRefDto {
                uuid,
                block_uuid: String::new(),
                page: String::new(),
                text: String::new(),
                found: false,
            },
        })
        .collect())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockRefSearchHit {
    pub uuid: String,
    pub page: String,
    pub text: String,
}

/// Ищет блоки для автодополнения ((...)).
#[tauri::command]
pub fn block_refs_search(
    query: String,
    limit: usize,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<BlockRefSearchHit>, String> {
    let root = state.root.read().clone().ok_or("граф не загружен")?;
    let graph = state.graph.read();
    let graph = graph.as_ref().ok_or("граф не загружен")?;
    Ok(graph
        .search_block_refs(&query, limit.min(50))
        .into_iter()
        .map(|hit| BlockRefSearchHit {
            uuid: hit.block_id.to_string(),
            page: external_page_name(graph, &root, &hit.page),
            text: hit.text,
        })
        .collect())
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockRefCreatedDto {
    pub r#ref: String,
    pub uuid: String,
    pub source_uuid: Option<String>,
}

fn editing_block_location(graph: &Graph, uuid: uuid::Uuid) -> Result<(String, usize), String> {
    let page = graph
        .block_page
        .get(&uuid)
        .ok_or("редактируемый блок не найден в графе")?;
    let position = graph.pages[page]
        .order
        .iter()
        .position(|id| *id == uuid)
        .ok_or("редактируемый блок не найден на странице")?;
    Ok((page.clone(), position))
}

/// Возвращает ((uuid)), при необходимости сохраняя постоянный id:: в блоке.
#[tauri::command]
pub async fn block_ref_create(
    uuid: String,
    editing_uuid: Option<String>,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<BlockRefCreatedDto, String> {
    let root = state.root.read().clone();
    let root = root.ok_or("граф не загружен")?;
    let id = uuid::Uuid::parse_str(&uuid).map_err(|e| format!("невалидный uuid: {e}"))?;
    let editing_location = editing_uuid
        .map(|value| {
            let editing = uuid::Uuid::parse_str(&value)
                .map_err(|e| format!("невалидный uuid редактируемого блока: {e}"))?;
            let graph = state.graph.read();
            let graph = graph.as_ref().ok_or("граф не загружен")?;
            editing_block_location(graph, editing)
        })
        .transpose()?;
    let ensured = {
        let mut graph = state.graph.write();
        let graph = graph.as_mut().ok_or("граф не загружен")?;
        graph.ensure_block_ref(&root, id)?
    };
    let current_uuid = if ensured.changed {
        crate::watcher::reindex_and_emit(&app);
        reindexed_block_uuid(&state, &ensured.page, ensured.position)?
    } else {
        uuid.clone()
    };
    let source_uuid = editing_location
        .map(|(page, position)| reindexed_block_uuid(&state, &page, position))
        .transpose()?;
    Ok(BlockRefCreatedDto {
        r#ref: format!("(({}))", ensured.persisted_id),
        uuid: current_uuid,
        source_uuid,
    })
}

fn external_page_name(graph: &Graph, root: &std::path::Path, local: &str) -> String {
    match graph.pages.get(local).map(|page| page.kind) {
        Some(PageKind::Page) => crate::core::page_names::canonical_page_name(root, local)
            .unwrap_or_else(|_| local.to_string()),
        _ => local.to_string(),
    }
}

fn page_get_impl(graph: &Graph, root: &std::path::Path, name: &str) -> Result<PageDto, String> {
    let page = graph
        .pages
        .get(name)
        .ok_or_else(|| format!("страница не найдена: {name}"))?;
    let blocks: Vec<BlockDto> = page
        .order
        .iter()
        .filter_map(|id| graph.blocks.get(id))
        .map(|block| {
            let mut dto = BlockDto::from(block);
            if let Some(ref_id) = block.props.get("id") {
                dto.ref_backlinks = block_ref_backlink_dtos(graph, root, ref_id);
            }
            dto
        })
        .collect();
    Ok(PageDto {
        name: external_page_name(graph, root, &page.name),
        kind: match page.kind {
            PageKind::Journal => "journal".into(),
            PageKind::Page => "page".into(),
        },
        blocks,
        // преамбулу показываем без служебных page-props и пустых строк
        preamble: page
            .preamble
            .iter()
            .filter(|l| !l.trim().is_empty() && !crate::core::parser::is_prop_line(l))
            .cloned()
            .collect(),
    })
}

/// Имена журналов, отсортированные от новых к старым
fn sorted_journals(graph: &Graph) -> Vec<String> {
    let mut journals: Vec<String> = graph
        .pages
        .iter()
        .filter(|(_, p)| p.kind == PageKind::Journal)
        .map(|(n, _)| n.clone())
        .collect();
    journals.sort();
    journals.reverse();
    journals
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BacklinkDto {
    pub uuid: uuid::Uuid,
    pub page: String,
    pub text: String,
    pub task: bool,
    pub status: Option<String>,
}

fn backlink_dtos(graph: &Graph, root: &std::path::Path, name: &str) -> Vec<BacklinkDto> {
    let mut seen = std::collections::HashSet::new();
    graph
        .backlinks_of(name)
        .into_iter()
        .filter(|(id, _)| seen.insert(*id))
        .filter_map(|(id, page)| {
            graph.blocks.get(&id).map(|b| BacklinkDto {
                uuid: id,
                page: external_page_name(graph, root, &page),
                text: b.content.trim_end().chars().take(120).collect(),
                task: b.is_task(),
                status: b.status.map(|s| s.to_marker().to_string()),
            })
        })
        .collect()
}

fn block_ref_backlink_dtos(
    graph: &Graph,
    root: &std::path::Path,
    target: &str,
) -> Vec<BacklinkDto> {
    graph
        .block_backlinks_of(target)
        .into_iter()
        .filter_map(|(id, page)| {
            graph.blocks.get(&id).map(|block| BacklinkDto {
                uuid: id,
                page: external_page_name(graph, root, &page),
                text: block.content.trim_end().chars().take(120).collect(),
                task: block.is_task(),
                status: block.status.map(|status| status.to_marker().to_string()),
            })
        })
        .collect()
}

/// Обратные ссылки на страницу
#[tauri::command]
pub fn backlinks_get(
    name: String,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<BacklinkDto>, String> {
    let root = state.root.read().clone().ok_or("граф не загружен")?;
    let graph = state.graph.read();
    let graph = graph.as_ref().ok_or("граф не загружен")?;
    let local = crate::core::page_names::local_page_name(&root, &name)
        .ok_or_else(|| "не удалось определить имя графа".to_string())?;
    Ok(backlink_dtos(graph, &root, &local))
}

/// Путь к графу по умолчанию: переменная окружения LOGTASK_GRAPH,
/// иначе последний из недавних графов. None — граф ещё не выбран
/// (пользователь выбирает его в приложении через диалог).
pub fn default_graph_path() -> Option<String> {
    if let Ok(p) = std::env::var("LOGTASK_GRAPH") {
        if std::path::Path::new(&p).is_dir() {
            return Some(p);
        }
    }
    crate::recent::list().first().map(|g| g.path.clone())
}

/// Список всех страниц (для сайдбара), отсортированный
#[tauri::command]
pub fn page_list(state: tauri::State<'_, AppState>) -> Result<Vec<String>, String> {
    let root = state.root.read().clone().ok_or("граф не загружен")?;
    let graph = state.graph.read();
    let graph = graph.as_ref().ok_or("граф не загружен")?;
    let mut names: Vec<String> = graph
        .pages
        .iter()
        .filter(|(_, page)| page.kind == PageKind::Page)
        .map(|(name, _)| external_page_name(graph, &root, name))
        .collect();
    names.sort();
    Ok(names)
}

#[derive(Debug, Clone, Serialize)]
pub struct PageTreeDto {
    pub pages: Vec<String>,
    pub directories: Vec<String>,
}

#[tauri::command]
pub fn page_tree(state: tauri::State<'_, AppState>) -> Result<PageTreeDto, String> {
    let root = state.root.read().clone().ok_or("граф не загружен")?;
    let graph = state.graph.read();
    let graph = graph.as_ref().ok_or("граф не загружен")?;
    let mut pages: Vec<String> = graph
        .pages
        .iter()
        .filter(|(_, page)| page.kind == PageKind::Page)
        .map(|(name, _)| external_page_name(graph, &root, name))
        .collect();
    pages.sort();
    let directories = Graph::page_directories(&root).map_err(|error| error.to_string())?;
    Ok(PageTreeDto { pages, directories })
}

#[tauri::command]
pub async fn page_directory_create(
    directory: String,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let root = state.root.read().clone().ok_or("граф не загружен")?;
    Graph::create_page_directory(&directory, &root).map_err(|error| error.to_string())?;
    crate::watcher::reindex_and_emit(&app);
    Ok(())
}

#[tauri::command]
pub fn page_path_get(name: String, state: tauri::State<'_, AppState>) -> Result<String, String> {
    let path = page_abs_path(&state, &name)?;
    Ok(path.to_string_lossy().into_owned())
}

/// Переименовывает страницу: файл + ссылки на неё во всех файлах графа.
/// Индекс перестраивается через reindex_and_emit — фронт получает
/// graph-changed с уже новым именем.
#[tauri::command]
pub async fn page_rename(
    old_name: String,
    new_name: String,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let root = state.root.read().clone();
    let root = root.ok_or("граф не загружен")?;
    let result = {
        let mut graph = state.graph.write();
        let Some(graph) = graph.as_mut() else {
            return Err("граф не загружен".into());
        };
        let old_local = crate::core::page_names::local_page_name(&root, &old_name)
            .ok_or_else(|| "не удалось определить имя графа".to_string())?;
        graph
            .rename_page(&old_local, &new_name, &root)
            .map_err(|e| format!("{e}"))
    };
    crate::watcher::reindex_and_emit(&app);
    result
}

/// Абсолютный путь к .md файлу страницы (журнал или обычная страница)
fn page_abs_path(state: &AppState, name: &str) -> Result<std::path::PathBuf, String> {
    let root = state.root.read().clone().ok_or("граф не загружен")?;
    let graph = state.graph.read();
    let graph = graph.as_ref().ok_or("граф не загружен")?;
    let local = crate::core::page_names::resolve_local_page_name(graph, &root, name)
        .ok_or("страница не найдена")?;
    let page = graph.pages.get(&local).ok_or("страница не найдена")?;
    let rel = page
        .path
        .clone()
        .unwrap_or_else(|| crate::core::index::default_rel_path(name, page.kind));
    Ok(root.join(rel))
}

/// Показывает файл страницы в системном файловом менеджере
/// (через Rust API opener-плагина, как open_external)
#[tauri::command]
pub fn page_reveal_in_files(name: String, state: tauri::State<'_, AppState>) -> Result<(), String> {
    let abs = page_abs_path(&state, &name)?;
    if !abs.exists() {
        return Err(format!("файл не найден: {}", abs.display()));
    }
    tauri_plugin_opener::reveal_item_in_dir(&abs).map_err(|e| e.to_string())
}

/// Удаляет страницу: стирает её .md файл. Журналы удалять можно так же —
/// это обычный файл. Индекс перестраивается через reindex_and_emit.
#[tauri::command]
pub async fn page_delete(
    name: String,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let root = state.root.read().clone().ok_or("граф не загружен")?;
    {
        let graph = state.graph.read();
        let graph = graph.as_ref().ok_or("граф не загружен")?;
        let local = crate::core::page_names::local_page_name(&root, &name)
            .ok_or_else(|| "не удалось определить имя графа".to_string())?;
        graph
            .delete_page_file(&local, &root)
            .map_err(|e| format!("удаление {name}: {e}"))?;
    }
    crate::watcher::reindex_and_emit(&app);
    Ok(())
}

/// Создаёт пустую страницу pages/<name>.md и возвращает её.
/// Если страница с таким именем (без учёта регистра) уже есть —
/// не создаёт ничего, возвращает существующую.
#[tauri::command]
pub async fn page_create(
    name: String,
    directory: Option<String>,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<PageDto, String> {
    let root = state.root.read().clone().ok_or("граф не загружен")?;
    let name = crate::core::page_names::local_page_name(&root, name.trim())
        .ok_or_else(|| "не удалось определить имя графа".to_string())?;
    let directory = directory.unwrap_or_default();
    crate::core::page_names::validate_relative_path(directory.trim(), true)
        .map_err(|error| error.to_string())?;
    let local = if directory.trim().is_empty() {
        name
    } else {
        format!("{}/{}", directory.trim(), name)
    };
    {
        let graph = state.graph.read();
        let graph = graph.as_ref().ok_or("граф не загружен")?;
        if let Some(existing) = graph
            .pages
            .keys()
            .find(|key| key.to_lowercase() == local.to_lowercase())
            .cloned()
        {
            return page_get_impl(graph, &root, &existing);
        }
    }
    Graph::create_page_file(&local, &root).map_err(|error| error.to_string())?;
    crate::watcher::reindex_and_emit(&app);
    let graph = state.graph.read();
    let graph = graph.as_ref().ok_or("граф не загружен")?;
    page_get_impl(graph, &root, &local)
}

/// Задача для UI: блок + страница-источник
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskDto {
    pub uuid: String,
    pub page: String,
    pub content: String,
    pub status: Option<String>,
    pub status_label: Option<String>,
    pub priority: Option<String>,
    pub urgency: Option<String>,
    pub importance: Option<String>,
    pub deadline: Option<String>,
    pub scheduled: Option<String>,
    pub tags: Vec<String>,
    pub done: bool,
    /// Родитель показан только ради пути к совпавшей вложенной задаче
    pub context: bool,
    /// свойства блока (source-id, author, url…), отсортированные по ключу
    pub props: Vec<(String, String)>,
    /// видимые строки-продолжения без свойств и LOGBOOK
    pub extra: Vec<String>,
    /// исходник блока для инлайн-редактора в карточке задачи
    pub source: String,
    pub clock_running: bool,
    /// вложенные задачи (дочерние блоки-задачи, рекурсивно)
    pub children: Vec<TaskDto>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskColumn {
    pub marker: String,
    pub label: String,
    pub tasks: Vec<TaskDto>,
}

fn task_dto(graph: &Graph, id: uuid::Uuid, block: &Block) -> TaskDto {
    let tags: Vec<String> = block
        .links
        .iter()
        .filter_map(|l| match l {
            crate::core::model::LinkTarget::Tag(t) => Some(t.clone()),
            _ => None,
        })
        .collect();
    let mut props: Vec<(String, String)> = block
        .props
        .iter()
        // collapsed — служебное свойство Logseq, в карточке это шум
        .filter(|(k, _)| k.as_str() != "collapsed")
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    props.sort();
    TaskDto {
        uuid: id.to_string(),
        page: graph.page_of_block(&id),
        content: block.content.trim().to_string(),
        status: block.status.map(|s| s.to_marker().to_string()),
        status_label: block.status.map(|s| s.label().to_string()),
        priority: block.priority.map(|p| format!("[#{p:?}]").replace('"', "")),
        urgency: block.urgency.map(|l| format!("{l:?}").to_lowercase()),
        importance: block.importance.map(|l| format!("{l:?}").to_lowercase()),
        deadline: block.props.get("deadline").cloned(),
        scheduled: block.props.get("scheduled").cloned(),
        tags,
        done: block.status.map(|s| s.is_done()).unwrap_or(false),
        context: false,
        props,
        extra: block_extra(block),
        source: block.edit_source(),
        clock_running: block.clock_running(),
        children: block
            .children
            .iter()
            .filter_map(|cid| graph.blocks.get(cid).map(|b| (*cid, b)))
            .filter(|(_, b)| b.is_task())
            .map(|(cid, b)| task_dto(graph, cid, b))
            .collect(),
    }
}

/// Убирает из выборки задачи, чей предок (по цепочке parent) тоже в выборке:
/// вложенные показываются внутри карточки родителя, а не отдельными карточками
fn strip_nested_tasks<'a>(
    graph: &Graph,
    tasks: Vec<(uuid::Uuid, &'a Block)>,
) -> Vec<(uuid::Uuid, &'a Block)> {
    let ids: std::collections::HashSet<uuid::Uuid> = tasks.iter().map(|(id, _)| *id).collect();
    tasks
        .into_iter()
        .filter(|(id, _)| {
            let mut cur = graph.blocks.get(id).and_then(|b| b.parent);
            while let Some(p) = cur {
                if ids.contains(&p) {
                    return false;
                }
                cur = graph.blocks.get(&p).and_then(|b| b.parent);
            }
            true
        })
        .collect()
}

/// Канбан: все задачи, сгруппированные по 6 статусам
#[tauri::command]
pub async fn kanban(state: tauri::State<'_, AppState>) -> Result<Vec<TaskColumn>, String> {
    let graph = state.graph.read();
    let graph = graph.as_ref().ok_or("граф не загружен")?;

    let mut columns: Vec<(String, String, Vec<TaskDto>)> = vec![
        ("LATER".into(), Status::Later.label().to_string(), vec![]),
        ("TODO".into(), Status::Todo.label().to_string(), vec![]),
        ("DOING".into(), Status::Doing.label().to_string(), vec![]),
        ("REVIEW".into(), Status::Review.label().to_string(), vec![]),
        ("DONE".into(), Status::Done.label().to_string(), vec![]),
        (
            "CANCELED".into(),
            Status::Canceled.label().to_string(),
            vec![],
        ),
    ];

    let by_marker: std::collections::HashMap<&str, usize> = [
        ("LATER", 0),
        ("TODO", 1),
        ("DOING", 2),
        ("REVIEW", 3),
        ("DONE", 4),
        ("CANCELED", 5),
    ]
    .into_iter()
    .collect();

    for (id, block) in strip_nested_tasks(graph, graph.all_tasks()) {
        let Some(status) = block.status else {
            continue;
        };
        let marker = status.to_marker();
        if let Some(&idx) = by_marker.get(marker) {
            columns[idx].2.push(task_dto(graph, id, block));
        }
    }

    // внутри колонки — по приоритету, потом по странице
    for (_, _, tasks) in columns.iter_mut() {
        tasks.sort_by(|a, b| {
            a.priority
                .clone()
                .unwrap_or("Z".into())
                .cmp(&b.priority.clone().unwrap_or("Z".into()))
                .then_with(|| a.page.cmp(&b.page))
        });
    }

    Ok(columns
        .into_iter()
        .map(|(marker, label, tasks)| TaskColumn {
            marker,
            label,
            tasks,
        })
        .collect())
}

fn sort_nested_task_dtos(tasks: &mut [TaskDto], order: &std::collections::HashMap<String, usize>) {
    for task in tasks.iter_mut() {
        sort_nested_task_dtos(&mut task.children, order);
    }
    tasks.sort_by_key(|task| order.get(&task.uuid).copied().unwrap_or(usize::MAX));
}

fn query_task_dtos(
    graph: &Graph,
    q: &crate::core::query::SavedQuery,
    status_order: &[Status],
) -> Vec<TaskDto> {
    let sorted = graph.query_with_status_order(q, status_order);
    let order: std::collections::HashMap<String, usize> = sorted
        .iter()
        .enumerate()
        .map(|(index, (id, _))| (id.to_string(), index))
        .collect();
    let matched: std::collections::HashSet<uuid::Uuid> = sorted.iter().map(|(id, _)| *id).collect();
    let mut included = matched.clone();
    for id in &matched {
        let mut parent = graph.blocks.get(id).and_then(|block| block.parent);
        while let Some(id) = parent {
            included.insert(id);
            parent = graph.blocks.get(&id).and_then(|block| block.parent);
        }
    }

    fn tree_dto(
        graph: &Graph,
        id: uuid::Uuid,
        matched: &std::collections::HashSet<uuid::Uuid>,
        included: &std::collections::HashSet<uuid::Uuid>,
    ) -> Option<TaskDto> {
        let block = graph.blocks.get(&id)?;
        let mut dto = task_dto(graph, id, block);
        dto.context = !matched.contains(&id);
        dto.children = block
            .children
            .iter()
            .filter(|id| included.contains(id))
            .filter_map(|id| tree_dto(graph, *id, matched, included))
            .collect();
        Some(dto)
    }

    let mut roots = Vec::new();
    for (id, _) in &sorted {
        let mut root = *id;
        while let Some(parent) = graph.blocks.get(&root).and_then(|block| block.parent) {
            if included.contains(&parent) {
                root = parent;
            } else {
                break;
            }
        }
        if !roots.contains(&root) {
            roots.push(root);
        }
    }
    let mut tasks: Vec<_> = roots
        .into_iter()
        .filter_map(|id| tree_dto(graph, id, &matched, &included))
        .collect();
    sort_nested_task_dtos(&mut tasks, &order);
    tasks
}

/// Задачи по сохранённой подборке (фильтр + сортировка)
#[tauri::command]
pub fn tasks_by_query(
    mut q: crate::core::query::SavedQuery,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<TaskDto>, String> {
    let root = state.root.read().clone().ok_or("граф не загружен")?;
    localize_query(&root, &mut q);
    let status_order: Vec<Status> = crate::settings::load(&root)?
        .statuses
        .iter()
        .filter_map(|status| Status::from_marker(&status.marker))
        .collect();
    let graph = state.graph.read();
    let graph = graph.as_ref().ok_or("граф не загружен")?;
    Ok(query_task_dtos(graph, &q, &status_order))
}

/// Квадрант матрицы Эйзенхауэра
#[derive(Debug, Clone, Serialize)]
pub struct MatrixQuadrant {
    pub key: String,
    pub label: String,
    /// (urgency, importance) для дроп-зоны
    pub urgency: String,
    pub importance: String,
    pub tasks: Vec<TaskDto>,
}

/// Матрица Эйзенхауэра: открытые задачи по 4 квадрантам
#[tauri::command]
pub async fn matrix(state: tauri::State<'_, AppState>) -> Result<Vec<MatrixQuadrant>, String> {
    use crate::core::model::{level_str, Level, Quadrant};

    let graph = state.graph.read();
    let graph = graph.as_ref().ok_or("граф не загружен")?;

    let mut quadrants: Vec<MatrixQuadrant> = vec![
        MatrixQuadrant {
            key: "do".into(),
            label: "Сделать".into(),
            urgency: level_str(Level::High),
            importance: level_str(Level::High),
            tasks: vec![],
        },
        MatrixQuadrant {
            key: "schedule".into(),
            label: "Запланировать".into(),
            urgency: level_str(Level::Low),
            importance: level_str(Level::High),
            tasks: vec![],
        },
        MatrixQuadrant {
            key: "delegate".into(),
            label: "Делегировать".into(),
            urgency: level_str(Level::High),
            importance: level_str(Level::Low),
            tasks: vec![],
        },
        MatrixQuadrant {
            key: "drop".into(),
            label: "Отбросить".into(),
            urgency: level_str(Level::Low),
            importance: level_str(Level::Low),
            tasks: vec![],
        },
    ];

    let by_key: [(&str, usize); 4] = [("do", 0), ("schedule", 1), ("delegate", 2), ("drop", 3)];

    for (id, block) in strip_nested_tasks(graph, graph.all_tasks()) {
        // только открытые задачи
        if block.status.map(|s| s.is_done()).unwrap_or(false) {
            continue;
        }
        let q = block.quadrant();
        let key = match q {
            Quadrant::Do => "do",
            Quadrant::Schedule => "schedule",
            Quadrant::Delegate => "delegate",
            Quadrant::Drop => "drop",
        };
        let idx = by_key.iter().find(|(k, _)| *k == key).map(|(_, i)| *i);
        if let Some(idx) = idx {
            quadrants[idx].tasks.push(task_dto(graph, id, block));
        }
    }

    // внутри квадранта — по приоритету
    for q in quadrants.iter_mut() {
        q.tasks.sort_by(|a, b| {
            a.priority
                .clone()
                .unwrap_or("Z".into())
                .cmp(&b.priority.clone().unwrap_or("Z".into()))
                .then_with(|| a.page.cmp(&b.page))
        });
    }

    Ok(quadrants)
}

/// Меняет срочность/важность задачи (drag&drop в матрице). Перезаписывает .md.
#[tauri::command]
pub async fn task_set_quadrant(
    uuid: String,
    urgency: Option<String>,
    importance: Option<String>,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    use crate::core::model::{parse_level, Level};

    let root = state.root.read().clone();
    let root = root.ok_or("граф не загружен")?;
    let id = uuid::Uuid::parse_str(&uuid).map_err(|e| format!("невалидный uuid: {e}"))?;

    let parse = |v: Option<String>, name: &str| -> Result<Option<Level>, String> {
        v.map(|s| parse_level(&s).ok_or_else(|| format!("недопустимый уровень {name}: {s:?}")))
            .transpose()
    };
    let urgency = parse(urgency, "urgency")?;
    let importance = parse(importance, "importance")?;
    if urgency.is_none() && importance.is_none() {
        return Err("нужно указать хотя бы одно свойство".into());
    }

    let (page, position) = {
        let mut graph = state.graph.write();
        let Some(graph) = graph.as_mut() else {
            return Err("граф не загружен".into());
        };
        let page_name = graph.page_of_block(&id);
        let position = graph
            .pages
            .get(&page_name)
            .and_then(|page| page.order.iter().position(|block| block == &id))
            .ok_or("блок не найден в графе")?;
        let page = graph
            .set_block_quadrant(&id, urgency, importance, &root)
            .map_err(|e| format!("ошибка записи: {e}"))?;
        (page, position)
    };

    let Some(page) = page else {
        return Err("блок не найден в графе".into());
    };
    crate::watcher::reindex_and_emit(&app);
    reindexed_block_uuid(&state, &page, position)
}

fn canonicalize_query(
    graph: &Graph,
    root: &std::path::Path,
    query: &mut crate::core::query::SavedQuery,
) -> bool {
    let mut changed = false;
    for (value, prefix) in [
        (&mut query.filter.page, false),
        (&mut query.filter.page_prefix, true),
        (&mut query.filter.exclude_page, false),
    ] {
        let Some(current) = value else { continue };
        if prefix {
            let canonical = crate::core::page_names::stored_page_name(graph, root, current, true);
            changed |= canonical != *current;
            *current = canonical;
        } else {
            let canonical = current
                .split(',')
                .map(|name| {
                    crate::core::page_names::stored_page_name(graph, root, name.trim(), false)
                })
                .collect::<Vec<_>>()
                .join(",");
            changed |= canonical != *current;
            *current = canonical;
        }
    }
    changed
}

fn localize_query(root: &std::path::Path, query: &mut crate::core::query::SavedQuery) {
    for current in [
        &mut query.filter.page,
        &mut query.filter.page_prefix,
        &mut query.filter.exclude_page,
    ]
    .into_iter()
    .flatten()
    {
        *current = current
            .split(',')
            .map(|name| {
                crate::core::page_names::local_page_name(root, name.trim())
                    .unwrap_or_else(|| name.trim().to_string())
            })
            .collect::<Vec<_>>()
            .join(",");
    }
}

/// Сохранённые запросы графа (читает/пишет <граф>/.logtask/queries.json)
#[tauri::command]
pub fn queries_list(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<crate::core::query::SavedQuery>, String> {
    let root = state.root.read().clone();
    let Some(root) = root else {
        return Ok(default_queries());
    };
    let path = root.join(".logtask").join("queries.json");
    if path.exists() {
        match std::fs::read_to_string(&path) {
            Ok(text) => {
                let mut queries: Vec<crate::core::query::SavedQuery> =
                    serde_json::from_str(&text).map_err(|e| format!("queries.json: {e}"))?;
                let graph = state.graph.read();
                let graph = graph.as_ref().ok_or("граф не загружен")?;
                let mut changed = false;
                for query in &mut queries {
                    changed |= canonicalize_query(graph, &root, query);
                }
                if changed {
                    let migrated =
                        serde_json::to_string_pretty(&queries).map_err(|e| e.to_string())?;
                    crate::core::fswrite::atomic_write(&path, &migrated)
                        .map_err(|e| e.to_string())?;
                }
                Ok(queries)
            }
            Err(_) => Ok(default_queries()),
        }
    } else {
        Ok(default_queries())
    }
}

#[tauri::command]
pub fn queries_save(
    queries: Vec<crate::core::query::SavedQuery>,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let root = state.root.read().clone();
    let root = root.ok_or("граф не загружен")?;
    let dir = root.join(".logtask");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{e}"))?;
    let path = dir.join("queries.json");
    let text = serde_json::to_string_pretty(&queries).map_err(|e| format!("{e}"))?;
    crate::core::fswrite::atomic_write(&path, &text).map_err(|e| e.to_string())
}

/// Импорт `:default-queries` из logseq/config.edn (разовый при первом старте):
/// переносит группы запросов (например, «Сейчас / Проекты / Остальные дела»)
#[tauri::command]
pub fn import_logseq_queries(state: tauri::State<'_, AppState>) -> Result<usize, String> {
    let root = state.root.read().clone();
    let root = root.ok_or("граф не загружен")?;
    let config = root.join("logseq").join("config.edn");
    if !config.exists() {
        return Err("logseq/config.edn не найден".into());
    }
    let text = std::fs::read_to_string(&config).map_err(|e| format!("{e}"))?;
    let imported = crate::config_edn::parse_default_queries(&text);
    if imported.is_empty() {
        return Ok(0);
    }
    let dir = root.join(".logtask");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{e}"))?;
    let path = dir.join("queries.json");
    let text = serde_json::to_string_pretty(&imported).map_err(|e| format!("{e}"))?;
    crate::core::fswrite::atomic_write(&path, &text).map_err(|e| e.to_string())?;
    Ok(imported.len())
}

fn imported_push_info(block: &Block) -> Option<(String, String)> {
    let source = block.props.get("source")?.clone();
    let remote_id = block.props.get("source-id")?.clone();
    Some((source, remote_id))
}

/// Меняет статус задачи (drag&drop в канбане). Перезаписывает .md файл.
#[tauri::command]
pub async fn task_set_status(
    uuid: String,
    marker: String,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    let root = state.root.read().clone();
    let root = root.ok_or("граф не загружен")?;
    let id = uuid::Uuid::parse_str(&uuid).map_err(|e| format!("невалидный uuid: {e}"))?;
    let status = Status::from_marker(&marker).ok_or(format!("неизвестный маркер: {marker}"))?;
    let push_info = {
        let graph = state.graph.read();
        graph
            .as_ref()
            .and_then(|g| g.blocks.get(&id))
            .and_then(imported_push_info)
    };

    let (page, position) = {
        let mut graph = state.graph.write();
        let Some(graph) = graph.as_mut() else {
            return Err("граф не загружен".into());
        };
        let page_name = graph.page_of_block(&id);
        let position = graph
            .pages
            .get(&page_name)
            .and_then(|page| page.order.iter().position(|block| block == &id))
            .ok_or("блок не найден в графе")?;
        let page = graph
            .set_block_status(&id, status, &root)
            .map_err(|e| format!("ошибка записи: {e}"))?;
        (page, position)
    };

    let Some(page) = page else {
        return Err("блок не найден в графе".into());
    };

    // переиндексируем и оповестим UI
    crate::watcher::reindex_and_emit(&app);

    if let Some((src, rid)) = push_info {
        tauri::async_runtime::spawn(async move {
            let settings = match crate::settings::load(std::path::Path::new(&root)) {
                Ok(settings) => settings,
                Err(e) => {
                    log::warn!("настройки push не загружены: {e}");
                    return;
                }
            };
            let Some(cfg) = settings
                .integrations
                .sources
                .iter()
                .find(|s| s.id == src && s.enabled)
            else {
                return;
            };
            let gkey = crate::sync::secrets::graph_key(std::path::Path::new(&root));
            if let Err(e) = crate::sync::push_status_standalone(cfg, &gkey, &rid, status).await {
                log::warn!("push статуса {rid} в {src}: {e}");
                let _ =
                    crate::sync::state::record_error(std::path::Path::new(&root), &src, Some(e));
            }
        });
    }
    reindexed_block_uuid(&state, &page, position)
}

/// UUID блока после полной переиндексации: открытое меню продолжает
/// изменять ту же позицию на той же странице, а не устаревший идентификатор.
fn reindexed_block_uuid(state: &AppState, page: &str, position: usize) -> Result<String, String> {
    let graph = state.graph.read();
    let graph = graph.as_ref().ok_or("граф не загружен")?;
    graph
        .pages
        .get(page)
        .and_then(|page| page.order.get(position))
        .map(|id| id.to_string())
        .ok_or_else(|| "блок не найден после переиндексации".into())
}

fn finish_created_block(state: &AppState, page: &str, position: usize) -> Result<String, String> {
    reindexed_block_uuid(state, page, position)
}

#[tauri::command]
pub fn clipboard_text_write(text: String) -> Result<(), String> {
    arboard::Clipboard::new()
        .and_then(|mut clipboard| clipboard.set_text(text))
        .map_err(|e| format!("не удалось записать текст в буфер обмена: {e}"))
}

fn edit_snapshot(state: &AppState) -> Option<crate::core::model::Graph> {
    state.graph.read().clone()
}

fn page_source(graph: &crate::core::model::Graph, name: &str) -> Option<String> {
    graph
        .pages
        .get(name)
        .map(|page| crate::core::serializer::serialize_page(page, &graph.blocks))
}

fn edit_page_changes(
    before: Option<&crate::core::model::Graph>,
    after: &crate::core::model::Graph,
) -> std::collections::HashMap<String, Option<String>> {
    let names: std::collections::HashSet<String> = before
        .into_iter()
        .flat_map(|graph| graph.pages.keys().cloned())
        .chain(after.pages.keys().cloned())
        .collect();
    names
        .into_iter()
        .filter_map(|name| {
            let previous = before.and_then(|graph| page_source(graph, &name));
            let current = page_source(after, &name);
            (previous != current).then_some((name, current))
        })
        .collect()
}

fn edit_restore_reverse_changes(
    current: &crate::core::model::Graph,
    expected: &std::collections::HashMap<String, Option<String>>,
) -> std::collections::HashMap<String, Option<String>> {
    expected
        .keys()
        .map(|name| (name.clone(), page_source(current, name)))
        .collect()
}

fn push_edit_snapshot(state: &AppState, snapshot: Option<crate::core::model::Graph>) {
    let Some(graph) = snapshot else { return };
    let Some(current) = edit_snapshot(state) else {
        return;
    };
    let expected = edit_page_changes(Some(&graph), &current);
    if expected.is_empty() {
        return;
    }
    let mut history = state.edit_history.lock();
    if history.len() >= 50 {
        history.remove(0);
    }
    history.push(crate::state::EditSnapshot { graph, expected });
    drop(history);
    state.edit_redo.lock().clear();
}

fn plan_edit_restore(
    current: &crate::core::model::Graph,
    target: &crate::core::model::Graph,
    expected: &std::collections::HashMap<String, Option<String>>,
    root: &std::path::Path,
) -> Result<Vec<(std::path::PathBuf, String)>, String> {
    let mut changed = Vec::new();
    for (name, expected_source) in expected {
        if page_source(current, name) != *expected_source {
            return Err("страница изменена после операции — отмена остановлена".into());
        }
        let after = page_source(target, name);
        if current.pages.contains_key(name) != target.pages.contains_key(name) {
            return Err("отмена создания или удаления страницы пока не поддерживается".into());
        }
        let page = current
            .pages
            .get(name)
            .or_else(|| target.pages.get(name))
            .unwrap();
        let rel = page
            .path
            .clone()
            .unwrap_or_else(|| crate::core::index::default_rel_path(&page.name, page.kind));
        let abs = root.join(rel);
        if let Some(known) = current.pages.get(name).and_then(|page| page.mtime) {
            let actual = std::fs::metadata(&abs)
                .and_then(|meta| meta.modified())
                .map_err(|e| format!("проверка файла: {e}"))?;
            if actual != known {
                return Err("файл изменён другим приложением — отмена остановлена".into());
            }
        }
        changed.push((abs, after.unwrap_or_default()));
    }
    Ok(changed)
}

fn restore_edit_snapshot(
    app: &tauri::AppHandle,
    state: &AppState,
    undo: bool,
) -> Result<bool, String> {
    let current = state.graph.read().clone().ok_or("граф не загружен")?;
    let target = if undo {
        state.edit_history.lock().pop()
    } else {
        state.edit_redo.lock().pop()
    };
    let Some(target) = target else {
        return Ok(false);
    };
    let root = state.root.read().clone().ok_or("граф не загружен")?;
    let opposite_expected = edit_restore_reverse_changes(&current, &target.expected);
    let changed = plan_edit_restore(&current, &target.graph, &target.expected, &root)?;
    for (abs, text) in changed {
        crate::core::fswrite::atomic_write(&abs, &text)
            .map_err(|e| format!("ошибка отмены: {e}"))?;
    }
    let opposite = crate::state::EditSnapshot {
        graph: current,
        expected: opposite_expected,
    };
    if undo {
        state.edit_redo.lock().push(opposite);
    } else {
        state.edit_history.lock().push(opposite);
    }
    crate::watcher::reindex_and_emit(app);
    Ok(true)
}

#[tauri::command]
pub async fn edit_undo(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<bool, String> {
    restore_edit_snapshot(&app, &state, true)
}

#[tauri::command]
pub async fn edit_redo(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<bool, String> {
    restore_edit_snapshot(&app, &state, false)
}

/// Меняет текст блока (редактирование в UI)
#[tauri::command]
pub async fn block_update_text(
    uuid: String,
    content: String,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    let root = state.root.read().clone();
    let root = root.ok_or("граф не загружен")?;
    let id = uuid::Uuid::parse_str(&uuid).map_err(|e| format!("невалидный uuid: {e}"))?;

    let before = edit_snapshot(&state);
    let page = {
        let mut graph = state.graph.write();
        let Some(graph) = graph.as_mut() else {
            return Err("граф не загружен".into());
        };
        graph
            .set_block_text(&id, &content, &root)
            .map_err(|e| format!("ошибка записи: {e}"))?
    };

    let Some(page) = page else {
        return Err("блок не найден в графе".into());
    };
    push_edit_snapshot(&state, before);
    crate::watcher::reindex_and_emit(&app);
    Ok(page)
}

/// Сохраняет черновик и следующий статус одной записью страницы.
#[tauri::command]
pub async fn block_set_source_and_status(
    uuid: String,
    content: String,
    marker: String,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    let root = state.root.read().clone();
    let root = root.ok_or("граф не загружен")?;
    let id = uuid::Uuid::parse_str(&uuid).map_err(|e| format!("невалидный uuid: {e}"))?;
    let status = Status::from_marker(&marker).ok_or(format!("неизвестный маркер: {marker}"))?;
    let before = edit_snapshot(&state);
    let (page, position) = {
        let mut graph = state.graph.write();
        let Some(graph) = graph.as_mut() else {
            return Err("граф не загружен".into());
        };
        let page_name = graph.page_of_block(&id);
        let position = graph
            .pages
            .get(&page_name)
            .and_then(|page| page.order.iter().position(|block| block == &id))
            .ok_or("блок не найден в графе")?;
        let page = graph
            .set_block_source_and_status(&id, status, &content, &root)
            .map_err(|e| format!("ошибка записи: {e}"))?;
        (page, position)
    };
    let Some(page) = page else {
        return Err("блок не найден в графе".into());
    };
    push_edit_snapshot(&state, before);
    crate::watcher::reindex_and_emit(&app);
    reindexed_block_uuid(&state, &page, position)
}

#[derive(serde::Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum BlocksBatchOperationDto {
    Delete,
    Move { direction: i8 },
    Indent { direction: i8 },
}

fn parse_block_ids(uuids: &[String]) -> Result<Vec<uuid::Uuid>, String> {
    uuids
        .iter()
        .map(|uuid| uuid::Uuid::parse_str(uuid).map_err(|e| format!("невалидный uuid: {e}")))
        .collect()
}

#[tauri::command]
pub async fn blocks_batch_apply(
    uuids: Vec<String>,
    operation: BlocksBatchOperationDto,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<bool, String> {
    let root = state.root.read().clone().ok_or("граф не загружен")?;
    let ids = parse_block_ids(&uuids)?;
    let operation = match operation {
        BlocksBatchOperationDto::Delete => crate::core::block_batch::BatchOperation::Delete,
        BlocksBatchOperationDto::Move { direction } => {
            crate::core::block_batch::BatchOperation::Move { direction }
        }
        BlocksBatchOperationDto::Indent { direction } => {
            crate::core::block_batch::BatchOperation::Indent { direction }
        }
    };
    let before = edit_snapshot(&state);
    let changed = {
        let mut graph = state.graph.write();
        let graph = graph.as_mut().ok_or("граф не загружен")?;
        graph
            .apply_block_batch(&ids, operation, &root)
            .map_err(|e| format!("ошибка записи: {e}"))?
            .is_some()
    };
    if changed {
        push_edit_snapshot(&state, before);
        crate::watcher::reindex_and_emit(&app);
    }
    Ok(changed)
}

#[tauri::command]
pub async fn blocks_markdown_get(
    uuids: Vec<String>,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    let ids = parse_block_ids(&uuids)?;
    let graph = state.graph.read();
    let graph = graph.as_ref().ok_or("граф не загружен")?;
    graph.blocks_markdown(&ids)
}

/// Удаляет блок и его поддерево
#[tauri::command]
pub async fn block_delete(
    uuid: String,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    let root = state.root.read().clone();
    let root = root.ok_or("граф не загружен")?;
    let id = uuid::Uuid::parse_str(&uuid).map_err(|e| format!("невалидный uuid: {e}"))?;

    let before = edit_snapshot(&state);
    let page = {
        let mut graph = state.graph.write();
        let Some(graph) = graph.as_mut() else {
            return Err("граф не загружен".into());
        };
        graph
            .delete_block(&id, &root)
            .map_err(|e| format!("ошибка записи: {e}"))?
    };

    let Some(page) = page else {
        return Err("блок не найден в графе".into());
    };
    push_edit_snapshot(&state, before);
    crate::watcher::reindex_and_emit(&app);
    Ok(page)
}

/// Результат склейки блоков: страница и свежий uuid выжившего блока
/// (после записи uuid пересоздаются — фронт продолжает редактирование)
#[derive(serde::Serialize)]
pub struct MergeResultDto {
    pub page: String,
    pub uuid: String,
}

async fn merge_cmd(
    uuid: String,
    op: &str,
    source: Option<String>,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<Option<MergeResultDto>, String> {
    let root = state.root.read().clone();
    let root = root.ok_or("граф не загружен")?;
    let id = uuid::Uuid::parse_str(&uuid).map_err(|e| format!("невалидный uuid: {e}"))?;

    let before = edit_snapshot(&state);
    let res = {
        let mut graph = state.graph.write();
        let Some(graph) = graph.as_mut() else {
            return Err("граф не загружен".into());
        };
        let r = match (op, source.as_deref()) {
            ("up", Some(source)) => graph.merge_block_up_with_source(&id, source, &root),
            ("up", None) => graph.merge_block_up(&id, &root),
            ("down", Some(source)) => graph.merge_block_down_with_source(&id, source, &root),
            ("down", None) => graph.merge_block_down(&id, &root),
            ("indent", Some(source)) => graph.indent_block_with_source(&id, source, &root),
            ("indent", None) => graph.indent_block(&id, &root),
            ("outdent", Some(source)) => graph.outdent_block_with_source(&id, source, &root),
            ("outdent", None) => graph.outdent_block(&id, &root),
            (other, _) => return Err(format!("неизвестная операция: {other}")),
        };
        r.map_err(|e| format!("ошибка записи: {e}"))?
    };

    let Some((page, pos)) = res else {
        return Ok(None);
    };
    push_edit_snapshot(&state, before);
    // полная переиндексация пересоздаёт uuid — находим финальный uuid
    // выжившего блока по его позиции уже в новом графе
    crate::watcher::reindex_and_emit(&app);
    let fresh_uuid = {
        let graph = state.graph.read();
        graph
            .as_ref()
            .and_then(|g| g.pages.get(&page))
            .and_then(|p| p.order.get(pos).copied())
    };
    Ok(fresh_uuid.map(|u| MergeResultDto {
        page,
        uuid: u.to_string(),
    }))
}

/// Лог-мост для отладки фронта: пишет сообщение в лог приложения
#[tauri::command]
pub fn log_frontend(msg: String) {
    log::info!("frontend: {msg}");
}

/// Склеивает блок с вышестоящим (Backspace в начале редактируемого блока,
/// как в Logseq): текст уходит вверх, дети переезжают, блок удаляется.
#[tauri::command]
pub async fn block_merge_up(
    uuid: String,
    source: String,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<Option<MergeResultDto>, String> {
    merge_cmd(uuid, "up", Some(source), app, state).await
}

/// Склеивает блок с нижестоящим (Delete в конце редактируемого блока).
#[tauri::command]
pub async fn block_merge_down(
    uuid: String,
    source: String,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<Option<MergeResultDto>, String> {
    merge_cmd(uuid, "down", Some(source), app, state).await
}

/// Tab: блок становится ребёнком предыдущего соседа (как в Logseq).
#[tauri::command]
pub async fn block_indent(
    uuid: String,
    source: Option<String>,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<Option<MergeResultDto>, String> {
    merge_cmd(uuid, "indent", source, app, state).await
}

/// Shift+Tab: блок поднимается на уровень родителя.
#[tauri::command]
pub async fn block_outdent(
    uuid: String,
    source: Option<String>,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<Option<MergeResultDto>, String> {
    merge_cmd(uuid, "outdent", source, app, state).await
}

/// Enter в редакторе: разбивает блок на два по позиции курсора —
/// `before` остаётся в текущем блоке, `after` уходит в новый блок ниже.
/// Возвращает страницу и свежий uuid нового блока (фронт продолжает
/// редактирование уже в нём).
#[tauri::command]
pub async fn block_split(
    uuid: String,
    before: String,
    after: String,
    as_child: Option<bool>,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<Option<MergeResultDto>, String> {
    let root = state.root.read().clone();
    let root = root.ok_or("граф не загружен")?;
    let id = uuid::Uuid::parse_str(&uuid).map_err(|e| format!("невалидный uuid: {e}"))?;

    let snapshot = edit_snapshot(&state);
    let res = {
        let mut graph = state.graph.write();
        let Some(graph) = graph.as_mut() else {
            return Err("граф не загружен".into());
        };
        if as_child == Some(true) {
            graph.split_block_as_child(&id, &before, &after, &root)
        } else {
            graph.split_block(&id, &before, &after, &root)
        }
        .map_err(|e| format!("ошибка записи: {e}"))?
    };

    let Some((page, pos)) = res else {
        return Ok(None);
    };
    push_edit_snapshot(&state, snapshot);
    crate::watcher::reindex_and_emit(&app);
    let fresh_uuid = {
        let graph = state.graph.read();
        graph
            .as_ref()
            .and_then(|g| g.pages.get(&page))
            .and_then(|p| p.order.get(pos).copied())
    };
    Ok(fresh_uuid.map(|u| MergeResultDto {
        page,
        uuid: u.to_string(),
    }))
}

/// Создаёт новый блок в конце страницы.
/// marker — один из LATER/TODO/DOING/... или null для обычного блока
#[tauri::command]
pub async fn block_create(
    page: String,
    content: String,
    marker: Option<String>,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    let root = state.root.read().clone();
    let root = root.ok_or("граф не загружен")?;
    let page = crate::core::page_names::local_page_name(&root, &page)
        .ok_or_else(|| "не удалось определить имя графа".to_string())?;
    let status = marker.as_deref().and_then(Status::from_marker);

    let position = {
        let mut graph = state.graph.write();
        let Some(graph) = graph.as_mut() else {
            return Err("граф не загружен".into());
        };
        if !graph.pages.contains_key(&page)
            && crate::core::index::journal_name(std::path::Path::new(&page)).as_deref()
                == Some(page.as_str())
        {
            Graph::create_journal_with_entry(&root, &page, &content, status)
                .map_err(|e| format!("ошибка создания журнала: {e}"))?;
            1 // После служебного заголовка журнала.
        } else {
            graph
                .ensure_page(&page, &root)
                .map_err(|e| format!("ошибка создания страницы: {e}"))?;
            let position = graph.pages[&page].order.len();
            graph
                .append_block(&page, &content, status, &root)
                .map_err(|e| format!("ошибка записи: {e}"))?
                .ok_or("страница не найдена")?;
            position
        }
    };
    crate::watcher::reindex_and_emit(&app);
    finish_created_block(&state, &page, position)
}

/// Создаёт файл сегодняшнего журнала (journals/YYYY_MM_DD.md), если его нет.
/// Ничего не делает, если файл существует.
fn ensure_today_journal(root: &std::path::Path, graph: &mut Graph) {
    let name = today_journal_name();
    if graph.pages.contains_key(&name) {
        return;
    }
    let title = format!("- {}\n", crate::core::model::journal_title(&name));
    match Graph::ensure_journal_file(root, &name) {
        Ok(true) => log::info!("создана страница журнала: {name}"),
        Ok(false) => return,
        Err(e) => {
            log::warn!("не удалось создать журнал {name}: {e}");
            return;
        }
    }
    // индексируем новый файл, чтобы он появился сразу
    let mut stats = IndexStats {
        pages: 0,
        journals: 0,
        blocks: 0,
        tasks: 0,
        links: 0,
    };
    let rel = std::path::PathBuf::from(format!("journals/{name}.md"));
    graph.index_file_content(
        &name,
        crate::core::model::PageKind::Journal,
        &title,
        None,
        &mut stats,
        Some(rel),
    );
}

/// Имя сегодняшнего журнала: "2026_09_30"
fn today_journal_name() -> String {
    chrono::Local::now().format("%Y_%m_%d").to_string()
}

/// Проверка из фонового таймера: после смены суток создаёт новый журнал
/// и отправляет обычное событие обновления графа в открытую ленту.
fn ensure_journal_after_rollover(app: &tauri::AppHandle) {
    let state = app.state::<AppState>();
    let Some(root) = state.root.read().clone() else {
        return;
    };
    let name = today_journal_name();
    match Graph::ensure_journal_file(&root, &name) {
        Ok(true) => {
            log::info!("создана страница журнала после смены суток: {name}");
            crate::watcher::reindex_and_emit(app);
        }
        Ok(false) => {}
        Err(e) => log::warn!("не удалось создать журнал после смены суток: {e}"),
    }
}

/// Удаляет пустые журналы, кроме сегодняшнего. Ошибка очистки не мешает
/// открыть граф: файл остаётся на диске и будет показан как прежде.
pub(crate) fn cleanup_empty_journals(root: &std::path::Path, graph: &Graph) -> bool {
    match graph.delete_empty_journals(root, &today_journal_name()) {
        Ok(removed) => {
            for name in &removed {
                log::info!("удалён пустой журнал: {name}");
            }
            !removed.is_empty()
        }
        Err(e) => {
            log::warn!("не удалось очистить пустые журналы: {e}");
            false
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClockTaskDto {
    pub uuid: String,
    pub page: String,
    pub content: String,
    pub started_at: Option<String>,
    pub ended_at: Option<String>,
    pub total: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClockOverviewDto {
    pub running: Vec<ClockTaskDto>,
    pub recent: Vec<ClockTaskDto>,
}

pub fn clock_overview_snapshot(graph: &Graph) -> ClockOverviewDto {
    let mut running = Vec::new();
    let mut recent = Vec::new();
    for (id, block) in &graph.blocks {
        if !block.is_task() {
            continue;
        }
        let task = |started_at: Option<String>, ended_at: Option<String>| ClockTaskDto {
            uuid: id.to_string(),
            page: graph.page_of_block(id),
            content: block.content.trim().to_string(),
            started_at,
            ended_at,
            total: total_clock_duration(block),
        };
        if let Some(clock) = block.logbook.iter().rev().find(|clock| clock.end.is_none()) {
            running.push(task(Some(clock.start.clone()), None));
        } else if let Some(ended_at) = block
            .logbook
            .iter()
            .filter_map(|clock| clock.end.as_ref())
            .max()
        {
            recent.push(task(None, Some(ended_at.clone())));
        }
    }
    running.sort_by(|a, b| {
        b.started_at
            .cmp(&a.started_at)
            .then_with(|| a.uuid.cmp(&b.uuid))
    });
    recent.sort_by(|a, b| {
        b.ended_at
            .cmp(&a.ended_at)
            .then_with(|| a.uuid.cmp(&b.uuid))
    });
    recent.truncate(10);
    ClockOverviewDto { running, recent }
}

/// Возвращает активные часы и десять задач с последними остановками.
#[tauri::command]
pub async fn clock_overview(state: tauri::State<'_, AppState>) -> Result<ClockOverviewDto, String> {
    let graph = state.graph.read();
    let graph = graph.as_ref().ok_or("граф не загружен")?;
    Ok(clock_overview_snapshot(graph))
}

/// Запускает CLOCK на задаче (если уже идёт — ничего не делает)
#[tauri::command]
pub async fn clock_start(
    uuid: String,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    clock_toggle(uuid, true, app, state).await
}

/// Останавливает CLOCK на задаче. Возвращает путь страницы (для переиндексации).
#[tauri::command]
pub async fn clock_stop(
    uuid: String,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    clock_toggle(uuid, false, app, state).await
}

async fn clock_toggle(
    uuid: String,
    start: bool,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    let root = state.root.read().clone();
    let root = root.ok_or("граф не загружен")?;
    let id = uuid::Uuid::parse_str(&uuid).map_err(|e| format!("невалидный uuid: {e}"))?;
    let now = crate::core::model::org_timestamp_now();

    let (result, position) = {
        let mut graph = state.graph.write();
        let Some(graph) = graph.as_mut() else {
            return Err("граф не загружен".into());
        };
        let page_name = graph.page_of_block(&id);
        let position = graph
            .pages
            .get(&page_name)
            .and_then(|page| page.order.iter().position(|block| block == &id))
            .ok_or("блок не найден в графе")?;
        let result = graph
            .mutate_block(&id, &root, |b| {
                if start {
                    b.clock_start(&now);
                } else {
                    let _ = b.clock_stop(&now);
                }
            })
            .map_err(|e| format!("ошибка записи: {e}"))?;
        (result, position)
    };

    let Some(page) = result else {
        return Err("блок не найден в графе".into());
    };
    crate::watcher::reindex_and_emit(&app);
    reindexed_block_uuid(&state, &page, position)
}

fn migrate_stored_settings(
    graph: &Graph,
    root: &std::path::Path,
    settings: &mut crate::settings::Settings,
) -> bool {
    let mut changed = false;
    for favorite in &mut settings.favorites {
        let canonical = crate::core::page_names::stored_page_name(graph, root, favorite, false);
        changed |= canonical != *favorite;
        *favorite = canonical;
    }
    for source in &mut settings.integrations.sources {
        if !source.page.is_empty() {
            let canonical =
                crate::core::page_names::stored_page_name(graph, root, &source.page, false);
            changed |= canonical != source.page;
            source.page = canonical;
        }
    }
    changed
}

/// Настройки графа (тема, шрифты, статусы канбана)
#[tauri::command]
pub fn settings_get(
    state: tauri::State<'_, AppState>,
) -> Result<crate::settings::Settings, String> {
    let root = state.root.read().clone();
    match root {
        Some(root) => {
            let mut settings = crate::settings::load(&root)?;
            let graph = state.graph.read();
            let graph = graph.as_ref().ok_or("граф не загружен")?;
            let changed = migrate_stored_settings(graph, &root, &mut settings);
            if changed {
                crate::settings::save(&root, &settings).map_err(|e| e.to_string())?;
            }
            Ok(settings)
        }
        None => Ok(crate::settings::Settings::default()),
    }
}

/// Сохраняет настройки графа
fn ensure_settings_graph_root(current: &std::path::Path, expected: &str) -> Result<(), String> {
    ensure_expected_graph_root(current, expected)
}

#[tauri::command]
pub fn settings_save(
    settings: crate::settings::Settings,
    expected_root: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let root = state.root.read().clone();
    let Some(root) = root else {
        return Err("граф не загружен".into());
    };
    ensure_settings_graph_root(&root, &expected_root)?;
    crate::settings::save(&root, &settings).map_err(|e| format!("ошибка: {e}"))
}

// ---------- Интеграции (синхронизация задач) ----------

/// Состояние источников: последний синк/ошибка (из integrations-state.json)
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceStateDto {
    pub id: String,
    pub last_sync: Option<String>,
    pub last_error: Option<String>,
    /// задан ли токен в keyring (только если источник его использует)
    pub secret_set: Option<bool>,
}

#[tauri::command]
pub fn integrations_states(
    state: tauri::State<'_, AppState>,
) -> Result<Vec<SourceStateDto>, String> {
    let root = state.root.read().clone().ok_or("граф не загружен")?;
    let settings = crate::settings::load(&root)?;
    let st = crate::sync::state::load(&root)?;
    let gkey = crate::sync::secrets::graph_key(&root);
    Ok(settings
        .integrations
        .sources
        .iter()
        .map(|cfg| {
            let s = st.sources.get(&cfg.id);
            SourceStateDto {
                id: cfg.id.clone(),
                last_sync: s.and_then(|x| x.last_sync.clone()),
                last_error: s.and_then(|x| x.last_error.clone()),
                secret_set: cfg
                    .token_ref
                    .as_deref()
                    .map(|t| crate::sync::secrets::is_set(&gkey, t)),
            }
        })
        .collect())
}

/// Сохраняет секрет (токен) в системное хранилище. В settings.json
/// попадает только имя (tokenRef / ${secret:имя}).
#[tauri::command]
pub fn integrations_set_secret(
    name: String,
    value: String,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    let root = state.root.read().clone().ok_or("граф не загружен")?;
    let gkey = crate::sync::secrets::graph_key(&root);
    let r = crate::sync::secrets::set(&gkey, &name, &value);
    match &r {
        Ok(()) => log::info!("секрет {name:?} сохранён в keyring (граф {gkey})"),
        Err(e) => log::warn!("секрет {name:?} НЕ сохранён: {e}"),
    }
    r
}

/// Проверка подключения: fetch без записи в граф. Возвращает число задач.
#[tauri::command]
pub async fn integrations_test(
    source: crate::sync::config::SourceConfig,
    state: tauri::State<'_, AppState>,
) -> Result<usize, String> {
    let root = state.root.read().clone().ok_or("граф не загружен")?;
    let client = crate::sync::http::client()?;
    let tasks =
        crate::sync::fetch_all(&client, &source, &crate::sync::secrets::graph_key(&root)).await?;
    Ok(tasks.len())
}

/// Ручная синхронизация: одного источника (sourceId) или всех включённых
#[tauri::command]
pub async fn integrations_sync(
    source_id: Option<String>,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<crate::sync::SyncReport>, String> {
    let root = state.root.read().clone().ok_or("граф не загружен")?;
    let settings = crate::settings::load(&root)?;
    let context = crate::sync::current_context(&state).ok_or("граф не загружен")?;
    let mut reports = vec![];
    for cfg in settings
        .integrations
        .sources
        .iter()
        .filter(|s| s.enabled && source_id.as_ref().map(|id| &s.id == id).unwrap_or(true))
    {
        reports
            .push(crate::sync::sync_source_with_context(&app, &state, cfg, context.clone()).await);
    }
    Ok(reports)
}

/// Устанавливает приоритет задачи ([#A]/[#B]/[#C] или сброс)
#[tauri::command]
pub async fn task_set_priority(
    uuid: String,
    priority: Option<String>,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    use crate::core::model::Priority;

    let root = state.root.read().clone();
    let root = root.ok_or("граф не загружен")?;
    let id = uuid::Uuid::parse_str(&uuid).map_err(|e| format!("невалидный uuid: {e}"))?;
    let prio = match priority.as_deref() {
        None => None,
        Some("A") => Some(Priority::A),
        Some("B") => Some(Priority::B),
        Some("C") => Some(Priority::C),
        Some(other) => {
            return Err(format!(
                "недопустимый приоритет: {other:?} (ожидалось A/B/C или null)"
            ))
        }
    };

    let (page, position) = {
        let mut graph = state.graph.write();
        let Some(graph) = graph.as_mut() else {
            return Err("граф не загружен".into());
        };
        let page_name = graph.page_of_block(&id);
        let position = graph
            .pages
            .get(&page_name)
            .and_then(|page| page.order.iter().position(|block| block == &id))
            .ok_or("блок не найден в графе")?;
        let page = graph
            .mutate_block(&id, &root, |b| b.set_priority(prio))
            .map_err(|e| format!("ошибка записи: {e}"))?;
        (page, position)
    };

    let Some(page) = page else {
        return Err("блок не найден в графе".into());
    };
    crate::watcher::reindex_and_emit(&app);
    reindexed_block_uuid(&state, &page, position)
}

/// Устанавливает свойство (deadline/scheduled/urgency/importance…)
#[tauri::command]
pub async fn block_set_prop(
    uuid: String,
    key: String,
    value: Option<String>,
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    let root = state.root.read().clone();
    let root = root.ok_or("граф не загружен")?;
    let id = uuid::Uuid::parse_str(&uuid).map_err(|e| format!("невалидный uuid: {e}"))?;

    let (page, position) = {
        let mut graph = state.graph.write();
        let Some(graph) = graph.as_mut() else {
            return Err("граф не загружен".into());
        };
        let page_name = graph.page_of_block(&id);
        let position = graph
            .pages
            .get(&page_name)
            .and_then(|page| page.order.iter().position(|block| block == &id))
            .ok_or("блок не найден в графе")?;
        let page = graph
            .mutate_block(&id, &root, |b| b.set_prop(&key, value.as_deref()))
            .map_err(|e| format!("ошибка записи: {e}"))?;
        (page, position)
    };

    let Some(page) = page else {
        return Err("блок не найден в графе".into());
    };
    crate::watcher::reindex_and_emit(&app);
    reindexed_block_uuid(&state, &page, position)
}

/// Список недавних графов
#[tauri::command]
pub fn recent_graphs() -> Vec<crate::recent::RecentGraph> {
    crate::recent::list()
}

/// Удаляет граф из списка недавних (сам граф с диска не трогаем)
#[tauri::command]
pub fn recent_remove(path: String) {
    crate::recent::remove(&path);
}

/// Диалог выбора папки графа (нативный)
#[tauri::command]
pub async fn pick_graph_dir(
    app: tauri::AppHandle,
    title: Option<String>,
) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;

    let (tx, rx) = std::sync::mpsc::channel();
    app.dialog()
        .file()
        .set_title(title.as_deref().unwrap_or("Выбрать папку графа Logseq"))
        .pick_folder(move |folder| {
            let _ = tx.send(folder);
        });

    let result = rx.recv().map_err(|e| format!("ошибка диалога: {e}"))?;
    Ok(result.map(|f| f.to_string()))
}

fn write_html_export(path: &std::path::Path, html: &str) -> std::io::Result<()> {
    crate::core::fswrite::atomic_write_bytes(path, html.as_bytes())
}

/// Сохраняет автономный HTML в выбранный пользователем файл.
#[tauri::command]
pub async fn export_html_save(
    app: tauri::AppHandle,
    suggested_name: String,
    html: String,
) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;

    let (tx, rx) = std::sync::mpsc::channel();
    app.dialog()
        .file()
        .set_title("Экспорт страницы в HTML")
        .set_file_name(suggested_name)
        .add_filter("HTML", &["html"])
        .save_file(move |file| {
            let _ = tx.send(file);
        });
    let file = rx.recv().map_err(|e| format!("ошибка диалога: {e}"))?;
    let Some(file) = file else {
        return Ok(None);
    };
    let path = file.to_string();
    write_html_export(std::path::Path::new(&path), &html)
        .map_err(|e| format!("не удалось сохранить HTML: {e}"))?;
    Ok(Some(path))
}

/// Создаёт пустую структуру графа с нуля (journals/ + pages/)
/// в выбранной папке. Существующие файлы не трогаются.
#[tauri::command]
pub async fn graph_create(path: String) -> Result<(), String> {
    let root = std::path::Path::new(&path);
    if root.exists() && !root.is_dir() {
        return Err(format!("не папка: {path}"));
    }
    crate::core::fswrite::scaffold_graph(root).map_err(|e| format!("не удалось создать граф: {e}"))
}

/// true, если в папке нет ни journals/, ни pages/ — кандидат на создание
/// нового графа (спросить пользователя перед scaffold)
#[tauri::command]
pub async fn graph_needs_scaffold(path: String) -> Result<bool, String> {
    let root = std::path::Path::new(&path);
    if !root.is_dir() {
        return Ok(true);
    }
    Ok(!root.join("journals").is_dir() && !root.join("pages").is_dir())
}

/// Запросы по умолчанию (пока config.edn не импортирован)
fn default_queries() -> Vec<crate::core::query::SavedQuery> {
    use crate::core::query::{SavedQuery, TaskFilter};

    vec![SavedQuery {
        title: "Открытые задачи".into(),
        filter: TaskFilter {
            open: true,
            ..Default::default()
        },
        sort: vec![],
        collapsed: false,
    }]
}

fn validate_visual_depth(depth: u8) -> Result<(), String> {
    if (1..=5).contains(&depth) {
        Ok(())
    } else {
        Err("глубина локального графа должна быть от 1 до 5".into())
    }
}

fn validate_visual_endpoints(from: &str, to: &str) -> Result<(), String> {
    if from.trim().is_empty() || to.trim().is_empty() {
        Err("пустой узел кратчайшего пути".into())
    } else {
        Ok(())
    }
}

fn ensure_expected_graph_root(current: &std::path::Path, expected: &str) -> Result<(), String> {
    if current == std::path::Path::new(expected) {
        Ok(())
    } else {
        Err("граф сменился, запись layout отменена".into())
    }
}

fn validate_visual_layout_len(len: usize) -> Result<(), String> {
    if len <= 50_000 {
        Ok(())
    } else {
        Err("слишком много записей layout: максимум 50 000".into())
    }
}

#[tauri::command]
pub fn visual_graph_snapshot(
    state: tauri::State<'_, AppState>,
) -> Result<crate::core::visual_graph::GraphSnapshotDto, String> {
    let graph = state.graph.read();
    let graph = graph.as_ref().ok_or("граф не загружен")?;
    Ok(graph.visual_snapshot())
}

#[tauri::command]
pub fn visual_graph_local(
    root: String,
    depth: u8,
    visible_ids: Vec<String>,
    backlinks: bool,
    forelinks: bool,
    interlinks: bool,
    state: tauri::State<'_, AppState>,
) -> Result<crate::core::visual_graph::GraphSnapshotDto, String> {
    validate_visual_depth(depth)?;
    let graph = state.graph.read();
    let graph = graph.as_ref().ok_or("граф не загружен")?;
    let visible = visible_ids.into_iter().collect();
    Ok(graph.local_snapshot(&root, depth, &visible, backlinks, forelinks, interlinks))
}

#[tauri::command]
pub fn visual_graph_path(
    visible_ids: Vec<String>,
    from: String,
    to: String,
    state: tauri::State<'_, AppState>,
) -> Result<Option<Vec<String>>, String> {
    validate_visual_endpoints(&from, &to)?;
    let graph = state.graph.read();
    let graph = graph.as_ref().ok_or("граф не загружен")?;
    let visible = visible_ids.into_iter().collect();
    Ok(graph.shortest_path(&visible, &from, &to))
}

#[tauri::command]
pub fn visual_graph_layout_get(
    scope: String,
    state: tauri::State<'_, AppState>,
) -> Result<Vec<crate::graph_layout::GraphLayoutEntry>, String> {
    let root = state.root.read().clone();
    let root = root.ok_or("граф не загружен")?;
    Ok(crate::graph_layout::load(&root)
        .into_iter()
        .find(|saved| saved.scope == scope)
        .map(|saved| saved.entries)
        .unwrap_or_default())
}

#[tauri::command]
pub fn visual_graph_layout_save(
    expected_root: String,
    scope: String,
    entries: Vec<crate::graph_layout::GraphLayoutEntry>,
    state: tauri::State<'_, AppState>,
) -> Result<(), String> {
    validate_visual_layout_len(entries.len())?;
    let root = state.root.read().clone();
    let root = root.ok_or("граф не загружен")?;
    ensure_expected_graph_root(&root, &expected_root)?;
    let _guard = state.layout_lock.lock();
    crate::graph_layout::save_scope(&root, &scope, entries).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn asset_open(path: String, state: tauri::State<'_, AppState>) -> Result<(), String> {
    let root = state.root.read().clone();
    let root = root.ok_or("граф не загружен")?;
    let canon = resolve_asset_path(&root, &path)?;
    tauri_plugin_opener::open_path(canon, None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn asset_reveal(path: String, state: tauri::State<'_, AppState>) -> Result<(), String> {
    let root = state.root.read().clone();
    let root = root.ok_or("граф не загружен")?;
    let canon = resolve_asset_path(&root, &path)?;
    tauri_plugin_opener::reveal_item_in_dir(canon).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn ping() -> &'static str {
    "logtask-core: ok"
}

#[tauri::command]
pub fn global_shortcuts_status(app: tauri::AppHandle) -> crate::shortcuts::BackendStatus {
    crate::shortcuts::status(&app)
}

#[tauri::command]
pub fn niri_config_write(app: tauri::AppHandle) -> Result<String, String> {
    let path = crate::shortcuts::niri::write_niri_config()?;
    let message = format!(
        "Создан {}. Добавьте `{}` в config.kdl и перезапустите Niri.",
        path.display(),
        crate::shortcuts::niri::niri_include()
    );
    crate::shortcuts::set_status(
        &app,
        crate::shortcuts::Backend::Niri,
        "требуется перезагрузка",
        message,
    );
    Ok(path.display().to_string())
}

/// Резолв пути ассета внутри графа. Logseq пишет ссылки на картинки
/// относительно md-файла (`../assets/x.png` из journals/ и pages/),
/// поэтому ведущие `..`/`./` отбрасываются и путь ищется от корня графа
/// (ассеты всегда лежат в корне). Выход за пределы графа запрещён.
fn resolve_asset_path(root: &std::path::Path, path: &str) -> Result<std::path::PathBuf, String> {
    use std::path::{Component, Path, PathBuf};

    let root_canon = root
        .canonicalize()
        .map_err(|e| format!("корень графа: {e}"))?;
    let p = Path::new(path);
    let joined = if p.is_absolute() {
        p.to_path_buf()
    } else {
        let stripped: PathBuf = p
            .components()
            .skip_while(|c| matches!(c, Component::ParentDir | Component::CurDir))
            .collect();
        root_canon.join(stripped)
    };
    let canon = joined
        .canonicalize()
        .map_err(|e| format!("файл не найден: {path}: {e}"))?;
    if !canon.starts_with(&root_canon) {
        return Err(format!("путь за пределами графа: {path}"));
    }
    Ok(canon)
}

const MAX_IMAGE_BYTES: usize = 25 * 1024 * 1024;

fn image_extension(data: &[u8], _mime: &str) -> Option<&'static str> {
    if data.len() > MAX_IMAGE_BYTES {
        return None;
    }
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if data.starts_with(b"\xff\xd8\xff") {
        Some("jpg")
    } else if data.starts_with(b"GIF87a") || data.starts_with(b"GIF89a") {
        Some("gif")
    } else if data.len() >= 12 && data.starts_with(b"RIFF") && &data[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

fn save_image(root: &std::path::Path, data: &[u8], mime: &str) -> Result<String, String> {
    let extension = image_extension(data, mime)
        .ok_or("поддерживаются только PNG, JPEG, GIF и WebP размером до 25 МБ")?;
    std::fs::create_dir_all(root).map_err(|e| format!("создание корня графа: {e}"))?;
    let root_canon = root
        .canonicalize()
        .map_err(|e| format!("корень графа: {e}"))?;
    let assets = root.join("assets");
    std::fs::create_dir_all(&assets).map_err(|e| format!("создание assets: {e}"))?;
    let assets_canon = assets
        .canonicalize()
        .map_err(|e| format!("каталог assets: {e}"))?;
    if !assets_canon.starts_with(&root_canon) {
        return Err("каталог assets находится за пределами графа".into());
    }
    let name = format!(
        "pasted-{}.{}",
        uuid::Uuid::new_v7(uuid::Timestamp::now(uuid::NoContext)),
        extension
    );
    crate::core::fswrite::atomic_write_bytes(&assets_canon.join(&name), data)
        .map_err(|e| format!("сохранение изображения: {e}"))?;
    Ok(format!("assets/{name}"))
}

fn encode_rgba_png(image: arboard::ImageData) -> Result<Vec<u8>, String> {
    let rgba = image::RgbaImage::from_raw(
        image.width as u32,
        image.height as u32,
        image.bytes.into_owned(),
    )
    .ok_or("некорректные данные изображения")?;
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(rgba)
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| format!("кодирование PNG: {e}"))?;
    Ok(out.into_inner())
}

#[cfg(target_os = "linux")]
fn gtk_clipboard_image(root: &std::path::Path) -> Result<Option<String>, String> {
    let Some(pixbuf) = gtk::Clipboard::get(&gtk::gdk::SELECTION_CLIPBOARD).wait_for_image() else {
        return Ok(None);
    };
    let data = pixbuf
        .save_to_bufferv("png", &[])
        .map_err(|e| format!("кодирование PNG из GTK: {e}"))?;
    save_image(root, &data, "image/png").map(Some)
}

#[cfg(not(target_os = "linux"))]
fn gtk_clipboard_image(_root: &std::path::Path) -> Result<Option<String>, String> {
    Ok(None)
}

fn save_clipboard_file(path: &std::path::Path, root: &std::path::Path) -> Result<String, String> {
    if !path.is_file() {
        return Err(format!("не файл: {}", path.display()));
    }
    let size = std::fs::metadata(path)
        .map_err(|e| format!("метаданные файла: {e}"))?
        .len();
    if size > MAX_IMAGE_BYTES as u64 {
        return Err("файл больше 25 МБ".into());
    }
    std::fs::create_dir_all(root).map_err(|e| format!("создание корня графа: {e}"))?;
    let root_canon = root
        .canonicalize()
        .map_err(|e| format!("корень графа: {e}"))?;
    let assets = root.join("assets");
    std::fs::create_dir_all(&assets).map_err(|e| format!("создание assets: {e}"))?;
    let assets_canon = assets
        .canonicalize()
        .map_err(|e| format!("каталог assets: {e}"))?;
    if !assets_canon.starts_with(&root_canon) {
        return Err("каталог assets находится за пределами графа".into());
    }
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or("");
    let name = format!(
        "pasted-{}{}",
        uuid::Uuid::new_v7(uuid::Timestamp::now(uuid::NoContext)),
        if extension.is_empty() {
            String::new()
        } else {
            format!(".{extension}")
        }
    );
    let data = std::fs::read(path).map_err(|e| format!("чтение файла: {e}"))?;
    crate::core::fswrite::atomic_write_bytes(&assets_canon.join(&name), &data)
        .map_err(|e| format!("сохранение файла: {e}"))?;
    Ok(format!("assets/{name}"))
}

#[tauri::command]
pub fn clipboard_asset_save(state: tauri::State<'_, AppState>) -> Result<Option<String>, String> {
    let root = state.root.read().clone();
    let root = root.ok_or("граф не загружен")?;
    if let Ok(mut clipboard) = arboard::Clipboard::new() {
        if let Ok(image) = clipboard.get_image() {
            let data = encode_rgba_png(image)?;
            return save_image(&root, &data, "image/png").map(Some);
        }
        if let Ok(paths) = clipboard.get().file_list() {
            if let Some(path) = paths.first() {
                return save_clipboard_file(path, &root).map(Some);
            }
        }
    }
    gtk_clipboard_image(&root)
}

#[tauri::command]
pub fn asset_save(
    data: Vec<u8>,
    mime: String,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    let root = state.root.read().clone();
    let root = root.ok_or("граф не загружен")?;
    save_image(&root, &data, &mime)
}

/// Картинка из графа как data-URL (для <img> в webview).
#[tauri::command]
pub async fn asset_data_url(
    path: String,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    let root = state.root.read().clone();
    let root = root.ok_or("граф не загружен")?;
    let canon = resolve_asset_path(&root, &path)?;
    let data = std::fs::read(&canon).map_err(|e| format!("чтение {path}: {e}"))?;
    let mime = match canon
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase()
        .as_str()
    {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        _ => "application/octet-stream",
    };
    Ok(format!("data:{mime};base64,{}", base64_encode(&data)))
}

/// Открывает внешнюю ссылку в системном браузере (через Rust API
/// opener-плагина — JS-вызов на этой системе молча не срабатывает)
#[tauri::command]
pub fn open_external(url: String) -> Result<(), String> {
    let parsed = reqwest::Url::parse(&url).map_err(|e| format!("url: {e}"))?;
    crate::sync::http::ensure_http_url(&parsed)?;
    tauri_plugin_opener::open_url(&url, None::<&str>).map_err(|e| e.to_string())
}

/// Favicon домена ссылки как data-URL. Грузится через reqwest (rustls):
/// webview на этой системе https грузить не может («TLS support is not
/// available»). Кэш — в памяти; пустая строка = «иконки нет».
#[tauri::command]
pub async fn favicon_data_url(
    url: String,
    state: tauri::State<'_, AppState>,
) -> Result<String, String> {
    let host = {
        let u = reqwest::Url::parse(&url).map_err(|e| format!("url: {e}"))?;
        u.host_str().unwrap_or("").to_string()
    };
    if host.is_empty() {
        return Err("нет домена в ссылке".into());
    }
    if let Some(cached) = state.favicons.read().get(&host) {
        return if cached.is_empty() {
            Err("иконки нет (кэш)".into())
        } else {
            Ok(cached.clone())
        };
    }

    let result = fetch_favicon(&host).await;
    state
        .favicons
        .write()
        .insert(host, result.clone().unwrap_or_default());
    result
}

async fn fetch_favicon(host: &str) -> Result<String, String> {
    let client = crate::sync::http::client()?;
    let url = format!("https://{host}/favicon.ico");
    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("favicon {host}: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("favicon {host}: HTTP {}", resp.status()));
    }
    let mime = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("image/x-icon")
        .split(';')
        .next()
        .unwrap_or("image/x-icon")
        .to_string();
    let data = crate::sync::http::read_body_limited(resp, crate::sync::http::MAX_FAVICON_BYTES)
        .await
        .map_err(|e| format!("favicon {host}: {e}"))?;
    if data.is_empty() {
        return Err(format!("favicon {host}: пустой ответ"));
    }
    Ok(format!("data:{mime};base64,{}", base64_encode(&data)))
}

/// Заголовок веб-страницы по ссылке (тег <title>): голые URL в режиме
/// просмотра показываются заголовком, как в Logseq. Кэш — в памяти;
/// пустая строка = «заголовка нет/ошибка».
#[tauri::command]
pub async fn web_title(url: String, state: tauri::State<'_, AppState>) -> Result<String, String> {
    if let Some(cached) = state.webtitles.read().get(&url) {
        return if cached.is_empty() {
            Err("заголовка нет (кэш)".into())
        } else {
            Ok(cached.clone())
        };
    }
    let result = fetch_title(&url).await;
    state
        .webtitles
        .write()
        .insert(url, result.clone().unwrap_or_default());
    result
}

async fn fetch_title(url: &str) -> Result<String, String> {
    let parsed = reqwest::Url::parse(url).map_err(|e| format!("url: {e}"))?;
    crate::sync::http::ensure_http_url(&parsed)?;
    let client = crate::sync::http::client()?;
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("title {url}: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("title {url}: HTTP {}", resp.status()));
    }
    let body = crate::sync::http::read_body_limited(resp, crate::sync::http::MAX_TITLE_BYTES)
        .await
        .map_err(|e| format!("title {url}: {e}"))?;
    let html = String::from_utf8_lossy(&body)
        .chars()
        .take(256 * 1024)
        .collect::<String>();
    let lower = html.to_lowercase();
    let start = lower
        .find("<title")
        .and_then(|i| lower[i..].find('>').map(|j| i + j + 1))
        .ok_or("нет <title>")?;
    let end = lower[start..]
        .find("</title>")
        .map(|j| start + j)
        .ok_or("нет </title>")?;
    let title = html[start..end].trim().to_string();
    if title.is_empty() {
        return Err("пустой <title>".into());
    }
    Ok(decode_entities(&title))
}

/// Минимальное раскодирование HTML-сущностей в заголовке
fn decode_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
}

/// Минимальный base64 без внешних зависимостей
fn base64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{
        backlink_dtos, base64_encode, canonicalize_query, localize_query, migrate_stored_settings,
        page_get_impl, prev_journals_slice, query_task_dtos, task_dto,
    };

    #[test]
    fn tasks_by_query_sorts_nested_tasks_with_parent_rules() {
        let dir = std::env::temp_dir().join("logtask_query_nested_sort_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("pages")).unwrap();
        std::fs::write(
            dir.join("pages/Источник.md"),
            "- TODO Родитель\n\t- TODO Без значений\n\t- TODO Низкая\n\t  urgency:: low\n\t- TODO Срочная\n\t  urgency:: high\n",
        )
        .unwrap();
        let mut graph = crate::core::model::Graph::default();
        graph.index_dir(&dir).unwrap();
        let q = crate::core::query::SavedQuery {
            title: "Тест".into(),
            filter: crate::core::query::TaskFilter::default(),
            sort: vec![crate::core::query::SortRule {
                field: crate::core::query::SortField::Urgency,
                direction: crate::core::query::SortDirection::Asc,
            }],
            collapsed: false,
        };

        let tasks = query_task_dtos(&graph, &q, &[]);
        let names: Vec<_> = tasks[0]
            .children
            .iter()
            .map(|task| task.content.as_str())
            .collect();
        assert_eq!(names, ["Срочная", "Низкая", "Без значений"]);
    }

    #[test]
    fn tasks_by_query_wraps_matching_child_with_parent_context() {
        let dir = std::env::temp_dir().join("logtask_query_parent_context_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("pages")).unwrap();
        std::fs::write(
            dir.join("pages/Источник.md"),
            "- DONE Родитель\n\t- DOING Подходит\n\t- TODO Не подходит\n",
        )
        .unwrap();
        let mut graph = crate::core::model::Graph::default();
        graph.index_dir(&dir).unwrap();
        let q = crate::core::query::SavedQuery {
            title: "В работе".into(),
            filter: crate::core::query::TaskFilter {
                status: vec![crate::core::model::Status::Doing],
                ..Default::default()
            },
            sort: vec![],
            collapsed: false,
        };

        let tasks = query_task_dtos(&graph, &q, &[]);
        assert_eq!(tasks.len(), 1);
        assert_eq!(tasks[0].content, "Родитель");
        assert!(tasks[0].context);
        assert_eq!(tasks[0].children.len(), 1);
        assert_eq!(tasks[0].children[0].content, "Подходит");
        assert!(!tasks[0].children[0].context);
    }

    #[test]
    fn task_dto_includes_visible_extra() {
        let dir = std::env::temp_dir().join("logtask_task_dto_extra_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("pages")).unwrap();
        std::fs::write(
            dir.join("pages/Источник.md"),
            "- TODO задача\n  продолжение\n  ![[../assets/image.png]]\n  importance:: medium\n  :LOGBOOK:\n  CLOCK: [2026-10-28 Wed 21:30:21]\n  :END:\n",
        )
        .unwrap();
        let mut graph = crate::core::model::Graph::default();
        graph.index_dir(&dir).unwrap();
        let (id, block) = graph.all_tasks().into_iter().next().unwrap();

        let dto = task_dto(&graph, id, block);
        assert_eq!(dto.extra, ["продолжение", "![[../assets/image.png]]"]);
    }

    #[test]
    fn task_dto_includes_clock_running() {
        let dir = std::env::temp_dir().join("logtask_task_dto_clock_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("pages")).unwrap();
        std::fs::write(
            dir.join("pages/Источник.md"),
            "- DOING задача\n  :LOGBOOK:\n  CLOCK: [2026-10-28 Wed 21:30:21]\n  :END:\n",
        )
        .unwrap();
        let mut graph = crate::core::model::Graph::default();
        graph.index_dir(&dir).unwrap();
        let (id, block) = graph.all_tasks().into_iter().next().unwrap();

        let dto = task_dto(&graph, id, block);

        assert!(dto.clock_running);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn clipboard_asset_encodes_rgba_as_png() {
        let rgba = arboard::ImageData {
            width: 1,
            height: 1,
            bytes: std::borrow::Cow::Borrowed(&[255, 0, 0, 255]),
        };
        let png = super::encode_rgba_png(rgba).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        let decoded = image::load_from_memory(&png).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (1, 1));
    }

    #[test]
    fn clipboard_file_copies_original_with_unique_name() {
        let dir = std::env::temp_dir().join("logtask_clipboard_file_root");
        let source = std::env::temp_dir().join("logtask clipboard source.pdf");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_file(&source);
        std::fs::write(&source, b"document").unwrap();
        let first = super::save_clipboard_file(&source, &dir).unwrap();
        let second = super::save_clipboard_file(&source, &dir).unwrap();
        assert_ne!(first, second);
        assert!(first.ends_with(".pdf"));
        assert_eq!(std::fs::read(dir.join(first)).unwrap(), b"document");
        assert!(super::save_clipboard_file(&dir, &dir).is_err());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_file(&source);
    }

    #[test]
    fn clipboard_file_rejects_oversized_source() {
        let dir = std::env::temp_dir().join("logtask_clipboard_file_limit_root");
        let source = std::env::temp_dir().join("logtask_clipboard_oversized.bin");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_file(&source);
        let file = std::fs::File::create(&source).unwrap();
        file.set_len(25 * 1024 * 1024 + 1).unwrap();
        drop(file);
        assert!(super::save_clipboard_file(&source, &dir).is_err());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_file(&source);
    }

    #[test]
    fn asset_save_detects_image_signatures() {
        assert_eq!(
            super::image_extension(b"\x89PNG\r\n\x1a\nxxxx", "image/png"),
            Some("png")
        );
        assert_eq!(
            super::image_extension(b"\xff\xd8\xff\xe0xxxx", "image/jpeg"),
            Some("jpg")
        );
        assert_eq!(
            super::image_extension(b"GIF89a-rest", "image/gif"),
            Some("gif")
        );
        assert_eq!(
            super::image_extension(b"RIFF1234WEBP-rest", "image/webp"),
            Some("webp")
        );
        assert_eq!(super::image_extension(b"not an image", "image/png"), None);
        assert_eq!(super::image_extension(b"", "image/png"), None);
        assert_eq!(
            super::image_extension(&vec![0; 25 * 1024 * 1024 + 1], "image/png"),
            None
        );
    }

    #[test]
    fn asset_save_writes_unique_files() {
        let dir = std::env::temp_dir().join("logtask_asset_save_test");
        let _ = std::fs::remove_dir_all(&dir);
        let data = b"\x89PNG\r\n\x1a\nxxxx";
        let first = super::save_image(&dir, data, "image/png").unwrap();
        let second = super::save_image(&dir, data, "image/png").unwrap();
        assert_ne!(first, second);
        assert!(first.starts_with("assets/pasted-"));
        assert!(first.ends_with(".png"));
        assert_eq!(std::fs::read(dir.join(first)).unwrap(), data);
        assert_eq!(std::fs::read(dir.join(second)).unwrap(), data);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn asset_save_rejects_assets_symlink_outside_root() {
        let dir = std::env::temp_dir().join("logtask_asset_save_symlink");
        let outside = std::env::temp_dir().join("logtask_asset_save_outside");
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&outside);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("assets")).unwrap();

        let result = super::save_image(&dir, b"\x89PNG\r\n\x1a\nxxxx", "image/png");
        assert!(result.is_err());
        assert!(std::fs::read_dir(&outside).unwrap().next().is_none());
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&outside);
    }

    #[test]
    fn settings_and_queries_migrate_canonical_page_names() {
        let dir = std::env::temp_dir().join("logtask_canonical_migration_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("pages/Repo")).unwrap();
        std::fs::write(dir.join("pages/A.md"), "- TODO A\n").unwrap();
        std::fs::write(dir.join("pages/Repo/B.md"), "- TODO B\n").unwrap();
        let mut graph = crate::core::model::Graph::default();
        graph.index_dir(&dir).unwrap();
        let mut settings = crate::settings::Settings {
            favorites: vec!["A".into(), "Missing".into()],
            ..Default::default()
        };
        settings
            .integrations
            .sources
            .push(crate::sync::config::SourceConfig {
                page: "A".into(),
                ..Default::default()
            });

        assert!(migrate_stored_settings(&graph, &dir, &mut settings));
        let graph_name = crate::core::page_names::graph_name(&dir).unwrap();
        assert_eq!(
            settings.favorites,
            [format!("{graph_name}/A"), "Missing".to_string()]
        );
        assert_eq!(
            settings.integrations.sources[0].page,
            format!("{graph_name}/A")
        );

        let mut query = crate::core::query::SavedQuery {
            filter: crate::core::query::TaskFilter {
                page: Some("A".into()),
                page_prefix: Some("Repo/".into()),
                exclude_page: Some("A,Missing".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(canonicalize_query(&graph, &dir, &mut query));
        localize_query(&dir, &mut query);
        assert_eq!(query.filter.page.as_deref(), Some("A"));
        assert_eq!(query.filter.page_prefix.as_deref(), Some("Repo/"));
        assert_eq!(query.filter.exclude_page.as_deref(), Some("A,Missing"));
        assert_eq!(graph.query(&query).len(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn page_dto_includes_block_ref_backlinks_on_target() {
        let dir = std::env::temp_dir().join("logtask_block_ref_backlink_dto_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("pages")).unwrap();
        let target = "019a2f10-7c3e-7c21-9f4a-3fd6c6e1a812";
        std::fs::write(
            dir.join("pages/Цель.md"),
            format!("- Исходный блок\n  id:: {target}\n"),
        )
        .unwrap();
        std::fs::write(
            dir.join("pages/Источник.md"),
            format!("- Ссылка (({target})) и повтор (({target}))\n"),
        )
        .unwrap();
        let mut graph = crate::core::model::Graph::default();
        graph.index_dir(&dir).unwrap();

        let page = page_get_impl(&graph, &dir, "Цель").unwrap();

        assert_eq!(page.blocks.len(), 1);
        assert_eq!(page.blocks[0].ref_backlinks.len(), 1);
        assert_eq!(
            page.blocks[0].ref_backlinks[0].page,
            "logtask_block_ref_backlink_dto_test/Источник"
        );
        assert!(page.blocks[0].ref_backlinks[0].text.starts_with("Ссылка"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn backlink_dtos_include_task_metadata() {
        let dir = std::env::temp_dir().join("logtask_backlink_dto_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("pages")).unwrap();
        std::fs::write(
            dir.join("pages/Источник.md"),
            "- обычная [[Заметка]]\n- DONE задача о [[Заметка]] и повторно [[Заметка]]\n",
        )
        .unwrap();
        let mut graph = crate::core::model::Graph::default();
        graph.index_dir(&dir).unwrap();

        let links = backlink_dtos(&graph, &dir, "Заметка");
        assert_eq!(links.len(), 2);
        let plain = links
            .iter()
            .find(|l| l.text == "обычная [[Заметка]]")
            .unwrap();
        assert_eq!(plain.page, "logtask_backlink_dto_test/Источник");
        assert!(!plain.task);
        assert_eq!(plain.status, None);
        assert!(graph.blocks.contains_key(&plain.uuid));
        let task = links
            .iter()
            .find(|l| l.text.starts_with("задача о [[Заметка]]"))
            .unwrap();
        assert_eq!(task.page, "logtask_backlink_dto_test/Источник");
        assert!(task.task);
        assert_eq!(task.status.as_deref(), Some("DONE"));
        assert!(graph.blocks.contains_key(&task.uuid));
    }

    #[test]
    fn base64_rfc4648_vectors() {
        assert_eq!(base64_encode(b""), "");
        assert_eq!(base64_encode(b"f"), "Zg==");
        assert_eq!(base64_encode(b"fo"), "Zm8=");
        assert_eq!(base64_encode(b"foo"), "Zm9v");
        assert_eq!(base64_encode(b"foob"), "Zm9vYg==");
        assert_eq!(base64_encode(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64_encode(b"foobar"), "Zm9vYmFy");
    }

    fn js(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn prev_returns_older_days() {
        let j = js(&[
            "2026_10_02",
            "2026_10_01",
            "2026_09_30",
            "2026_09_29",
            "2026_09_28",
        ]);
        assert_eq!(
            prev_journals_slice(&j, "2026_10_01", 2),
            js(&["2026_09_30", "2026_09_29"])
        );
    }

    #[test]
    fn prev_from_first_day() {
        let j = js(&["2026_10_02", "2026_10_01", "2026_09_30"]);
        assert_eq!(
            prev_journals_slice(&j, "2026_10_02", 5),
            js(&["2026_10_01", "2026_09_30"])
        );
    }

    #[test]
    fn prev_at_oldest_returns_empty() {
        let j = js(&["2026_10_02", "2026_10_01"]);
        assert!(prev_journals_slice(&j, "2026_10_01", 5).is_empty());
    }

    #[test]
    fn prev_unknown_date_returns_empty() {
        let j = js(&["2026_10_02"]);
        assert!(prev_journals_slice(&j, "2020_01_01", 5).is_empty());
    }

    /// Временный мини-граф: journals/ + assets/pic.png
    fn temp_graph(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("logtask-asset-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("journals")).unwrap();
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        std::fs::write(dir.join("assets/pic.png"), b"\x89PNG").unwrap();
        dir
    }

    #[test]
    fn asset_plain_relative_path() {
        let root = temp_graph("plain");
        let got = super::resolve_asset_path(&root, "assets/pic.png").unwrap();
        assert!(got.ends_with("assets/pic.png"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn asset_dotdot_from_journal_resolves_to_root() {
        // Logseq пишет ../assets/x.png относительно файла в journals/
        let root = temp_graph("dotdot");
        let got = super::resolve_asset_path(&root, "../assets/pic.png").unwrap();
        assert!(got.ends_with("assets/pic.png"));
        assert!(got.starts_with(root.canonicalize().unwrap()));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn asset_missing_file_errors() {
        let root = temp_graph("missing");
        assert!(super::resolve_asset_path(&root, "../assets/nope.png").is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn visual_graph_command_validates_depth_and_endpoints() {
        assert!(super::validate_visual_depth(1).is_ok());
        assert!(super::validate_visual_depth(5).is_ok());
        assert!(super::validate_visual_depth(0).is_err());
        assert!(super::validate_visual_depth(6).is_err());
        assert!(super::validate_visual_endpoints("", "page:B").is_err());
        assert!(super::validate_visual_endpoints("page:A", "").is_err());
        assert!(super::validate_visual_endpoints("page:A", "page:B").is_ok());
    }

    #[test]
    fn visual_graph_command_layout_limit() {
        assert!(super::validate_visual_layout_len(50_000).is_ok());
        assert!(super::validate_visual_layout_len(50_001).is_err());
    }

    #[test]
    fn visual_graph_layout_rejects_stale_root() {
        let current = std::path::PathBuf::from("/new");
        assert!(super::ensure_expected_graph_root(&current, "/new").is_ok());
        assert!(super::ensure_expected_graph_root(&current, "/old").is_err());
    }

    #[test]
    fn asset_escape_outside_root_forbidden() {
        let root = temp_graph("escape");
        assert!(super::resolve_asset_path(&root, "/etc/hostname").is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn push_info_is_captured_before_reindex() {
        let dir = std::env::temp_dir().join("logtask_push_info_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("pages")).unwrap();
        std::fs::write(
            dir.join("pages/Источник.md"),
            "- TODO Задача\n  source:: ppdb\n  source-id:: ppdb-1\n",
        )
        .unwrap();
        let mut graph = crate::core::model::Graph::default();
        graph.index_dir(&dir).unwrap();
        let id = *graph.pages["Источник"].order.first().unwrap();

        let captured = super::imported_push_info(&graph.blocks[&id]);
        graph
            .set_block_status(&id, crate::core::model::Status::Done, &dir)
            .unwrap();

        assert_eq!(captured, Some(("ppdb".into(), "ppdb-1".into())));
        assert!(!graph.blocks.contains_key(&id));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn created_uuid_is_resolved_after_reindex() {
        let dir = std::env::temp_dir().join("logtask_created_uuid_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("pages")).unwrap();
        std::fs::write(dir.join("pages/Источник.md"), "- первый\n- второй\n").unwrap();
        let mut graph = crate::core::model::Graph::default();
        graph.index_dir(&dir).unwrap();
        let state = crate::state::AppState::default();
        let expected = graph.pages["Источник"].order[1].to_string();
        *state.graph.write() = Some(graph);

        let actual = super::finish_created_block(&state, "Источник", 1).unwrap();

        assert_eq!(actual, expected);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn editing_block_location_survives_block_ref_reindex() {
        let dir = std::env::temp_dir().join("logtask_block_ref_editor_uuid_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("pages")).unwrap();
        std::fs::write(dir.join("pages/Источник.md"), "- редактируемый\n").unwrap();
        std::fs::write(dir.join("pages/Цель.md"), "- целевой\n").unwrap();
        let mut graph = crate::core::model::Graph::default();
        graph.index_dir(&dir).unwrap();
        let editing = graph.pages["Источник"].order[0];
        let target = graph.pages["Цель"].order[0];
        let (page, position) = super::editing_block_location(&graph, editing).unwrap();

        graph.ensure_block_ref(&dir, target).unwrap();
        let mut reindexed = crate::core::model::Graph::default();
        reindexed.index_dir(&dir).unwrap();
        let fresh = reindexed.pages[&page].order[position];

        assert_ne!(fresh, editing);
        assert_eq!(reindexed.blocks[&fresh].content, "редактируемый");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn undo_ignores_external_changes_to_untouched_pages() {
        let dir = std::env::temp_dir().join("logtask_undo_untouched_page_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("pages")).unwrap();
        std::fs::write(dir.join("pages/A.md"), "- старый A\n").unwrap();
        std::fs::write(dir.join("pages/B.md"), "- старый B\n").unwrap();
        let mut before = crate::core::model::Graph::default();
        before.index_dir(&dir).unwrap();
        std::fs::write(dir.join("pages/A.md"), "- новый A\n").unwrap();
        let mut after = crate::core::model::Graph::default();
        after.index_dir(&dir).unwrap();
        let expected = super::edit_page_changes(Some(&before), &after);
        std::fs::write(dir.join("pages/B.md"), "- внешний B\n").unwrap();
        let mut current = crate::core::model::Graph::default();
        current.index_dir(&dir).unwrap();

        let writes = super::plan_edit_restore(&current, &before, &expected, &dir).unwrap();

        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].0, dir.join("pages/A.md"));
        assert_eq!(writes[0].1, "- старый A\n");
        assert_eq!(
            std::fs::read_to_string(dir.join("pages/B.md")).unwrap(),
            "- внешний B\n"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn redo_ignores_external_changes_after_undo() {
        let dir = std::env::temp_dir().join("logtask_redo_untouched_page_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("pages")).unwrap();
        std::fs::write(dir.join("pages/A.md"), "- старый A\n").unwrap();
        std::fs::write(dir.join("pages/B.md"), "- старый B\n").unwrap();
        let mut before = crate::core::model::Graph::default();
        before.index_dir(&dir).unwrap();
        std::fs::write(dir.join("pages/A.md"), "- новый A\n").unwrap();
        let mut after = crate::core::model::Graph::default();
        after.index_dir(&dir).unwrap();
        let expected = super::edit_page_changes(Some(&before), &after);
        let opposite = super::edit_restore_reverse_changes(&before, &expected);
        std::fs::write(dir.join("pages/A.md"), "- старый A\n").unwrap();
        std::fs::write(dir.join("pages/B.md"), "- внешний B\n").unwrap();
        let mut current = crate::core::model::Graph::default();
        current.index_dir(&dir).unwrap();

        let writes = super::plan_edit_restore(&current, &after, &opposite, &dir).unwrap();

        assert_eq!(writes.len(), 1);
        assert_eq!(writes[0].0, dir.join("pages/A.md"));
        assert_eq!(writes[0].1, "- новый A\n");
        assert_eq!(
            std::fs::read_to_string(dir.join("pages/B.md")).unwrap(),
            "- внешний B\n"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn undo_rejects_external_edit_with_restored_mtime() {
        let dir = std::env::temp_dir().join("logtask_undo_same_mtime_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("pages")).unwrap();
        let path = dir.join("pages/A.md");
        std::fs::write(&path, "- старый A\n").unwrap();
        let mut before = crate::core::model::Graph::default();
        before.index_dir(&dir).unwrap();
        std::fs::write(&path, "- новый A\n").unwrap();
        let mut after = crate::core::model::Graph::default();
        after.index_dir(&dir).unwrap();
        let expected = super::edit_page_changes(Some(&before), &after);
        let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();
        std::fs::write(&path, "- внешний\n").unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(mtime))
            .unwrap();
        let mut current = crate::core::model::Graph::default();
        current.index_dir(&dir).unwrap();

        assert!(super::plan_edit_restore(&current, &before, &expected, &dir).is_err());
        assert_eq!(std::fs::read_to_string(path).unwrap(), "- внешний\n");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn settings_save_rejects_wrong_root() {
        let current = std::path::PathBuf::from("/graph-b");
        assert!(super::ensure_settings_graph_root(&current, "/graph-a").is_err());
        assert!(super::ensure_settings_graph_root(&current, "/graph-b").is_ok());
    }

    #[test]
    fn html_export_writes_utf8_and_replaces_existing_file() {
        let dir = std::env::temp_dir().join("logtask_html_export_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("Страница.html");
        std::fs::write(&path, "старый").unwrap();

        super::write_html_export(&path, "<h1>Новый текст</h1>").unwrap();

        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "<h1>Новый текст</h1>"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
