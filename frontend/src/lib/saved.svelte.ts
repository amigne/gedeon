import { api } from './api';

export interface SavedSearch {
	id: string;
	name: string;
	query: string;
	pinned: boolean;
	position: number;
	created_at: string;
}

/** Recherches enregistrées de l'utilisateur (F-33), partagées entre le menu et les pages. */
class SavedState {
	items = $state<SavedSearch[]>([]);
	loaded = false;

	get pinned() {
		return this.items.filter((s) => s.pinned);
	}

	async load(force = false) {
		if (this.loaded && !force) return;
		this.items = await api.get<SavedSearch[]>('/saved-searches');
		this.loaded = true;
	}

	async create(name: string, query: string, pinned: boolean) {
		await api.post('/saved-searches', { name, query, pinned });
		await this.load(true);
	}

	async update(s: SavedSearch, changes: Partial<Pick<SavedSearch, 'name' | 'query' | 'pinned'>>) {
		await api.put(`/saved-searches/${s.id}`, { name: s.name, query: s.query, pinned: s.pinned, ...changes });
		await this.load(true);
	}

	async remove(s: SavedSearch) {
		await api.delete(`/saved-searches/${s.id}`);
		await this.load(true);
	}

	reset() {
		this.items = [];
		this.loaded = false;
	}
}

export const saved = new SavedState();

/** Paramètres de liste normalisés (sans pagination), pour comparer et enregistrer. */
export function listQuery(params: { entries(): IterableIterator<[string, string]> }): string {
	// eslint-disable-next-line svelte/prefer-svelte-reactivity -- local, never read again after the return
	const p = new URLSearchParams();
	for (const [k, v] of [...params.entries()].sort(([a], [b]) => a.localeCompare(b))) {
		if (v !== '' && k !== 'offset' && k !== 'done') p.append(k, v);
	}
	return p.toString();
}

/** Découpe un extrait en morceaux surlignés ou non (marqueurs U+2063 / U+2064, jamais de HTML). */
export function highlight(snippet: string): { text: string; hit: boolean }[] {
	const out: { text: string; hit: boolean }[] = [];
	for (const part of snippet.split('\u2063')) {
		const end = part.indexOf('\u2064');
		const hit = end >= 0 ? part.slice(0, end) : null;
		const rest = end >= 0 ? part.slice(end + 1) : part;
		if (hit !== null && hit !== '') out.push({ text: hit, hit: true });
		if (rest) out.push({ text: rest.replaceAll('\u2064', ''), hit: false });
	}
	return out;
}
