import { For, Show, createEffect, createSignal, onMount } from "solid-js";
import type { JSX } from "solid-js";
import type { BlockRefDto } from "~/lib/api";
import type { InlineSegment } from "~/lib/text";
import { parseInline, splitMdBlocks, unescapeLeadingDash } from "~/lib/text";
import { blockRefsResolve, faviconDataUrl, openExternal, webTitle } from "~/lib/api";
import { LatestRequest, uniqueBlockRefIds } from "~/lib/blockRefs";
import { AssetImage } from "./AssetImage";
import { CodeBlock } from "./CodeBlock";
import { IconLink } from "./icons";

/** Favicon домена ссылки: грузится в Rust (webview https не может);
 *  если иконки нет — запасной значок-цепочка */
function FavIcon(props: { url: string }): JSX.Element {
  const [src, setSrc] = createSignal<string | null>(null);
  onMount(async () => {
    try {
      setSrc(await faviconDataUrl(props.url));
    } catch {
      setSrc(null);
    }
  });
  return (
    <Show
      when={src()}
      fallback={
        <span class="extlink-icon">
          <IconLink size={12} />
        </span>
      }
    >
      {(s) => <img class="favicon" src={s()} alt="" />}
    </Show>
  );
}

/** Голый URL: показываем заголовок страницы (подтягивается из <title>),
 *  пока грузится или недоступен — сам URL */
function BareUrlText(props: { url: string }): JSX.Element {
  const [title, setTitle] = createSignal<string | null>(null);
  onMount(async () => {
    try {
      setTitle(await webTitle(props.url));
    } catch {
      /* фолбэк — сам URL */
    }
  });
  return <>{title() ?? props.url}</>;
}

/** Текст блока без md-разметки: [[ссылки]], #теги, **жирный**, *курсив*,
 *  ~~зачёркнутый~~, `код`, ^^подсветка^^, ((block refs)), заголовки и код.
 *  Разметка видна только в режиме редактирования. Рендер — только
 *  JSX-сегменты, никакого innerHTML. */
export function RichText(props: {
  text: string;
  onOpenPage?: (name: string, uuid?: string) => void;
}): JSX.Element {
  const blocks = () => splitMdBlocks(props.text.trim());
  const [refs, setRefs] = createSignal<Record<string, BlockRefDto>>({});
  const requests = new LatestRequest();

  createEffect(() => {
    const ids = uniqueBlockRefIds(
      blocks().flatMap((block) => {
        if (block.kind === "code") return [];
        if (block.kind === "table") {
          return [...block.headers, ...block.rows.flat()].flatMap(parseInline);
        }
        return parseInline(block.text);
      }),
    );
    const epoch = requests.next();
    setRefs({});
    if (ids.length === 0) {
      setRefs({});
      return;
    }
    const resolve = (retry: boolean) => {
      void blockRefsResolve(ids).then((resolved) => {
        if (!requests.isCurrent(epoch)) return;
        setRefs(Object.fromEntries(resolved.map((target) => [target.uuid, target])));
        if (retry && resolved.some((target) => !target.found)) {
          window.setTimeout(() => {
            if (requests.isCurrent(epoch)) resolve(false);
          }, 700);
        }
      }).catch(() => {
        if (requests.isCurrent(epoch)) setRefs({});
      });
    };
    resolve(true);
  });

  const link = (seg: InlineSegment) => (
    <span
      class={seg.type === "link" ? "wikilink" : "hashtag"}
      title={props.onOpenPage ? `Открыть «${seg.target}»` : undefined}
      onClick={(e) => {
        if (!props.onOpenPage) return;
        e.stopPropagation();
        props.onOpenPage(seg.target ?? "");
      }}
    >
      {seg.text}
    </span>
  );

  const blockRef = (seg: InlineSegment): JSX.Element => {
    const uuid = seg.target ?? "";
    return (
      <Show when={refs()[uuid]} fallback={seg.text}>
        {(target) => (
          <Show
            when={target().found}
            fallback={<span class="block-ref-missing" title="Блок не найден">{seg.text}</span>}
          >
            <button
              type="button"
              class="block-ref"
              data-uuid={uuid}
              aria-label={`${target().text} — открыть блок на странице ${target().page}`}
              title={`Открыть блок на странице ${target().page}`}
              onClick={(event) => {
                event.stopPropagation();
                props.onOpenPage?.(target().page, target().blockUuid);
              }}
            >
              {target().text}
            </button>
          </Show>
        )}
      </Show>
    );
  };

  const renderSegments = (segs: InlineSegment[]): JSX.Element => (
    <For each={segs}>
      {(seg) => {
        switch (seg.type) {
          case "image":
            return <AssetImage src={seg.target ?? ""} alt={seg.text} />;
          case "url":
            return (
              <span
                class="extlink"
                title={`Открыть в браузере: ${seg.target}`}
                onClick={(e) => {
                  e.stopPropagation();
                  void openExternal(seg.target ?? "");
                }}
              >
                <FavIcon url={seg.target ?? ""} />
                {seg.text === seg.target ? (
                  <BareUrlText url={seg.target ?? ""} />
                ) : (
                  seg.text
                )}
              </span>
            );
          case "link":
          case "tag":
            return link(seg);
          case "blockRef":
            return blockRef(seg);
          case "bold":
            return <strong>{renderSegments(seg.children ?? [])}</strong>;
          case "italic":
            return <em>{renderSegments(seg.children ?? [])}</em>;
          case "strike":
            return <s>{renderSegments(seg.children ?? [])}</s>;
          case "code":
            return <code class="md-code">{seg.text}</code>;
          case "highlight":
            return <mark class="md-highlight">{renderSegments(seg.children ?? [])}</mark>;
          default:
            return unescapeLeadingDash(seg.text);
        }
      }}
    </For>
  );

  return (
    <For each={blocks()}>
      {(blk) => {
        if (blk.kind === "code") {
          return <CodeBlock text={blk.text} lang={blk.lang} />;
        }
        if (blk.kind === "table") {
          return (
            <div class="md-table-wrapper" tabindex="0" role="region" aria-label="Таблица">
              <table class="md-table">
                <thead>
                  <tr>
                    <For each={blk.headers}>
                      {(header, column) => (
                        <th scope="col" style={{ "text-align": blk.align[column()] ?? "left" }}>
                          {renderSegments(parseInline(header))}
                        </th>
                      )}
                    </For>
                  </tr>
                </thead>
                <tbody>
                  <For each={blk.rows}>
                    {(row) => (
                      <tr>
                        <For each={row}>
                          {(cell, column) => (
                            <td style={{ "text-align": blk.align[column()] ?? "left" }}>
                              {renderSegments(parseInline(cell))}
                            </td>
                          )}
                        </For>
                      </tr>
                    )}
                  </For>
                </tbody>
              </table>
            </div>
          );
        }
        if (blk.kind === "heading") {
          return (
            <span class={`md-line md-h md-h${blk.level}`}>
              {renderSegments(parseInline(blk.text))}
            </span>
          );
        }
        return <span class="md-line">{renderSegments(parseInline(blk.text))}</span>;
      }}
    </For>
  );
}
