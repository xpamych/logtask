import type { Component } from "solid-js";
import { Show, createEffect, createSignal, onCleanup, onMount } from "solid-js";
import type { GraphSummary, Settings } from "~/lib/api";
import {
  graphClose,
  graphCreate,
  graphLoad,
  graphNeedsScaffold,
  graphSummary,
  integrationsSync,
  logFrontend,
  pageList,
  pickGraphDir,
  recentGraphs,
  settingsGet,
  editRedo,
  editUndo,
  settingsSave,
  trayReady,
  visualGraphLayoutSave,
} from "~/lib/api";
import { AllPages } from "~/components/AllPages";
import { CommandPalette } from "~/components/CommandPalette";
import type { PaletteCommand } from "~/components/CommandPalette";
import { Contents } from "~/components/Contents";
import { JournalTape } from "~/components/JournalTape";
import { PageView } from "~/components/PageView";
import PanelResizer from "~/components/PanelResizer";
import { SettingsPage } from "~/components/SettingsPage";
import type { SettingsSection } from "~/components/SettingsPage";
import { ShortcutHelp } from "~/components/ShortcutHelp";
import { Sidebar } from "~/components/Sidebar";
import { TasksPage } from "~/components/TasksPage";
import { Topbar } from "~/components/Topbar";
import Welcome from "~/components/Welcome";
import { DEFAULT_GRAPH_VIEW_SETTINGS } from "~/lib/graph/defaults";
import { migrateGraphSettings } from "~/lib/graph/graphSettings";
import { GraphView } from "~/components/graph/GraphView";
import { GraphSettings } from "~/components/graph/GraphSettings";
import { LocalGraph } from "~/components/graph/LocalGraph";
import { todayJournalName } from "~/lib/text";
import { COMMAND_DEFINITIONS, pageActionAvailable } from "~/lib/commands";
import { activeModalContext, pushModalContext } from "~/lib/modalState";
import { commandForContext, effectiveShortcuts, formatShortcut, normalizeShortcut, shouldHandleGlobalShortcut } from "~/lib/shortcuts";
import { homeViewFromSetting } from "~/lib/homeView";
import type { MobilePanel } from "~/lib/mobilePanels";
import { centerGridColumn, mobilePanelAfterNavigation, mobilePanelAfterToggle, panelVisible } from "~/lib/mobilePanels";
import { isGraphNotChosen, loadGraphBootstrap } from "~/lib/startup";
import { selectedTaskUuid } from "~/lib/taskNavigation";
import { SettingsWriteQueue } from "~/lib/settingsQueue";
import { canonicalRenameTarget, graphBaseName, resolveCrossGraphTarget } from "~/lib/crossGraph";
import { pushRecentPage } from "~/lib/recentPages";

const RECENT_PAGES_KEY = "logtask:recentPages";

const DEFAULT_SETTINGS: Settings = {
  theme: "system",
  fontScale: 1.0,
  weekStart: 1,
  kanbanLimit: 50,
  sidebarWidth: 240,
  taskpanelWidth: 320,
  favorites: [],
  systemTitlebar: false,
  closeToTray: true,
  showCalendar: true,
  homeView: "journal",
  editorMode: "live",
  statuses: [
    { marker: "LATER", label: "Бэклог", color: "#888888", visible: true, shortcut: null },
    { marker: "TODO", label: "К выполнению", color: "#09bec8", visible: true, shortcut: null },
    { marker: "DOING", label: "В работе", color: "#ff9800", visible: true, shortcut: null },
    { marker: "REVIEW", label: "На проверке", color: "#9b59b6", visible: true, shortcut: null },
    { marker: "DONE", label: "Выполнено", color: "#4caf50", visible: true, shortcut: null },
    { marker: "CANCELED", label: "Отменено", color: "#f44336", visible: true, shortcut: null },
  ],
  integrations: { sources: [] },
  graphView: DEFAULT_GRAPH_VIEW_SETTINGS,
  shortcuts: {},
};

function loadRecentPages(root = "", pages: string[] = []): string[] {
  try {
    const scopedKey = root ? `${RECENT_PAGES_KEY}:${root}` : RECENT_PAGES_KEY;
    const raw = localStorage.getItem(scopedKey) ?? (root ? localStorage.getItem(RECENT_PAGES_KEY) : null);
    const parsed: unknown = raw ? JSON.parse(raw) : [];
    if (!Array.isArray(parsed)) return [];
    const graphName = graphBaseName(root);
    return parsed.filter((page): page is string => typeof page === "string").map((page) => {
      if (!root || pages.includes(page)) return page;
      const canonical = `${graphName}/${page}`;
      return pages.includes(canonical) ? canonical : page;
    });
  } catch {
    return [];
  }
}

function loadRightTab(): "toc" | "local" | "graphSettings" {
  try {
    const value = localStorage.getItem("logtask:rightTab");
    return value === "local" || value === "graphSettings" ? value : "toc";
  } catch {
    return "toc";
  }
}

/** свёрнутость боковых панелей между запусками (localStorage) */
function loadCollapsed(key: string): boolean {
  try {
    return localStorage.getItem(key) === "1";
  } catch {
    return false;
  }
}

function saveCollapsed(key: string, v: boolean) {
  try {
    localStorage.setItem(key, v ? "1" : "0");
  } catch {
    /* игнорируем */
  }
}

const App: Component = () => {
  const [summary, setSummary] = createSignal<GraphSummary | null>(null);
  const [starting, setStarting] = createSignal(true);
  const [pages, setPages] = createSignal<string[]>([]);
  const [error, setError] = createSignal<string | null>(null);
  const [refreshKey, setRefreshKey] = createSignal(0);
  const [current, setCurrent] = createSignal<string | null>(null);
  const [focusUuid, setFocusUuid] = createSignal<string | null>(null);
  const [showAllPages, setShowAllPages] = createSignal(false);
  const [showTasks, setShowTasks] = createSignal(false);
  const [showGraph, setShowGraph] = createSignal(false);
  const [rightTab, setRightTab] = createSignal<"toc" | "local" | "graphSettings">(loadRightTab());
  const [graphFocusId, setGraphFocusId] = createSignal<string | undefined>();
  const [layoutResetKey, setLayoutResetKey] = createSignal(0);
  const [settings, setSettings] = createSignal<Settings>(DEFAULT_SETTINGS);
  const [settingsSection, setSettingsSection] = createSignal<SettingsSection | null>(null);
  const [paletteMode, setPaletteMode] = createSignal<"commands" | "pages" | null>(null);
  const [helpOpen, setHelpOpen] = createSignal(false);
  const [sidebarW, setSidebarW] = createSignal(DEFAULT_SETTINGS.sidebarWidth);
  const [panelW, setPanelW] = createSignal(DEFAULT_SETTINGS.taskpanelWidth);
  const [sidebarCollapsed, setSidebarCollapsed] = createSignal(loadCollapsed("logtask:sidebarCollapsed"));
  const [panelCollapsed, setPanelCollapsed] = createSignal(loadCollapsed("logtask:panelCollapsed"));
  const [mobileLayout, setMobileLayout] = createSignal(window.matchMedia("(max-width: 768px)").matches);
  const [mobilePanel, setMobilePanel] = createSignal<MobilePanel | null>(null);
  const [recentPages, setRecentPages] = createSignal<string[]>(loadRecentPages());
  // граф явно закрыт пользователем — показываем экран приветствия
  const [graphClosed, setGraphClosed] = createSignal(false);

  const [syncing, setSyncing] = createSignal(false);
  const [toast, setToast] = createSignal<string | null>(null);
  let toastTimer: ReturnType<typeof setTimeout> | undefined;

  // автосохранение настроек: точка-индикатор в сайдбаре
  const [saveState, setSaveState] = createSignal<"saved" | "dirty" | "error">("saved");
  const [saveError, setSaveError] = createSignal<string | null>(null);
  let latestSaveRequest = 0;
  const settingsWriter = new SettingsWriteQueue<Settings>(
    async (next, root) => settingsSave(next, root),
    (sequence, error) => {
      if (sequence !== latestSaveRequest) return;
      if (error) {
        setSaveState("error");
        setSaveError(String(error));
      } else {
        setSaveState("saved");
      }
    },
  );

  // изменения со страницы настроек: мгновенно в сигнал (тема/шрифт
  // применяются сразу), на диск — сразу или с дебаунсом 400 мс
  const saveSettingsAuto = (s: Settings, opts?: { immediate?: boolean }) => {
    setSettings(s);
    setSaveState("dirty");
    setSaveError(null);
    const root = summary()?.root;
    if (!root) {
      setSaveState("error");
      setSaveError("граф не загружен");
      return;
    }
    latestSaveRequest = opts?.immediate
      ? settingsWriter.enqueue(root, s)
      : settingsWriter.schedule(root, s, 400);
  };

  const showToast = (text: string) => {
    setToast(text);
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => setToast(null), 6000);
  };

  const runSync = async () => {
    setSyncing(true);
    manualSync = true;
    try {
      const reports = await integrationsSync();
      const errors = reports.filter((r) => r.error);
      if (reports.length === 0) {
        showToast("Интеграции не настроены — добавьте источник в настройках");
      } else if (errors.length > 0) {
        showToast(`Синхронизация: ошибки в ${errors.map((r) => r.source).join(", ")}`);
      } else {
        const added = reports.reduce((n, r) => n + r.added, 0);
        const updated = reports.reduce((n, r) => n + r.updated, 0);
        showToast(`Синхронизировано: новых ${added}, обновлено ${updated}`);
      }
    } catch (e) {
      showToast(`Синхронизация не удалась: ${e}`);
    } finally {
      manualSync = false;
      setSyncing(false);
    }
  };

  const applySettings = (s: Settings) => {
    setSettings({ ...s, graphView: migrateGraphSettings(s.graphView) });
    setSidebarW(s.sidebarWidth);
    setPanelW(s.taskpanelWidth);
  };

  // сохраняем ширины панелей после отпускания ручки
  const commitWidths = () => {
    const s = { ...settings(), sidebarWidth: sidebarW(), taskpanelWidth: panelW() };
    saveSettingsAuto(s, { immediate: true });
  };

  // история навигации для кнопок назад/вперёд/домой
  type View =
    | { kind: "journal" }
    | { kind: "tasks" }
    | { kind: "pages" }
    | { kind: "graph" }
    | { kind: "settings"; section: SettingsSection }
    | { kind: "page"; name: string };

  const currentView = (): View =>
    settingsSection()
      ? { kind: "settings", section: settingsSection()! }
      : current()
        ? { kind: "page", name: current()! }
        : showGraph()
          ? { kind: "graph" }
          : showTasks()
            ? { kind: "tasks" }
            : showAllPages()
              ? { kind: "pages" }
              : { kind: "journal" };

  const [backStack, setBackStack] = createSignal<View[]>([]);
  const [fwdStack, setFwdStack] = createSignal<View[]>([]);

  const applyView = (v: View) => {
    setMobilePanel((current) => mobilePanelAfterNavigation(current, true));
    setFocusUuid(null);
    setSettingsSection(v.kind === "settings" ? v.section : null);
    setCurrent(v.kind === "page" ? v.name : null);
    setShowTasks(v.kind === "tasks");
    setShowAllPages(v.kind === "pages");
    setShowGraph(v.kind === "graph");
  };

  const navigate = (v: View, preserveRight = false) => {
    setMobilePanel((current) => mobilePanelAfterNavigation(current, preserveRight));
    const cur = currentView();
    if (JSON.stringify(cur) !== JSON.stringify(v)) {
      setBackStack((s) => [...s.slice(-49), cur]);
      setFwdStack([]);
    }
    applyView(v);
  };

  const goBack = () => {
    const stack = backStack();
    if (stack.length === 0) return;
    const prev = stack[stack.length - 1];
    setBackStack(stack.slice(0, -1));
    setFwdStack((s) => [...s, currentView()]);
    applyView(prev);
  };

  const goForward = () => {
    const stack = fwdStack();
    if (stack.length === 0) return;
    const next = stack[stack.length - 1];
    setFwdStack(stack.slice(0, -1));
    setBackStack((s) => [...s, currentView()]);
    applyView(next);
  };

  // боковые кнопки мыши: «назад» (3) / «вперёд» (4) — навигация по истории видов
  onMount(() => {
    const onMouseNav = (e: MouseEvent) => {
      if (e.button === 3) {
        e.preventDefault();
        goBack();
      } else if (e.button === 4) {
        e.preventDefault();
        goForward();
      }
    };
    window.addEventListener("mousedown", onMouseNav);
    onCleanup(() => window.removeEventListener("mousedown", onMouseNav));
  });

  onMount(() => {
    // Ctrl+Q — выход из приложения (linux-конвенция);
    // e.code, а не e.key — работает и в русской раскладке
    const onQuit = (e: KeyboardEvent) => {
      if (e.code === "KeyQ" && e.ctrlKey && !e.shiftKey && !e.altKey && !e.metaKey) {
        e.preventDefault();
        void import("@tauri-apps/api/app").then(({ exit }) => exit(0));
      }
    };
    window.addEventListener("keydown", onQuit);
    onCleanup(() => window.removeEventListener("keydown", onQuit));
  });

  onMount(() => {
    const onUndo = (event: KeyboardEvent) => {
      if (!(event.ctrlKey || event.metaKey) || event.code !== "KeyZ" || event.isComposing) return;
      if ((event.target as Element | null)?.closest?.(".cm-editor, input, textarea, [contenteditable=true]")) return;
      event.preventDefault();
      event.stopImmediatePropagation();
      void (event.shiftKey ? editRedo() : editUndo()).then((changed) => {
        if (!changed) showToast("Нет операций для отмены");
      }).catch((error) => showToast(String(error)));
    };
    window.addEventListener("keydown", onUndo, true);
    onCleanup(() => window.removeEventListener("keydown", onUndo, true));
  });

  onMount(() => {
    const media = window.matchMedia("(max-width: 768px)");
    const onMediaChange = (event: MediaQueryListEvent) => {
      setMobileLayout(event.matches);
      setMobilePanel(null);
    };
    const onEscape = (event: KeyboardEvent) => {
      if (event.key === "Escape") setMobilePanel(null);
    };
    media.addEventListener("change", onMediaChange);
    window.addEventListener("keydown", onEscape);
    onCleanup(() => {
      media.removeEventListener("change", onMediaChange);
      window.removeEventListener("keydown", onEscape);
    });
  });

  const saveRecentPages = (list: string[]) => {
    const root = summary()?.root;
    if (root) localStorage.setItem(`${RECENT_PAGES_KEY}:${root}`, JSON.stringify(list));
  };
  const rememberRecentPage = (name: string) => {
    const list = pushRecentPage(recentPages(), name);
    setRecentPages(list);
    saveRecentPages(list);
  };
  const openPageLocal = (name: string, uuid?: string, preserveRight = false) => {
    navigate({ kind: "page", name }, preserveRight);
    setFocusUuid(uuid ?? null);
    rememberRecentPage(name);
  };
  const openPage = async (name: string, uuid?: string, preserveRight = false) => {
    if (!name) return;
    const root = summary()?.root ?? "";
    let resolution = resolveCrossGraphTarget(name, root, pages(), []);
    if (resolution.kind === "unknown") {
      resolution = resolveCrossGraphTarget(name, root, pages(), await recentGraphs());
    }
    if (resolution.kind === "local") {
      openPageLocal(name, uuid, preserveRight);
    } else if (resolution.kind === "switch") {
      await openGraph(resolution.path, resolution.name);
    } else if (resolution.kind === "ambiguous") {
      showToast(`Несколько графов называются «${resolution.graphName}» — переход неоднозначен`);
    } else {
      const selected = await pickGraphDir(`Выбрать граф «${resolution.graphName}»`);
      if (!selected) return;
      if (graphBaseName(selected) !== resolution.graphName) {
        showToast(`Выбранный граф должен называться «${resolution.graphName}»`);
        return;
      }
      await openGraph(selected, resolution.name);
    }
  };

  const removeRecentPage = (name: string) => {
    const list = recentPages().filter((page) => page !== name);
    setRecentPages(list);
    saveRecentPages(list);
  };

  const showJournalDay = (name: string) => {
    navigate({ kind: "journal" });
    queueMicrotask(() => void journalTapeRef?.openDay(name));
  };

  const showJournal = () => showJournalDay(todayJournalName());

  const showTasksPage = () => navigate({ kind: "tasks" });

  const showAllPagesView = () => navigate({ kind: "pages" });

  const showGraphView = (id?: string, preserveRight = false) => {
    setGraphFocusId(id);
    setRightTab("graphSettings");
    navigate({ kind: "graph" }, preserveRight);
  };

  const showSettingsView = (section: SettingsSection) =>
    navigate({ kind: "settings", section });

  const pageCommandsAvailable = () => pageActionAvailable({
    current: current(),
    settings: settingsSection() !== null,
    graph: showGraph(),
    tasks: showTasks(),
    pages: showAllPages(),
  });

  const runGlobalCommand = (id: string) => {
    if ((id === "exportHtml" || id === "printPage" || id === "toggleEditorMode") && !pageCommandsAvailable()) return;
    if ((id === "newTask" || id === "today") && (starting() || !summary()?.root)) {
      showToast("Сначала выберите или дождитесь загрузки графа");
      return;
    }
    switch (id) {
      case "palette":
        setPaletteMode((mode) => (mode === "commands" ? null : "commands"));
        break;
      case "quickPage":
        setPaletteMode("pages");
        break;
      case "search":
        document.querySelector<HTMLInputElement>(".topbar-search input")?.focus();
        break;
      case "newTask":
        showJournal();
        window.setTimeout(() => window.dispatchEvent(new Event("logtask:new-task")), 0);
        break;
      case "today":
        showJournal();
        break;
      case "settings":
        showSettingsView("general");
        break;
      case "help":
        setHelpOpen((open) => !open);
        break;
      case "exportHtml":
        void (current() ? pageViewRef : journalTapeRef)?.exportHtml();
        break;
      case "printPage":
        window.print();
        break;
      case "toggleEditorMode":
        saveSettingsAuto({ ...settings(), editorMode: settings().editorMode === "live" ? "source" : "live" }, { immediate: true });
        break;
    }
  };

  const paletteCommands = (): PaletteCommand[] => {
    const effective = effectiveShortcuts(settings().shortcuts);
    if (paletteMode() === "pages") {
      return pages().map((name) => ({
        id: `page:${name}`,
        label: name,
        shortcut: null,
        enabled: true,
        run: () => openPage(name),
      }));
    }
    const globalCommands = COMMAND_DEFINITIONS.filter((command) => command.context === "global").map(
      (command) => ({
        id: command.id,
        label: command.label,
        shortcut: formatShortcut(effective[command.id], navigator.platform.includes("Mac")),
        enabled: !["exportHtml", "printPage", "toggleEditorMode"].includes(command.id)
          ? true
          : pageCommandsAvailable(),
        run: () => runGlobalCommand(command.id),
      }),
    );
    if (!showTasks() || !selectedTaskUuid()) return globalCommands;
    const taskCommands = COMMAND_DEFINITIONS.filter((command) => command.context === "taskList").map(
      (command) => ({
        id: command.id,
        label: command.label,
        shortcut: formatShortcut(effective[command.id], navigator.platform.includes("Mac")),
        enabled: true,
        run: () => queueMicrotask(() =>
          window.dispatchEvent(new CustomEvent("logtask:task-command", { detail: command.id })),
        ),
      }),
    );
    return [...globalCommands, ...taskCommands];
  };

  createEffect(() => {
    const context = paletteMode() ? "palette" : helpOpen() ? "help" : null;
    if (!context) return;
    const close = pushModalContext(context);
    onCleanup(close);
  });

  onMount(() => {
    const isMac = navigator.platform.includes("Mac");
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.isComposing) return;
      const shortcut = normalizeShortcut(e, isMac);
      if (!shortcut || !shouldHandleGlobalShortcut(e.target, shortcut)) return;
      const effective = effectiveShortcuts(settings().shortcuts);
      const id = commandForContext(shortcut, effective, "global");
      if (!id) return;
      if (activeModalContext() && !(activeModalContext() === "palette" && id === "palette")) return;
      e.preventDefault();
      runGlobalCommand(id);
    };
    window.addEventListener("keydown", onKeyDown);
    onCleanup(() => window.removeEventListener("keydown", onKeyDown));
  });

  // Стартовый вид при открытии графа.
  const homeViewOf = (s: Settings): View => homeViewFromSetting(s.homeView);

  const showHome = showJournal;

  const toggleFavorite = (name: string) => {
    const s = settings();
    const favorites = s.favorites.includes(name)
      ? s.favorites.filter((f) => f !== name)
      : [...s.favorites, name];
    const next = { ...s, favorites };
    setSettings(next);
    saveSettingsAuto(next, { immediate: true });
  };

  // страница переименована: подменяем имя в избранном и недавних,
  // навигируем на новое имя (индекс уже обновлён — придёт graph-changed)
  const renameCurrentPage = (newName: string) => {
    const old = current();
    if (!old) return;
    newName = canonicalRenameTarget(summary()?.root ?? "", newName);
    const s = settings();
    if (s.favorites.includes(old)) {
      const favorites = s.favorites.map((f) => (f === old ? newName : f));
      const next = { ...s, favorites };
      setSettings(next);
      saveSettingsAuto(next, { immediate: true });
    }
    if (recentPages().includes(old)) {
      const rec = recentPages().map((r) => (r === old ? newName : r));
      setRecentPages(rec);
      saveRecentPages(rec);
    }
    openPage(newName);
  };

  const forgetDeletedPage = (old: string) => {
    const s = settings();
    if (s.favorites.includes(old)) {
      const next = { ...s, favorites: s.favorites.filter((f) => f !== old) };
      setSettings(next);
      saveSettingsAuto(next, { immediate: true });
    }
    if (recentPages().includes(old)) {
      removeRecentPage(old);
    }
    if (current() === old) navigate(homeViewOf(settings()));
  };

  const deleteCurrentPage = () => {
    const old = current();
    if (!old) return;
    forgetDeletedPage(old);
  };

  // активный пункт навигации сайдбара
  const navView = (): "journal" | "pages" | "page" | "tasks" | "graph" | "settings" =>
    settingsSection()
      ? "settings"
      : current()
        ? "page"
        : showGraph()
          ? "graph"
          : showTasks()
            ? "tasks"
            : showAllPages()
              ? "pages"
              : "journal";

  onMount(async () => {
    try {
      const { summary, pages, settings } = await loadGraphBootstrap(graphLoad, pageList, settingsGet);
      setSummary(summary);
      settingsWriter.setGraph(summary.root ?? "");
      setPages(pages);
      setRecentPages(loadRecentPages(summary.root ?? "", pages));
      applySettings(settings);
      // стартовый вид — домашняя страница из настроек
      applyView(homeViewOf(settings));
      void listenGraphChanged();
      void listenSyncEvents();
    } catch (e) {
      setError(String(e));
      void logFrontend(`bootstrap: ${String(e)}`);
    } finally {
      setStarting(false);
    }
  });

  createEffect(() => {
    try {
      localStorage.setItem("logtask:rightTab", rightTab());
    } catch {
      // Активная вкладка не влияет на данные графа.
    }
  });

  // тема: system — следуем ОС и переключаемся на лету
  const systemDark =
    typeof window.matchMedia === "function"
      ? window.matchMedia("(prefers-color-scheme: dark)")
      : null;
  const [osDark, setOsDark] = createSignal(systemDark?.matches ?? true);
  onMount(() => {
    if (!systemDark) return;
    const onChange = (e: MediaQueryListEvent) => setOsDark(e.matches);
    systemDark.addEventListener("change", onChange);
    onCleanup(() => systemDark.removeEventListener("change", onChange));
  });

  // применяем тему и масштаб шрифта
  createEffect(() => {
    const s = settings();
    const dark = s.theme === "system" ? osDark() : s.theme !== "light";
    document.body.classList.toggle("theme-light", !dark);
    document.body.classList.toggle("theme-dark", dark);
    document.documentElement.style.fontSize = `${s.fontScale * 14}px`;
  });

  // системная рамка окна вкл/выкл (применяется на лету)
  createEffect(() => {
    const sys = settings().systemTitlebar;
    void (async () => {
      try {
        const { getCurrentWindow } = await import("@tauri-apps/api/window");
        await getCurrentWindow().setDecorations(sys);
      } catch {
        // фронт вне Tauri — рамкой управляет браузер
      }
    })();
  });

  let unlistenGraph: (() => void) | undefined;
  const unlistenSync: (() => void)[] = [];
  const unlistenTray: (() => void)[] = [];
  onCleanup(() => {
    unlistenGraph?.();
    unlistenSync.forEach((u) => u());
    unlistenTray.forEach((u) => u());
  });

  const listenTrayEvents = async () => {
    try {
      const { listen } = await import("@tauri-apps/api/event");
      unlistenTray.push(await listen("tray-today", () => runGlobalCommand("today")));
      unlistenTray.push(await listen("tray-new-task", () => runGlobalCommand("newTask")));
      for (const event of await trayReady()) {
        runGlobalCommand(event === "tray-today" ? "today" : "newTask");
      }
    } catch (e) {
      console.warn("события трея не подключены:", e);
    }
  };
  onMount(() => void listenTrayEvents());

  const listenGraphChanged = async () => {
    try {
      const { listen } = await import("@tauri-apps/api/event");
      unlistenGraph = await listen("graph-changed", () => {
        setRefreshKey((k) => k + 1);
        void graphSummary()
          .then(async (s) => {
            setSummary(s);
            setPages(await pageList());
          })
          .catch((e) => console.error("graph-changed: не обновить сводку:", e));
      });
    } catch (e) {
      // фронт запущен вне Tauri (npm run dev) — live-обновления недоступны
      console.warn("слушатель graph-changed не подключён:", e);
    }
  };

  // фоновые синки интеграций (по интервалу/при открытии графа) — прогресс и ошибки
  // ручной синк (кнопка ⟳) сам показывает итог — его события не дублируем
  let manualSync = false;
  const listenSyncEvents = async () => {
    try {
      const { listen } = await import("@tauri-apps/api/event");
      unlistenSync.push(await listen("sync-started", () => setSyncing(true)));
      unlistenSync.push(
        await listen<{ source: string; error?: string }>(
          "sync-finished",
          (e) => {
            setSyncing(false);
            if (!manualSync && e.payload.error) {
              showToast(`Синхронизация «${e.payload.source}»: ${e.payload.error}`);
            }
          },
        ),
      );
    } catch {
      /* вне Tauri */
    }
  };

  const openGraph = async (path: string, pendingPage?: string) => {
    setError(null);
    setStarting(true);
    try {
      // папка без journals/ и pages/ — предлагаем создать граф с нуля
      if (await graphNeedsScaffold(path)) {
        const ok = confirm(
          `В папке «${path}» нет journals/ и pages/.\nСоздать здесь новый граф?`,
        );
        if (!ok) return;
        await graphCreate(path);
      }
      const { summary, pages, settings } = await loadGraphBootstrap(() => graphLoad(path), pageList, settingsGet);
      setSummary(summary);
      settingsWriter.setGraph(summary.root ?? "");
      setGraphClosed(false);
      setBackStack([]);
      setFwdStack([]);
      applySettings(settings);
      // стартовый вид графа — домашняя страница из настроек
      applyView(homeViewOf(settings));
      setPages(pages);
      setRecentPages(loadRecentPages(summary.root ?? "", pages));
      if (pendingPage) openPageLocal(pendingPage);
      setRefreshKey((k) => k + 1);
    } catch (e) {
      setError(String(e));
    } finally {
      setStarting(false);
    }
  };

  // закрыть текущий граф: выгружаем в Rust и возвращаемся на экран приветствия
  const closeGraph = async () => {
    try {
      await graphClose();
    } catch (e) {
      console.error("graph close:", e);
    }
    settingsWriter.setGraph("");
    setSummary(null);
    setPages([]);
    setCurrent(null);
    setShowAllPages(false);
    setShowTasks(false);
    setBackStack([]);
    setFwdStack([]);
    setError(null);
    setGraphClosed(true);
  };

  // первый запуск: граф не выбран — показываем приветственный экран
  const graphNotChosen = () => isGraphNotChosen(summary(), graphClosed(), error());

  const pickGraph = async () => {
    const path = await pickGraphDir();
    if (path) await openGraph(path);
  };

  // новый граф с нуля: выбор папки → scaffold (journals/ + pages/) → открытие
  const createGraph = async () => {
    const path = await pickGraphDir("Выбрать папку для нового графа");
    if (!path) return;
    setError(null);
    try {
      await graphCreate(path);
    } catch (e) {
      setError(String(e));
      return;
    }
    await openGraph(path);
  };

  const gridCols = () =>
    mobileLayout()
      ? "1fr"
      : `${sidebarCollapsed() ? 0 : sidebarW()}px ${sidebarCollapsed() ? 0 : 5}px 1fr ` +
        `${panelCollapsed() ? 0 : 5}px ${panelCollapsed() ? 0 : panelW()}px`;

  let journalTapeRef: {
    openDay: (name: string) => Promise<void>;
    exportHtml: () => Promise<void>;
  } | undefined;
  let pageViewRef: { exportHtml: () => Promise<void> } | undefined;

  return (
    <Show when={!starting()} fallback={<div class="placeholder">Загрузка графа…</div>}>
      <Show when={!graphNotChosen()} fallback={<Welcome onPick={pickGraph} onCreate={createGraph} />}>
        <div
          class="shell"
          classList={{
            mobile: mobileLayout(),
            "mobile-open-left": mobileLayout() && mobilePanel() === "left",
            "mobile-open-right": mobileLayout() && mobilePanel() === "right",
          }}
        >
        <Topbar
          onOpenPage={openPage}
          sidebarCollapsed={mobileLayout() ? mobilePanel() !== "left" : sidebarCollapsed()}
          panelCollapsed={mobileLayout() ? mobilePanel() !== "right" : panelCollapsed()}
          onToggleSidebar={() => {
            if (mobileLayout()) {
              setMobilePanel(mobilePanelAfterToggle(mobilePanel(), "left"));
              return;
            }
            setSidebarCollapsed((v) => {
              saveCollapsed("logtask:sidebarCollapsed", !v);
              return !v;
            });
          }}
          onTogglePanel={() => {
            if (mobileLayout()) {
              setMobilePanel(mobilePanelAfterToggle(mobilePanel(), "right"));
              return;
            }
            setPanelCollapsed((v) => {
              saveCollapsed("logtask:panelCollapsed", !v);
              return !v;
            });
          }}
          systemTitlebar={settings().systemTitlebar}
          canBack={backStack().length > 0}
          canForward={fwdStack().length > 0}
          onBack={goBack}
          onForward={goForward}
          onHome={showHome}
          onSync={() => void runSync()}
          syncing={syncing()}
          refreshKey={refreshKey()}
          onError={showToast}
        />
        <div class="app" style={{ "grid-template-columns": gridCols() }}>
          <Show when={mobileLayout() && mobilePanel() !== null}>
            <button
              type="button"
              class="mobile-backdrop"
              aria-label="Закрыть панель"
              onClick={() => setMobilePanel(null)}
            />
          </Show>
          <Show when={panelVisible(mobileLayout(), sidebarCollapsed(), mobilePanel(), "left")}>
            <div
              class="mobile-sidebar-slot"
              inert={mobileLayout() && mobilePanel() !== "left"}
              aria-hidden={mobileLayout() && mobilePanel() !== "left"}
            >
            <Sidebar
              summary={summary()}
              view={navView()}
              settingsSection={settingsSection()}
              saveState={saveState()}
              saveError={saveError()}
              favorites={settings().favorites}
              recentPages={recentPages()}
              showCalendar={settings().showCalendar}
              weekStart={settings().weekStart === 0 ? 0 : 1}
              refreshKey={refreshKey()}
              onOpenDay={showJournalDay}
              onOpenPage={openPage}
              onRemoveRecentPage={removeRecentPage}
              onPageDeleted={forgetDeletedPage}
              onError={showToast}
              onShowJournal={showJournal}
              onShowTasks={showTasksPage}
              onShowAllPages={showAllPagesView}
              onShowGraph={showGraphView}
              onOpenSettings={showSettingsView}
              onOpenGraph={openGraph}
              onCloseGraph={() => void closeGraph()}
            />
            <PanelResizer side="left" start={sidebarW} onResize={setSidebarW} onCommit={commitWidths} />
            </div>
          </Show>
          <div class="center-content" style={{ "grid-column": centerGridColumn(mobileLayout()) }}>
          <Show when={summary()}>
            <Show
              when={settingsSection()}
              fallback={
                <Show
                  when={current()}
                  fallback={
                    <Show
                      when={showGraph()}
                      fallback={
                        <Show
                          when={showTasks()}
                          fallback={
                            <Show
                              when={showAllPages()}
                              fallback={
                                <JournalTape
                                  ref={(handle) => (journalTapeRef = handle)}
                                  refreshKey={refreshKey()}
                                  onOpenPage={openPage}
                                  settings={settings()}
                                  onToast={showToast}
                                  onDayEdited={rememberRecentPage}
                                  onDayDeleted={forgetDeletedPage}
                                />
                              }
                            >
                              <AllPages
                                graphRoot={summary()?.root ?? ""}
                                refreshKey={refreshKey()}
                                pages={pages()}
                                favorites={settings().favorites}
                                onOpenPage={openPage}
                                onToggleFavorite={toggleFavorite}
                                onToast={showToast}
                              />
                            </Show>
                          }
                        >
                          <TasksPage
                            graphRoot={summary()?.root ?? ""}
                            refreshKey={refreshKey()}
                            settings={settings()}
                            onOpenPage={openPage}
                          />
                        </Show>
                      }
                    >
                      <GraphView
                        refreshKey={refreshKey()}
                        graphRoot={summary()?.root ?? ""}
                        settings={settings().graphView}
                        onSettingsChange={(graphView) =>
                          saveSettingsAuto({ ...settings(), graphView })
                        }
                        onOpenPage={openPage}
                        onOpenLocal={(name) => {
                          openPage(name);
                          setRightTab("local");
                        }}
                        initialSelectedId={graphFocusId()}
                        layoutResetKey={layoutResetKey()}
                      />
                    </Show>
                  }
                >
                  {(name) => (
                    <PageView
                      ref={(handle) => (pageViewRef = handle)}
                      name={name()}
                      onOpenPage={openPage}
                      onToast={showToast}
                      refreshKey={refreshKey()}
                      focusUuid={focusUuid()}
                      settings={settings()}
                      favorite={settings().favorites.includes(name())}
                      onToggleFavorite={() => toggleFavorite(name())}
                      onRename={renameCurrentPage}
                      onDeleted={deleteCurrentPage}
                      onEdited={rememberRecentPage}
                    />
                  )}
                </Show>
              }
            >
              {(sec) => (
                <SettingsPage
                  settings={settings()}
                  section={sec()}
                  saveError={saveError()}
                  onChange={saveSettingsAuto}
                />
              )}
            </Show>
          </Show>
          </div>
          <Show when={panelVisible(mobileLayout(), panelCollapsed(), mobilePanel(), "right")}>
            <PanelResizer side="right" start={panelW} onResize={setPanelW} onCommit={commitWidths} />
            <aside
              class="taskpanel"
              inert={mobileLayout() && mobilePanel() !== "right"}
              aria-hidden={mobileLayout() && mobilePanel() !== "right"}
            >
              <div class="tabs">
                <Show when={!showGraph()}>
                  <button class="tab" classList={{ active: rightTab() === "toc" }} onClick={() => setRightTab("toc")}>Оглавление</button>
                  <button class="tab" classList={{ active: rightTab() === "local" }} onClick={() => setRightTab("local")}>Связи</button>
                </Show>
                <Show when={showGraph()}>
                  <button class="tab active">Настройки графа</button>
                </Show>
              </div>
              <div class="taskpanel-body">
                <Show when={showGraph()}>
                  <GraphSettings
                    settings={settings().graphView}
                    onChange={(graphView) => saveSettingsAuto({ ...settings(), graphView })}
                    onRecalculate={() => {
                      void visualGraphLayoutSave(summary()?.root ?? "", "global", []).then(() => setLayoutResetKey((key) => key + 1));
                    }}
                    onReset={() => saveSettingsAuto({ ...settings(), graphView: DEFAULT_GRAPH_VIEW_SETTINGS })}
                  />
                </Show>
                <Show when={!showGraph() && rightTab() === "toc"}>
                  <Contents
                    page={current()}
                    refreshKey={refreshKey()}
                    onOpenPage={(name, uuid) => openPage(name, uuid, true)}
                  />
                </Show>
                <Show when={!showGraph() && rightTab() === "local"}>
                  <LocalGraph
                    page={current() ?? todayJournalName()}
                    graphRoot={summary()?.root ?? ""}
                    refreshKey={refreshKey()}
                    settings={settings().graphView}
                    onSettingsChange={(graphView) => saveSettingsAuto({ ...settings(), graphView })}
                    onOpenPage={(name) => openPage(name, undefined, true)}
                    onOpenGlobal={(id) => showGraphView(id, true)}
                  />
                </Show>
                <Show when={error()}>{(e) => <p class="error">{e()}</p>}</Show>
              </div>
            </aside>
          </Show>
        </div>
        <Show when={toast()}>
          <div class="toast">{toast()}</div>
        </Show>
        <CommandPalette
          open={paletteMode() !== null}
          commands={paletteCommands()}
          onClose={() => setPaletteMode(null)}
        />
        <ShortcutHelp open={helpOpen()} settings={settings()} onClose={() => setHelpOpen(false)} />
      </div>
      </Show>
    </Show>
  );
};

export default App;
