import { Mark, mergeAttributes } from '@tiptap/core';

export type SmallTextSize = 'sm' | 'xs';

declare module '@tiptap/core' {
  interface Commands<ReturnType> {
    smallText: {
      toggleSmallText: (size?: SmallTextSize) => ReturnType;
    };
  }
}

/**
 * Smaller-than-body text, stored as `<small>` (or `<small class="xs">` for the smaller step)
 * in the note, the same way underline is stored as `<u>`. Markdown has no text-size syntax,
 * so inline HTML is the portable option: it survives the source-mode round trip and still
 * renders in other Markdown apps.
 */
export const SmallText = Mark.create({
  name: 'smallText',

  addAttributes() {
    return {
      size: {
        default: 'sm' as SmallTextSize,
        parseHTML: (element: HTMLElement) =>
          element.classList.contains('xs') ? 'xs' : 'sm',
        renderHTML: (attributes: Record<string, unknown>) =>
          attributes.size === 'xs' ? { class: 'xs' } : {},
      },
    };
  },

  parseHTML() {
    return [{ tag: 'small' }];
  },

  renderHTML({ HTMLAttributes }) {
    return ['small', mergeAttributes(HTMLAttributes), 0];
  },

  addCommands() {
    return {
      toggleSmallText:
        (size: SmallTextSize = 'sm') =>
        ({ editor, commands }) => {
          const activeSize =
            (editor.getAttributes('smallText').size as SmallTextSize | undefined) ?? 'sm';
          // Pressing the same step again removes the mark; the other step replaces it.
          if (editor.isActive('smallText') && activeSize === size) {
            return commands.unsetMark(this.name);
          }
          return commands.setMark(this.name, { size });
        },
    };
  },
});
