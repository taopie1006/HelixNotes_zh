<script lang="ts">
	import { tick } from 'svelte';
	import Editor from '../../src/lib/components/Editor.svelte';
	import { appConfig, activeNote, activeNotePath, editorDirty, readOnly, sourceMode } from '../../src/lib/stores/app';
	import { selectEditorMode } from '../../src/lib/editor/mode';
	import { applyLanguage } from '../../src/lib/i18n';
	import type { AppConfig, NoteContent } from '../../src/lib/types';

	let editor = $state<Editor>();
	const front = '---\nid: secret-id\ntitle: Secret\ntags: []\npinned: false\ncreated: 2026-01-01T00:00:00Z\nmodified: 2026-01-01T00:00:00Z\n---\n';
	const body = ['# Secret', '', ...Array.from({ length: 12 }, (_, index) => `Paragraph ${index + 1}`).flatMap((line) => [line, ''])].join('\n').trimEnd();
	let note: NoteContent = {
		path: '/vault/Secret.md',
		meta: { id: 'secret-id', title: 'Secret', tags: [], pinned: false, created: '2026-01-01T00:00:00Z', modified: '2026-01-01T00:00:00Z' },
		content: body,
		raw: `${front}${body}\n`,
	};

	applyLanguage('en');
	appConfig.set({ active_vault: '/vault', vaults: [{ path: '/vault', name: 'Work' }], enable_wiki_links: false,
		hide_title_in_body: false, title_mode: 'input', show_line_numbers: false, default_view_mode: true,
		new_note_editor_mode: 'rich' } as AppConfig);
	activeNote.set(structuredClone(note));
	activeNotePath.set(note.path);
	editorDirty.set(false);
	sourceMode.set(false);
	selectEditorMode('rich');

	const calls: Array<{ command: string; args: any }> = [];
	const unexpected: string[] = [];
	(window as any).__TAURI_INTERNALS__.invoke = async (command: string, args: any) => {
		calls.push({ command, args });
		if (command === 'plugin:event|listen') return 1;
		if (command.startsWith('plugin:event|') || command.startsWith('plugin:window|')) return;
		if (command === 'read_note') return structuredClone(note);
		if (command === 'save_note') {
			note = { ...note, meta: args.meta, content: args.body, raw: `${front}${args.body}\n` };
			return structuredClone(note);
		}
		unexpected.push(command);
		return undefined;
	};

	let initialized = false;
	$effect(() => {
		if (editor && !initialized) {
			initialized = true;
			editor.loadNote(note.path, note.content);
			void tick().then(() => {
				readOnly.set(false);
				selectEditorMode('rich');
			});
		}
	});

	const panelButton = () => document.querySelector('.secret-panel-actions .primary') as HTMLButtonElement | null;

	Object.assign(window, {
		secretFixture: {
			ready: () => !!document.querySelector('.ProseMirror'),
			snapshot: () => {
				const blocks = [...document.querySelectorAll('.ProseMirror > *')];
				const card = document.querySelector('.ProseMirror .secret-block');
				const box = card?.getBoundingClientRect();
				return {
					panel: !!document.querySelector('.secret-panel'),
					blocksOnScreen: document.querySelectorAll('.ProseMirror .secret-block').length,
					cardIndex: card ? blocks.indexOf(card) : -1,
					cardInViewport: box ? box.top >= 0 && box.bottom <= window.innerHeight : false,
					selected: document.querySelector('.ProseMirror .secret-block.ProseMirror-selectednode') !== null,
					html: document.querySelector('.ProseMirror')?.innerHTML ?? '',
					body: editor?.getCurrentBody() ?? '',
					error: document.querySelector('.secret-modal-error')?.textContent ?? '',
					buttonDisabled: panelButton()?.disabled ?? null,
					buttonText: panelButton()?.textContent?.trim() ?? '',
					unexpected: [...unexpected],
					calls: calls.map((entry) => entry.command),
				};
			},
		},
	});
</script>

<main>
	<Editor bind:this={editor} />
</main>

<style>
	:global(:root) {
		--bg-primary: #fff; --bg-secondary: #f3f5f7; --bg-hover: #e7edf0; --text-primary: #20252b;
		--text-secondary: #626e79; --text-tertiary: #79838d; --accent: #276e68; --accent-hover: #1f5e59;
		--border-color: #ced6dc; --border-light: #e4e9ed; --editor-font-size: 16px; --editor-line-height: 1.6;
	}
	:global(body) { margin: 0; }
	:global(main) { height: 100vh; }
</style>
