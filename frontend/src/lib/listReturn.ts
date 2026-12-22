// Retour à la liste des documents telle qu'on l'a quittée (issue #89) : la liste
// retient sa requête (onglet, filtres, recherche, tri) pour la session de l'onglet.

const KEY = 'gedeon.documents.search';

/** Retient la requête courante de la liste (`?status=sample&q=…`, ou vide). */
export function rememberList(search: string) {
	try {
		sessionStorage.setItem(KEY, search);
	} catch {
		/* stockage indisponible : retour à la liste par défaut */
	}
}

/** Adresse de la liste telle qu'on l'a quittée, ou `/documents` à défaut. */
export function listUrl(): string {
	try {
		const s = sessionStorage.getItem(KEY) ?? '';
		return s.startsWith('?') ? `/documents${s}` : '/documents';
	} catch {
		return '/documents';
	}
}
