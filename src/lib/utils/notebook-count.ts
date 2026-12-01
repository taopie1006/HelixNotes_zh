import type { NotebookEntry } from '../types';

/** Total notes in a notebook subtree, including every nested notebook. */
export function countNotesInNotebook(notebook: NotebookEntry): number {
	return notebook.note_count + notebook.children.reduce(
		(sum, child) => sum + countNotesInNotebook(child),
		0,
	);
}
