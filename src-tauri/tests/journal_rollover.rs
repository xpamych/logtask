//! Создание журнала нового дня без перезапуска приложения.

use std::fs;

use logtask_lib::core::model::Graph;

#[test]
fn creates_requested_journal_once_and_preserves_existing_file() {
    let dir = std::env::temp_dir().join("logtask_journal_rollover_test");
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("journals")).unwrap();

    assert!(Graph::ensure_journal_file(&dir, "2026_11_03").unwrap());
    let file = dir.join("journals/2026_11_03.md");
    assert_eq!(fs::read_to_string(&file).unwrap(), "- Nov 3rd, 2026\n");

    fs::write(&file, "- Nov 3rd, 2026\n- Запись\n").unwrap();
    assert!(!Graph::ensure_journal_file(&dir, "2026_11_03").unwrap());
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "- Nov 3rd, 2026\n- Запись\n"
    );
}

#[test]
fn first_entry_creates_a_complete_journal_without_overwriting_an_existing_file() {
    let dir = std::env::temp_dir().join(format!("logtask_first_journal_{}", uuid::Uuid::now_v7()));
    fs::create_dir(&dir).unwrap();
    let day = "2026_11_03";
    let file = dir.join("journals/2026_11_03.md");

    assert!(Graph::create_journal_with_entry(&dir, day, " \n ", None).is_err());
    assert!(Graph::create_journal_with_entry(&dir, "2026_02_30", "Запись", None).is_err());
    assert!(!dir.join("journals").exists());

    let source = "Запись\n\\- строка текста";
    Graph::create_journal_with_entry(&dir, day, source, None).unwrap();
    assert_eq!(
        Graph::create_journal_with_entry(&dir, day, "Другая запись", None)
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::AlreadyExists
    );
    assert_eq!(fs::read_dir(dir.join("journals")).unwrap().count(), 1);
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "- Nov 3rd, 2026\n- Запись\n  \\- строка текста\n"
    );

    let mut graph = Graph::default();
    graph.index_dir(&dir).unwrap();
    let order = &graph.pages[day].order;
    assert_eq!(order.len(), 2);
    let entry = order[1];
    assert_eq!(graph.blocks[&entry].edit_source(), source);
    assert!(graph
        .delete_empty_journals(&dir, "2026_11_04")
        .unwrap()
        .is_empty());

    graph.delete_block(&entry, &dir).unwrap();
    assert_eq!(
        graph.delete_empty_journals(&dir, "2026_11_04").unwrap(),
        [day]
    );
    assert!(!file.exists());
    fs::remove_dir_all(dir).unwrap();
}
