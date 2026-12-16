// Politique de sécurité du contenu (CSP) : en-tête strict et page de connexion sans
// violation. Le parcours des pages connectées se fait dans parcours.spec.ts, avec la
// session déjà ouverte (`crawlWithoutCspViolation`).

import { expect, test } from '@playwright/test';
import { watchCsp } from './csp';

test('CSP sans style ni script en ligne, page de connexion sans violation', async ({ page, request }) => {
	const res = await request.get('/connexion');
	const csp = res.headers()['content-security-policy'] ?? '';
	const styleSrc = csp.split(';').find((d) => d.trim().startsWith('style-src')) ?? '';
	expect(styleSrc.trim()).toBe("style-src 'self'");
	expect(csp).not.toContain('unsafe');

	const violations = watchCsp(page);
	await page.goto('/connexion');
	await expect(page.getByRole('button', { name: 'Se connecter' })).toBeVisible();
	await page.waitForLoadState('networkidle');
	expect(violations).toEqual([]);
});
