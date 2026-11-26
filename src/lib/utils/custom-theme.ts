import type { CustomTheme, CustomThemeColors } from '$lib/types';

// Optional emphasis colors a custom theme can set in its JSON. Unset keys leave the CSS variable
// undefined, so the editor styles fall back to the regular text color and older themes are unchanged.
const OPTIONAL_COLOR_VARS: [keyof CustomThemeColors, string][] = [
	['bold_color', '--bold-color'],
	['italic_color', '--italic-color'],
	['bold_italic_color', '--bold-italic-color'],
	['hr_color', '--hr-color'],
];

export const CUSTOM_THEME_VARS = [
	'--bg-primary', '--bg-secondary', '--bg-tertiary',
	'--bg-hover', '--bg-active', '--bg-editor',
	'--text-primary', '--text-secondary', '--border-color',
	'--border-light', '--text-tertiary',
	...OPTIONAL_COLOR_VARS.map(([, cssVar]) => cssVar),
];

// A custom theme carries nine base colors, but the stylesheet also reads --border-light and
// --text-tertiary. Named themes set those in their own :root[data-theme] block; a custom theme
// has no such block, so without these they fall back to the light defaults in app.css and a dark
// custom theme draws near-white dividers. Derive them from the closest color the theme does have.
export function applyCustomThemeVars(root: HTMLElement, ct: CustomTheme) {
	const c = ct.colors;
	root.style.setProperty('--bg-primary', c.bg_primary);
	root.style.setProperty('--bg-secondary', c.bg_secondary);
	root.style.setProperty('--bg-tertiary', c.bg_tertiary);
	root.style.setProperty('--bg-hover', c.bg_hover);
	root.style.setProperty('--bg-active', c.bg_active);
	root.style.setProperty('--bg-editor', c.bg_editor);
	root.style.setProperty('--text-primary', c.text_primary);
	root.style.setProperty('--text-secondary', c.text_secondary);
	root.style.setProperty('--border-color', c.border_color);
	root.style.setProperty('--border-light', c.border_color);
	root.style.setProperty('--text-tertiary', c.text_secondary);
	for (const [key, cssVar] of OPTIONAL_COLOR_VARS) {
		const value = c[key]?.trim();
		if (value) root.style.setProperty(cssVar, value);
		else root.style.removeProperty(cssVar);
	}
}

export function clearCustomThemeVars(root: HTMLElement) {
	for (const v of CUSTOM_THEME_VARS) root.style.removeProperty(v);
}
