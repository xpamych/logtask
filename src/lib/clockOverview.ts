import type { ClockTaskDto } from "./api";

function parseTotal(value: string | null): number {
  if (!value) return 0;
  const parts = value.split(":").map(Number);
  if (parts.length !== 3 || parts.some((part) => !Number.isFinite(part) || part < 0)) return 0;
  return parts[0] * 3600 + parts[1] * 60 + parts[2];
}

function parseOrgTimestamp(value: string): number | null {
  const match = /^(\d{4})-(\d{2})-(\d{2}) \w{3} (\d{2}):(\d{2})(?::(\d{2}))?$/.exec(value.trim());
  if (!match) return null;
  const [year, month, day, hour, minute, second] = match.slice(1)
    .map((part) => part === undefined ? 0 : Number(part));
  const date = new Date(year, month - 1, day, hour, minute, second);
  return date.getFullYear() === year && date.getMonth() === month - 1 && date.getDate() === day &&
    date.getHours() === hour && date.getMinutes() === minute && date.getSeconds() === second
    ? date.getTime()
    : null;
}

function formatDuration(seconds: number): string {
  const whole = Math.max(0, Math.floor(seconds));
  return `${Math.floor(whole / 3600)}:${String(Math.floor(whole / 60) % 60).padStart(2, "0")}:${String(whole % 60).padStart(2, "0")}`;
}

export function clockMenuLeft(triggerLeft: number, menuWidth: number, viewportWidth: number): number {
  return Math.max(8, Math.min(triggerLeft, viewportWidth - menuWidth - 8));
}

export function clockLabel(task: ClockTaskDto, now: Date): string {
  const total = parseTotal(task.total);
  const started = task.startedAt ? parseOrgTimestamp(task.startedAt) : null;
  return formatDuration(total + (started === null ? 0 : (now.getTime() - started) / 1000));
}
