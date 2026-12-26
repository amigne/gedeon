// Screenshots of the tutorial (docs/users/*/tutoriel.md). The file name makes them run first, on an
// instance that is still empty, like that of the reader. Everything is deleted afterwards.
import { mkdirSync } from 'node:fs';
import { chromium, expect, test, type Locator } from '@playwright/test';
import { client, letterPdf } from './foyer';

const USER = process.env.GEDEON_E2E_USER ?? 'e2e';
const PASSWORD = process.env.GEDEON_E2E_PASSWORD ?? '';

for (const lang of ['fr', 'en'] as const) {
	test(`tutorial (${lang})`, async () => {
		const dir = `test-results/images/${lang}`;
		mkdirSync(dir, { recursive: true });
		const t = (fr: string, en: string) => (lang === 'fr' ? fr : en);
		// Date inputs follow the language of the browser, not that of the page.
		const browser = await chromium.launch({
			channel: 'chromium',
			env: { ...(process.env as Record<string, string>), LANGUAGE: lang === 'fr' ? 'fr' : 'en_GB' }
		});
		const { baseURL, timezoneId } = test.info().project.use;
		const context = await browser.newContext({ baseURL, timezoneId, locale: `${lang}-CH`, viewport: { width: 1200, height: 800 } });
		const page = await context.newPage();
		const shot = async (name: string, height: number, target?: Locator) => {
			await page.setViewportSize({ width: 1200, height });
			await page.waitForLoadState('networkidle');
			await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur?.());
			await (target ?? page).screenshot({ path: `${dir}/${name}.png` });
		};
		const button = (fr: string, en: string) => page.getByRole('button', { name: t(fr, en), exact: true });

		await page.goto('/connexion');
		await page.locator('input[autocomplete="username"]').fill(USER);
		await page.locator('input[type="password"]').fill(PASSWORD);
		await page.locator('button[type="submit"]').click();
		await expect(page.locator('nav .brand')).toBeVisible();
		const api = await client(page);
		const me = (await api.get('/auth/me')).user;
		await api.send('PATCH', `/users/${me.id}`, { display_name: 'Camille Exemple', email: 'camille@example.org' });

		// 1. Upload
		await page.goto('/');
		await page.locator('input[type="file"]').first().setInputFiles({
			name: 'scan0042.pdf',
			mimeType: 'application/pdf',
			buffer: letterPdf([{
				from: ['Électroménager Modèle SA', 'Rue Inventée 5, 1000 Lausanne'],
				title: 'Facture 4471',
				lines: ['Date : 08.12.2026', '', 'Lave-linge, livraison et installation', 'Garantie : deux ans', 'Montant : CHF 890.00']
			}])
		});
		const fileNow = page.getByRole('link', { name: t('Classer maintenant', 'File now') });
		await expect(fileNow).toBeVisible();
		await shot('tutoriel-depot', 640);

		// 2. The document page, once the text has been read
		await fileNow.click();
		const form = page.locator('section.meta form.card');
		await expect(form.locator('.cands').first()).toBeVisible({ timeout: 60_000 });
		const id = new URL(page.url()).pathname.split('/').pop();
		await page.waitForTimeout(1500);
		await shot('tutoriel-fiche', 1000);

		// 3. Filing
		await form.getByLabel(t('Titre', 'Title')).fill('Lave-linge');
		await form.getByLabel(t('Catégorie', 'Category')).selectOption({ label: 'Facture' });
		await expect(form.locator('input[type="date"]').first()).toHaveValue('2026-12-08');
		await form.getByRole('button', { name: t('Nouveau', 'New'), exact: true }).click();
		const dialog = page.locator('dialog[open]');
		await dialog.locator('input').fill('Électroménager Modèle SA');
		await shot('tutoriel-correspondant', 1000, dialog);
		await dialog.getByRole('button', { name: t('Créer', 'Create') }).click();
		await expect(dialog).toHaveCount(0);
		const tag = form.getByPlaceholder(t('Ajouter une étiquette', 'Add a tag'));
		await tag.fill('Logement');
		await tag.press('Enter');
		await expect(form.locator('.tag')).toHaveCount(1);
		await form.getByLabel('Montant').fill('890');
		await shot('tutoriel-classement', 1300, form);

		// 4. Confirmation
		await button('Valider et suivant', 'Confirm and next').click();
		await expect(page).toHaveURL(/done=unconfirmed/);
		await shot('tutoriel-termine', 560);

		// 5. Search: the word is only in the text of the document
		await page.goto('/');
		await page.getByRole('searchbox').fill('garantie');
		await page.getByRole('searchbox').press('Enter');
		await expect(page.getByRole('link', { name: 'Lave-linge' })).toBeVisible();
		await shot('tutoriel-recherche', 640);

		await api.send('DELETE', `/documents/${id}`);
		await api.send('DELETE', `/documents/${id}/purge`);
		for (const kind of ['tags', 'correspondents']) {
			for (const item of await api.get(`/${kind}`)) await api.send('DELETE', `/${kind}/${item.id}`);
		}
		await browser.close();
	});
}
