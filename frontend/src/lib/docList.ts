// Liste des documents : filtres appliqués aux documents déjà chargés (issue #101).
import type { DocumentSummary } from './api';

/** Filtres de la liste, tels que lus dans l'URL. */
export type ListFilters = Record<string, string | boolean>;

/** Filtres qui ne font qu'ajouter une valeur (vide → valeur). */
const ADDED = ['status', 'category_id', 'correspondent_id', 'tag_id'];

function tagSet(v: string | boolean | undefined): string[] {
	return typeof v === 'string' && v ? v.split(',').filter(Boolean) : [];
}

/**
 * Le passage de `prev` à `next` ne fait que restreindre la liste, avec des filtres que
 * l'on sait appliquer aux documents déjà chargés : ajout d'une catégorie, d'un
 * correspondant, d'une étiquette, d'un état, ou période resserrée. Les documents
 * chargés qui y répondent sont alors le début exact de la nouvelle liste (même tri),
 * et le serveur ne sert qu'à la compléter.
 */
export function narrows(prev: ListFilters, next: ListFilters): boolean {
	const keys = new Set([...Object.keys(prev), ...Object.keys(next)]);
	for (const k of keys) {
		const a = prev[k] ?? '';
		const b = next[k] ?? '';
		if (a === b) continue;
		if (ADDED.includes(k)) {
			if (a !== '') return false;
		} else if (k === 'tags') {
			const after = tagSet(b);
			if (!tagSet(a).every((t) => after.includes(t))) return false;
		} else if (k === 'date_from' || k === 'added_from') {
			if (a !== '' && (b === '' || b < a)) return false;
		} else if (k === 'date_to' || k === 'added_to') {
			if (a !== '' && (b === '' || b > a)) return false;
		} else {
			return false;
		}
	}
	return true;
}

/** Le document répond aux filtres que `narrows` sait appliquer. */
export function matches(d: DocumentSummary, f: ListFilters): boolean {
	const s = (k: string) => (typeof f[k] === 'string' ? (f[k] as string) : '');
	if (s('status') && d.status !== s('status')) return false;
	if (s('category_id') && d.category_id !== s('category_id')) return false;
	if (s('correspondent_id') && d.correspondent_id !== s('correspondent_id')) return false;
	if (s('tag_id') && !d.tag_ids.includes(s('tag_id'))) return false;
	if (!tagSet(f.tags).every((t) => d.tag_ids.includes(t))) return false;
	const day = d.document_date ?? '';
	if (s('date_from') && (!day || day < s('date_from'))) return false;
	if (s('date_to') && (!day || day > s('date_to'))) return false;
	// Date d'ajout : jour UTC, comme le serveur.
	const added = d.created_at.slice(0, 10);
	if (s('added_from') && added < s('added_from')) return false;
	if (s('added_to') && added > s('added_to')) return false;
	return true;
}
