import { For, Show, batch, createEffect, createSignal, onCleanup, onMount } from "solid-js";
import type { JSX } from "solid-js";
import type { BacklinkDto, PageDto, Settings } from "~/lib/api";
import {
  backlinksGet,
  blockDelete,
  journalList,
  journalPrev,
  pageDelete,
  pageGet,
  pageRevealInFiles,
  taskSetStatus,
} from "~/lib/api";
import { formatJournalName, journalLogseqTitle, todayJournalName } from "~/lib/text";
import { refreshGuarded, setEditingBlock, setPendingEdit } from "~/lib/editState";
import { backlinksRefreshToken, calendarDraftAfterOpen, visibleJournalsAfterRefresh } from "~/lib/journalRefresh";
import { composerMarker } from "~/lib/composer";
import { findJournalDay } from "~/lib/journalOpen";
import { savePages } from "~/lib/exportActions";
import { BlockCollection } from "./editor/BlockCollection";
import { BlockComposer } from "./editor/BlockComposer";
import { RichText } from "./RichText";

const PAGE_SIZE = 5;

export function JournalTape(props: {
  onOpenPage: (name: string) => void;
  refreshKey: number;
  settings?: Settings | null;
  onToast?: (text: string) => void;
  onDayEdited?: (name: string) => void;
  onDayDeleted?: (name: string) => void;
  ref?: (handle: {
    openDay: (name: string) => Promise<void>;
    exportHtml: () => Promise<void>;
  }) => void;
}): JSX.Element {
  const [days, setDays] = createSignal<string[]>([]);
  const [pages, setPages] = createSignal<Record<string, PageDto>>({});
  const [loading, setLoading] = createSignal(false);
  const [done, setDone] = createSignal(false);
  const [error, setError] = createSignal<string | null>(null);
  const [exportBusy, setExportBusy] = createSignal(false);
  const [menuDay, setMenuDay] = createSignal<string | null>(null);
  const [printOnly, setPrintOnly] = createSignal<string | null>(null);
  const [calendarDraft, setCalendarDraft] = createSignal<PageDto | null>(null);
  let publishedDraft: PageDto | null = null;
  const [futurePage, setFuturePage] = createSignal<PageDto | null>(null);
  const displayDays = () => {
    const extra = calendarDraft()?.name ?? futurePage()?.name;
    return extra && !days().includes(extra) ? [...days(), extra].sort((a, b) => b.localeCompare(a)) : days();
  };
  const savedPage = (name: string) => pages()[name] ?? (futurePage()?.name === name ? futurePage() : null);
  const displayedPage = (name: string) => savedPage(name) ?? (calendarDraft()?.name === name ? calendarDraft() : null);

  // поколение загрузки: защита от гонки reload'ов (старт + graph-changed
  // от watcher'а) — устаревший reload не должен дописывать свои дни
  let epoch = 0;
  let openDayEpoch = 0;

  const loadDay = async (name: string, my: number): Promise<PageDto> => {
    let page = pages()[name];
    if (!page) {
      const fetched = await pageGet(name);
      if (my !== epoch) return fetched;
      page = fetched;
      setPages((prev) => ({ ...prev, [name]: fetched }));
    }
    return page;
  };

  const appendDays = async (names: string[], my: number) => {
    if (my !== epoch) return;
    if (names.length === 0) {
      setDone(true);
      return;
    }
    setLoading(true);
    try {
      for (const name of names) {
        if (my !== epoch) return;
        await loadDay(name, my);
      }
      if (my !== epoch) return;
      // на всякий случай отсекаем дни, которые уже есть в ленте
      setDays((prev) => [...prev, ...names.filter((n) => !prev.includes(n))]);
      // если лента всё ещё не заполняет экран — догружаем следующую порцию
      requestAnimationFrame(maybeLoadMore);
    } catch (e) {
      if (my === epoch) setError(String(e));
    } finally {
      if (my === epoch) setLoading(false);
    }
  };

  const loadMore = async () => {
    if (loading() || done()) return;
    const oldest = days()[days().length - 1];
    if (!oldest) return;
    const my = epoch;
    const older = await journalPrev(oldest, PAGE_SIZE);
    await appendDays(older, my);
  };

  const reload = async () => {
    const my = ++epoch;
    const draft = calendarDraft();
    const future = futurePage();
    const today = todayJournalName();
    const opening = openDayEpoch;
    const scrollTop = mainEl?.scrollTop ?? 0;
    setError(null);
    setLoading(true);
    try {
      const all = await journalList();
      const journals = all.filter((name) => name <= today);
      if (my !== epoch) return;
      const names = visibleJournalsAfterRefresh(days(), journals, PAGE_SIZE, draft?.name ?? future?.name);
      const [fresh, refreshedFuture] = await Promise.all([
        Promise.all(names.map((name) => pageGet(name))),
        future && future.name > today && all.includes(future.name) ? pageGet(future.name) : null,
      ]);
      if (my !== epoch) return;
      const savedDay = draft && draft === publishedDraft && draft === calendarDraft() && all.includes(draft.name) ? draft.name : null;
      batch(() => {
        setPages(Object.fromEntries(names.map((name, index) => [name, fresh[index]])));
        setDays(names);
        if (savedDay) {
          publishedDraft = null;
          setCalendarDraft(null);
        }
        if (future === futurePage()) setFuturePage(refreshedFuture);
      });
      setDone(journals.length <= names.length);
      requestAnimationFrame(() => {
        if (my !== epoch || !mainEl) return;
        if (savedDay && opening === openDayEpoch) dayElement(savedDay > today ? today : savedDay)?.scrollIntoView({ block: "start" });
        else mainEl.scrollTop = scrollTop;
        maybeLoadMore();
      });
    } catch (e) {
      if (my === epoch) setError(String(e));
    } finally {
      if (my === epoch) setLoading(false);
    }
  };

  const dayElement = (name: string) => mainEl?.querySelector(`[data-journal-day="${name}"]`);

  const openDay = async (name: string) => {
    const my = ++openDayEpoch;
    setError(null);
    const draft = calendarDraft();
    if (draft && calendarDraftAfterOpen(draft.name, name, composerText()) === null) closeComposer(draft.name);
    if (futurePage()?.name !== name) setFuturePage(null);
    try {
      if (!savedPage(name) && calendarDraft()?.name !== name) {
        const journals = await journalList();
        if (my !== openDayEpoch) return;
        if (!journals.includes(name)) {
          batch(() => {
            setCalendarDraft({ name, kind: "journal", blocks: [], preamble: [] });
            openComposer(name);
          });
        } else if (name > todayJournalName()) {
          const page = await pageGet(name);
          if (my !== openDayEpoch) return;
          setFuturePage(page);
        } else {
          if (days().length === 0) await reload();
          if (my !== openDayEpoch) return;
          if (!days().includes(name)) {
            const oldest = days()[days().length - 1];
            if (!oldest || name > oldest) {
              const fresh = await pageGet(name);
              if (my !== openDayEpoch) return;
              setPages((prev) => ({ ...prev, [name]: fresh }));
              setDays((prev) => [...prev, name].sort((a, b) => b.localeCompare(a)));
            } else {
              const older = await findJournalDay(name, oldest, journalPrev);
              if (my !== openDayEpoch) return;
              await appendDays(older, epoch);
            }
          }
        }
      }
      if (my !== openDayEpoch) return;
      requestAnimationFrame(() => {
        if (my !== openDayEpoch) return;
        const el = dayElement(name);
        if (!el) return;
        el.scrollIntoView({ block: "start", behavior: "auto" });
        el.classList.add("block-focus");
        window.setTimeout(() => el.classList.remove("block-focus"), 2200);
      });
    } catch (e) {
      if (my === openDayEpoch) setError(String(e));
    }
  };

  const exportPages = async (selected: PageDto[]) => {
    if (selected.length === 0 || exportBusy()) return;
    setExportBusy(true);
    setError(null);
    try {
      const saved = await savePages(selected);
      if (saved) props.onToast?.(`HTML сохранён: ${saved}`);
    } catch (e) {
      setError(String(e));
    } finally {
      setExportBusy(false);
    }
  };
  const exportHtml = async () => {
    const loaded = displayDays().flatMap((name) => {
      const current = savedPage(name);
      return current ? [current] : [];
    });
    await exportPages(loaded);
  };
  const printDay = (name: string) => {
    setPrintOnly(name);
    const cleanup = () => setPrintOnly(null);
    window.addEventListener("afterprint", cleanup, { once: true });
    try {
      window.print();
    } finally {
      window.removeEventListener("afterprint", cleanup);
      cleanup();
    }
  };
  props.ref?.({ openDay, exportHtml });

  const onDayChanged = (name: string) => {
    props.onDayEdited?.(name);
    guardedReload();
  };

  const onStatusChange = async (name: string, uuid: string, marker: string): Promise<string> => {
    try {
      const freshUuid = await taskSetStatus(uuid, marker);
      onDayChanged(name);
      return freshUuid;
    } catch (e) {
      setError(String(e));
      throw e;
    }
  };

  const onDelete = async (name: string, uuid: string) => {
    try {
      await blockDelete(uuid);
      const journals = await journalList();
      if (journals.includes(name)) props.onDayEdited?.(name);
      else props.onDayDeleted?.(name);
      await reload();
    } catch (e) {
      setError(String(e));
    }
  };

  const revealDay = async (name: string) => {
    setMenuDay(null);
    try {
      await pageRevealInFiles(name);
    } catch (e) {
      setError(String(e));
    }
  };

  const deleteDay = async (name: string) => {
    setMenuDay(null);
    if (!confirm(`Удалить заметку за ${formatJournalName(name)}? Файл Markdown будет удалён с диска.`)) return;
    try {
      await pageDelete(name);
      props.onDayDeleted?.(name);
      await reload();
    } catch (e) {
      setError(String(e));
    }
  };

  /// переход кареткой из редактора блока к соседнему в ленте дня
  /// (стрелка вверх/вниз): сосед входит в редактирование, курсор —
  /// в его начало или конец
  const onBlockNavigate = (uuid: string, dir: -1 | 1): boolean => {
    for (const name of displayDays()) {
      const page = savedPage(name);
      if (!page) continue;
      const list = tapeBlocks(page);
      const i = list.findIndex((x) => x.uuid === uuid);
      if (i < 0) continue;
      const neighbor = list[i + dir];
      if (!neighbor) return false; // край дня: выше/ниже только соседний день
      setEditingBlock(neighbor.uuid);
      setPendingEdit({
        uuid: neighbor.uuid,
        at: dir === 1 ? 0 : neighbor.source.length,
      });
      return true;
    }
    return false;
  };

  // инлайн-редактор новой записи в пустом дне: открывается по клику
  // на «В этот день записей нет», Enter/blur сохраняет, Escape отменяет
  const [composerDay, setComposerDay] = createSignal<string | null>(null);
  const [composerKind, setComposerKind] = createSignal<"TODO" | null>(null);
  const [composerText, setComposerText] = createSignal("");
  const openComposer = (day: string, kind: "command" | "plain" = "plain") => {
    setComposerText("");
    setComposerDay(day);
    setComposerKind(composerMarker(kind));
  };

  const closeComposer = (day: string) => batch(() => {
    if (composerDay() === day) {
      setComposerDay(null);
      setComposerKind(null);
      setComposerText("");
    }
    if (calendarDraft()?.name === day) {
      publishedDraft = null;
      setCalendarDraft(null);
    }
  });

  onMount(reload);

  onMount(() => {
    const openToday = () => openComposer(todayJournalName(), "command");
    window.addEventListener("logtask:new-task", openToday);
    onCleanup(() => window.removeEventListener("logtask:new-task", openToday));
  });

  // бесконечная подгрузка: следим за скроллом самой ленты (.journal —
  // скролл-контейнер) и догружаем дни, когда до низа остаётся < 300px
  let mainEl: HTMLElement | undefined;

  const maybeLoadMore = () => {
    if (!mainEl) return;
    if (mainEl.scrollTop + mainEl.clientHeight >= mainEl.scrollHeight - 300) {
      void loadMore();
    }
  };

  // блоки дня без служебной строки-заголовка ("Sep 30th, 2026"), которую
  // Logtask пишет в новый журнал: дата уже есть в заголовке дня
  const tapeBlocks = (page: PageDto) => {
    const first = page.blocks[0];
    if (
      page.kind === "journal" &&
      first &&
      first.content.trim() === journalLogseqTitle(page.name)
    ) {
      return page.blocks.slice(1);
    }
    return page.blocks;
  };

  // перезагрузка при изменении графа (watcher): во время редактирования
  // блока откладывается, чтобы не затирать черновик
  const guardedReload = refreshGuarded(() => void reload());
  let lastKey = -1;
  createEffect(() => {
    if (props.refreshKey !== lastKey) {
      lastKey = props.refreshKey;
      if (lastKey > 0) guardedReload();
    }
  });

  return (
    <main class="journal" ref={mainEl} onScroll={maybeLoadMore}>
      <Show when={error()}>
        {(e) => <div class="error">{e()}</div>}
      </Show>
      <For each={displayDays()}>
        {(name) => (
          <section
            class="day"
            classList={{ "print-only": printOnly() === name }}
            data-journal-day={name}
          >
            <h2 class="day-title" onContextMenu={(event) => {
              if (!savedPage(name)) return;
              event.preventDefault();
              setMenuDay(name);
            }}>
              <span>{formatJournalName(name)}</span>
              <Show when={savedPage(name)}>
                <button
                  class="star-btn page-menu-btn print-hidden"
                  title="Действия со днём"
                  onClick={(e) => {
                    e.stopPropagation();
                    setMenuDay(menuDay() === name ? null : name);
                  }}
                >
                  ⋯
                </button>
              </Show>
              <Show when={savedPage(name) && menuDay() === name}>
                <>
                  <div class="menu-backdrop" onClick={() => setMenuDay(null)} />
                  <div class="block-menu ctx-menu day-menu" onClick={(e) => e.stopPropagation()}>
                    <button
                      class="page-menu-item"
                      disabled={exportBusy()}
                      onClick={() => {
                        setMenuDay(null);
                        const page = savedPage(name);
                        if (page) void exportPages([page]);
                      }}
                    >
                      {exportBusy() ? "Экспорт…" : "Экспорт в HTML"}
                    </button>
                    <button
                      class="page-menu-item"
                      onClick={() => {
                        setMenuDay(null);
                        printDay(name);
                      }}
                    >
                      Печать
                    </button>
                    <button class="page-menu-item" onClick={() => void revealDay(name)}>
                      Открыть в файловом менеджере
                    </button>
                    <button class="page-menu-item danger" onClick={() => void deleteDay(name)}>
                      Удалить заметку
                    </button>
                  </div>
                </>
              </Show>
            </h2>
            <Show when={displayedPage(name)} fallback={<div class="placeholder">…</div>}>
              {(page) => (
                <>
                  <BlockCollection
                    containerId={name}
                    blocks={tapeBlocks(page())}
                    onOpenPage={props.onOpenPage}
                    onChanged={() => onDayChanged(name)}
                    onStatusChange={(uuid, marker) => onStatusChange(name, uuid, marker)}
                    onDelete={(uuid) => onDelete(name, uuid)}
                    onNavigate={onBlockNavigate}
                    settings={props.settings}
                    onError={setError}
                  />
                  <Show
                    when={composerDay() === name}
                    fallback={
                      <Show when={tapeBlocks(page()).length === 0}>
                        <button
                          class="placeholder placeholder-btn"
                          title="Нажмите, чтобы добавить запись"
                          onClick={() => openComposer(name)}
                        >
                          В этот день записей нет
                        </button>
                      </Show>
                    }
                  >
                    <BlockComposer
                      page={name}
                      marker={composerKind()}
                      closeOnSave={calendarDraft()?.name === name}
                      onDraftChange={setComposerText}
                      onCreated={() => {
                        const draft = calendarDraft();
                        if (draft?.name === name) publishedDraft = draft;
                        props.onDayEdited?.(name);
                        return reload();
                      }}
                      onClose={() => closeComposer(name)}
                      onError={setError}
                    />
                  </Show>
                  <BacklinksPanel name={name} refreshKey={props.refreshKey} />
                </>
              )}
            </Show>
          </section>
        )}
      </For>
      <div class="tape-sentinel">
        {loading() ? "Загрузка…" : done() && days().length > 0 ? "Это все журналы" : ""}
      </div>
    </main>
  );
}

function BacklinksPanel(props: { name: string; refreshKey: number }): JSX.Element {
  const [links, setLinks] = createSignal<BacklinkDto[]>([]);
  const [open, setOpen] = createSignal(false);

  createEffect(() => {
    void backlinksRefreshToken(props.name, props.refreshKey);
    backlinksGet(props.name).then(setLinks).catch(() => setLinks([]));
  });

  return (
    <Show when={links().length > 0}>
      <div class="backlinks">
        <button class="backlinks-toggle" onClick={() => setOpen((v) => !v)}>
          <span class="caret">{open() ? "▾" : "▸"}</span>
          <span class="backlinks-title">Ссылки на эту страницу ({links().length})</span>
        </button>
        <Show when={open()}>
          <div class="backlinks-list">
            <For each={links()}>
              {(item) => (
                <div class="backlink">
                  <span class="backlink-from">{item.page}</span>
                  <span class="backlink-text">
                    <RichText text={item.text} />
                  </span>
                </div>
              )}
            </For>
          </div>
        </Show>
      </div>
    </Show>
  );
}
