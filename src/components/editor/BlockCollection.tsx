import { For, createEffect, createMemo, createSignal, onCleanup, onMount } from "solid-js";
import type { JSX } from "solid-js";
import type { BlockDto, Settings } from "~/lib/api";
import { blocksBatchApply, blocksMarkdownGet, clipboardTextWrite } from "~/lib/api";
import { blockDragStarted, pruneBlockSelection, remapSelectionAfterSave, selectBlock, selectedBlockUuids, extendBlockSelection, subtreeSelectionRange } from "~/lib/blockSelection";
import type { BlockSelectionState } from "~/lib/blockSelection";
import { blockChildrenSet, blockCollectionKeyAllowed, toggleCollapsed, visibleBlockUuids } from "~/lib/blockTree";
import { editingBlock } from "~/lib/editState";
import { BlockView } from "../BlockView";
import { BlockTreeLinks } from "./BlockTreeLinks";
import { treeActiveUuids, blockParentUuids } from "~/lib/blockTreeLinks";

function isBlockText(target: EventTarget | null): boolean {
  const element = target instanceof Element ? target : target instanceof Node ? target.parentElement : null;
  return !!element?.closest(".block-text");
}

function hasBlockTextSelection(): boolean {
  const range = window.getSelection();
  return !!range && !range.isCollapsed && (isBlockText(range.anchorNode) || isBlockText(range.focusNode));
}

export function BlockCollection(props: {
  containerId: string;
  blocks: BlockDto[];
  settings?: Settings | null;
  onOpenPage?: (name: string, uuid?: string) => void;
  onChanged?: () => void;
  onStatusChange?: (uuid: string, marker: string) => Promise<string>;
  onDelete?: (uuid: string) => void | Promise<void>;
  onNavigate?: (uuid: string, dir: -1 | 1) => boolean;
  onError?: (message: string) => void;
}): JSX.Element {
  const [selection, setSelection] = createSignal<BlockSelectionState | null>(null);
  const [collapsed, setCollapsed] = createSignal<ReadonlySet<string>>(new Set());
  const [hoveredUuid, setHoveredUuid] = createSignal<string | null>(null);
  let container: HTMLDivElement | undefined;
  let pointerStart: { uuid: string; x: number; y: number; text: boolean } | null = null;
  let dragSelection: "text" | "blocks" | null = null;
  let savedSelection: { blocks: BlockDto[]; editedUuid: string } | null = null;
  const visible = createMemo(() => visibleBlockUuids(props.blocks, collapsed()));
  const visibleSet = createMemo(() => new Set(visible()));
  const visibleBlocks = createMemo(() => props.blocks.filter((block) => visibleSet().has(block.uuid)));
  const selected = createMemo(() => selectedBlockUuids(selection(), visible()));
  const selectedSet = createMemo(() => new Set(selected()));
  const treeActive = createMemo(() => treeActiveUuids(props.blocks, hoveredUuid()));
  const childrenSet = createMemo(() => blockChildrenSet(props.blocks));
  const focusContainer = () => queueMicrotask(() => container?.focus());
  const select = (uuid: string, extend = false) => {
    window.getSelection()?.removeAllRanges();
    setSelection((current) => extend
      ? extendBlockSelection(current ?? selectBlock(null, props.containerId, uuid), visible(), uuid)
      : selectBlock(current, props.containerId, uuid));
    focusContainer();
  };
  const extendByRow = (uuid: string, direction: -1 | 1) => {
    const ids = visible();
    const index = ids.indexOf(uuid);
    const target = index < 0 ? undefined : ids[index + direction];
    if (!target) return false;
    setSelection(extendBlockSelection(selection() ?? selectBlock(null, props.containerId, uuid), ids, target));
    focusContainer();
    return true;
  };
  const selectAll = (uuid?: string) => {
    const ids = visible();
    if (!ids.length) return;
    const current = selection();
    if (current) {
      const selectedIds = selectedBlockUuids(current, ids);
      if (selectedIds.length === ids.length) return;
      const parent = blockParentUuids(props.blocks)[current.anchorUuid] ?? null;
      if (parent && ids.includes(parent)) {
        const range = subtreeSelectionRange(visibleBlocks(), parent);
        setSelection(range && ids.includes(range[1])
          ? { containerId: props.containerId, anchorUuid: range[0], focusUuid: range[1] }
          : selectBlock(current, props.containerId, parent));
        focusContainer();
        return;
      }
    } else if (uuid) {
      setSelection(selectBlock(null, props.containerId, uuid));
      focusContainer();
      return;
    }
    setSelection({ containerId: props.containerId, anchorUuid: ids[0], focusUuid: ids[ids.length - 1] });
    focusContainer();
  };
  onMount(() => {
    const onSelectionKey = (event: KeyboardEvent) => {
      if (document.activeElement !== container || !selection() || hasBlockTextSelection()) return;
      const mod = event.ctrlKey || event.metaKey;
      if (mod && (event.code === "KeyA" || event.key.toLowerCase() === "a")) {
        event.preventDefault();
        event.stopImmediatePropagation();
        selectAll();
      } else if (event.key === "Escape") {
        event.preventDefault();
        event.stopImmediatePropagation();
        window.getSelection()?.removeAllRanges();
        setSelection(null);
      } else if (
        (mod && ["KeyC", "KeyX"].includes(event.code)) ||
        event.key === "Backspace" || event.key === "Delete" || event.key === "Tab" ||
        ((event.shiftKey || mod) && (event.key === "ArrowUp" || event.key === "ArrowDown"))
      ) {
        event.preventDefault();
        event.stopImmediatePropagation();
        onKeyDown(event);
      }
    };
    window.addEventListener("keydown", onSelectionKey, true);
    onCleanup(() => window.removeEventListener("keydown", onSelectionKey, true));

    // Click приходит и после протягивания. Перехватываем его до ссылок и редактора.
    const onSelectionClick = (event: MouseEvent) => {
      if (!event.detail || !dragSelection) return;
      const selected = dragSelection === "blocks" || hasBlockTextSelection();
      dragSelection = null;
      if (!selected) return;
      event.preventDefault();
      event.stopPropagation();
    };
    const onSelectStart = (event: Event) => {
      if (pointerStart && (!pointerStart.text || dragSelection === "blocks")) event.preventDefault();
    };
    const element = container;
    element?.addEventListener("click", onSelectionClick, true);
    element?.addEventListener("selectstart", onSelectStart);
    window.addEventListener("pointerup", onPointerUp, true);
    window.addEventListener("pointercancel", onPointerUp, true);
    onCleanup(() => {
      element?.removeEventListener("click", onSelectionClick, true);
      element?.removeEventListener("selectstart", onSelectStart);
      window.removeEventListener("pointerup", onPointerUp, true);
      window.removeEventListener("pointercancel", onPointerUp, true);
    });
  });
  createEffect(() => {
    const current = selection();
    const ids = visible();
    const blocks = props.blocks;
    if (!current) savedSelection = null;
    const saved = savedSelection;
    if (current && saved && !blocks.some((block) => block.uuid === saved.editedUuid)) {
      savedSelection = null;
      const remapped = current.containerId === props.containerId
        ? remapSelectionAfterSave(current, saved.blocks, blocks, saved.editedUuid)
        : null;
      setSelection(pruneBlockSelection(remapped, ids));
      return;
    }
    setSelection(pruneBlockSelection(current, ids));
  });
  const copy = async (): Promise<boolean> => {
    try {
      const markdown = await blocksMarkdownGet(selected());
      try {
        await navigator.clipboard.writeText(markdown);
      } catch {
        await clipboardTextWrite(markdown);
      }
      return true;
    } catch (error) {
      props.onError?.(String(error));
      return false;
    }
  };
  const apply = async (operation: Parameters<typeof blocksBatchApply>[1], confirmDelete = false) => {
    const ids = selected();
    if (!ids.length) return;
    if (confirmDelete && !confirm(`Удалить выбранные блоки (${ids.length}) со всеми вложенными?`)) return;
    try {
      if (await blocksBatchApply(ids, operation)) {
        setSelection(null);
        props.onChanged?.();
      }
    } catch (error) {
      props.onError?.(String(error));
    }
  };
  const onKeyDown = (event: KeyboardEvent) => {
    const current = selection();
    if (!current || document.activeElement !== container || hasBlockTextSelection() || event.isComposing) return;
    const mod = event.ctrlKey || event.metaKey;
    if (event.shiftKey && !event.altKey && !mod && (event.key === "ArrowUp" || event.key === "ArrowDown")) {
      event.preventDefault();
      extendByRow(current.focusUuid, event.key === "ArrowUp" ? -1 : 1);
      return;
    }
    if (savedSelection || !blockCollectionKeyAllowed(editingBlock() !== null)) return;
    if (mod && (event.code === "KeyA" || event.key.toLowerCase() === "a")) {
      event.preventDefault(); event.stopPropagation(); selectAll();
    } else if (mod && (event.code === "KeyC" || event.key.toLowerCase() === "c")) {
      event.preventDefault(); void copy();
    } else if (mod && (event.code === "KeyX" || event.key.toLowerCase() === "x")) {
      event.preventDefault(); void copy().then((ok) => { if (ok) void apply({ kind: "delete" }); });
    } else if (event.key === "Backspace" || event.key === "Delete") {
      event.preventDefault(); void apply({ kind: "delete" }, true);
    } else if (mod && event.shiftKey && (event.key === "ArrowUp" || event.key === "ArrowDown")) {
      event.preventDefault(); void apply({ kind: "move", direction: event.key === "ArrowUp" ? -1 : 1 });
    } else if (event.key === "Tab") {
      event.preventDefault(); void apply({ kind: "indent", direction: event.shiftKey ? -1 : 1 });
    } else if (event.key === "Escape") {
      event.preventDefault();
      event.stopPropagation();
      window.getSelection()?.removeAllRanges();
      setSelection(null);
    }
  };
  const blockUuidAt = (target: EventTarget | null) =>
    (target as Element | null)?.closest?.(".block")?.getAttribute("data-uuid") ?? null;
  const onPointerDown = (event: PointerEvent) => {
    if (event.button !== 0) return;
    pointerStart = null;
    dragSelection = null;
    const text = isBlockText(event.target) || (event.target instanceof Element && !!event.target.closest(".block-cm"));
    if (text && !event.shiftKey) setSelection(null);
    if (!text && editingBlock() !== null) return;
    const uuid = blockUuidAt(event.target);
    if (uuid) pointerStart = { uuid, x: event.clientX, y: event.clientY, text };
  };
  const onPointerMove = (event: PointerEvent) => {
    if (!pointerStart || (event.buttons & 1) === 0) return;
    const target = blockUuidAt(event.target);
    if (dragSelection !== "blocks" && pointerStart.text && (!target || target === pointerStart.uuid)) {
      if (!dragSelection && (event.clientX !== pointerStart.x || event.clientY !== pointerStart.y)) {
        dragSelection = "text";
        setSelection(null);
      }
      return;
    }
    if (dragSelection !== "blocks" && !blockDragStarted(pointerStart, { x: event.clientX, y: event.clientY })) return;
    if (!target) return;
    event.preventDefault();
    if (dragSelection !== "blocks") {
      dragSelection = "blocks";
      window.getSelection()?.removeAllRanges();
      setSelection(selectBlock(null, props.containerId, pointerStart.uuid));
    }
    setSelection((current) => extendBlockSelection(current, visible(), target));
  };
  const onPointerUp = () => {
    if (pointerStart && dragSelection === "blocks") {
      window.getSelection()?.removeAllRanges();
      focusContainer();
    }
    pointerStart = null;
  };
  return (
    <div
      ref={container}
      class="block-collection"
      tabindex={-1}
      onKeyDown={onKeyDown}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onMouseOver={(event) => setHoveredUuid((event.target as Element).closest(".block")?.getAttribute("data-uuid") ?? null)}
      onMouseLeave={() => setHoveredUuid(null)}
    >
      <BlockTreeLinks container={container} blocks={props.blocks} activeUuids={treeActive()} version={collapsed()} />
      <For each={visibleBlocks()}>
        {(block, index) => (
          <BlockView
            block={block}
            deferred={index() > 50}
            firstBlock={props.blocks[0]?.uuid === block.uuid}
            onOpenPage={props.onOpenPage}
            onChanged={props.onChanged}
            onStatusChange={props.onStatusChange}
            onDelete={props.onDelete}
            onNavigate={props.onNavigate}
            settings={props.settings}
            selected={selectedSet().has(block.uuid)}
            treeActive={treeActive().has(block.uuid)}
            hasChildren={childrenSet().has(block.uuid)}
            collapsed={collapsed().has(block.uuid)}
            onToggleFold={() => setCollapsed(toggleCollapsed(collapsed(), block.uuid))}
            onSelect={(uuid, extend) => select(uuid, extend)}
            onSelectAll={selectAll}
            onCancelEdit={(uuid) => select(uuid)}
            onBeginEdit={() => setSelection(null)}
            onExtendBlockSelection={extendByRow}
            onSaved={(editedUuid) => {
              if (selection()) savedSelection = { blocks: props.blocks, editedUuid };
            }}
          />
        )}
      </For>
    </div>
  );
}
