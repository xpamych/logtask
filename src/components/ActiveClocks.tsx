import { For, Show, createEffect, createSignal, onCleanup, onMount } from "solid-js";
import type { JSX } from "solid-js";
import type { ClockOverviewDto, ClockTaskDto } from "~/lib/api";
import { clockOverview, clockStart, clockStop } from "~/lib/api";
import { clockLabel, clockMenuLeft } from "~/lib/clockOverview";
import { menuFocusIndex } from "~/lib/menuNavigation";

export function ActiveClocks(props: {
  refreshKey: number;
  onOpenPage: (name: string, uuid: string) => void;
  onError: (message: string) => void;
}): JSX.Element {
  const [snapshot, setSnapshot] = createSignal<ClockOverviewDto>({ running: [], recent: [] });
  const [open, setOpen] = createSignal(false);
  const [busy, setBusy] = createSignal(false);
  const [now, setNow] = createSignal(new Date());
  const [position, setPosition] = createSignal({ left: 8, top: 8 });
  let trigger!: HTMLButtonElement;
  let menu!: HTMLDivElement;
  let epoch = 0;

  const load = async (focusAction?: string) => {
    const current = ++epoch;
    try {
      const next = await clockOverview();
      if (current !== epoch) return;
      const focused = focusAction ?? (menu?.contains(document.activeElement)
        ? (document.activeElement as HTMLElement).dataset.clockAction
        : undefined);
      setSnapshot(next);
      if (focused) {
        queueMicrotask(() => {
          const button = Array.from(menu.querySelectorAll<HTMLButtonElement>("[data-clock-action]"))
            .find((item) => item.dataset.clockAction === focused);
          button?.focus();
        });
      }
    } catch (error) {
      if (current === epoch) props.onError(`Не удалось загрузить часы: ${String(error)}`);
    }
  };

  createEffect(() => {
    void props.refreshKey;
    void load();
  });

  onMount(() => {
    const timer = window.setInterval(() => setNow(new Date()), 1000);
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || !open()) return;
      event.preventDefault();
      event.stopImmediatePropagation();
      setOpen(false);
      trigger.focus();
    };
    window.addEventListener("keydown", onKeyDown, true);
    onCleanup(() => {
      window.clearInterval(timer);
      window.removeEventListener("keydown", onKeyDown, true);
      epoch += 1;
    });
  });

  const toggle = async (task: ClockTaskDto, start: boolean) => {
    if (busy()) return;
    setBusy(true);
    try {
      const freshUuid = start ? await clockStart(task.uuid) : await clockStop(task.uuid);
      setBusy(false);
      await load(`toggle:${freshUuid}`);
    } catch (error) {
      props.onError(`Не удалось ${start ? "продолжить" : "остановить"} задачу: ${String(error)}`);
    } finally {
      setBusy(false);
    }
  };

  const openTask = (task: ClockTaskDto) => {
    setOpen(false);
    props.onOpenPage(task.page, task.uuid);
  };

  const onMenuKeyDown = (event: KeyboardEvent) => {
    if (event.key === "Tab") {
      setOpen(false);
      trigger.focus();
      return;
    }
    const items = Array.from(menu.querySelectorAll<HTMLButtonElement>("button:not(:disabled)"));
    const next = menuFocusIndex(event.key, items.indexOf(document.activeElement as HTMLButtonElement), items.length);
    if (next === null) return;
    event.preventDefault();
    event.stopPropagation();
    items[next]?.focus();
  };

  return (
    <div class="active-clocks">
      <button
        ref={trigger}
        type="button"
        class="topbar-btn active-clocks-trigger"
        classList={{ running: snapshot().running.length > 0 }}
        title="Активные часы"
        aria-label={`Активные часы: ${snapshot().running.length}`}
        aria-expanded={open()}
        onClick={() => {
          const next = !open();
          if (next) {
            const rect = trigger.getBoundingClientRect();
            const width = Math.min(480, window.innerWidth - 16);
            setPosition({
              left: clockMenuLeft(rect.left, width, window.innerWidth),
              top: rect.bottom + 6,
            });
            void load();
          }
          setOpen(next);
        }}
      >
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
          <circle cx="12" cy="13" r="8" />
          <path d="M12 9v4l2 2M9 2h6" />
        </svg>
        <Show when={snapshot().running.length > 0}>
          <span class="active-clocks-count">{snapshot().running.length}</span>
        </Show>
      </button>
      <Show when={open()}>
        <button type="button" class="menu-backdrop" aria-label="Закрыть часы" onClick={() => setOpen(false)} />
        <div
          ref={menu}
          class="block-menu active-clocks-menu"
          aria-label="Учёт времени"
          style={{ left: `${position().left}px`, top: `${position().top}px` }}
          onKeyDown={onMenuKeyDown}
        >
          <div class="active-clocks-title">Активные</div>
          <Show when={snapshot().running.length > 0} fallback={<div class="active-clocks-empty">Нет активных часов</div>}>
            <For each={snapshot().running}>
              {(task) => (
                <div class="active-clock-row">
                  <button
                    type="button"
                    class="active-clock-source"
                    data-clock-action={`open:${task.uuid}`}
                    onClick={() => openTask(task)}
                  >
                    <span class="active-clock-content">{task.content}</span>
                    <span class="active-clock-page">{task.page}</span>
                  </button>
                  <span class="active-clock-time">{clockLabel(task, now())}</span>
                  <button
                    type="button"
                    class="active-clock-toggle"
                    data-clock-action={`toggle:${task.uuid}`}
                    disabled={busy()}
                    onClick={() => void toggle(task, false)}
                  >
                    Остановить
                  </button>
                </div>
              )}
            </For>
          </Show>
          <Show when={snapshot().recent.length > 0}>
            <div class="active-clocks-title">Недавно остановленные</div>
            <For each={snapshot().recent}>
              {(task) => (
                <div class="active-clock-row">
                  <button
                    type="button"
                    class="active-clock-source"
                    data-clock-action={`open:${task.uuid}`}
                    onClick={() => openTask(task)}
                  >
                    <span class="active-clock-content">{task.content}</span>
                    <span class="active-clock-page">{task.page}</span>
                  </button>
                  <span class="active-clock-time">{clockLabel(task, now())}</span>
                  <button
                    type="button"
                    class="active-clock-toggle"
                    data-clock-action={`toggle:${task.uuid}`}
                    disabled={busy()}
                    onClick={() => void toggle(task, true)}
                  >
                    Продолжить
                  </button>
                </div>
              )}
            </For>
          </Show>
        </div>
      </Show>
    </div>
  );
}
