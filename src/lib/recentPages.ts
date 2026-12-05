export function pushRecentPage(pages: string[], name: string): string[] {
  return [name, ...pages.filter((page) => page !== name)].slice(0, 10);
}
