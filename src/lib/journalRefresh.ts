/** Видимые дни после обновления: сохраняем глубину уже загруженной ленты. */
export function visibleJournalsAfterRefresh(
  current: string[],
  available: string[],
  pageSize: number,
  through?: string,
): string[] {
  const firstCurrent = current.length > 0 ? available.indexOf(current[0]) : -1;
  const newBefore = Math.max(0, firstCurrent);
  const throughCount = through ? available.indexOf(through) + 1 : 0;
  return available.slice(0, Math.max(pageSize, current.length + newBefore, throughCount));
}

export function calendarDraftAfterOpen(current: string | null, target: string, text = ""): string | null {
  return current === target || text.trim() ? current : null;
}

export function backlinksRefreshToken(name: string, refreshKey: number): string {
  return `${name}:${refreshKey}`;
}
