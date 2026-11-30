//! Модель данных Logtask (см. docs/01-architecture.md).

use std::collections::HashMap;
use std::hash::{Hash, Hasher};

use serde::{Deserialize, Serialize};

pub fn content_hash(text: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// Уровень срочности/важности задачи
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[derive(Default)]
pub enum Level {
    #[default]
    Low,
    Medium,
    High,
}

/// Сколько дней до дедлайна считается "скоро" для автосрочности
pub const URGENT_DAYS: i64 = 3;

/// Строковое представление уровня для записи в .md
pub fn level_str(l: Level) -> String {
    match l {
        Level::Low => "low",
        Level::Medium => "medium",
        Level::High => "high",
    }
    .to_string()
}

/// Парсит уровень из строки ("high"/"3"/"medium"…)
pub fn parse_level(v: &str) -> Option<Level> {
    match v.trim().to_ascii_lowercase().as_str() {
        "low" | "1" => Some(Level::Low),
        "medium" | "med" | "2" => Some(Level::Medium),
        "high" | "3" => Some(Level::High),
        _ => None,
    }
}

/// Секунды от эпохи в локальном поясе (для org_timestamp и дат журнала)
fn local_epoch_secs() -> i64 {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let offset = chrono::Local::now().offset().local_minus_utc() as i64;
    now + offset
}

/// Текущее локальное время в формате Org-mode/Logseq: "2026-09-30 Wed 10:00:05"
pub fn org_timestamp_now() -> String {
    org_timestamp(local_epoch_secs())
}

/// Секунды от эпохи → Org timestamp
pub fn org_timestamp(secs: i64) -> String {
    let days = secs.div_euclid(86400);
    let s = secs.rem_euclid(86400);
    let (h, m, sec) = (s / 3600, (s % 3600) / 60, s % 60);
    let (y, mo, d) = days_to_ymd(days);
    let dow = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    let dow_idx = (days + 4).rem_euclid(7); // 1970-01-01 = Thursday
    format!(
        "{y:04}-{mo:02}-{d:02} {} {h:02}:{m:02}:{sec:02}",
        dow[dow_idx as usize]
    )
}

/// Разность двух Org timestamp в формате Logseq: "118:30:48" (без префикса
/// "=>  " — его добавляет сериализатор; парсер хранит duration так же)
pub fn org_duration(start: &str, end: &str) -> Option<String> {
    let a = parse_org_time(start)?;
    let b = parse_org_time(end)?;
    if b < a {
        return None;
    }
    let total = b - a;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    Some(format!("{h}:{m:02}:{s:02}"))
}

/// Org timestamp → секунды от эпохи
fn parse_org_time(s: &str) -> Option<i64> {
    // "2026-09-30 Wed 10:00:05" или "2026-09-30 Wed 10:00"
    let s = s.trim();
    let date_part = s.get(..10)?;
    let rest = &s[10..].trim();
    let y: i64 = date_part.get(..4)?.parse().ok()?;
    let mo: u32 = date_part.get(5..7)?.parse().ok()?;
    let d: u32 = date_part.get(8..10)?.parse().ok()?;

    // пропускаем день недели, но если его нет — берём время из первого токена
    let time = rest
        .split_whitespace()
        .nth(1)
        .or_else(|| rest.split_whitespace().next())
        .unwrap_or("00:00:00");
    let mut tp = time.split(':');
    let h: i64 = tp.next()?.parse().ok()?;
    let m: i64 = tp.next().unwrap_or("0").parse().ok()?;
    let sec: i64 = tp.next().unwrap_or("0").parse().ok()?;

    let days = ymd_to_days(y, mo, d);
    Some(days * 86400 + h * 3600 + m * 60 + sec)
}

/// (год, месяц, день) → дни от 1970-01-01 (алгоритм Ховарда Хиннанта)
pub fn ymd_to_days(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64; // [0, 399]
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) as u64 + 2) / 5 + d as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe as i64 - 719468
}

/// Дни от эпохи → (год, месяц, день)
pub fn days_to_ymd(days: i64) -> (i64, u32, u32) {
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Заголовок журнала как в Logseq: "Sep 30th, 2026"
pub fn journal_title(name: &str) -> String {
    let mut parts = name.split('_');
    let (y, m, d) = (
        parts.next().unwrap_or("1970"),
        parts.next().unwrap_or("01"),
        parts.next().unwrap_or("01"),
    );
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let m_idx: usize = (m.parse::<usize>().unwrap_or(1)).saturating_sub(1).min(11);
    let day: u32 = d.parse().unwrap_or(1);
    let suffix = match day % 10 {
        1 if day != 11 => "st",
        2 if day != 12 => "nd",
        3 if day != 13 => "rd",
        _ => "th",
    };
    format!("{} {}{}, {}", month[m_idx], day, suffix, y)
}

/// deadline:: в формате YYYY-MM-DD — скоро ли (в пределах days дней)?
/// Просроченный дедлайн тоже срочный — нижней границы нет.
pub fn deadline_is_soon(deadline: &str, days: i64) -> bool {
    let Some(d) = parse_date(deadline) else {
        return false;
    };
    d <= now_days() + days
}

/// День в "днях от эпохи" из строки YYYY-MM-DD
fn parse_date(s: &str) -> Option<i64> {
    let s = s.trim();
    let mut parts = s.split('-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: u32 = parts.next()?.parse().ok()?;
    let d: u32 = parts.next()?.parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    Some(ymd_to_days(y, m, d))
}

fn now_days() -> i64 {
    local_epoch_secs() / 86400
}

/// Приоритет Logseq: [#A] > [#B] > [#C]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Priority {
    A,
    B,
    C,
}

/// Маркер приоритета для записи в .md
pub fn priority_marker(p: Priority) -> &'static str {
    match p {
        Priority::A => "[#A]",
        Priority::B => "[#B]",
        Priority::C => "[#C]",
    }
}

/// Строка CLOCK как в .md (без отступа): "CLOCK: [start]--[end] =>  dur"
fn clock_source_line(c: &Clock) -> String {
    let mut s = format!("CLOCK: [{}]", c.start);
    if let Some(end) = &c.end {
        s.push_str(&format!("--[{end}]"));
    }
    if let Some(d) = &c.duration {
        s.push_str(&format!(" =>  {d}"));
    }
    s
}

impl Priority {
    /// [#A] → high, [#B] → medium, [#C] → low
    pub fn importance(self) -> Level {
        match self {
            Priority::A => Level::High,
            Priority::B => Level::Medium,
            Priority::C => Level::Low,
        }
    }
}

/// Маркеры статусов задач (см. docs/02-format.md)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Status {
    /// Бэклог
    Later,
    /// К выполнению
    Todo,
    /// В работе
    Doing,
    /// На проверке
    Review,
    /// Выполнено
    Done,
    /// Отменено
    Canceled,
}

impl Status {
    /// Порядок в канбане
    pub fn order(self) -> u8 {
        match self {
            Status::Later => 0,
            Status::Todo => 1,
            Status::Doing => 2,
            Status::Review => 3,
            Status::Done => 4,
            Status::Canceled => 5,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Status::Later => "Бэклог",
            Status::Todo => "К выполнению",
            Status::Doing => "В работе",
            Status::Review => "На проверке",
            Status::Done => "Выполнено",
            Status::Canceled => "Отменено",
        }
    }

    pub fn is_done(self) -> bool {
        matches!(self, Status::Done | Status::Canceled)
    }

    /// Все валидные маркеры Logseq, которые понимаем
    pub fn from_marker(s: &str) -> Option<Self> {
        match s.trim() {
            "LATER" | "BACKLOG" => Some(Status::Later),
            "TODO" => Some(Status::Todo),
            "DOING" | "IN-PROGRESS" | "STARTED" | "NOW" => Some(Status::Doing),
            "REVIEW" | "WAITING" | "WAIT" => Some(Status::Review),
            "DONE" | "COMPLETED" => Some(Status::Done),
            "CANCELED" | "CANCELLED" => Some(Status::Canceled),
            _ => None,
        }
    }

    /// Каноничный маркер для записи в .md
    pub fn to_marker(self) -> &'static str {
        match self {
            Status::Later => "LATER",
            Status::Todo => "TODO",
            Status::Doing => "DOING",
            Status::Review => "REVIEW",
            Status::Done => "DONE",
            Status::Canceled => "CANCELED",
        }
    }
}

/// Квадрант матрицы Эйзенхауэра
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Quadrant {
    /// I — сделать: срочно + важно
    Do,
    /// II — запланировать: несрочно + важно
    Schedule,
    /// III — делегировать/быстро: срочно + неважно
    Delegate,
    /// IV — выкинуть: несрочно + неважно
    Drop,
}

/// Запись учёта времени в :LOGBOOK:
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Clock {
    pub start: String,
    pub end: Option<String>,
    /// "H:MM:SS", считывается из "=>  H:MM:SS" если есть
    pub duration: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LinkTarget {
    /// [[Имя страницы]] — вики-ссылка
    Page(String),
    /// #тег
    Tag(String),
    /// ((uuid)) — block reference (только чтение)
    Block(String),
    /// Локальное вложение внутри assets/
    Asset(String),
}

/// Запись в блоке после его основной строки: свойство, логбук или сырая строка.
/// Порядок важен для round-trip сериализации. Каждый вариант хранит свой
/// точный отступ, чтобы сериализация давала байт-в-байт исходный текст.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Trailing {
    Prop {
        indent: String,
        key: String,
        /// исходный разделитель от `::` до начала значения (например `"::  "`)
        sep: String,
        /// сырое значение после разделителя (без trim, с хвостовыми пробелами)
        value: String,
    },
    /// `:LOGBOOK:`
    LogbookStart(String),
    /// `:END:`
    LogbookEnd(String),
    /// CLOCK-запись: idx — индекс в Block.logbook
    Clock {
        indent: String,
        idx: usize,
    },
    Raw {
        indent: String,
        text: String,
    },
    /// пустая строка (между блоками или внутри trailing);
    /// принадлежит последнему встреченному блоку — в т.ч. глубоко вложенному
    Blank,
}

/// Позиция вставки новой записи блока: перед первой пустой строкой
/// (свойства/логбук должны прилегать к блоку, как пишет Logseq)
fn insert_pos_before_blank(trailing: &[Trailing]) -> usize {
    trailing
        .iter()
        .position(|t| matches!(t, Trailing::Blank))
        .unwrap_or(trailing.len())
}

/// Сериализационное представление блока (для round-trip в исходный .md)
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockRaw {
    /// точный отступ строки блока в исходнике
    pub indent_str: String,
    /// "-", "- " — bullet без маркера/контента
    pub bullet: String,
    /// сырой текст маркера и приоритета с разделителями ("DONE  [#B] ")
    pub marker_str: String,
    /// trailing-строки в исходном порядке
    pub trailing: Vec<Trailing>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    pub id: Option<uuid::Uuid>,
    /// отступ в уровнях (0 — верхний уровень)
    pub indent: u8,
    /// маркер статуса задачи
    pub status: Option<Status>,
    /// [#A]/[#B]/[#C]
    pub priority: Option<Priority>,
    /// текст блока без маркера/приоритета
    pub content: String,
    /// `key:: value` свойства
    pub props: HashMap<String, String>,
    /// urgency:: / importance:: (свойства как поля)
    pub urgency: Option<Level>,
    pub importance: Option<Level>,
    pub logbook: Vec<Clock>,
    /// ссылки, извлечённые из content: [[..]] и #..
    pub links: Vec<LinkTarget>,
    /// uuid дочерних блоков (для дерева)
    pub children: Vec<uuid::Uuid>,
    /// uuid родителя
    pub parent: Option<uuid::Uuid>,
    pub raw: BlockRaw,
}

impl Block {
    pub fn is_task(&self) -> bool {
        self.status.is_some()
            || self.priority.is_some()
            || self.urgency.is_some()
            || self.importance.is_some()
            || self.props.contains_key("deadline")
            || self.props.contains_key("scheduled")
    }

    /// Меняет статус задачи и маркер в raw-фрагменте так, чтобы
    /// round-trip сериализация осталась байт-точной для остального файла.
    pub fn set_status(&mut self, status: Status) {
        let all_markers = [
            "LATER",
            "TODO",
            "DOING",
            "REVIEW",
            "DONE",
            "CANCELED",
            "NOW",
            "BACKLOG",
            "WAITING",
            "WAIT",
            "IN-PROGRESS",
            "STARTED",
            "COMPLETED",
            "CANCELLED",
        ];
        let lead_len = self.raw.marker_str.len() - self.raw.marker_str.trim_start().len();
        let (lead, rest) = self.raw.marker_str.split_at(lead_len);

        let mut tail = rest;
        for m in all_markers {
            if tail.starts_with(m) {
                let after = &tail[m.len()..];
                // поглощаем ровно один пробел после маркера (как в Logseq)
                tail = after.strip_prefix(' ').unwrap_or(after);
                break;
            }
        }

        let marker = status.to_marker();
        self.raw.marker_str = format!("{lead}{marker} {tail}");
        self.status = Some(status);
    }

    /// Важность: явное свойство важнее приоритета [#A]/[#B]/[#C]
    pub fn effective_importance(&self) -> Level {
        self.importance
            .or_else(|| self.priority.map(Priority::importance))
            .unwrap_or_default()
    }

    /// Срочность: явное свойство, иначе автосрочность по deadline
    /// (дедлайн в пределах URGENT_DAYS дней → high)
    pub fn effective_urgency(&self) -> Level {
        if let Some(u) = self.urgency {
            return u;
        }
        if let Some(deadline) = self.props.get("deadline") {
            if deadline_is_soon(deadline, URGENT_DAYS) {
                return Level::High;
            }
        }
        Level::Low
    }

    /// Устанавливает/сбрасывает свойство (deadline::, scheduled::, …).
    /// urgency/importance лучше менять через set_level.
    pub fn set_prop(&mut self, key: &str, value: Option<&str>) {
        match value {
            Some(v) => {
                self.props.insert(key.to_string(), v.to_string());
                let existing = self
                    .raw
                    .trailing
                    .iter()
                    .position(|t| matches!(t, Trailing::Prop { key: k, .. } if k == key));
                if let Some(idx) = existing {
                    // меняем только значение — исходный разделитель сохраняем
                    if let Trailing::Prop { value: val, .. } = &mut self.raw.trailing[idx] {
                        *val = v.trim().to_string();
                    }
                } else {
                    let indent = format!("{}  ", self.raw.indent_str);
                    let prop = Trailing::Prop {
                        indent,
                        key: key.to_string(),
                        sep: ":: ".to_string(),
                        value: v.trim().to_string(),
                    };
                    // перед LOGBOOK, если он есть, и до первой пустой строки —
                    // свойство должно прилегать к блоку
                    let pos = self
                        .raw
                        .trailing
                        .iter()
                        .position(|t| matches!(t, Trailing::LogbookStart(_)))
                        .unwrap_or(self.raw.trailing.len())
                        .min(insert_pos_before_blank(&self.raw.trailing));
                    self.raw.trailing.insert(pos, prop);
                }
            }
            None => {
                self.props.remove(key);
                self.raw
                    .trailing
                    .retain(|t| !matches!(t, Trailing::Prop { key: k, .. } if k == key));
            }
        }
        self.refresh_levels();
    }

    /// Устанавливает приоритет [#A]/[#B]/[#C] или сбрасывает.
    /// Обновляет marker_str так, чтобы round-trip остался точным.
    pub fn set_priority(&mut self, priority: Option<Priority>) {
        const MARKERS: [&str; 14] = [
            "LATER",
            "TODO",
            "DOING",
            "REVIEW",
            "DONE",
            "CANCELED",
            "NOW",
            "BACKLOG",
            "WAITING",
            "WAIT",
            "IN-PROGRESS",
            "STARTED",
            "COMPLETED",
            "CANCELLED",
        ];

        // ищем существующий [#X] в marker_str
        let old_pos = self.raw.marker_str.find("[#");
        if let Some(pos) = old_pos {
            let rest = &self.raw.marker_str[pos..];
            // длина старого [#X] — 4 символа
            let len = rest.find(']').map(|e| e + 1).unwrap_or(4).min(rest.len());
            let after = &rest[len..];
            match priority {
                Some(p) => {
                    let tag = priority_marker(p);
                    self.raw.marker_str =
                        format!("{}{}{}", &self.raw.marker_str[..pos], tag, after);
                }
                None => {
                    // убираем [#X] и один следующий пробел
                    let after = after.strip_prefix(' ').unwrap_or(after);
                    self.raw.marker_str = format!("{}{}", &self.raw.marker_str[..pos], after);
                }
            }
        } else if let Some(p) = priority {
            // вставляем [#X] после маркера
            let ms = &self.raw.marker_str;
            let mut insert_at = ms.len();
            for m in MARKERS {
                if let Some(pos) = ms.find(m) {
                    let after_marker = pos + m.len();
                    let after = &ms[after_marker..];
                    let ws = after.len() - after.trim_start().len();
                    insert_at = after_marker + ws;
                    break;
                }
            }
            let tag = priority_marker(p);
            let mut new_ms = String::new();
            new_ms.push_str(&ms[..insert_at]);
            new_ms.push_str(tag);
            new_ms.push(' ');
            new_ms.push_str(&ms[insert_at..]);
            self.raw.marker_str = new_ms;
        }
        self.priority = priority;
    }

    /// Устанавливает/сбрасывает свойство urgency:: или importance::
    /// и обновляет raw-фрагмент для байт-точной сериализации.
    /// При добавлении свойство вставляется перед :LOGBOOK: (как в Logseq).
    pub fn set_level(&mut self, key: &str, level: Option<Level>) {
        match level {
            Some(l) => {
                let value = level_str(l);
                self.props.insert(key.to_string(), value.clone());
                let existing = self
                    .raw
                    .trailing
                    .iter()
                    .position(|t| matches!(t, Trailing::Prop { key: k, .. } if k == key));
                if let Some(idx) = existing {
                    // меняем только значение — исходный разделитель сохраняем
                    if let Trailing::Prop { value: v, .. } = &mut self.raw.trailing[idx] {
                        *v = value;
                    }
                } else {
                    let indent = format!("{}  ", self.raw.indent_str);
                    let prop = Trailing::Prop {
                        indent,
                        key: key.to_string(),
                        sep: ":: ".to_string(),
                        value: value.clone(),
                    };
                    // перед LOGBOOK, если он есть, и до первой пустой строки —
                    // свойство должно прилегать к блоку
                    let pos = self
                        .raw
                        .trailing
                        .iter()
                        .position(|t| matches!(t, Trailing::LogbookStart(_)))
                        .unwrap_or(self.raw.trailing.len())
                        .min(insert_pos_before_blank(&self.raw.trailing));
                    self.raw.trailing.insert(pos, prop);
                }
            }
            None => {
                self.props.remove(key);
                self.raw
                    .trailing
                    .retain(|t| !matches!(t, Trailing::Prop { key: k, .. } if k == key));
            }
        }
        self.refresh_levels();
    }

    /// Пересчитывает urgency/importance из props
    pub fn refresh_levels(&mut self) {
        self.urgency = self.props.get("urgency").and_then(|v| parse_level(v));
        self.importance = self.props.get("importance").and_then(|v| parse_level(v));
    }

    /// Меняет текст блока. Ведущий маркер приоритета `[#A]/[#B]/[#C]`
    /// (как в Logseq) перепарсивается: уходит в priority и marker_str,
    /// в content остаётся чистый текст.
    pub fn set_content(&mut self, content: &str) {
        let mut text = content;
        let mut prio = None;
        if let Some(rest) = text.strip_prefix("[#") {
            if let Some(end) = rest.find(']') {
                prio = match &rest[..end] {
                    "A" => Some(Priority::A),
                    "B" => Some(Priority::B),
                    "C" => Some(Priority::C),
                    _ => None,
                };
                if prio.is_some() {
                    text = rest[end + 1..].trim_start();
                }
            }
        }
        if prio != self.priority {
            self.set_priority(prio);
        }
        self.content = text.to_string();
    }

    /// Базовый отступ строк-продолжений: отступ блока + 2 пробела (как Logseq)
    fn base_indent(&self) -> String {
        format!("{}  ", self.raw.indent_str)
    }

    /// Отступ относительно базового: срезаем префикс base, если он есть
    fn rel_indent<'a>(indent: &'a str, base: &str) -> &'a str {
        indent.strip_prefix(base).unwrap_or(indent)
    }

    /// Строки-продолжения блока как редактируемый текст (без базового
    /// отступа, в исходном порядке: свойства, :LOGBOOK:/CLOCK, сырые строки).
    /// Хвостовые пустые строки (разделитель между блоками) не включаются.
    pub fn source_lines(&self) -> Vec<String> {
        let base = self.base_indent();
        let mut lines: Vec<String> = Vec::new();
        for t in &self.raw.trailing {
            match t {
                Trailing::Prop {
                    indent,
                    key,
                    sep,
                    value,
                } => lines.push(format!(
                    "{}{}{}{}",
                    Self::rel_indent(indent, &base),
                    key,
                    sep,
                    value
                )),
                Trailing::LogbookStart(indent) => {
                    lines.push(format!("{}:LOGBOOK:", Self::rel_indent(indent, &base)))
                }
                Trailing::LogbookEnd(indent) => {
                    lines.push(format!("{}:END:", Self::rel_indent(indent, &base)))
                }
                Trailing::Clock { indent, idx } => {
                    if let Some(c) = self.logbook.get(*idx) {
                        lines.push(format!(
                            "{}{}",
                            Self::rel_indent(indent, &base),
                            clock_source_line(c)
                        ));
                    }
                }
                Trailing::Raw { indent, text } => {
                    lines.push(format!("{}{}", Self::rel_indent(indent, &base), text))
                }
                Trailing::Blank => lines.push(String::new()),
            }
        }
        while lines.last().is_some_and(|l| l.is_empty()) {
            lines.pop();
        }
        lines
    }

    /// Полный редактируемый текст блока (как в Logseq): `[#X] первая строка`
    /// + строки-продолжения без базового отступа.
    pub fn edit_source(&self) -> String {
        let mut s = String::new();
        if let Some(p) = self.priority {
            s.push_str(priority_marker(p));
            s.push(' ');
        }
        s.push_str(&self.content);
        let extra = self.source_lines();
        if !extra.is_empty() {
            s.push('\n');
            s.push_str(&extra.join("\n"));
        }
        s
    }

    /// Заменяет содержимое блока редактируемым текстом: первая строка —
    /// контент с опциональным `[#X]`, дальше — свойства, :LOGBOOK:/CLOCK
    /// и сырые строки (отступ = отступ блока + 2 пробела). Хвостовые пустые
    /// строки-разделители блоков сохраняются.
    pub fn set_source(&mut self, text: &str) {
        let tail_blanks = self
            .raw
            .trailing
            .iter()
            .rev()
            .take_while(|t| matches!(t, Trailing::Blank))
            .count();

        let mut lines = text.split('\n');
        self.set_content(lines.next().unwrap_or(""));

        let base = self.base_indent();
        self.raw.trailing.clear();
        self.props.clear();
        self.logbook.clear();

        for line in lines {
            if line.trim().is_empty() {
                self.raw.trailing.push(Trailing::Blank);
                continue;
            }
            let trimmed_end = line.trim_end();
            if trimmed_end.starts_with(":LOGBOOK:") {
                self.raw.trailing.push(Trailing::LogbookStart(base.clone()));
            } else if trimmed_end.starts_with(":END:") {
                self.raw.trailing.push(Trailing::LogbookEnd(base.clone()));
            } else if let Some(clock) = super::parser::parse_clock(trimmed_end) {
                let idx = self.logbook.len();
                self.logbook.push(clock);
                self.raw.trailing.push(Trailing::Clock {
                    indent: base.clone(),
                    idx,
                });
            } else if let Some((key, sep, value)) = super::parser::parse_prop(line) {
                if !key.is_empty() && !key.contains(char::is_whitespace) {
                    self.props.insert(key.clone(), value.trim().to_string());
                    self.raw.trailing.push(Trailing::Prop {
                        indent: base.clone(),
                        key,
                        sep,
                        value,
                    });
                } else {
                    self.raw.trailing.push(Trailing::Raw {
                        indent: base.clone(),
                        text: line.to_string(),
                    });
                }
            } else {
                self.raw.trailing.push(Trailing::Raw {
                    indent: base.clone(),
                    text: line.to_string(),
                });
            }
        }
        for _ in 0..tail_blanks {
            self.raw.trailing.push(Trailing::Blank);
        }
        self.refresh_levels();
    }

    /// Идёт ли сейчас отсчёт времени (есть CLOCK без конца)
    pub fn clock_running(&self) -> bool {
        self.logbook.iter().any(|c| c.end.is_none())
    }

    /// Запускает CLOCK. Если уже идёт — ничего не делает.
    pub fn clock_start(&mut self, now: &str) {
        if self.clock_running() {
            return;
        }
        let indent = format!("{}  ", self.raw.indent_str);
        // если :LOGBOOK: уже есть — просто добавляем clock,
        // иначе создаём обёртку в trailing (сериализатор выведет её)
        let has_logbook = self
            .raw
            .trailing
            .iter()
            .any(|t| matches!(t, Trailing::LogbookStart(_)));
        if !has_logbook {
            // обёртку вставляем до пустых строк — иначе :LOGBOOK: оторвётся от блока
            let pos = insert_pos_before_blank(&self.raw.trailing);
            self.raw
                .trailing
                .insert(pos, Trailing::LogbookStart(indent.clone()));
            self.raw
                .trailing
                .insert(pos + 1, Trailing::LogbookEnd(indent.clone()));
        }
        self.logbook.push(Clock {
            start: now.to_string(),
            end: None,
            duration: None,
        });
        // trailing-запись — перед :END: последней LOGBOOK-секции,
        // чтобы часы сериализовались на своём месте
        let idx = self.logbook.len() - 1;
        let pos = self
            .raw
            .trailing
            .iter()
            .rposition(|t| matches!(t, Trailing::LogbookEnd(_)))
            .unwrap_or(self.raw.trailing.len());
        self.raw
            .trailing
            .insert(pos, Trailing::Clock { indent, idx });
    }

    /// Останавливает CLOCK. Возвращает длительность "H:MM:SS" (без префикса "=>  ").
    pub fn clock_stop(&mut self, now: &str) -> Option<String> {
        let clock = self.logbook.iter_mut().rev().find(|c| c.end.is_none())?;
        clock.end = Some(now.to_string());
        let dur = org_duration(&clock.start, now);
        clock.duration = dur.clone();
        dur
    }

    /// Квадрант матрицы Эйзенхауэра
    pub fn quadrant(&self) -> Quadrant {
        let u = self.effective_urgency();
        let i = self.effective_importance();
        match (u, i) {
            (Level::High, Level::High) => Quadrant::Do,
            (Level::High, _) => Quadrant::Delegate,
            (_, Level::High) => Quadrant::Schedule,
            _ => Quadrant::Drop,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PageKind {
    Journal,
    Page,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Page {
    /// для журнала — "2026_09_11", для страницы — имя
    pub name: String,
    pub kind: PageKind,
    /// топ-уровневые блоки (uuid)
    pub roots: Vec<uuid::Uuid>,
    /// порядок блоков как в файле
    pub order: Vec<uuid::Uuid>,
    /// сырые строки до первого блока (для round-trip)
    #[serde(default)]
    pub preamble: Vec<String>,
    /// пустые строки в конце файла (для round-trip)
    #[serde(default)]
    pub trailing_blank: u16,
    /// оканчивается ли файл переводом строки (для round-trip)
    #[serde(default = "default_true")]
    pub ends_with_newline: bool,
    pub mtime: Option<std::time::SystemTime>,
    #[serde(default)]
    pub content_hash: u64,
    /// путь к файлу относительно корня графа
    #[serde(default)]
    pub path: Option<std::path::PathBuf>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Graph {
    /// все блоки графа
    pub blocks: HashMap<uuid::Uuid, Block>,
    pub pages: HashMap<String, Page>,
    /// page-name → ссылающиеся блоки (обратные ссылки)
    pub backlinks: HashMap<String, Vec<uuid::Uuid>>,
    /// постоянный id:: блока → блоки с ((block-ref)) на него
    #[serde(default)]
    pub block_backlinks: HashMap<String, Vec<uuid::Uuid>>,
    /// обратная мапа: блок → страница (поддерживается при индексации)
    pub block_page: HashMap<uuid::Uuid, String>,
}
