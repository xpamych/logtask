import { For, Show, createSignal, onCleanup, onMount } from "solid-js";
import type { JSX } from "solid-js";
import type { GraphSummary, RecentGraph } from "~/lib/api";
import { pageDelete, pageRevealInFiles, pickGraphDir, recentGraphs, recentRemove } from "~/lib/api";
import {
  IconCalendar,
  IconFileText,
  IconSettings,
  IconTasks,
  IconX,
} from "~/components/icons";
import { SETTINGS_SECTIONS } from "./SettingsPage";
import { graphBaseName } from "~/lib/crossGraph";
import { localQueryText } from "~/lib/pageTree";
import { formatJournalName } from "~/lib/text";
import { menuFocusIndex } from "~/lib/menuNavigation";
import { MiniCalendar } from "./MiniCalendar";
import type { SettingsSection } from "./SettingsPage";

export function Sidebar(props: {
  summary: GraphSummary | null;
  /** активный пункт навигации */
  view: "journal" | "pages" | "page" | "tasks" | "graph" | "settings";
  /** активный раздел настроек (null — настройки закрыты) */
  settingsSection: SettingsSection | null;
  /** состояние автосохранения настроек: точка у пункта «Настройки» */
  saveState: "saved" | "dirty" | "error";
  saveError: string | null;
  favorites: string[];
  recentPages: string[];
  showCalendar: boolean;
  weekStart: 0 | 1;
  refreshKey: number;
  onOpenDay: (name: string) => void;
  onOpenPage: (name: string) => void;
  onRemoveRecentPage: (name: string) => void;
  onPageDeleted: (name: string) => void;
  onError: (message: string) => void;
  onShowJournal: () => void;
  onShowTasks: () => void;
  onShowAllPages: () => void;
  onShowGraph: () => void;
  onOpenSettings: (section: SettingsSection) => void;
  onOpenGraph: (path: string) => void;
  onCloseGraph: () => void;
}): JSX.Element {
  const [recents, setRecents] = createSignal<RecentGraph[]>([]);
  const [graphMenu, setGraphMenu] = createSignal(false);
  const [showFavorites, setShowFavorites] = createSignal(true);
  const [showRecent, setShowRecent] = createSignal(true);
  const [recentMenuName, setRecentMenuName] = createSignal("");
  const [recentMenuPosition, setRecentMenuPosition] = createSignal({ x: 0, y: 0 });
  let recentMenu!: HTMLDivElement;
  let recentMenuTrigger: HTMLButtonElement | null = null;

  const openRecentMenu = (name: string, x: number, y: number, trigger: HTMLButtonElement) => {
    recentMenuTrigger = trigger;
    setRecentMenuName(name);
    recentMenu.showPopover();
    const { width, height } = recentMenu.getBoundingClientRect();
    setRecentMenuPosition({
      x: Math.max(8, Math.min(x, window.innerWidth - width - 8)),
      y: Math.max(8, Math.min(y, window.innerHeight - height - 8)),
    });
  };
  const closeRecentMenu = (restoreFocus: boolean) => {
    recentMenu.hidePopover();
    if (restoreFocus) recentMenuTrigger?.focus();
  };

  onMount(() => {
    // Учитываем новое нажатие снаружи, чтобы отпускание правой кнопки,
    // открывшей меню, не закрывало его в WebKit.
    const dismissOutside = (event: PointerEvent) => {
      if (!event.composedPath().includes(recentMenu)) closeRecentMenu(false);
    };
    const dismissOnEscape = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || !recentMenu.matches(":popover-open")) return;
      event.preventDefault();
      event.stopImmediatePropagation();
      closeRecentMenu(true);
    };
    window.addEventListener("pointerdown", dismissOutside, true);
    window.addEventListener("keydown", dismissOnEscape, true);
    onCleanup(() => {
      window.removeEventListener("pointerdown", dismissOutside, true);
      window.removeEventListener("keydown", dismissOnEscape, true);
    });
  });

  const revealRecentPage = async () => {
    const name = recentMenuName();
    closeRecentMenu(true);
    try {
      await pageRevealInFiles(name);
    } catch (error) {
      props.onError(`Не удалось показать файл «${name}»: ${String(error)}`);
    }
  };

  const deleteRecentPage = async () => {
    const name = recentMenuName();
    const root = props.summary?.root;
    closeRecentMenu(true);
    if (!confirm(`Удалить страницу «${formatJournalName(name)}»? Файл Markdown будет удалён с диска.`)) return;
    try {
      await pageDelete(name);
      if (root === props.summary?.root) props.onPageDeleted(name);
    } catch (error) {
      props.onError(`Не удалось удалить страницу «${name}»: ${String(error)}`);
    }
  };

  const graphName = () => {
    const root = props.summary?.root;
    if (!root) return "Граф не выбран";
    return root.split("/").filter(Boolean).pop() ?? root;
  };

  const loadRecents = async () => {
    try {
      setRecents(await recentGraphs());
    } catch {
      setRecents([]);
    }
  };
  void loadRecents();

  const toggleGraphMenu = () => {
    // при открытии обновляем список — вдруг графы добавлялись снаружи
    if (!graphMenu()) void loadRecents();
    setGraphMenu((v) => !v);
  };

  const addGraph = async () => {
    setGraphMenu(false);
    const path = await pickGraphDir();
    if (path) props.onOpenGraph(path);
  };

  const switchGraph = (path: string) => {
    setGraphMenu(false);
    if (path !== props.summary?.root) props.onOpenGraph(path);
  };

  const removeGraph = async (path: string) => {
    await recentRemove(path);
    setRecents((list) => list.filter((g) => g.path !== path));
    // удалили текущий граф — закрываем его и уходим на экран приветствия
    if (path === props.summary?.root) props.onCloseGraph();
  };

  return (
    <aside class="sidebar">
      <div class="sidebar-graph">
        <button
          class="graph-switch"
          title={props.summary?.root ?? "граф не выбран"}
          onClick={toggleGraphMenu}
        >
          <span class="graph-switch-name">{graphName()}</span>
          <span class="caret">{graphMenu() ? "▴" : "▾"}</span>
        </button>
      </div>

      <Show when={graphMenu()}>
        <div class="menu-backdrop" onClick={() => setGraphMenu(false)} />
        <div class="graph-menu">
          <button class="graph-menu-item graph-menu-add" onClick={addGraph}>
            ＋ Добавить граф…
          </button>
          <Show when={recents().length > 0}>
            <div class="graph-menu-sep" />
            <For each={recents()}>
              {(g) => (
                <div
                  class="graph-menu-row"
                  classList={{ current: g.path === props.summary?.root }}
                >
                  <button
                    class="graph-menu-item"
                    title={g.path}
                    onClick={() => switchGraph(g.path)}
                  >
                    {g.path.split("/").filter(Boolean).pop() ?? g.path}
                  </button>
                  <button
                    class="graph-menu-remove"
                    title={`Убрать из списка: ${g.path}`}
                    onClick={() => void removeGraph(g.path)}
                  >
                    <IconX size={12} />
                  </button>
                </div>
              )}
            </For>
          </Show>
        </div>
      </Show>

      <Show when={props.showCalendar}>
        <MiniCalendar weekStart={props.weekStart} refreshKey={props.refreshKey} onSelect={props.onOpenDay} />
      </Show>

      <nav class="sidebar-section">
        <div class="sidebar-title">Навигация</div>
        <div class="nav-list">
          <button
            class="nav-item"
            classList={{ active: props.view === "journal" }}
            onClick={props.onShowJournal}
          >
            <IconCalendar /> Журналы
          </button>
          <button
            class="nav-item"
            classList={{ active: props.view === "tasks" }}
            onClick={props.onShowTasks}
          >
            <IconTasks /> Задачи
          </button>
          <button
            class="nav-item"
            classList={{ active: props.view === "pages" }}
            onClick={props.onShowAllPages}
          >
            <IconFileText /> Все страницы
          </button>
          <button
            class="nav-item"
            classList={{ active: props.view === "graph" }}
            onClick={props.onShowGraph}
          >
            <span aria-hidden="true">◉</span> Граф
          </button>
          <button
            class="nav-item nav-settings"
            classList={{ active: props.view === "settings" }}
            onClick={() => props.onOpenSettings("general")}
          >
            <IconSettings /> Настройки
            <span
              class="save-dot"
              classList={{
                saved: props.saveState === "saved",
                dirty: props.saveState === "dirty",
                error: props.saveState === "error",
              }}
              title={
                props.saveState === "error"
                  ? `Ошибка сохранения: ${props.saveError ?? ""}`
                  : props.saveState === "dirty"
                    ? "Сохранение…"
                    : "Настройки сохранены"
              }
            />
          </button>
          <Show when={props.view === "settings" && props.settingsSection}>
            {(sec) => (
              <div class="nav-sublist">
                <For each={SETTINGS_SECTIONS}>
                  {(s) => (
                    <button
                      class="nav-item nav-subitem"
                      classList={{ active: sec() === s.id }}
                      onClick={() => props.onOpenSettings(s.id)}
                    >
                      {s.label}
                    </button>
                  )}
                </For>
              </div>
            )}
          </Show>
        </div>
      </nav>

      <Show when={props.favorites.length > 0}>
        <nav class="sidebar-section">
          <button class="sidebar-collapse" onClick={() => setShowFavorites((v) => !v)}>
            <span class="sidebar-title">Избранное</span>
            <span class="caret">{showFavorites() ? "▾" : "▸"}</span>
          </button>
          <Show when={showFavorites()}>
            <div class="scroll-list">
              <For each={props.favorites}>
                {(name) => (
                  <button class="page-item" onClick={() => props.onOpenPage(name)}>
                    {name}
                  </button>
                )}
              </For>
            </div>
          </Show>
        </nav>
      </Show>

      <Show when={props.recentPages.length > 0}>
        <nav class="sidebar-section">
          <button class="sidebar-collapse" onClick={() => setShowRecent((v) => !v)}>
            <span class="sidebar-title">Недавнее</span>
            <span class="caret">{showRecent() ? "▾" : "▸"}</span>
          </button>
          <Show when={showRecent()}>
            <div class="scroll-list">
              <For each={props.recentPages}>
                {(name) => {
                  const journal = /^\d{4}_\d{2}_\d{2}$/.test(name);
                  return (
                    <div class="recent-page-row" onContextMenu={(event) => {
                      event.preventDefault();
                      const trigger = event.currentTarget.querySelector<HTMLButtonElement>(".page-item");
                      if (trigger) openRecentMenu(name, event.clientX, event.clientY, trigger);
                    }}>
                      <button
                        class="page-item"
                        title={name}
                        onClick={() => journal ? props.onOpenDay(name) : props.onOpenPage(name)}
                        onKeyDown={(event) => {
                          if (event.key !== "ContextMenu" && !(event.shiftKey && event.key === "F10")) return;
                          event.preventDefault();
                          const rect = event.currentTarget.getBoundingClientRect();
                          openRecentMenu(name, rect.left, rect.bottom, event.currentTarget);
                        }}
                      >
                        {journal ? formatJournalName(name) : localQueryText(name, graphBaseName(props.summary?.root ?? ""))}
                      </button>
                      <button
                        class="graph-menu-remove"
                        aria-label={`Убрать ${name} из недавних`}
                        title="Убрать из недавнего"
                        onClick={() => props.onRemoveRecentPage(name)}
                      >
                        <IconX size={12} />
                      </button>
                    </div>
                  );
                }}
              </For>
            </div>
          </Show>
        </nav>
      </Show>
      <div
        ref={recentMenu}
        popover="manual"
        class="block-menu ctx-menu page-menu recent-page-menu print-hidden"
        aria-label={`Действия со страницей «${recentMenuName()}»`}
        style={{ left: `${recentMenuPosition().x}px`, top: `${recentMenuPosition().y}px` }}
        onContextMenu={(event) => event.preventDefault()}
        onKeyDown={(event) => {
          if (event.key === "Tab") {
            closeRecentMenu(false);
            recentMenuTrigger?.focus();
            return;
          }
          const items = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement>("button:not(:disabled)"));
          const next = menuFocusIndex(event.key, items.indexOf(document.activeElement as HTMLButtonElement), items.length);
          if (next === null) return;
          event.preventDefault();
          event.stopPropagation();
          items[next]?.focus();
        }}
      >
        <button type="button" class="page-menu-item" autofocus onClick={() => void revealRecentPage()}>
          Открыть в проводнике
        </button>
        <button type="button" class="page-menu-item danger" onClick={() => void deleteRecentPage()}>
          Удалить страницу
        </button>
      </div>
    </aside>
  );
}
