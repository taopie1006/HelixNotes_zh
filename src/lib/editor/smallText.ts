import { Mark, mergeAttributes } from '@tiptap/core';

declare module '@tiptap/core' {
  interface Commands<ReturnType> {
    smallText: {
      toggleSmallText: () => ReturnType;
    };
  }
}

/**
 * Smaller-than-body text, stored as `<small>` in the note (same convention as
 * underline's `<u>`). Typical use: captions under images that should read one
 * step below the paragraph size.
 */
export const SmallText = Mark.create({
  name: 'smallText',

  parseHTML() {
    return [{ tag: 'small' }];
  },

  renderHTML({ HTMLAttributes }) {
    return ['small', mergeAttributes(HTMLAttributes), 0];
  },

  addCommands() {
    return {
      toggleSmallText: () => ({ commands }) => commands.toggleMark(this.name),
    };
  },
});
