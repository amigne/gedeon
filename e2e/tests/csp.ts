// Politique de sécurité du contenu (CSP) : aucune violation sur les pages principales.
// La CSP n'autorise ni script ni style en ligne (attributs style= compris) ; un
// attribut style="…" ajouté par mégarde serait bloqué en silence par le navigateur.
// Ces outils le signalent.

import { expect, type Page } from '@playwright/test';
import { unique } from './fixtures';

/** Relève les violations de CSP : événement `securitypolicyviolation` et console. */
export function watchCsp(page: Page): string[] {
	const violations: string[] = [];
	page.on('console', (msg) => {
		const text = msg.text();
		if (/Content Security Policy|CSP violation/i.test(text)) violations.push(`${page.url()} : ${text}`);
	});
	// Remonte l'événement du document vers la console, à chaque chargement de page.
	void page.addInitScript(() => {
		document.addEventListener('securitypolicyviolation', (e) => {
			console.error(
				`CSP violation: ${e.violatedDirective} ${e.blockedURI || ''} ${e.sourceFile || ''}:${e.lineNumber || ''}`
			);
		});
	});
	return violations;
}

/**
 * Parcourt les pages principales avec une session déjà ouverte (pas de nouvelle
 * connexion : la limitation des tentatives compte aussi les connexions réussies) et
 * vérifie qu'aucune violation n'a été relevée par `watchCsp`, posé avant.
 */
export async function crawlWithoutCspViolation(page: Page, violations: string[]) {
	// Étiquette colorée : sa couleur passe par une directive style: (CSSOM, autorisée).
	const me = await (await page.request.get('/api/v1/auth/me')).json();
	const tag = await page.request.post('/api/v1/tags', {
		headers: { 'x-csrf-token': me.csrf_token },
		data: { name: unique('Csp'), color: '#2f5d8a' }
	});
	expect(tag.status()).toBe(201);

	for (const path of [
		'/',
		'/documents',
		'/dossiers',
		'/parametres',
		'/compte',
		'/admin/utilisateurs',
		'/admin/journal'
	]) {
		await page.goto(path);
		await expect(page.getByRole('button', { name: 'Déconnexion' })).toBeVisible();
		await page.waitForLoadState('networkidle');
	}
	// Fiche d'un document, s'il en existe un.
	const list = await (await page.request.get('/api/v1/documents')).json();
	const first = list.items?.[0];
	if (first) {
		await page.goto(`/documents/${first.id}`);
		await page.waitForLoadState('networkidle');
	}
	expect(violations).toEqual([]);
}
