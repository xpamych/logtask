export interface TokenRefSource {
  id: string;
  name: string;
  tokenRef: string | null;
}

/** Возвращает имя другого источника с тем же tokenRef (или null). */
export function tokenRefConflictName(
  sources: readonly TokenRefSource[],
  sourceId: string,
  tokenRef: string | null,
): string | null {
  const name = tokenRef?.trim();
  if (!name) return null;
  const other = sources.find((source) => source.id !== sourceId && source.tokenRef?.trim() === name);
  return other ? other.name || other.id : null;
}
