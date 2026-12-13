// File de classement (F-20) et de revue (F-26) : enchaînement des documents
// « à classer » ou « à vérifier », du plus ancien au plus récent.
import { api, query, type DocumentPage } from './api';

export type QueueMode = 'inbox' | 'review';

export function isQueueMode(v: string | null): v is QueueMode {
	return v === 'inbox' || v === 'review';
}

const key = (mode: QueueMode) => `gedeon.skipped.${mode}`;

function skipped(mode: QueueMode): string[] {
	try {
		return JSON.parse(sessionStorage.getItem(key(mode)) ?? '[]');
	} catch {
		return [];
	}
}

/** Met un document de côté pour la session (« Passer »). */
export function skip(mode: QueueMode, id: string) {
	const list = skipped(mode);
	if (!list.includes(id)) sessionStorage.setItem(key(mode), JSON.stringify([...list, id].slice(-500)));
}

export function resetQueue(mode: QueueMode) {
	sessionStorage.removeItem(key(mode));
}

/** Prochain document de la file (hors document courant et documents passés). */
export async function next(mode: QueueMode, current?: string): Promise<{ id: string | null; remaining: number }> {
	const page = await api.get<DocumentPage>(`/documents${query({ status: mode, sort: 'added_asc', limit: 200 })}`);
	const skip = new Set(skipped(mode));
	const todo = page.items.filter((d) => d.id !== current && !skip.has(d.id));
	return { id: todo[0]?.id ?? null, remaining: page.total - (page.items.length - todo.length) };
}

export function queueUrl(mode: QueueMode, id: string) {
	return `/documents/${id}?file=${mode}`;
}
