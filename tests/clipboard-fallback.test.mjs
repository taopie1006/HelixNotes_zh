import assert from 'node:assert/strict';
import test from 'node:test';

const { copyTextToClipboard, copyPngToClipboard } = await import('../src/lib/api.ts');

function setup(nativeFails, webviewFails = false) {
  const calls = [];
  globalThis.window = { __TAURI_INTERNALS__: { invoke: async command => {
    calls.push(command);
    if (nativeFails) throw new Error('X11 server connection timed out because it was unreachable');
  } } };
  const clipboard = {
    writeText: async text => { calls.push(`webview:text:${text}`); if (webviewFails) throw new Error('denied'); },
    write: async items => { calls.push(`webview:items:${items.length}`); if (webviewFails) throw new Error('denied'); },
  };
  Object.defineProperty(globalThis, 'navigator', { value: { clipboard }, configurable: true });
  globalThis.ClipboardItem = class { constructor(data) { this.data = data; } };
  return calls;
}

test('native clipboard copy is used when it works, without touching the webview clipboard', async () => {
  const calls = setup(false);
  await copyTextToClipboard('/vault/Note.md');
  assert.deepEqual(calls, ['copy_text_to_clipboard']);
});

test('a failed native copy (sandboxed Flatpak on Hyprland) falls back to the webview clipboard', async () => {
  let calls = setup(true);
  await copyTextToClipboard('/vault/Note.md');
  assert.deepEqual(calls, ['copy_text_to_clipboard', 'webview:text:/vault/Note.md']);
  calls = setup(true);
  await copyPngToClipboard(new Uint8Array([137, 80, 78, 71]));
  assert.deepEqual(calls, ['copy_png_to_clipboard', 'webview:items:1']);
});

test('when both clipboards fail, the native error is reported', async () => {
  setup(true, true);
  await assert.rejects(copyTextToClipboard('x'), /X11 server connection timed out/);
});
