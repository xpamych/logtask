import { onCleanup, onMount } from "solid-js";
import type { JSX } from "solid-js";
import { defaultKeymap, history, historyKeymap, redo as redoCm, undo as undoCm } from "@codemirror/commands";
import { EditorState } from "@codemirror/state";
import { EditorView, keymap } from "@codemirror/view";
import { editRedo, editUndo } from "~/lib/api";
import { classifyEditorKey, selectAllAction, toggleInlineMarkup } from "./editorCommands";

export function BlockEditor(props: {
  initialValue: string;
  initialAnchor: number;
  mode: "live" | "source";
  onDraft: (text: string) => void;
  onSave: (text: string) => void;
  onCycleStatus: (text: string) => void;
  onCancel: () => void;
  onSplit: (text: string, start: number, end: number) => void;
  onIndent: (out: boolean, at: number, text: string) => void;
  onMerge: (direction: -1 | 1, text: string) => void;
  onNavigate: (direction: -1 | 1, text: string) => boolean;
  onExtendBlockSelection?: (direction: -1 | 1) => boolean;
  onSelectAll: () => void;
  onPaste?: (event: ClipboardEvent) => void;
  onKeyDown?: (event: KeyboardEvent) => boolean;
  ref?: (view: EditorView | null) => void;
}): JSX.Element {
  void props.mode;
  let host!: HTMLDivElement;
  let view: EditorView | undefined;
  let lastSelectAllAt = 0;
  onMount(() => {
    const run = (event: KeyboardEvent): boolean => {
      if (!view || event.isComposing || event.keyCode === 229) return false;
      if (props.onExtendBlockSelection && event.shiftKey && !event.ctrlKey && !event.metaKey && !event.altKey &&
          (event.key === "ArrowUp" || event.key === "ArrowDown")) {
        const direction = event.key === "ArrowUp" ? -1 : 1;
        const { head, assoc } = view.state.selection.main;
        const edge = direction < 0 ? 0 : view.state.doc.length;
        const caret = view.coordsAtPos(head, assoc < 0 ? -1 : 1);
        const boundary = view.coordsAtPos(edge, direction < 0 ? 1 : -1);
        // Перенос по ширине тоже образует отдельную строку в редакторе.
        const atEdge = head === edge || (caret && boundary && caret.top < boundary.bottom && boundary.top < caret.bottom);
        if (atEdge && props.onExtendBlockSelection(direction)) {
          event.preventDefault();
          event.stopPropagation();
          return true;
        }
      }
      if (props.onKeyDown?.(event)) return true;
      const command = classifyEditorKey(event, {
        value: view.state.doc.toString(),
        selectionStart: view.state.selection.main.from,
        selectionEnd: view.state.selection.main.to,
      });
      if (!command) return false;
      if (command !== "selectAllBlocks") lastSelectAllAt = 0;
      if (command === "navigateUp" || command === "navigateDown") {
        return props.onNavigate(command === "navigateUp" ? -1 : 1, view.state.doc.toString());
      }
      event.preventDefault();
      event.stopPropagation();
      const selection = view.state.selection.main;
      const text = view.state.doc.toString();
      switch (command) {
        case "split": props.onSplit(text, selection.from, selection.to); break;
        case "save": props.onSave(text); break;
        case "cycleStatus": props.onCycleStatus(text); break;
        case "cancel": props.onCancel(); break;
        case "indent": props.onIndent(false, selection.from, text); break;
        case "outdent": props.onIndent(true, selection.from, text); break;
        case "selectAllBlocks": {
          const now = performance.now();
          const action = selectAllAction(lastSelectAllAt, now);
          lastSelectAllAt = now;
          if (action === "text") {
            view.dispatch({ selection: { anchor: 0, head: view.state.doc.length } });
          } else {
            lastSelectAllAt = 0;
            props.onSelectAll();
          }
          break;
        }
        case "mergeUp": props.onMerge(-1, text); break;
        case "mergeDown": props.onMerge(1, text); break;
        case "undo": if (!undoCm(view)) void editUndo(); break;
        case "redo": if (!redoCm(view)) void editRedo(); break;
        case "bold":
        case "italic":
        case "strike":
        case "highlight": {
          const marker = command === "bold" ? "**" : command === "italic" ? "*" : command === "strike" ? "~~" : "^^";
          const next = toggleInlineMarkup(text, selection.from, selection.to, marker);
          view.dispatch({
            changes: { from: 0, to: view.state.doc.length, insert: next.text },
            selection: { anchor: next.start, head: next.end },
          });
          break;
        }
      }
      return true;
    };
    view = new EditorView({
      parent: host,
      state: EditorState.create({
        doc: props.initialValue,
        selection: { anchor: Math.min(props.initialAnchor, props.initialValue.length) },
        extensions: [
          history(),
          keymap.of([{ any: (target, event) => {
            if (target !== view) return false;
            return run(event);
          } }, ...defaultKeymap, ...historyKeymap]),
          EditorView.lineWrapping,
          EditorView.contentAttributes.of({ "aria-label": "Текст блока" }),
          EditorView.updateListener.of((update) => {
            if (update.docChanged) {
              lastSelectAllAt = 0;
              props.onDraft(update.state.doc.toString());
            }
          }),
          EditorView.domEventHandlers({
            blur: () => props.onSave(view?.state.doc.toString() ?? ""),
            paste: (event) => props.onPaste?.(event),
          }),
        ],
      }),
    });
    props.ref?.(view);
    const captureEditorCommand = (event: KeyboardEvent) => {
      if (!(event.ctrlKey || event.metaKey) || event.isComposing || event.keyCode === 229) return;
      const allowed = event.code === "KeyA" || event.code === "KeyZ" || event.code === "KeyB" || event.code === "KeyI" ||
        (event.shiftKey && (event.code === "KeyS" || event.code === "KeyH"));
      if (!allowed) return;
      if (run(event)) {
        event.preventDefault();
        event.stopImmediatePropagation();
      }
    };
    view.dom.addEventListener("keydown", captureEditorCommand, true);
    onCleanup(() => view?.dom.removeEventListener("keydown", captureEditorCommand, true));
    view.focus();
  });
  onCleanup(() => {
    props.ref?.(null);
    view?.destroy();
  });
  return <div ref={host} class="block-cm" />;
}
