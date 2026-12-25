export type AssetSave = (data: number[], mime: string) => Promise<string>;

export interface TextInputAdapter {
  readonly value: string;
  readonly selectionStart: number;
  readonly selectionEnd: number;
}

const pending = new WeakMap<object, Promise<unknown>>();

const SUPPORTED_MIME = new Set(["image/png", "image/jpeg", "image/gif", "image/webp", "application/x-qt-image"]);

export function insertAtCursor(
  text: string,
  start: number,
  end: number,
  insertion: string,
): { text: string; caret: number } {
  return {
    text: text.slice(0, start) + insertion + text.slice(end),
    caret: start + insertion.length,
  };
}

export function pasteImage(
  e: ClipboardEvent,
  textarea: TextInputAdapter,
  save: AssetSave,
  nativeSave?: () => Promise<string | null>,
): Promise<{ handled: boolean; text?: string; caret?: number; error?: string }> {
  const current = pending.get(textarea);
  if (current) {
    e.preventDefault();
    return Promise.resolve({ handled: true });
  }
  const items = Array.from(e.clipboardData?.items ?? []);
  const files = Array.from(e.clipboardData?.files ?? []);
  const item = items.find((item) =>
    SUPPORTED_MIME.has(item.type),
  );
  const file = item?.getAsFile() ?? files.find((file) =>
    SUPPORTED_MIME.has(file.type),
  );
  if (!file && (!nativeSave || items.length > 0 || files.length > 0)) {
    return Promise.resolve({ handled: false });
  }
  e.preventDefault();
  const operation = (async () => {
    try {
      const path = file
        ? await save(Array.from(new Uint8Array(await file.arrayBuffer())), file.type)
        : await nativeSave!();
      if (!path) {
        const text = e.clipboardData?.getData("text/plain") ?? "";
        return { handled: true, ...insertAtCursor(textarea.value, textarea.selectionStart, textarea.selectionEnd, text) };
      }
      const insertion = `![[../${path}]]`;
      return { handled: true, ...insertAtCursor(textarea.value, textarea.selectionStart, textarea.selectionEnd, insertion) };
    } catch (error) {
      return { handled: true, error: error instanceof Error ? error.message : String(error) };
    } finally {
      pending.delete(textarea);
    }
  })();
  pending.set(textarea, operation);
  return operation;
}

export async function waitForImagePaste(textarea: TextInputAdapter): Promise<void> {
  await pending.get(textarea);
}
