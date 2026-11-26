import assert from 'node:assert/strict';
import test from 'node:test';
import { EditorState } from '@codemirror/state';
import { markdown } from '@codemirror/lang-markdown';
import { ensureSyntaxTree } from '@codemirror/language';
import { SLASH_COMMANDS, applySlashCommand, matchSlashCommands, slashQuery } from '../src/lib/editor/source/slash-commands.ts';

function state(text, readOnly = false) {
  const caret = text.indexOf('§');
  const doc = text.replace('§', '');
  const s = EditorState.create({ doc, selection: { anchor: caret }, extensions: [markdown(), EditorState.readOnly.of(readOnly)] });
  ensureSyntaxTree(s, s.doc.length, 5000);
  return s;
}
const cmd = id => SLASH_COMMANDS.find(c => c.id === id);
function run(text, id) {
  const s = state(text);
  const q = slashQuery(s);
  assert.ok(q, `menu opens for ${JSON.stringify(text)}`);
  const next = s.update(applySlashCommand(s, q.from, s.selection.main.head, cmd(id))).state;
  const head = next.selection.main.head;
  return next.doc.toString().slice(0, head) + '§' + next.doc.toString().slice(head);
}

test('the menu opens only for "/" at a line start or after a space, in Edit mode, outside code', () => {
  assert.deepEqual(slashQuery(state('/h§')), { from: 0, query: 'h' });
  assert.deepEqual(slashQuery(state('some text /bo§')), { from: 10, query: 'bo' });
  assert.equal(slashQuery(state('and/or§')), null, 'mid-word slash');
  assert.equal(slashQuery(state('https://example.com/§')), null, 'URL');
  assert.equal(slashQuery(state('/ §')), null, 'slash then space');
  assert.equal(slashQuery(state('/h2§', true)), null, 'read-only view mode');
  assert.equal(slashQuery(state('```\n/h2§\n```')), null, 'fenced code');
  assert.equal(slashQuery(state('text `/h2§` more')), null, 'inline code');
});

test('commands match by id, English name and translated name; no match closes the menu', () => {
  assert.equal(matchSlashCommands('h2')[0].id, 'h2');
  assert.equal(matchSlashCommands('todo')[0].id, 'todo');
  assert.ok(matchSlashCommands('heading').every(c => c.id.startsWith('h')));
  const zh = key => ({ 'ui.bold': '粗体', 'ui.heading_2': '标题 2' })[key] ?? key;
  assert.equal(matchSlashCommands('粗体', zh)[0].id, 'bold');
  assert.equal(matchSlashCommands('标题2', zh)[0].id, 'h2');
  assert.deepEqual(matchSlashCommands('zzz'), []);
  assert.equal(matchSlashCommands('').length, SLASH_COMMANDS.length);
});

test('line commands set or replace the line prefix and keep the text', () => {
  assert.equal(run('/h2§', 'h2'), '## §');
  assert.equal(run('Groceries /todo§', 'todo'), '- [ ] Groceries§');
  assert.equal(run('# Old title /h3§', 'h3'), '### Old title§');
  assert.equal(run('- item /numbered§', 'numbered'), '1. item§');
  assert.equal(run('  nested /bullet§', 'bullet'), '  - nested§');
  assert.equal(run('/quote§ tail', 'quote'), '> §tail');
  assert.equal(run('  /bullet§', 'bullet'), '  - §');
});

test('inline commands wrap at the caret; block commands get their own line', () => {
  assert.equal(run('Make this /bold§', 'bold'), 'Make this **§**');
  assert.equal(run('/link§', 'link'), '[§](https://)');
  assert.equal(run('/code§', 'code'), '```\n§\n```');
  assert.equal(run('/divider§', 'divider'), '---\n§');
  assert.equal(run('/table§', 'table'), '| § |  |\n| --- | --- |\n|  |  |');
  assert.equal(run('Intro /code§', 'code'), 'Intro\n```\n§\n```');
});
