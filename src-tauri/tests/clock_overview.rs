use logtask_lib::{commands::clock_overview_snapshot, core::model::Graph};

fn graph(name: &str, source: &str) -> Graph {
    let dir = std::env::temp_dir().join(format!(
        "logtask_clock_overview_{name}_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("journals")).unwrap();
    std::fs::write(dir.join("journals/2026_12_05.md"), source).unwrap();
    let mut graph = Graph::default();
    graph.index_dir(&dir).unwrap();
    graph
}

#[test]
fn running_and_recent_clocks_are_sorted_and_deduplicated() {
    let loaded = graph("mixed", concat!(
        "- DOING Активная ранняя\n  :LOGBOOK:\n  CLOCK: [2026-12-05 Sat 08:00:00]\n  :END:\n",
        "- DOING Активная поздняя\n  :LOGBOOK:\n  CLOCK: [2026-12-05 Sat 10:00:00]\n  :END:\n",
        "- TODO Недавняя\n  :LOGBOOK:\n  CLOCK: [2026-12-05 Sat 08:30:00]--[2026-12-05 Sat 09:00:00] =>  0:30:00\n  CLOCK: [2026-12-05 Sat 07:00:00]--[2026-12-05 Sat 08:00:00] =>  1:00:00\n  :END:\n",
        "- TODO Старшая\n  :LOGBOOK:\n  CLOCK: [2026-12-04 Fri 08:00:00]--[2026-12-04 Fri 08:10:00] =>  0:10:00\n  :END:\n",
        "- TODO Средняя\n  :LOGBOOK:\n  CLOCK: [2026-12-05 Sat 06:00:00]--[2026-12-05 Sat 06:20:00] =>  0:20:00\n  :END:\n",
    ));

    let result = clock_overview_snapshot(&loaded);
    assert_eq!(
        result
            .running
            .iter()
            .map(|task| task.content.as_str())
            .collect::<Vec<_>>(),
        ["Активная поздняя", "Активная ранняя"]
    );
    assert_eq!(result.running[0].page, "2026_12_05");
    assert_eq!(
        result.running[0].started_at.as_deref(),
        Some("2026-12-05 Sat 10:00:00")
    );
    assert_eq!(result.running[0].ended_at, None);
    assert_eq!(
        result
            .recent
            .iter()
            .map(|task| task.content.as_str())
            .collect::<Vec<_>>(),
        ["Недавняя", "Средняя", "Старшая"]
    );
    assert_eq!(result.recent[0].total.as_deref(), Some("1:30:00"));
    assert_eq!(
        result.recent[0].ended_at.as_deref(),
        Some("2026-12-05 Sat 09:00:00")
    );
    assert!(result.running[0].uuid.parse::<uuid::Uuid>().is_ok());
}

#[test]
fn recent_is_limited_and_excludes_running_and_empty_graphs() {
    let mut source = String::new();
    for index in 0..12 {
        source.push_str(&format!(
            "- TODO Задача {index}\n  :LOGBOOK:\n  CLOCK: [2026-12-05 Sat {index:02}:00:00]--[2026-12-05 Sat {index:02}:30:00] =>  0:30:00\n  :END:\n"
        ));
    }
    source.push_str("- DOING Активная\n  :LOGBOOK:\n  CLOCK: [2026-12-05 Sat 12:00:00]\n  :END:\n");
    let loaded = graph("limit", &source);

    let result = clock_overview_snapshot(&loaded);
    assert_eq!(result.recent.len(), 10);
    assert_eq!(result.recent[0].content, "Задача 11");
    assert_eq!(result.recent[9].content, "Задача 2");
    assert!(!result.recent.iter().any(|task| task.content == "Активная"));

    let empty = graph("empty", "- Обычная запись\n");
    let result = clock_overview_snapshot(&empty);
    assert!(result.running.is_empty());
    assert!(result.recent.is_empty());
}
