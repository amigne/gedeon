import adapter from '@sveltejs/adapter-static';
import { sveltekit } from '@sveltejs/kit/vite';
import { defineConfig } from 'vite';

export default defineConfig({
	plugins: [
		sveltekit({
			compilerOptions: {
				runes: ({ filename }) =>
					filename.split(/[/\\]/).includes('node_modules') ? undefined : true
			},
			// Application monopage : le backend Rust sert `index.html` pour toute route inconnue.
			adapter: adapter({ fallback: 'index.html' })
		})
	],
	server: {
		// En développement, l'API est servie par `gedeon serve` sur le port 8080.
		proxy: {
			'/api': 'http://127.0.0.1:8080',
			'/health': 'http://127.0.0.1:8080'
		}
	}
});
