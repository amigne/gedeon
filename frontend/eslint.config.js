import js from '@eslint/js';
import svelte from 'eslint-plugin-svelte';
import globals from 'globals';
import ts from 'typescript-eslint';

export default ts.config(
	{ ignores: ['build/', '.svelte-kit/', 'node_modules/', 'src/lib/paraglide/'] },
	js.configs.recommended,
	ts.configs.recommended,
	svelte.configs.recommended,
	{ languageOptions: { globals: { ...globals.browser, ...globals.node } } },
	{
		files: ['**/*.svelte', '**/*.svelte.ts'],
		languageOptions: { parserOptions: { parser: ts.parser } }
	},
	{
		// The TypeScript compiler (pnpm run check) already reports undefined names, types included.
		files: ['**/*.ts', '**/*.svelte'],
		rules: { 'no-undef': 'off' }
	},
	{
		rules: {
			// A leading underscore marks a value left out on purpose.
			'@typescript-eslint/no-unused-vars': ['error', { argsIgnorePattern: '^_', varsIgnorePattern: '^_' }],
			// Gedeon is always served at the root of its host name: there is no base path to resolve.
			'svelte/no-navigation-without-resolve': 'off',
			// `{'…' /* texte-ok */}` marks a text that is not translated (scripts/lint-texts.mjs).
			'svelte/no-useless-mustaches': ['error', { ignoreIncludesComment: true }]
		}
	}
);
