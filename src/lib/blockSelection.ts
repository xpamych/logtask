export function subtreeSelectionRange(
  blocks: { uuid: string; indent: number }[],
  uuid: string,
): [string, string] | null {
  const start = blocks.findIndex((block) => block.uuid === uuid);
  if (start < 0) return null;
  let end = start;
  while (end + 1 < blocks.length && blocks[end + 1].indent > blocks[start].indent) end++;
  return [uuid, blocks[end].uuid];
}

export function blockDragStarted(
  start: { x: number; y: number },
  current: { x: number; y: number },
): boolean {
  return Math.hypot(current.x - start.x, current.y - start.y) >= 6;
}

export interface BlockSelectionState {
  containerId: string;
  anchorUuid: string;
  focusUuid: string;
}

type SelectionBlock = { uuid: string; indent: number; source: string; status: string | null };

export function remapSelectionAfterSave(
  selection: BlockSelectionState,
  before: readonly SelectionBlock[],
  after: readonly SelectionBlock[],
  editedUuid: string,
): BlockSelectionState | null {
  // Запись текста пересоздаёт UUID. Переносим диапазон только если порядок
  // и содержимое остальных блоков соответствуют снимку до записи.
  if (before.length !== after.length || before.some((block, index) => {
    const updated = after[index];
    return block.indent !== updated.indent || block.status !== updated.status ||
      (block.uuid !== editedUuid && block.source !== updated.source);
  })) return null;
  const anchor = after[before.findIndex((block) => block.uuid === selection.anchorUuid)];
  const focus = after[before.findIndex((block) => block.uuid === selection.focusUuid)];
  return anchor && focus ? { ...selection, anchorUuid: anchor.uuid, focusUuid: focus.uuid } : null;
}

export function selectBlock(
  _state: BlockSelectionState | null,
  containerId: string,
  uuid: string,
): BlockSelectionState {
  return { containerId, anchorUuid: uuid, focusUuid: uuid };
}

export function extendBlockSelection(
  state: BlockSelectionState | null,
  orderedUuids: string[],
  targetUuid: string,
): BlockSelectionState | null {
  if (!state || !orderedUuids.includes(state.anchorUuid) || !orderedUuids.includes(targetUuid)) {
    return state;
  }
  return { ...state, focusUuid: targetUuid };
}

export function selectedBlockUuids(
  state: BlockSelectionState | null,
  orderedUuids: string[],
): string[] {
  if (!state) return [];
  const anchor = orderedUuids.indexOf(state.anchorUuid);
  const focus = orderedUuids.indexOf(state.focusUuid);
  if (anchor < 0 || focus < 0) return [];
  return orderedUuids.slice(Math.min(anchor, focus), Math.max(anchor, focus) + 1);
}

export function pruneBlockSelection(
  state: BlockSelectionState | null,
  orderedUuids: string[],
): BlockSelectionState | null {
  if (!state) return null;
  if (!orderedUuids.includes(state.anchorUuid) || !orderedUuids.includes(state.focusUuid)) return null;
  return state;
}
