import assert from 'node:assert/strict';
import test from 'node:test';
import { countNotesInNotebook } from './notebook-count.ts';

function notebook(name, note_count, children = []) {
  return { name, path: name, relative_path: name, note_count, children };
}

test('parent notebooks count notes in nested notebooks', () => {
  const tree = notebook('root', 0, [
    notebook('a', 2, [notebook('a-1', 3), notebook('a-2', 0, [notebook('a-2-1', 1)])]),
    notebook('b', 4),
  ]);

  assert.equal(countNotesInNotebook(tree), 10);
  assert.equal(countNotesInNotebook(tree.children[0]), 6);
  assert.equal(countNotesInNotebook(tree.children[1]), 4);
});

test('empty and leaf notebooks keep their direct count', () => {
  assert.equal(countNotesInNotebook(notebook('empty', 0)), 0);
  assert.equal(countNotesInNotebook(notebook('leaf', 7)), 7);
});
