// Politique de sécurité du contenu (CSP) : aucune violation sur les pages principales.
// La CSP n'autorise ni script ni style en ligne (attributs style= compris) ; un
// attribut style="…" ajouté par mégarde serait bloqué en silence par le navigateur.
// Ce test le signale.

import { expect, test, type Page } from '@playwright/test';
import { unique } from './fixtures';

const ADMIN = process.env.GEDEON_E2E_USER ?? 'e2e';
const PASSWORD = process.env.GEDEON_E2E_PASSWORD ?? '';

/** Relève les violations de CSP : événement `securitypolicyviolation` et console. */
function watchCsp(page: Page): string[] {
	const violations: string[] = [];
	page.on('console', (msg) => {
		const text = msg.text();
		if (/Content Security Policy|CSP violation/i.test(text)) violations.push(`${page.url()} : ${text}`);
	});
	// Remonte l'événement du document vers la console, à chaque chargement de page.
	page.addInitScript(() => {
		document.addEventListener('securitypolicyviolation', (e) => {
			console.error(
				`CSP violation: ${e.violatedDirective} ${e.blockedURI || ''} ${e.sourceFile || ''}:${e.lineNumber || ''}`
			);
		});
	});
	return violations;
}

test('CSP sans style en ligne et sans violation sur les pages principales', async ({ page, request }) => {
	if (!PASSWORD) throw new Error('GEDEON_E2E_PASSWORD manquant (lancer via scripts/e2e.sh)');

	const res = await request.get('/connexion');
	const csp = res.headers()['content-security-policy'] ?? '';
	const styleSrc = csp.split(';').find((d) => d.trim().startsWith('style-src')) ?? '';
	expect(styleSrc.trim()).toBe("style-src 'self'");
	expect(csp).not.toContain('unsafe');

	const violations = watchCsp(page);

	await page.goto('/connexion');
	await page.getByLabel('Identifiant').fill(ADMIN);
	await page.getByLabel('Mot de passe').fill(PASSWORD);
	await page.getByRole('button', { name: 'Se connecter' }).click();
	await expect(page.getByRole('button', { name: 'Déconnexion' })).toBeVisible();

	// Étiquette colorée : sa couleur passe par une directive style: (CSSOM, autorisée).
	const me = await (await page.request.get('/api/v1/auth/me')).json();
	const tag = await page.request.post('/api/v1/tags', {
		headers: { 'x-csrf-token': me.csrf_token },
		data: { name: unique('Csp'), color: '#2f5d8a' }
	});
	expect(tag.status()).toBe(201);

	const pages = [
		'/',
		'/documents',
		'/dossiers',
		'/parametres',
		'/compte',
		'/admin/utilisateurs',
		'/admin/journal'
	];
	for (const path of pages) {
		await page.goto(path);
		await expect(page.getByRole('button', { name: 'Déconnexion' })).toBeVisible();
		await page.waitForLoadState('networkidle');
	}
	// Fiche d'un document, s'il en existe un (créé par parcours.spec.ts, lancé avant).
	const list = await (await page.request.get('/api/v1/documents')).json();
	const first = list.items?.[0];
	if (first) {
		await page.goto(`/documents/${first.id}`);
		await page.waitForLoadState('networkidle');
	}

	expect(violations).toEqual([]);
});
