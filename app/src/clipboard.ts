/**
 * Puts text that is still being fetched on the clipboard. Call it directly
 * from the click: WebKit allows a clipboard write only while it handles the
 * click, so the write starts at once and is given the text as a promise.
 */
export async function copyText(text: Promise<string>): Promise<void> {
  if (typeof ClipboardItem !== "undefined") {
    const blob = text.then((t) => new Blob([t], { type: "text/plain" }));
    try {
      await navigator.clipboard.write([new ClipboardItem({ "text/plain": blob })]);
      return;
    } catch {
      // Report a failed fetch as itself; for a refused write, try the plain way.
      await text;
    }
  }
  const ready = await text;
  try {
    await navigator.clipboard.writeText(ready);
  } catch (e) {
    if (!copyBySelection(ready)) throw e;
  }
}

/** The older way to copy, which needs no clipboard permission from the WebView. */
function copyBySelection(text: string): boolean {
  const focused = document.activeElement;
  const area = document.createElement("textarea");
  area.value = text;
  area.style.position = "fixed";
  area.style.opacity = "0";
  document.body.append(area);
  area.select();
  try {
    return document.execCommand("copy");
  } catch {
    return false;
  } finally {
    area.remove();
    if (focused instanceof HTMLElement) focused.focus();
  }
}
