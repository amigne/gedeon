import { paraglideVitePlugin } from '@inlang/paraglide-js';
import adapter from '@sveltejs/adapter-static';
import { sveltekit } from '@sveltejs/kit/vite';
import type { Plugin } from 'vite';
import { defineConfig } from 'vitest/config';

/**
 * La CSP de Gedeon n'autorise aucun style en ligne (`style-src 'self'`) : un attribut
 * `style="…"` du balisage est bloqué par le navigateur. Le composant racine de
 * SvelteKit en porte un sur sa zone d'annonce aux lecteurs d'écran
 * (`#svelte-announcer`). On le convertit avant compilation en directives `style:`,
 * que Svelte applique par le CSSOM (`element.style`), autorisé par la CSP.
 */
function strictCspRoot(): Plugin {
	const root = /[/\\]@sveltejs[/\\]kit[/\\]src[/\\]runtime[/\\]components[/\\]root\.svelte$/;
	return {
		name: 'gedeon-strict-csp-root',
		enforce: 'pre',
		transform(code, id) {
			if (!root.test(id.split('?')[0])) return;
			const out = code.replace(/\sstyle="([^"{}]*)"/g, (_, decls: string) =>
				decls
					.split(';')
					.map((d) => d.trim())
					.filter(Boolean)
					.map((d) => {
						const i = d.indexOf(':');
						return ` style:${d.slice(0, i).trim()}="${d.slice(i + 1).trim()}"`;
					})
					.join('')
			);
			if (/\sstyle="/.test(out)) {
				this.error('root.svelte : attribut style= non converti (CSP stricte)');
			}
			return { code: out, map: null };
		}
	};
}

export default defineConfig({
	plugins: [
		strictCspRoot(),
		// Messages de l'interface (messages/*.json), compilés en fonctions typées. La langue
		// active est choisie par src/lib/i18n.ts.
		paraglideVitePlugin({
			project: './project.inlang',
			outdir: './src/lib/paraglide',
			strategy: ['baseLocale'],
			emitTsDeclarations: true
		}),
		sveltekit({
			compilerOptions: {
				runes: ({ filename }) =>
					filename.split(/[/\\]/).includes('node_modules') ? undefined : true
			},
			// Application monopage : le backend Rust sert `index.html` pour toute route inconnue.
			adapter: adapter({ fallback: 'index.html' })
		})
	],
	// Unit tests (pnpm run test): the logic of src/lib that needs no component.
	test: { environment: 'jsdom', include: ['tests/**/*.test.ts'], restoreMocks: true, unstubGlobals: true },
	server: {
		// En développement, l'API est servie par `gedeon serve` sur le port 8080.
		proxy: {
			'/api': 'http://127.0.0.1:8080',
			'/health': 'http://127.0.0.1:8080'
		}
	}
});
