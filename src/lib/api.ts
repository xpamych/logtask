import { invoke } from "@tauri-apps/api/core";

export interface GraphSummary {
  pages: number;
  journals: number;
  blocks: number;
  tasks: number;
  backlinks: number;
  root: string | null;
}

export interface GraphNodeDto {
  id: string;
  title: string;
  kind: "page" | "journal" | "tag" | "virtual" | "asset" | "cluster";
  path: string | null;
  tags: string[];
  degree: number;
  assetPath: string | null;
  exists: boolean;
}

export interface GraphEdgeDto {
  id: string;
  source: string;
  target: string;
  weight: number;
}

export interface GraphSnapshotDto {
  nodes: GraphNodeDto[];
  edges: GraphEdgeDto[];
  revision: number;
}

export interface GraphLayoutEntry {
  id: string;
  x: number;
  y: number;
  pinned: boolean;
}

export interface GraphColorGroup {
  id: string;
  query: string;
  color: string;
  enabled: boolean;
  clustered: boolean;
}

export interface GraphViewSettings {
  search: string;
  showJournals: boolean;
  showTags: boolean;
  showAssets: boolean;
  onlyExisting: boolean;
  hideOrphans: boolean;
  exclusions: string[];
  groups: GraphColorGroup[];
  arrows: boolean;
  nodeScale: number;
  edgeScale: number;
  labelThreshold: number;
  centerForce: number;
  repelForce: number;
  linkForce: number;
  linkDistance: number;
  alphaDecay: number;
  localDepth: number;
  localBacklinks: boolean;
  localForelinks: boolean;
  localInterlinks: boolean;
  journalAggregation: string;
  clusterThreshold: number;
  qualityTickMs?: number;
}

export async function visualGraphSnapshot(): Promise<GraphSnapshotDto> {
  return invoke<GraphSnapshotDto>("visual_graph_snapshot");
}

export async function visualGraphLocal(
  root: string,
  depth: number,
  visibleIds: string[],
  options?: Pick<GraphViewSettings, "localBacklinks" | "localForelinks" | "localInterlinks">,
): Promise<GraphSnapshotDto> {
  return invoke<GraphSnapshotDto>("visual_graph_local", {
    root,
    depth,
    visibleIds,
    backlinks: options?.localBacklinks ?? true,
    forelinks: options?.localForelinks ?? true,
    interlinks: options?.localInterlinks ?? true,
  });
}

export async function visualGraphPath(
  visibleIds: string[],
  from: string,
  to: string,
): Promise<string[] | null> {
  return invoke<string[] | null>("visual_graph_path", { visibleIds, from, to });
}

export async function visualGraphLayoutGet(scope: string): Promise<GraphLayoutEntry[]> {
  return invoke<GraphLayoutEntry[]>("visual_graph_layout_get", { scope });
}

export async function visualGraphLayoutSave(
  root: string,
  scope: string,
  entries: GraphLayoutEntry[],
): Promise<void> {
  await invoke<void>("visual_graph_layout_save", { expectedRoot: root, scope, entries });
}

export async function assetOpen(path: string): Promise<void> {
  await invoke<void>("asset_open", { path });
}

export async function assetReveal(path: string): Promise<void> {
  await invoke<void>("asset_reveal", { path });
}

export interface BlockDto {
  uuid: string;
  status: string | null;
  statusLabel: string | null;
  priority: string | null;
  content: string;
  indent: number;
  task: boolean;
  urgency: string | null;
  importance: string | null;
  links: string[];
  clockRunning: boolean;
  clockTotal: string | null;
  deadline: string | null;
  scheduled: string | null;
  extra: string[];
  /** полный редактируемый текст блока (как в Logseq): [#X] + контент +
   *  все строки-продолжения без базового отступа */
  source: string;
  /** блоки, содержащие ((block-ref)) на постоянный id:: этого блока */
  refBacklinks: BacklinkDto[];
}

export interface PageDto {
  name: string;
  kind: string;
  blocks: BlockDto[];
  preamble: string[];
}

export interface SearchHit {
  kind: string;
  page: string;
  text: string;
}

export async function ping(): Promise<string> {
  return invoke<string>("ping");
}

export async function graphLoad(path?: string): Promise<GraphSummary> {
  return invoke<GraphSummary>("graph_load", { path: path ?? null });
}

export async function graphSummary(): Promise<GraphSummary> {
  return invoke<GraphSummary>("graph_summary");
}

export async function graphClose(): Promise<void> {
  await invoke<void>("graph_close");
}

export async function journalList(): Promise<string[]> {
  return invoke<string[]>("journal_list");
}

export async function journalPrev(before: string, n: number): Promise<string[]> {
  return invoke<string[]>("journal_prev", { before, n });
}

export async function pageGet(name: string): Promise<PageDto> {
  return invoke<PageDto>("page_get", { name });
}

export async function followLink(target: string): Promise<PageDto | null> {
  return invoke<PageDto | null>("follow_link", { target });
}

export interface BacklinkDto {
  uuid: string;
  page: string;
  text: string;
  task: boolean;
  status: string | null;
}

export async function backlinksGet(name: string): Promise<BacklinkDto[]> {
  return invoke<BacklinkDto[]>("backlinks_get", { name });
}

export async function pageList(): Promise<string[]> {
  return invoke<string[]>("page_list");
}

export interface PageTreeDto {
  pages: string[];
  directories: string[];
}

export async function pageTree(): Promise<PageTreeDto> {
  return invoke<PageTreeDto>("page_tree");
}

export async function pageDirectoryCreate(directory: string): Promise<void> {
  await invoke<void>("page_directory_create", { directory });
}

export async function pagePathGet(name: string): Promise<string> {
  return invoke<string>("page_path_get", { name });
}

/** Переименовать страницу: файл + ссылки на неё во всём графе */
export async function pageRename(oldName: string, newName: string): Promise<void> {
  return invoke<void>("page_rename", { oldName, newName });
}

/** Показать .md файл страницы в системном файловом менеджере */
export async function pageRevealInFiles(name: string): Promise<void> {
  return invoke<void>("page_reveal_in_files", { name });
}

/** Удалить страницу (её .md файл) */
export async function pageDelete(name: string): Promise<void> {
  return invoke<void>("page_delete", { name });
}

/** Создать пустую страницу в pages/<directory>/<name>.md */
export async function pageCreate(name: string, directory = ""): Promise<PageDto> {
  return invoke<PageDto>("page_create", { name, directory });
}

export interface TaskDto {
  uuid: string;
  page: string;
  content: string;
  status: string | null;
  statusLabel: string | null;
  priority: string | null;
  urgency: string | null;
  importance: string | null;
  deadline: string | null;
  scheduled: string | null;
  tags: string[];
  done: boolean;
  /** родитель показан только как путь к совпавшей вложенной задаче */
  context: boolean;
  props: [string, string][];
  /** видимые строки-продолжения без свойств и LOGBOOK */
  extra: string[];
  /** исходник блока для инлайн-редактора в карточке */
  source: string;
  clockRunning: boolean;
  /** вложенные задачи (дочерние блоки-задачи, рекурсивно) */
  children: TaskDto[];
}

export interface TaskColumn {
  marker: string;
  label: string;
  tasks: TaskDto[];
}

export interface TaskFilter {
  open: boolean;
  status: string[];
  page: string | null;
  pagePrefix: string | null;
  excludePage: string | null;
  tags: string[];
  quadrant: string | null;
}

export type SortDirection = "asc" | "desc";

export interface SortRule {
  field: string; // "status" | "priority" | "urgency" | "importance"; created_at — no-op, в UI не показывается
  direction: SortDirection;
}

export interface SavedQuery {
  title: string;
  filter: TaskFilter;
  sort: SortRule[];
  collapsed: boolean;
}

export async function kanban(): Promise<TaskColumn[]> {
  return invoke<TaskColumn[]>("kanban");
}

export async function tasksByQuery(q: SavedQuery): Promise<TaskDto[]> {
  return invoke<TaskDto[]>("tasks_by_query", { q });
}

export const SORT_FIELDS: { key: string; label: string; defaultDir: SortDirection }[] = [
  { key: "status", label: "Статус", defaultDir: "asc" },
  { key: "priority", label: "Приоритет", defaultDir: "desc" },
  { key: "urgency", label: "Срочность", defaultDir: "desc" },
  { key: "importance", label: "Важность", defaultDir: "desc" },
];

export async function queriesList(): Promise<SavedQuery[]> {
  return invoke<SavedQuery[]>("queries_list");
}

export async function queriesSave(queries: SavedQuery[]): Promise<void> {
  await invoke<void>("queries_save", { queries });
}

export async function importLogseqQueries(): Promise<number> {
  return invoke<number>("import_logseq_queries");
}

export async function taskSetStatus(uuid: string, marker: string): Promise<string> {
  return invoke<string>("task_set_status", { uuid, marker });
}

export interface MatrixQuadrant {
  key: string;
  label: string;
  urgency: string;
  importance: string;
  tasks: TaskDto[];
}

export async function matrix(): Promise<MatrixQuadrant[]> {
  return invoke<MatrixQuadrant[]>("matrix");
}

export async function taskSetQuadrant(
  uuid: string,
  urgency: string | null,
  importance: string | null,
): Promise<string> {
  return invoke<string>("task_set_quadrant", { uuid, urgency, importance });
}

export async function blockUpdateText(uuid: string, content: string): Promise<string> {
  return invoke<string>("block_update_text", { uuid, content });
}

export async function blockSetSourceAndStatus(uuid: string, content: string, marker: string): Promise<string> {
  return invoke<string>("block_set_source_and_status", { uuid, content, marker });
}

export async function blockDelete(uuid: string): Promise<string> {
  return invoke<string>("block_delete", { uuid });
}

export type BlocksBatchOperation =
  | { kind: "delete" }
  | { kind: "move"; direction: -1 | 1 }
  | { kind: "indent"; direction: -1 | 1 };

export async function blocksBatchApply(
  uuids: string[],
  operation: BlocksBatchOperation,
): Promise<boolean> {
  return invoke<boolean>("blocks_batch_apply", { uuids, operation });
}

export async function blocksMarkdownGet(uuids: string[]): Promise<string> {
  return invoke<string>("blocks_markdown_get", { uuids });
}

export async function clipboardTextWrite(text: string): Promise<void> {
  return invoke<void>("clipboard_text_write", { text });
}

export async function editUndo(): Promise<boolean> {
  return invoke<boolean>("edit_undo");
}

export async function editRedo(): Promise<boolean> {
  return invoke<boolean>("edit_redo");
}

export interface MergeResult {
  page: string;
  uuid: string;
}

/** Склеить блок с вышестоящим (Backspace в начале блока) */
export async function blockMergeUp(uuid: string, source: string): Promise<MergeResult | null> {
  return invoke<MergeResult | null>("block_merge_up", { uuid, source });
}

/** Склеить блок с нижестоящим (Delete в конце блока) */
export async function blockMergeDown(uuid: string, source: string): Promise<MergeResult | null> {
  return invoke<MergeResult | null>("block_merge_down", { uuid, source });
}

/** Tab: сделать блок ребёнком предыдущего соседа */
export async function blockIndent(uuid: string, source?: string): Promise<MergeResult | null> {
  return invoke<MergeResult | null>("block_indent", { uuid, source: source ?? null });
}

/** Shift+Tab: поднять блок на уровень родителя */
export async function blockOutdent(uuid: string, source?: string): Promise<MergeResult | null> {
  return invoke<MergeResult | null>("block_outdent", { uuid, source: source ?? null });
}

/** Enter: разбить блок на два по курсору; возвращает uuid нового блока */
export async function blockSplit(
  uuid: string,
  before: string,
  after: string,
  asChild?: boolean,
): Promise<MergeResult | null> {
  return invoke<MergeResult | null>("block_split", { uuid, before, after, asChild: asChild ?? false });
}

export async function blockCreate(
  page: string,
  content: string,
  marker: string | null,
): Promise<string> {
  return invoke<string>("block_create", { page, content, marker });
}

export interface ClockTaskDto {
  uuid: string;
  page: string;
  content: string;
  startedAt: string | null;
  endedAt: string | null;
  total: string | null;
}

export interface ClockOverviewDto {
  running: ClockTaskDto[];
  recent: ClockTaskDto[];
}

export async function clockOverview(): Promise<ClockOverviewDto> {
  return invoke<ClockOverviewDto>("clock_overview");
}

export async function clockStart(uuid: string): Promise<string> {
  return invoke<string>("clock_start", { uuid });
}

export async function clockStop(uuid: string): Promise<string> {
  return invoke<string>("clock_stop", { uuid });
}

export interface StatusConfig {
  marker: string;
  label: string;
  color: string;
  visible: boolean;
  shortcut: string | null;
}

export interface Settings {
  theme: string;
  fontScale: number;
  weekStart: number;
  kanbanLimit: number;
  sidebarWidth: number;
  taskpanelWidth: number;
  favorites: string[];
  systemTitlebar: boolean;
  closeToTray: boolean;
  showCalendar: boolean;
  homeView: string;
  editorMode: "live" | "source";
  statuses: StatusConfig[];
  integrations: IntegrationsConfig;
  graphView: GraphViewSettings;
  shortcuts: Record<string, string | null>;
}

export async function trayReady(): Promise<string[]> {
  return invoke<string[]>("tray_ready");
}

export interface GlobalShortcutsStatus {
  backend: string;
  status: string;
  message: string;
}

export async function globalShortcutsStatus(): Promise<GlobalShortcutsStatus> {
  return invoke<GlobalShortcutsStatus>("global_shortcuts_status");
}

export async function niriConfigWrite(): Promise<string> {
  return invoke<string>("niri_config_write");
}

export async function settingsGet(): Promise<Settings> {
  return invoke<Settings>("settings_get");
}

export async function settingsSave(settings: Settings, expectedRoot: string): Promise<void> {
  await invoke<void>("settings_save", { settings, expectedRoot });
}

// ---------- Интеграции ----------

export interface PushConfig {
  url: string;
  method: string;
  bodyTemplate: unknown;
  statusMapOut: Record<string, string>;
}

export interface SourceConfig {
  id: string;
  type: string; // "generic" | "gitea" | "github" | "gitlab"
  name: string;
  enabled: boolean;
  page: string;
  pageTemplate: string;
  baseUrl: string;
  tokenRef: string | null;
  repos: string[];
  state: string | null;
  url: string;
  method: string;
  headers: Record<string, string>;
  itemsPath: string;
  fields: Record<string, string>;
  statusMap: Record<string, string>;
  priorityMap: Record<string, string>;
  push: PushConfig | null;
  syncIntervalMin: number;
}

export interface IntegrationsConfig {
  sources: SourceConfig[];
}

export interface SourceState {
  id: string;
  lastSync: string | null;
  lastError: string | null;
  secretSet: boolean | null;
}

export interface SyncReport {
  source: string;
  added: number;
  updated: number;
  pushed: number;
  removed: number;
  error?: string;
}

/** Новый источник с дефолтами (для кнопки «Добавить») */
export function newSourceConfig(kind: string): SourceConfig {
  return {
    id: "",
    type: kind,
    name: "",
    enabled: true,
    page: "",
    pageTemplate: "{repo} - TODO",
    baseUrl: "",
    tokenRef: null,
    repos: [],
    state: "open",
    url: "",
    method: "GET",
    headers: {},
    itemsPath: "",
    fields: {},
    statusMap: {},
    priorityMap: {},
    push: null,
    syncIntervalMin: 0,
  };
}

export async function integrationsStates(): Promise<SourceState[]> {
  return invoke<SourceState[]>("integrations_states");
}

export async function integrationsSetSecret(name: string, value: string): Promise<void> {
  await invoke<void>("integrations_set_secret", { name, value });
}

export async function integrationsTest(source: SourceConfig): Promise<number> {
  return invoke<number>("integrations_test", { source });
}

export async function integrationsSync(sourceId?: string): Promise<SyncReport[]> {
  return invoke<SyncReport[]>("integrations_sync", { sourceId: sourceId ?? null });
}

export async function taskSetPriority(
  uuid: string,
  priority: string | null,
): Promise<string> {
  return invoke<string>("task_set_priority", { uuid, priority });
}

export async function blockSetProp(
  uuid: string,
  key: string,
  value: string | null,
): Promise<string> {
  return invoke<string>("block_set_prop", { uuid, key, value });
}

export interface RecentGraph {
  path: string;
  lastOpened: string;
}

export async function recentGraphs(): Promise<RecentGraph[]> {
  return invoke<RecentGraph[]>("recent_graphs");
}

export async function recentRemove(path: string): Promise<void> {
  await invoke<void>("recent_remove", { path });
}

export async function pickGraphDir(title?: string): Promise<string | null> {
  return invoke<string | null>("pick_graph_dir", { title: title ?? null });
}

/** Создаёт пустую структуру графа (journals/ + pages/) в выбранной папке */
export async function graphCreate(path: string): Promise<void> {
  return invoke<void>("graph_create", { path });
}

/** true, если в папке нет ни journals/, ни pages/ — кандидат на новый граф */
export async function graphNeedsScaffold(path: string): Promise<boolean> {
  return invoke<boolean>("graph_needs_scaffold", { path });
}

export async function search(query: string): Promise<SearchHit[]> {
  return invoke<SearchHit[]>("search", { query });
}

export interface BlockRefDto {
  uuid: string;
  blockUuid: string;
  page: string;
  text: string;
  found: boolean;
}

export async function blockRefsResolve(uuids: string[]): Promise<BlockRefDto[]> {
  return invoke<BlockRefDto[]>("block_refs_resolve", { uuids });
}

export interface BlockRefSearchHit {
  uuid: string;
  page: string;
  text: string;
}

export async function blockRefsSearch(query: string, limit = 6): Promise<BlockRefSearchHit[]> {
  return invoke<BlockRefSearchHit[]>("block_refs_search", { query, limit });
}

export interface BlockRefCreatedDto {
  ref: string;
  uuid: string;
  sourceUuid?: string;
}

export async function blockRefCreate(uuid: string, editingUuid?: string): Promise<BlockRefCreatedDto> {
  return invoke<BlockRefCreatedDto>("block_ref_create", { uuid, editingUuid: editingUuid ?? null });
}

/** Сохраняет изображение из буфера в assets графа */
export async function assetSave(data: number[], mime: string): Promise<string> {
  return invoke<string>("asset_save", { data, mime });
}

/** Читает изображение или файл напрямую из системного clipboard */
export async function clipboardAssetSave(): Promise<string | null> {
  return invoke<string | null>("clipboard_asset_save");
}

/** Открывает внешнюю ссылку в системном браузере (IPC → opener-плагин в Rust) */
export async function openExternal(url: string): Promise<void> {
  return invoke<void>("open_external", { url });
}

/** Favicon домена ссылки как data-URL (грузится в Rust, кэшируется) */
export async function faviconDataUrl(url: string): Promise<string> {
  return invoke<string>("favicon_data_url", { url });
}

/** Заголовок веб-страницы по ссылке (тег title, грузится в Rust, кэшируется) */
export async function webTitle(url: string): Promise<string> {
  return invoke<string>("web_title", { url });
}

/** Картинка из графа как data-URL (для <img>) */
export async function assetDataUrl(path: string): Promise<string> {
  return invoke<string>("asset_data_url", { path });
}

/** Сохраняет HTML через нативный диалог; null — пользователь отменил выбор */
export async function exportHtmlSave(suggestedName: string, html: string): Promise<string | null> {
  return invoke<string | null>("export_html_save", { suggestedName, html });
}

/** Отладка: писать сообщение фронта в лог приложения */
export async function logFrontend(msg: string): Promise<void> {
  return invoke<void>("log_frontend", { msg });
}
