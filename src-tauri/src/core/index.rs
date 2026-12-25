//! Индекс графа: чтение папки, построение in-memory графа,
//! обратные ссылки, теги.

use std::path::{Path, PathBuf};

use uuid::Uuid;

use super::model::{Block, Graph, LinkTarget, Page, PageKind, Trailing};
use super::parser::parse_document;

/// Имена журналов: "2026_09_11" — валидная дата
pub(crate) fn journal_name(path: &Path) -> Option<String> {
    let stem = path.file_stem()?.to_str()?;
    let mut parts = stem.split('_');
    let (y, m, d) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    if y.len() == 4
        && m.len() == 2
        && d.len() == 2
        && y.parse::<u16>().is_ok()
        && m.parse::<u8>()
            .map(|m| (1..=12).contains(&m))
            .unwrap_or(false)
        && d.parse::<u8>()
            .map(|d| (1..=31).contains(&d))
            .unwrap_or(false)
    {
        return Some(stem.to_string());
    }
    None
}

/// Результат индексации
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct IndexStats {
    pub pages: usize,
    pub journals: usize,
    pub blocks: usize,
    pub tasks: usize,
    pub links: usize,
}

impl Graph {
    /// Индексирует папку графа (journals/ и pages/).
    /// Возвращает статистику. Ошибки чтения отдельных файлов игнорируются
    /// (логируются вызывающим), индексация продолжается.
    pub fn index_dir(&mut self, root: &Path) -> std::io::Result<IndexStats> {
        self.blocks.clear();
        self.pages.clear();
        self.backlinks.clear();
        self.block_backlinks.clear();
        self.block_page.clear();

        if let Some((cached, stats)) = super::index_cache::load(root) {
            *self = cached;
            return Ok(stats);
        }

        let journals_dir = root.join("journals");
        let pages_dir = root.join("pages");
        let manifest = super::index_cache::manifest(root);
        let mut complete = true;

        let mut stats = IndexStats {
            pages: 0,
            journals: 0,
            blocks: 0,
            tasks: 0,
            links: 0,
        };

        if journals_dir.is_dir() {
            self.index_subdir(
                root,
                &journals_dir,
                PageKind::Journal,
                &mut stats,
                &mut complete,
            )?;
        }
        if pages_dir.is_dir() {
            self.index_subdir(root, &pages_dir, PageKind::Page, &mut stats, &mut complete)?;
        }

        // обратные ссылки
        self.rebuild_backlinks(root);
        if complete {
            if let Some(files) = manifest {
                super::index_cache::save_if_unchanged(root, self, &stats, files);
            }
        }

        Ok(stats)
    }

    fn index_subdir(
        &mut self,
        root: &Path,
        dir: &Path,
        kind: PageKind,
        stats: &mut IndexStats,
        complete: &mut bool,
    ) -> std::io::Result<()> {
        let entries = super::page_names::markdown_files(dir, kind == PageKind::Page)?;

        for path in entries {
            let name = match kind {
                PageKind::Journal => match journal_name(&path) {
                    Some(n) => n,
                    None => continue,
                },
                PageKind::Page => match path.strip_prefix(dir).ok().map(|relative| {
                    let mut without_extension = relative.to_path_buf();
                    without_extension.set_extension("");
                    super::page_names::path_to_slashes(&without_extension)
                }) {
                    Some(Some(name)) if !name.is_empty() => name,
                    _ => continue,
                },
            };
            if self.pages.contains_key(&name) {
                continue;
            }
            let text = match std::fs::read_to_string(&path) {
                Ok(t) => t,
                Err(_) => {
                    *complete = false;
                    continue;
                }
            };
            let mtime = std::fs::metadata(&path)
                .ok()
                .and_then(|m| m.modified().ok());
            let rel_path = path.strip_prefix(root).ok().map(|p| p.to_path_buf());
            self.index_file_content(&name, kind, &text, mtime, stats, rel_path);
        }
        Ok(())
    }

    /// Парсит один файл и добавляет блоки в граф
    pub fn index_file_content(
        &mut self,
        name: &str,
        kind: PageKind,
        text: &str,
        mtime: Option<std::time::SystemTime>,
        stats: &mut IndexStats,
        path: Option<PathBuf>,
    ) {
        let parsed = parse_document(text);
        let mut roots = Vec::new();
        let mut order = Vec::new();

        for block in parsed.blocks {
            let id = block.id.expect("свежий uuid");
            if block.is_task() {
                stats.tasks += 1;
            }
            stats.links += block.links.len();
            if block.parent.is_none() {
                roots.push(id);
            }
            order.push(id);
            self.block_page.insert(id, name.to_string());
            self.blocks.insert(id, block);
        }

        match kind {
            PageKind::Journal => stats.journals += 1,
            PageKind::Page => stats.pages += 1,
        }
        stats.blocks += order.len();

        self.pages.insert(
            name.to_string(),
            Page {
                name: name.to_string(),
                kind,
                roots,
                order,
                preamble: parsed.preamble,
                trailing_blank: parsed.trailing_blank,
                ends_with_newline: parsed.ends_with_newline,
                mtime,
                content_hash: super::model::content_hash(text),
                path,
            },
        );
    }

    /// Перестраивает карту обратных ссылок: page-name → блоки, которые ссылаются
    pub fn rebuild_backlinks(&mut self, root: &Path) {
        self.backlinks.clear();
        self.block_backlinks.clear();
        for (id, block) in &self.blocks {
            for link in &block.links {
                let target = match link {
                    LinkTarget::Page(target) | LinkTarget::Tag(target) => {
                        super::page_names::local_page_name(root, target)
                            .filter(|local| {
                                target == local
                                    || self.pages.contains_key(local)
                                    || super::page_names::graph_name(root)
                                        .is_ok_and(|graph| target.starts_with(&format!("{graph}/")))
                            })
                            .unwrap_or_else(|| target.clone())
                    }
                    LinkTarget::Block(raw) => {
                        if let Ok(target) = Uuid::parse_str(raw) {
                            self.block_backlinks
                                .entry(target.to_string())
                                .or_default()
                                .push(*id);
                        }
                        continue;
                    }
                    LinkTarget::Asset(_) => continue,
                };
                self.backlinks.entry(target).or_default().push(*id);
            }
        }
    }

    /// Удаляет блок из всех индексов
    fn remove_block(&mut self, id: &Uuid) {
        self.blocks.remove(id);
        self.block_page.remove(id);
    }

    /// Блоки-задачи страницы (с сортировкой как в файле)
    pub fn tasks_of_page(&self, page: &str) -> Vec<(Uuid, &Block)> {
        let Some(page) = self.pages.get(page) else {
            return Vec::new();
        };
        page.order
            .iter()
            .filter_map(|id| self.blocks.get(id).map(|b| (*id, b)))
            .filter(|(_, b)| b.is_task())
            .collect()
    }

    /// Все задачи графа (в стабильном порядке: имя страницы, позиция)
    pub fn all_tasks(&self) -> Vec<(Uuid, &Block)> {
        let mut pages: Vec<&String> = self.pages.keys().collect();
        pages.sort();
        let mut out = Vec::new();
        for page in pages {
            out.extend(self.tasks_of_page(page));
        }
        out
    }

    /// Перечитывает файл страницы с диска и переиндексирует её
    /// (заменяет блоки страницы и перестраивает обратные ссылки).
    /// Используется и после успешной записи, и для восстановления памяти
    /// после неудачной (чтобы граф не расходился с файлом).
    fn reload_page(
        &mut self,
        name: &str,
        kind: PageKind,
        abs: &Path,
        root: &Path,
        rel_path: Option<PathBuf>,
    ) {
        if let Some(page) = self.pages.get(name) {
            let old_order = page.order.clone();
            for old in old_order {
                self.remove_block(&old);
            }
        }
        let Ok(text) = std::fs::read_to_string(abs) else {
            return;
        };
        let mtime = std::fs::metadata(abs).ok().and_then(|m| m.modified().ok());
        let mut stats = IndexStats {
            pages: 0,
            journals: 0,
            blocks: 0,
            tasks: 0,
            links: 0,
        };
        self.index_file_content(name, kind, &text, mtime, &mut stats, rel_path);
        self.rebuild_backlinks(root);
    }

    /// Обратные ссылки на страницу: (id блока, его страница)
    pub fn backlinks_of(&self, page: &str) -> Vec<(Uuid, String)> {
        let ids = self.backlinks.get(page).cloned().unwrap_or_default();
        ids.into_iter()
            .filter_map(|id| self.blocks.get(&id).map(|_| (id, self.page_of_block(&id))))
            .collect()
    }

    /// Имя страницы, содержащей блок
    pub fn page_of_block(&self, id: &Uuid) -> String {
        self.block_page.get(id).cloned().unwrap_or_default()
    }

    /// Применяет функцию к блоку и перезаписывает файл страницы на диск.
    /// Перед записью проверяет mtime файла — если он изменился извне
    /// (Syncthing/Logseq), возвращает Err, чтобы не затереть чужие правки.
    /// После записи файл переиндексируется (блоки/ссылки/обратные ссылки).
    /// Возвращает имя страницы, если блок найден и сохранён.
    pub fn mutate_block<F>(
        &mut self,
        id: &Uuid,
        root: &Path,
        f: F,
    ) -> std::io::Result<Option<String>>
    where
        F: FnOnce(&mut super::model::Block),
    {
        let page_name = self.page_of_block(id);
        if page_name.is_empty() {
            return Ok(None);
        }

        // f меняет только блок, не структуру страницы — снимок остаётся свежим
        let Some(page_snapshot) = self.pages.get(&page_name).cloned() else {
            return Ok(None);
        };
        let kind = page_snapshot.kind;
        let rel_path = page_snapshot
            .path
            .clone()
            .unwrap_or_else(|| default_rel_path(&page_snapshot.name, page_snapshot.kind));

        let abs = root.join(&rel_path);

        // защита от перезаписи чужих правок
        check_mtime(&abs, page_snapshot.mtime)?;

        let Some(block) = self.blocks.get_mut(id) else {
            return Ok(None);
        };
        f(block);

        let text = super::serializer::serialize_page(&page_snapshot, &self.blocks);
        if let Err(e) = super::fswrite::atomic_write(&abs, &text) {
            // память уже изменена — перечитываем страницу с диска, чтобы
            // in-memory граф не расходился с файлом
            self.reload_page(&page_name, kind, &abs, root, Some(rel_path.clone()));
            return Err(e);
        }

        // переиндексация этой страницы: удалить старые блоки и добавить новые
        self.reload_page(&page_name, kind, &abs, root, Some(rel_path));

        Ok(Some(page_name))
    }

    /// Создаёт журнал указанного дня со служебным заголовком Logseq.
    /// Существующий файл не изменяется. Индекс обновляет вызывающий код.
    pub fn ensure_journal_file(root: &Path, name: &str) -> std::io::Result<bool> {
        use std::io::Write;

        let dir = root.join("journals");
        std::fs::create_dir_all(&dir)?;
        let path = dir.join(format!("{name}.md"));
        let title = format!("- {}\n", super::model::journal_title(name));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                file.write_all(title.as_bytes())?;
                file.sync_all()?;
                Ok(true)
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Создаёт журнал сразу с первой записью, чтобы watcher видел целый файл.
    pub fn create_journal_with_entry(
        root: &Path,
        name: &str,
        source: &str,
        status: Option<super::model::Status>,
    ) -> std::io::Result<()> {
        use std::io::{Error, ErrorKind};

        if !matches!(chrono::NaiveDate::parse_from_str(name, "%Y_%m_%d"),
            Ok(date) if date.format("%Y_%m_%d").to_string() == name)
        {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "недопустимая дата журнала",
            ));
        }
        if source.trim().is_empty() {
            return Err(Error::new(ErrorKind::InvalidInput, "пустая запись журнала"));
        }

        let dir = root.join("journals");
        match std::fs::create_dir(&dir) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        if !std::fs::symlink_metadata(&dir)?.is_dir() {
            return Err(Error::new(
                ErrorKind::InvalidInput,
                "journals должен быть каталогом",
            ));
        }

        let mut block = super::serializer::new_block(String::new(), 0);
        if let Some(status) = status {
            block.set_status(status);
        } else {
            block.status = None;
            block.raw.marker_str.clear();
        }
        block.set_source(source);
        let text = format!(
            "- {}\n{}",
            super::model::journal_title(name),
            block.to_markdown()
        );
        super::fswrite::atomic_create(&dir.join(format!("{name}.md")), &text)
    }

    /// Создаёт пустой файл pages/<name>.md. Индекс не трогает —
    /// переиндексация делается снаружи (watcher::reindex_and_emit).
    /// Файл, уже существующий на диске, не затирается: создание идёт
    /// атомарно-эксклюзивно (create_new), гонки с внешними писателями нет.
    pub fn create_page_file(name: &str, root: &Path) -> std::io::Result<()> {
        use std::fs::OpenOptions;
        use std::io::ErrorKind;

        let name = name.trim();
        if name.is_empty() {
            return Err(std::io::Error::new(
                ErrorKind::InvalidInput,
                "имя страницы пустое",
            ));
        }
        let relative = super::page_names::validate_relative_path(name, false)?;
        let parent = relative
            .parent()
            .unwrap_or_else(|| Path::new(""))
            .to_path_buf();
        let abs = root.join("pages").join(relative).with_extension("md");
        create_safe_pages_directory(root, &parent)?;
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&abs)
            .and_then(|f| f.sync_all())
            .map_err(|e| {
                if e.kind() == ErrorKind::AlreadyExists {
                    std::io::Error::new(e.kind(), format!("файл уже существует: {}", abs.display()))
                } else {
                    std::io::Error::new(e.kind(), format!("создание {}: {e}", abs.display()))
                }
            })
    }

    pub fn create_page_directory(directory: &str, root: &Path) -> std::io::Result<()> {
        let relative = super::page_names::validate_relative_path(directory.trim(), false)?;
        let abs = create_safe_pages_directory(root, &relative)?;
        let metadata = std::fs::symlink_metadata(&abs)?;
        if metadata.is_dir() && !metadata.file_type().is_symlink() {
            Ok(())
        } else {
            Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "по указанному пути существует не каталог",
            ))
        }
    }

    pub fn page_directories(root: &Path) -> std::io::Result<Vec<String>> {
        let pages = root.join("pages");
        let mut directories = Vec::new();
        if pages.is_dir() {
            collect_page_directories(&pages, &pages, &mut directories)?;
        }
        directories.sort();
        Ok(directories)
    }

    /// Создаёт и индексирует отсутствующую обычную страницу для первой записи.
    /// Существующие страницы и журналы остаются без изменений.
    pub fn ensure_page(&mut self, name: &str, root: &Path) -> std::io::Result<()> {
        if self.pages.contains_key(name) {
            return Ok(());
        }
        if name.trim() != name {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "имя страницы содержит пробелы по краям",
            ));
        }
        if journal_name(Path::new(name)).is_some() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "журнал нельзя создавать как обычную страницу",
            ));
        }

        Self::create_page_file(name, root)?;
        let name = name.trim();
        let rel = PathBuf::from("pages").join(format!("{name}.md"));
        let mtime = std::fs::metadata(root.join(&rel))?.modified().ok();
        self.pages.insert(
            name.to_string(),
            Page {
                name: name.to_string(),
                kind: PageKind::Page,
                roots: Vec::new(),
                order: Vec::new(),
                preamble: Vec::new(),
                trailing_blank: 0,
                ends_with_newline: true,
                mtime,
                content_hash: super::model::content_hash(""),
                path: Some(rel),
            },
        );
        Ok(())
    }

    /// Удаляет файлы журналов, которые лента показывает пустыми: без блоков
    /// либо только со служебным заголовком даты. Сегодняшний день и страницы
    /// с непустой преамбулой сохраняются. Индекс обновляет вызывающий код.
    pub fn delete_empty_journals(&self, root: &Path, today: &str) -> std::io::Result<Vec<String>> {
        let mut candidates: Vec<(&String, &super::model::Page)> = self
            .pages
            .iter()
            .filter(|(name, page)| {
                page.kind == PageKind::Journal
                    && name.as_str() != today
                    && page.preamble.iter().all(|line| line.trim().is_empty())
                    && match page.order.as_slice() {
                        [] => true,
                        [id] => self.blocks.get(id).is_some_and(|block| {
                            block.content.trim() == super::model::journal_title(name)
                        }),
                        _ => false,
                    }
            })
            .collect();
        candidates.sort_by_key(|(name, _)| *name);

        let mut removed = Vec::new();
        for (name, page) in candidates {
            let rel = page
                .path
                .clone()
                .unwrap_or_else(|| default_rel_path(name, page.kind));
            let abs = root.join(rel);
            check_mtime(&abs, page.mtime)?;
            std::fs::remove_file(&abs)?;
            removed.push(name.clone());
        }
        Ok(removed)
    }

    /// Меняет статус задачи (drag&drop в канбане, кружок статуса, меню).
    /// Учёт времени привязан к статусу «В работе»: переход в DOING запускает
    /// CLOCK, выход из DOING останавливает (если идёт).
    pub fn set_block_status(
        &mut self,
        id: &Uuid,
        status: super::model::Status,
        root: &Path,
    ) -> std::io::Result<Option<String>> {
        self.mutate_block(id, root, |b| {
            b.set_status(status);
            let now = super::model::org_timestamp_now();
            if status == super::model::Status::Doing {
                b.clock_start(&now);
            } else if b.clock_running() {
                let _ = b.clock_stop(&now);
            }
        })
    }

    /// Меняет срочность/важность задачи (drag&drop в матрице).
    /// None — оставляет свойство как есть (явный сброс через set_level).
    pub fn set_block_quadrant(
        &mut self,
        id: &Uuid,
        urgency: Option<super::model::Level>,
        importance: Option<super::model::Level>,
        root: &Path,
    ) -> std::io::Result<Option<String>> {
        self.mutate_block(id, root, |b| {
            if let Some(u) = urgency {
                b.set_level("urgency", Some(u));
            }
            if let Some(i) = importance {
                b.set_level("importance", Some(i));
            }
        })
    }

    /// Меняет текст блока целиком (контент + строки-продолжения, см.
    /// Block::set_source)
    pub fn set_block_text(
        &mut self,
        id: &Uuid,
        content: &str,
        root: &Path,
    ) -> std::io::Result<Option<String>> {
        self.mutate_block(id, root, |b| b.set_source(content))
    }

    pub fn set_block_source_and_status(
        &mut self,
        id: &Uuid,
        status: super::model::Status,
        source: &str,
        root: &Path,
    ) -> std::io::Result<Option<String>> {
        self.mutate_block(id, root, |b| {
            b.set_status(status);
            b.set_source(source);
        })
    }

    /// Удаляет блок, поднимая его детей на освободившийся уровень
    pub fn delete_block(&mut self, id: &Uuid, root: &Path) -> std::io::Result<Option<String>> {
        let page_name = self.page_of_block(id);
        if page_name.is_empty() {
            return Ok(None);
        }
        let (kind, rel_path, mtime) = {
            let Some(page) = self.pages.get(&page_name) else {
                return Ok(None);
            };
            (
                page.kind,
                page.path
                    .clone()
                    .unwrap_or_else(|| default_rel_path(&page.name, page.kind)),
                page.mtime,
            )
        };
        let abs = root.join(&rel_path);

        // защита от перезаписи чужих правок — до любых мутаций памяти
        check_mtime(&abs, mtime)?;

        // Дети занимают место удаляемого блока, сохраняя взаимную вложенность.
        let (parent, new_prefix, children) = {
            let block = &self.blocks[id];
            (
                block.parent,
                block.raw.indent_str.clone(),
                block.children.clone(),
            )
        };
        let mut siblings = match parent {
            Some(parent) => self.blocks[&parent].children.clone(),
            None => self.pages[&page_name].roots.clone(),
        };
        let position = siblings
            .iter()
            .position(|item| item == id)
            .expect("блок у родителя");
        siblings.splice(position..=position, children.iter().copied());
        match parent {
            Some(parent) => self.blocks.get_mut(&parent).expect("родитель").children = siblings,
            None => self.pages.get_mut(&page_name).expect("страница").roots = siblings,
        }

        for child in children {
            let old_prefix = self.blocks[&child].raw.indent_str.clone();
            let mut stack = vec![child];
            while let Some(current) = stack.pop() {
                let block = self.blocks.get_mut(&current).expect("дочерний блок");
                block.indent -= 1;
                let suffix = block
                    .raw
                    .indent_str
                    .strip_prefix(&old_prefix)
                    .unwrap_or("")
                    .to_string();
                block.raw.indent_str = format!("{new_prefix}{suffix}");
                for item in &mut block.raw.trailing {
                    let indent = match item {
                        super::model::Trailing::Prop { indent, .. }
                        | super::model::Trailing::LogbookStart(indent)
                        | super::model::Trailing::LogbookEnd(indent)
                        | super::model::Trailing::Clock { indent, .. }
                        | super::model::Trailing::Raw { indent, .. } => indent,
                        super::model::Trailing::Blank => continue,
                    };
                    let suffix = indent.strip_prefix(&old_prefix).unwrap_or("  ").to_string();
                    *indent = format!("{new_prefix}{suffix}");
                }
                if current == child {
                    block.parent = parent;
                }
                stack.extend(block.children.iter().copied());
            }
        }
        self.remove_block(id);
        if let Some(page) = self.pages.get_mut(&page_name) {
            page.order.retain(|x| x != id);
        }

        let page_snapshot = self.pages[&page_name].clone();
        let text = super::serializer::serialize_page(&page_snapshot, &self.blocks);
        if let Err(e) = super::fswrite::atomic_write(&abs, &text) {
            // память уже изменена — перечитываем страницу с диска, чтобы
            // in-memory граф не расходился с файлом
            self.reload_page(&page_name, kind, &abs, root, Some(rel_path.clone()));
            return Err(e);
        }

        self.reload_page(&page_name, kind, &abs, root, Some(rel_path));
        Ok(Some(page_name))
    }

    /// Склеивает блок с блоком выше (Backspace в начале блока, как в Logseq):
    /// первая строка текущего блока становится отдельной trailing-строкой
    /// сразу после последней строки вышестоящего (маркер статуса/приоритета
    /// становится обычным текстом, отступ строки сохраняется), дочерние
    /// переезжают к вышестоящему с отступами по уровням (канонический tab
    /// на уровень), текущий блок удаляется. Вышестоящий — предыдущий
    /// в порядке документа. Первому блоку страницы склеиваться не с кем →
    /// Ok(None).
    /// Возвращает (страница, позиция выжившего блока в порядке документа) —
    /// uuid после перезаписи страницы и полной переиндексации меняются
    /// дважды, поэтому наружу отдаём позицию, а uuid вычисляет команда
    /// уже по финальному графу.
    pub fn merge_block_up(
        &mut self,
        id: &Uuid,
        root: &Path,
    ) -> std::io::Result<Option<(String, usize)>> {
        self.merge_block_up_impl(id, None, root)
    }

    pub fn merge_block_up_with_source(
        &mut self,
        id: &Uuid,
        source: &str,
        root: &Path,
    ) -> std::io::Result<Option<(String, usize)>> {
        self.merge_block_up_impl(id, Some(source), root)
    }

    fn merge_block_up_impl(
        &mut self,
        id: &Uuid,
        source: Option<&str>,
        root: &Path,
    ) -> std::io::Result<Option<(String, usize)>> {
        let page_name = self.page_of_block(id);
        if page_name.is_empty() {
            return Ok(None);
        }
        let (kind, rel_path, mtime) = {
            let Some(page) = self.pages.get(&page_name) else {
                return Ok(None);
            };
            (
                page.kind,
                page.path
                    .clone()
                    .unwrap_or_else(|| default_rel_path(&page.name, page.kind)),
                page.mtime,
            )
        };
        let abs = root.join(&rel_path);
        check_mtime(&abs, mtime)?;

        let page = &self.pages[&page_name];
        let Some(pos) = page.order.iter().position(|x| x == id) else {
            return Ok(None);
        };
        if pos == 0 {
            if page.order.len() == 1 && source.is_some_and(|text| !text.trim().is_empty()) {
                self.blocks.get_mut(id).expect("блок").set_source("");
                self.write_page(&page_name, kind, rel_path, abs, root)?;
                return Ok(Some((page_name, 0)));
            }
            return Ok(None); // первому блоку не с кем склеиваться
        }
        let prev_id = page.order[pos - 1];
        if let Some(source) = source {
            self.blocks.get_mut(id).expect("блок").set_source(source);
        }

        // данные текущего блока
        let (
            cur_content,
            cur_trailing,
            cur_children,
            cur_indent,
            cur_indent_str,
            cur_marker,
            cur_parent,
        ) = {
            let b = &self.blocks[id];
            (
                b.content.clone(),
                b.raw.trailing.clone(),
                b.children.clone(),
                b.indent,
                b.raw.indent_str.clone(),
                b.raw.marker_str.clone(),
                b.parent,
            )
        };
        let (pred_indent, pred_indent_str) = {
            let b = &self.blocks[&prev_id];
            (b.indent, b.raw.indent_str.clone())
        };

        // первая строка склеиваемого блока становится отдельной строкой
        // сразу после последней строки вышестоящего (trailing-строкой):
        // маркер статуса/приоритета становится обычным текстом, как в
        // Logseq при переносе «TODO foo» в другую строку; отступ строки
        // сохраняется; без вставки пробелов и триммов контента
        let line = if cur_marker.trim().is_empty() {
            cur_content.clone()
        } else {
            format!("{} {}", cur_marker.trim(), cur_content)
        };
        {
            let prev = self.blocks.get_mut(&prev_id).expect("prev блок");
            // Blank-разделители после последней строки блока съедаются
            while prev
                .raw
                .trailing
                .last()
                .is_some_and(|t| matches!(t, Trailing::Blank))
            {
                prev.raw.trailing.pop();
            }
            let empty = line.trim().is_empty()
                && cur_trailing
                    .iter()
                    .all(|item| matches!(item, Trailing::Blank));
            if !empty {
                let text = if line.starts_with("- ") {
                    format!("\\{line}")
                } else {
                    line
                };
                prev.raw.trailing.push(Trailing::Raw {
                    indent: cur_indent_str.clone(),
                    text,
                });
            }
            // остальные trailing-строки склеиваемого дописываются следом
            if !empty {
                prev.raw.trailing.extend(cur_trailing);
            }
            prev.children.extend(cur_children.iter().copied());
        }

        // поддерево переезжает: уровни и отступы сдвигаются к новому
        // родителю; indent_str пересчитывается по уровням — канонический
        // tab на каждый уровень глубины (как пишет Logtask), независимо
        // от исходного стиля отступов
        let mut descendants = cur_children.clone();
        let mut stack = cur_children.clone();
        while let Some(c) = stack.pop() {
            if let Some(b) = self.blocks.get(&c) {
                stack.extend(b.children.iter().copied());
                descendants.extend(b.children.iter().copied());
            }
        }
        for d in descendants {
            let Some(b) = self.blocks.get_mut(&d) else {
                continue;
            };
            let delta = b.indent - cur_indent;
            b.indent = pred_indent + delta;
            b.raw.indent_str = format!("{pred_indent_str}{}", "\t".repeat(delta as usize));
            if cur_children.contains(&d) {
                b.parent = Some(prev_id);
            }
        }

        // текущий блок удаляется (дети уже перепривязаны)
        self.remove_block(id);
        if let Some(p) = cur_parent.and_then(|p| self.blocks.get_mut(&p)) {
            p.children.retain(|x| x != id);
        }
        if let Some(page) = self.pages.get_mut(&page_name) {
            page.order.retain(|x| x != id);
            page.roots.retain(|x| x != id);
        }

        let page_snapshot = self.pages[&page_name].clone();
        let text = super::serializer::serialize_page(&page_snapshot, &self.blocks);
        if let Err(e) = super::fswrite::atomic_write(&abs, &text) {
            self.reload_page(&page_name, kind, &abs, root, Some(rel_path.clone()));
            return Err(e);
        }
        self.reload_page(&page_name, kind, &abs, root, Some(rel_path));
        // выживший блок остался на позиции prev (pos - 1)
        Ok(Some((page_name, pos - 1)))
    }

    /// Склеивание с нижестоящим блоком (Delete в конце блока): нижестоящий
    /// присоединяется к текущему — это merge_block_up для следующего блока
    /// в порядке документа.
    pub fn merge_block_down(
        &mut self,
        id: &Uuid,
        root: &Path,
    ) -> std::io::Result<Option<(String, usize)>> {
        let page_name = self.page_of_block(id);
        let Some(page) = self.pages.get(&page_name) else {
            return Ok(None);
        };
        let Some(pos) = page.order.iter().position(|x| x == id) else {
            return Ok(None);
        };
        let Some(&next) = page.order.get(pos + 1) else {
            return Ok(None); // последнему блоку не с кем склеиваться
        };
        self.merge_block_up(&next, root)
    }

    pub fn merge_block_down_with_source(
        &mut self,
        id: &Uuid,
        source: &str,
        root: &Path,
    ) -> std::io::Result<Option<(String, usize)>> {
        let page_name = self.page_of_block(id);
        let Some(page) = self.pages.get(&page_name) else {
            return Ok(None);
        };
        let Some(pos) = page.order.iter().position(|x| x == id) else {
            return Ok(None);
        };
        let Some(&next) = page.order.get(pos + 1) else {
            return Ok(None);
        };
        self.merge_block_up_impl(&next, Some(source), root)
    }

    /// Общий пролог операций над одной страницей: страница блока, пути,
    /// проверка mtime (защита от перезаписи чужих правок).
    pub(crate) fn page_io(
        &self,
        id: &Uuid,
        root: &Path,
    ) -> std::io::Result<Option<(String, super::model::PageKind, PathBuf, PathBuf)>> {
        let page_name = self.page_of_block(id);
        if page_name.is_empty() {
            return Ok(None);
        }
        let Some(page) = self.pages.get(&page_name) else {
            return Ok(None);
        };
        let rel_path = page
            .path
            .clone()
            .unwrap_or_else(|| default_rel_path(&page.name, page.kind));
        let abs = root.join(&rel_path);
        check_mtime(&abs, page.mtime)?;
        Ok(Some((page_name, page.kind, rel_path, abs)))
    }

    /// Сериализация и запись страницы после мутации + переиндексация
    pub(crate) fn write_page(
        &mut self,
        page_name: &str,
        kind: super::model::PageKind,
        rel_path: PathBuf,
        abs: PathBuf,
        root: &Path,
    ) -> std::io::Result<()> {
        let page_snapshot = self.pages[page_name].clone();
        let text = super::serializer::serialize_page(&page_snapshot, &self.blocks);
        if let Err(e) = super::fswrite::atomic_write(&abs, &text) {
            self.reload_page(page_name, kind, &abs, root, Some(rel_path.clone()));
            return Err(e);
        }
        self.reload_page(page_name, kind, &abs, root, Some(rel_path));
        Ok(())
    }

    /// Tab в редакторе: блок становится последним ребёнком предыдущего
    /// соседа того же уровня (как в Logseq). Поддерево сдвигается на уровень
    /// глубже. Порядок в документе не меняется. Нет предыдущего соседа →
    /// Ok(None). Возвращает (страница, позиция блока в порядке документа).
    pub fn indent_block(
        &mut self,
        id: &Uuid,
        root: &Path,
    ) -> std::io::Result<Option<(String, usize)>> {
        self.indent_block_impl(id, None, root)
    }

    pub fn indent_block_with_source(
        &mut self,
        id: &Uuid,
        source: &str,
        root: &Path,
    ) -> std::io::Result<Option<(String, usize)>> {
        self.indent_block_impl(id, Some(source), root)
    }

    fn indent_block_impl(
        &mut self,
        id: &Uuid,
        source: Option<&str>,
        root: &Path,
    ) -> std::io::Result<Option<(String, usize)>> {
        let Some((page_name, kind, rel_path, abs)) = self.page_io(id, root)? else {
            return Ok(None);
        };
        if let Some(source) = source {
            self.blocks.get_mut(id).expect("блок").set_source(source);
        }

        let (parent, old_indent_str) = {
            let b = &self.blocks[id];
            (b.parent, b.raw.indent_str.clone())
        };
        let siblings: Vec<Uuid> = match parent {
            Some(p) => self.blocks[&p].children.clone(),
            None => self.pages[&page_name].roots.clone(),
        };
        let Some(idx) = siblings.iter().position(|x| x == id) else {
            return Ok(None);
        };
        if idx == 0 {
            return Ok(None); // первому среди соседей некуда — не с кем
        }
        let new_parent = siblings[idx - 1];
        let np_indent_str = self.blocks[&new_parent].raw.indent_str.clone();
        // единица отступа нового уровня: из существующих детей нового
        // родителя, иначе tab (как пишет Logseq/Logtask для новых блоков)
        let unit = self.blocks[&new_parent]
            .children
            .first()
            .and_then(|c| self.blocks.get(c))
            .and_then(|c| c.raw.indent_str.strip_prefix(&np_indent_str))
            .unwrap_or("\t")
            .to_string();
        let new_prefix = format!("{old_indent_str}{unit}");

        // перепривязка к новому родителю
        match parent {
            Some(p) => self
                .blocks
                .get_mut(&p)
                .expect("parent")
                .children
                .retain(|x| x != id),
            None => self
                .pages
                .get_mut(&page_name)
                .expect("page")
                .roots
                .retain(|x| x != id),
        }
        self.blocks
            .get_mut(&new_parent)
            .expect("new parent")
            .children
            .push(*id);

        // поддерево: уровень +1, отступы — новый префикс
        let mut stack = vec![*id];
        while let Some(c) = stack.pop() {
            let Some(b) = self.blocks.get_mut(&c) else {
                continue;
            };
            b.indent += 1;
            let suffix = b
                .raw
                .indent_str
                .strip_prefix(&old_indent_str)
                .unwrap_or("")
                .to_string();
            b.raw.indent_str = format!("{new_prefix}{suffix}");
            if c == *id {
                b.parent = Some(new_parent);
            }
            stack.extend(b.children.iter().copied());
        }

        // позиция считается ДО записи: reload_page пересоздаёт uuid
        let pos = self.pages[&page_name]
            .order
            .iter()
            .position(|x| x == id)
            .expect("блок на месте");
        self.write_page(&page_name, kind, rel_path, abs, root)?;
        Ok(Some((page_name, pos)))
    }

    /// Shift+Tab: блок поднимается на уровень родителя и встаёт сразу после
    /// поддерева родителя (как в Logseq). Поддерево блока сдвигается на
    /// уровень выше. Блоку верхнего уровня некуда → Ok(None).
    pub fn outdent_block(
        &mut self,
        id: &Uuid,
        root: &Path,
    ) -> std::io::Result<Option<(String, usize)>> {
        self.outdent_block_impl(id, None, root)
    }

    pub fn outdent_block_with_source(
        &mut self,
        id: &Uuid,
        source: &str,
        root: &Path,
    ) -> std::io::Result<Option<(String, usize)>> {
        self.outdent_block_impl(id, Some(source), root)
    }

    fn outdent_block_impl(
        &mut self,
        id: &Uuid,
        source: Option<&str>,
        root: &Path,
    ) -> std::io::Result<Option<(String, usize)>> {
        let Some((page_name, kind, rel_path, abs)) = self.page_io(id, root)? else {
            return Ok(None);
        };
        if let Some(source) = source {
            self.blocks.get_mut(id).expect("блок").set_source(source);
        }

        let Some(parent) = self.blocks[id].parent else {
            return Ok(None);
        };
        let gp = self.blocks[&parent].parent;
        let p_level = self.blocks[&parent].indent;
        let p_indent_str = self.blocks[&parent].raw.indent_str.clone();
        let old_indent_str = self.blocks[id].raw.indent_str.clone();
        let cur_level = self.blocks[id].indent;
        // блок встаёт на уровень родителя: новый префикс = отступ родителя
        let new_prefix = p_indent_str.clone();

        // порядок документа — preorder, поддеревья непрерывны:
        // вырезаем поддерево блока и вставляем сразу за поддеревом родителя
        let order = &self.pages[&page_name].order;
        let p_pos = order.iter().position(|x| x == &parent).expect("parent");
        let cur_pos = order.iter().position(|x| x == id).expect("cur");
        let mut p_end = p_pos + 1;
        while p_end < order.len() && self.blocks[&order[p_end]].indent > p_level {
            p_end += 1;
        }
        let mut cur_end = cur_pos + 1;
        while cur_end < order.len() && self.blocks[&order[cur_end]].indent > cur_level {
            cur_end += 1;
        }
        let mut new_order = order.clone();
        let segment: Vec<Uuid> = new_order.drain(cur_pos..cur_end).collect();
        let insert_at = p_end - segment.len();
        for (i, x) in segment.into_iter().enumerate() {
            new_order.insert(insert_at + i, x);
        }
        self.pages.get_mut(&page_name).expect("page").order = new_order;

        // перепривязка: из детей родителя — в дети деда (или roots) после родителя
        self.blocks
            .get_mut(&parent)
            .expect("parent")
            .children
            .retain(|x| x != id);
        match gp {
            Some(g) => {
                let ch = &mut self.blocks.get_mut(&g).expect("gp").children;
                let pi = ch.iter().position(|x| x == &parent).expect("parent in gp");
                ch.insert(pi + 1, *id);
            }
            None => {
                let roots = &mut self.pages.get_mut(&page_name).expect("page").roots;
                let pi = roots
                    .iter()
                    .position(|x| x == &parent)
                    .expect("parent in roots");
                roots.insert(pi + 1, *id);
            }
        }

        // поддерево: уровень -1, отступы — новый префикс
        let mut stack = vec![*id];
        while let Some(c) = stack.pop() {
            let Some(b) = self.blocks.get_mut(&c) else {
                continue;
            };
            b.indent -= 1;
            let suffix = b
                .raw
                .indent_str
                .strip_prefix(&old_indent_str)
                .unwrap_or("")
                .to_string();
            b.raw.indent_str = format!("{new_prefix}{suffix}");
            if c == *id {
                b.parent = gp;
            }
            stack.extend(b.children.iter().copied());
        }

        // позиция считается ДО записи: reload_page пересоздаёт uuid
        let pos = self.pages[&page_name]
            .order
            .iter()
            .position(|x| x == id)
            .expect("блок на месте");
        self.write_page(&page_name, kind, rel_path, abs, root)?;
        Ok(Some((page_name, pos)))
    }

    /// Enter в редакторе: разбивает блок на два по позиции курсора.
    /// `before` остаётся в текущем блоке, `after` уходит в новый обычный
    /// блок-сосед сразу под поддеревом текущего; статус, свойства и LOGBOOK
    /// остаются только в верхнем блоке.
    /// Возвращает (страница, позиция нового блока в порядке документа).
    pub fn split_block(
        &mut self,
        id: &Uuid,
        before: &str,
        after: &str,
        root: &Path,
    ) -> std::io::Result<Option<(String, usize)>> {
        self.split_block_impl(id, before, after, false, root)
    }

    pub fn split_block_as_child(
        &mut self,
        id: &Uuid,
        before: &str,
        after: &str,
        root: &Path,
    ) -> std::io::Result<Option<(String, usize)>> {
        self.split_block_impl(id, before, after, true, root)
    }

    fn split_block_impl(
        &mut self,
        id: &Uuid,
        before: &str,
        after: &str,
        as_child: bool,
        root: &Path,
    ) -> std::io::Result<Option<(String, usize)>> {
        let Some((page_name, kind, rel_path, abs)) = self.page_io(id, root)? else {
            return Ok(None);
        };

        let (parent, indent, indent_str) = {
            let b = &self.blocks[id];
            (b.parent, b.indent, b.raw.indent_str.clone())
        };

        // верхний блок — текст до курсора (set_source парсит продолжения)
        self.blocks.get_mut(id).expect("блок").set_source(before);

        // новый блок-сосед с текстом после курсора
        let mut nb =
            super::serializer::new_block(String::new(), if as_child { indent + 1 } else { indent });
        nb.raw.indent_str = if as_child {
            format!("{indent_str}\t")
        } else {
            indent_str
        };
        nb.status = None;
        nb.raw.marker_str = String::new();
        nb.set_source(after);
        nb.parent = if as_child { Some(*id) } else { parent };
        let new_id = nb.id.expect("свежий uuid");
        self.block_page.insert(new_id, page_name.clone());
        self.blocks.insert(new_id, nb);

        // развёрнутый родитель получает новый первый дочерний блок;
        // в остальных случаях создаётся сосед сразу после текущего
        if as_child {
            self.blocks
                .get_mut(id)
                .expect("parent")
                .children
                .insert(0, new_id);
        } else {
            match parent {
                Some(p) => {
                    let ch = &mut self.blocks.get_mut(&p).expect("parent").children;
                    let i = ch.iter().position(|x| x == id).expect("блок у родителя");
                    ch.insert(i + 1, new_id);
                }
                None => {
                    let roots = &mut self.pages.get_mut(&page_name).expect("page").roots;
                    let i = roots.iter().position(|x| x == id).expect("блок в roots");
                    roots.insert(i + 1, new_id);
                }
            }
        }

        // порядок документа: сразу после поддерева текущего блока
        let order = &self.pages[&page_name].order;
        let pos = order.iter().position(|x| x == id).expect("блок на месте");
        let mut end = pos + 1;
        if !as_child {
            while end < order.len() && self.blocks[&order[end]].indent > indent {
                end += 1;
            }
        }
        self.pages
            .get_mut(&page_name)
            .expect("page")
            .order
            .insert(end, new_id);

        self.write_page(&page_name, kind, rel_path, abs, root)?;
        Ok(Some((page_name, end)))
    }

    /// Добавляет новый блок в конец страницы (корневой уровень).
    /// Возвращает uuid нового блока.
    pub fn append_block(
        &mut self,
        page_name: &str,
        content: &str,
        status: Option<super::model::Status>,
        root: &Path,
    ) -> std::io::Result<Option<Uuid>> {
        self.append_block_with(page_name, content, status, root, |_| {})
    }

    /// Добавляет и полностью настраивает блок до единственной записи страницы.
    pub fn append_block_with<F>(
        &mut self,
        page_name: &str,
        content: &str,
        status: Option<super::model::Status>,
        root: &Path,
        configure: F,
    ) -> std::io::Result<Option<Uuid>>
    where
        F: FnOnce(&mut super::model::Block),
    {
        let Some(page) = self.pages.get(page_name) else {
            return Ok(None);
        };
        let (kind, rel_path, mtime) = (
            page.kind,
            page.path
                .clone()
                .unwrap_or_else(|| default_rel_path(&page.name, page.kind)),
            page.mtime,
        );
        let abs = root.join(&rel_path);

        // защита от перезаписи чужих правок — до любых мутаций памяти
        check_mtime(&abs, mtime)?;

        let mut block = super::serializer::new_block(content.to_string(), 0);
        if let Some(s) = status {
            block.set_status(s);
        } else {
            // обычный блок без маркера
            block.status = None;
            block.raw.marker_str = String::new();
        }
        configure(&mut block);
        let id = block.id.expect("свежий uuid");
        self.block_page.insert(id, page_name.to_string());
        self.blocks.insert(id, block);
        if let Some(page) = self.pages.get_mut(page_name) {
            page.roots.push(id);
            page.order.push(id);
        }

        let page_snapshot = self.pages[page_name].clone();
        let text = super::serializer::serialize_page(&page_snapshot, &self.blocks);
        if let Err(e) = super::fswrite::atomic_write(&abs, &text) {
            // память уже изменена — перечитываем страницу с диска, чтобы
            // in-memory граф не расходился с файлом
            self.reload_page(page_name, kind, &abs, root, Some(rel_path.clone()));
            return Err(e);
        }

        self.reload_page(page_name, kind, &abs, root, Some(rel_path));
        // uuid пересоздаётся при переиндексации (Logseq не хранит его в .md),
        // поэтому находим свежий блок по содержанию
        let new_id = self
            .pages
            .get(page_name)
            .and_then(|p| p.order.last().copied())
            .filter(|id| {
                self.blocks
                    .get(id)
                    .map(|b| b.content == content)
                    .unwrap_or(false)
            });
        Ok(new_id)
    }
    /// Переименовывает страницу: файл pages/<old>.md → pages/<new>.md и
    /// переписывает ссылки на неё (`[[old]]`, `[[old|alias]]`, `#old`) во
    /// всех затронутых файлах графа (по индексу обратных ссылок).
    /// Индекс не перестраивает — это делает вызывающий (reindex_and_emit).
    pub fn rename_page(&mut self, old: &str, new: &str, root: &Path) -> std::io::Result<()> {
        self.rename_page_with_writer(old, new, root, super::fswrite::atomic_write)
    }

    pub fn rename_page_with_writer<F>(
        &mut self,
        old: &str,
        new: &str,
        root: &Path,
        mut write: F,
    ) -> std::io::Result<()>
    where
        F: FnMut(&Path, &str) -> std::io::Result<()>,
    {
        struct RenameFile {
            abs: PathBuf,
            original: String,
            updated: String,
            mtime: std::time::SystemTime,
        }

        let invalid =
            |msg: &str| std::io::Error::new(std::io::ErrorKind::InvalidInput, msg.to_string());
        let new = new.trim();
        if new.is_empty() {
            return Err(invalid("имя страницы не может быть пустым"));
        }
        if new.contains('/') || new.contains('\\') {
            return Err(invalid("имя страницы не может содержать / и \\"));
        }
        let Some(page) = self.pages.get(old) else {
            return Err(invalid("страница не найдена"));
        };
        if page.kind != PageKind::Page {
            return Err(invalid("журналы нельзя переименовывать"));
        }
        let new_local = old
            .rsplit_once('/')
            .map(|(parent, _)| format!("{parent}/{new}"))
            .unwrap_or_else(|| new.to_string());
        if self.pages.contains_key(&new_local) {
            return Err(invalid("страница с таким именем уже существует"));
        }

        let old_rel = page
            .path
            .clone()
            .unwrap_or_else(|| default_rel_path(old, page.kind));
        let old_abs = root.join(old_rel);
        let new_abs = old_abs.with_file_name(format!("{new}.md"));
        if new_abs.exists() {
            return Err(invalid("файл с таким именем уже существует"));
        }
        let old_mtime = page
            .mtime
            .ok_or_else(|| std::io::Error::other("нет mtime страницы в индексе"))?;

        let mut affected: Vec<String> = Vec::new();
        if let Some(ids) = self.backlinks.get(old) {
            for id in ids {
                let page_name = self.page_of_block(id);
                if !page_name.is_empty() && !affected.contains(&page_name) {
                    affected.push(page_name);
                }
            }
        }
        affected.sort();

        let mut files = Vec::new();
        for name in affected {
            let Some(p) = self.pages.get(&name) else {
                continue;
            };
            let read_abs = if name == old {
                old_abs.clone()
            } else {
                let rel = p
                    .path
                    .clone()
                    .unwrap_or_else(|| default_rel_path(&p.name, p.kind));
                root.join(rel)
            };
            let original = std::fs::read_to_string(&read_abs)?;
            let mut updated = super::rename::replace_refs(&original, old, &new_local);
            if let (Ok(canonical_old), Ok(canonical_new)) = (
                super::page_names::canonical_page_name(root, old),
                super::page_names::canonical_page_name(root, &new_local),
            ) {
                updated = super::rename::replace_refs(&updated, &canonical_old, &canonical_new);
            }
            let mtime = p
                .mtime
                .ok_or_else(|| std::io::Error::other(format!("нет mtime страницы {name}")))?;
            check_mtime(&read_abs, Some(mtime))?;
            if updated == original {
                continue;
            }
            files.push(RenameFile {
                abs: if name == old {
                    new_abs.clone()
                } else {
                    read_abs
                },
                original,
                updated,
                mtime,
            });
        }

        check_mtime(&old_abs, Some(old_mtime))?;
        std::fs::rename(&old_abs, &new_abs)?;
        let mut written: Vec<RenameFile> = Vec::new();
        let mut failure = None;
        for file in files {
            if let Err(e) = check_mtime(&file.abs, Some(file.mtime)) {
                failure = Some(e);
                break;
            }
            if let Err(e) = write(&file.abs, &file.updated) {
                failure = Some(e);
                break;
            }
            written.push(file);
        }
        if let Some(e) = failure {
            let mut inconsistent = Vec::new();
            for file in written.iter().rev() {
                match std::fs::read_to_string(&file.abs) {
                    Ok(current) if current == file.updated => {
                        if write(&file.abs, &file.original).is_err() {
                            inconsistent.push(file.abs.display().to_string());
                        }
                    }
                    _ => inconsistent.push(file.abs.display().to_string()),
                }
            }
            if std::fs::rename(&new_abs, &old_abs).is_err() {
                inconsistent.push(old_abs.display().to_string());
            }
            if inconsistent.is_empty() {
                return Err(e);
            }
            return Err(std::io::Error::other(format!(
                "{e}; не удалось откатить: {}",
                inconsistent.join(", ")
            )));
        }
        Ok(())
    }

    pub fn delete_page_file(&self, name: &str, root: &Path) -> std::io::Result<()> {
        let page = self
            .pages
            .get(name)
            .ok_or_else(|| std::io::Error::other("страница не найдена"))?;
        let rel = page
            .path
            .clone()
            .unwrap_or_else(|| default_rel_path(&page.name, page.kind));
        let abs = root.join(rel);
        check_mtime(&abs, page.mtime)?;
        std::fs::remove_file(abs)
    }
}

fn create_safe_pages_directory(root: &Path, relative: &Path) -> std::io::Result<PathBuf> {
    let mut current = root.join("pages");
    for component in std::iter::once(None).chain(relative.components().map(Some)) {
        if let Some(component) = component {
            current.push(component.as_os_str());
        }
        match std::fs::symlink_metadata(&current) {
            Ok(metadata) if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
            Ok(_) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::AlreadyExists,
                    format!("путь содержит файл или symlink: {}", current.display()),
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&current)?;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(current)
}

fn collect_page_directories(
    root: &Path,
    dir: &Path,
    output: &mut Vec<String>,
) -> std::io::Result<()> {
    let mut entries = std::fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(|entry| entry.path());
    for entry in entries {
        let file_type = entry.file_type()?;
        if !file_type.is_dir() || file_type.is_symlink() {
            continue;
        }
        let path = entry.path();
        if let Some(relative) = path
            .strip_prefix(root)
            .ok()
            .and_then(super::page_names::path_to_slashes)
        {
            output.push(relative);
        }
        collect_page_directories(root, &path, output)?;
    }
    Ok(())
}

/// Err, если файл на диске новее прочитанного (внешняя правка)
fn check_mtime(abs: &Path, known: Option<std::time::SystemTime>) -> std::io::Result<()> {
    if let Some(known) = known {
        let actual = std::fs::metadata(abs).and_then(|m| m.modified())?;
        if actual != known {
            return Err(std::io::Error::other(
                "файл изменён другим приложением — обнови граф",
            ));
        }
    }
    Ok(())
}

/// Путь к файлу страницы по умолчанию: journals/<name>.md или pages/<name>.md
pub(crate) fn default_rel_path(name: &str, kind: super::model::PageKind) -> PathBuf {
    match kind {
        super::model::PageKind::Journal => PathBuf::from("journals").join(format!("{name}.md")),
        super::model::PageKind::Page => PathBuf::from("pages").join(format!("{name}.md")),
    }
}

impl Graph {
    /// Все имена страниц + тегов (для автодополнения [[...]])
    pub fn all_page_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.pages.keys().cloned().collect();
        for target in self.backlinks.keys() {
            if !names.contains(target) {
                names.push(target.clone());
            }
        }
        names.sort();
        names
    }

    /// Полнотекстовый поиск по блокам (без учёта регистра, Unicode-aware)
    pub fn search(&self, query: &str, limit: usize) -> Vec<(Uuid, String)> {
        let q = query.to_lowercase();
        if q.is_empty() {
            return Vec::new();
        }
        let mut out: Vec<(Uuid, String)> = self
            .blocks
            .iter()
            .filter(|(_, b)| b.content.to_lowercase().contains(&q))
            .map(|(id, b)| (*id, b.content.clone()))
            .collect();
        // сначала сортировка (короткие релевантнее), потом лимит — детерминированно
        out.sort_by(|a, b| a.1.len().cmp(&b.1.len()).then_with(|| a.1.cmp(&b.1)));
        out.truncate(limit);
        out
    }
}
