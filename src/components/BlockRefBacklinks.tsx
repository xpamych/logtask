import { For, Show, createSignal, onCleanup, onMount } from "solid-js";
import type { JSX } from "solid-js";
import { Portal } from "solid-js/web";
import type { BacklinkDto } from "~/lib/api";
import { IconLink } from "./icons";
import { RichText } from "./RichText";

export function BlockRefBacklinks(props: {
  items: BacklinkDto[];
  onOpenPage?: (name: string, uuid?: string) => void;
}): JSX.Element {
  const [open, setOpen] = createSignal(false);
  const [position, setPosition] = createSignal({ x: 8, y: 8 });
  let menuEl: HTMLSpanElement | undefined;
  let triggerEl: HTMLSpanElement | undefined;
  const stop = (event: Event) => event.stopPropagation();
  const closeOutside = (event: PointerEvent) => {
    const target = event.target as Node | null;
    if (!triggerEl?.contains(target) && !menuEl?.contains(target)) setOpen(false);
  };
  onMount(() => document.addEventListener("pointerdown", closeOutside));
  onCleanup(() => document.removeEventListener("pointerdown", closeOutside));
  const show = (target: HTMLElement) => {
    const rect = target.querySelector("button")?.getBoundingClientRect();
    if (rect) {
      setPosition({
        x: Math.max(8, Math.min(rect.left, window.innerWidth - 428)),
        y: rect.bottom + 304 > window.innerHeight
          ? Math.max(8, rect.top - 304)
          : rect.bottom + 4,
      });
    }
    setOpen(true);
  };

  return (
    <Show when={props.items.length > 0}>
      <span
        ref={triggerEl}
        class="block-ref-backlinks"
        onPointerDown={stop}
        onClick={stop}
        onMouseEnter={(event) => show(event.currentTarget)}
        onFocusIn={(event) => show(event.currentTarget)}
        onKeyDown={(event) => {
          if (event.key === "Escape") setOpen(false);
        }}
        onFocusOut={(event) => {
          const target = event.relatedTarget as Node | null;
          if (!event.currentTarget.contains(target) && !menuEl?.contains(target)) setOpen(false);
        }}
      >
        <button
          type="button"
          class="block-ref-backlinks-toggle"
          aria-label={`Обратные ссылки на блок: ${props.items.length}`}
          aria-expanded={open()}
          onClick={(event) => {
            if (open()) setOpen(false);
            else show(event.currentTarget.parentElement!);
          }}
        >
          <IconLink size={12} />
          <span>{props.items.length}</span>
        </button>
        <Show when={open()}>
          <Portal mount={document.body}>
          <span
            ref={menuEl}
            class="block-menu block-ref-backlinks-menu"
            role="dialog"
            aria-label="Обратные ссылки на блок"
            style={{ left: `${position().x}px`, top: `${position().y}px`, right: "auto" }}
          >
            <span class="block-menu-title">Ссылки на блок · {props.items.length}</span>
            <span class="backlinks-list">
              <For each={props.items}>
                {(item) => (
                  <button
                    type="button"
                    class="backlink"
                    title={`Открыть блок на странице ${item.page}`}
                    onClick={(event) => {
                      event.stopPropagation();
                      setOpen(false);
                      props.onOpenPage?.(item.page, item.uuid);
                    }}
                  >
                    <span class="backlink-from">{item.page}</span>
                    <Show when={item.status}>
                      {(status) => <span class="backlink-status">{status()}</span>}
                    </Show>
                    <span class="backlink-text">
                      <RichText text={item.text || "Пустой блок"} onOpenPage={props.onOpenPage} />
                    </span>
                  </button>
                )}
              </For>
            </span>
          </span>
          </Portal>
        </Show>
      </span>
    </Show>
  );
}
