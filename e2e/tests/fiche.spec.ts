// Fiche d'un document : saisie en cours gardée, réponses en retard sans effet sur le
// document suivant ; corbeille filtrée : nombre réel de documents effacés.
import { expect, type Page, test } from '@playwright/test';
import { unique } from './fixtures';

const ADMIN = process.env.GEDEON_E2E_USER ?? 'e2e';
const PASSWORD = process.env.GEDEON_E2E_PASSWORD ?? '';

// Lien interne, suivi sans recharger la page.
async function follow(page: Page, url: string) {
	await expect(page.locator('main')).toBeVisible();
	await page.evaluate((href) => {
		const a = document.createElement('a');
		a.href = href;
		document.querySelector('main')!.append(a);
		a.click();
	}, url);
}

test('fiche : saisie gardée, réponses en retard ignorées ; corbeille filtrée', async ({ page }) => {
	await page.goto('/connexion');
	await page.getByLabel('Identifiant').fill(ADMIN);
	await page.getByLabel('Mot de passe').fill(PASSWORD);
	await page.getByRole('button', { name: 'Se connecter' }).click();
	await expect(page.getByRole('button', { name: 'Déconnexion' })).toBeVisible();
	const me = await (await page.request.get('/api/v1/auth/me')).json();
	const headers = { 'x-csrf-token': me.csrf_token };
	const get = async (id: string) => (await page.request.get(`/api/v1/documents/${id}`)).json();

	const word = unique('Fichier');
	const ids: string[] = [];
	for (const n of ['un', 'deux']) {
		const up = await page.request.post('/api/v1/documents', {
			headers,
			multipart: {
				files: { name: `${word} ${n}.txt`, mimeType: 'text/plain', buffer: Buffer.from(`Note ${word} ${n}`) }
			}
		});
		ids.push((await up.json()).documents[0].id);
	}
	for (const id of ids)
		await expect.poll(async () => (await get(id)).processing, { timeout: 60_000 }).not.toBe('pending');
	const categories = await (await page.request.get('/api/v1/categories')).json();
	for (const id of ids)
		await page.request.patch(`/api/v1/documents/${id}`, { headers, data: { category_id: categories[0].id } });
	const folder = await (
		await page.request.post('/api/v1/folders', { headers, data: { title: `Dossier ${word}` } })
	).json();

	// Une action annexe garde la saisie non enregistrée.
	const title = page.getByLabel('Titre');
	await page.goto(`/documents/${ids[0]}`);
	await title.fill('Saisie en cours');
	await page.locator('select').filter({ hasText: 'Ajouter à un dossier' }).selectOption(folder.id);
	await page.getByRole('button', { name: 'Ajouter', exact: true }).click();
	await expect(page.getByText('Document ajouté au dossier.')).toBeVisible();
	await expect(page.getByRole('link', { name: 'Ouvrir le dossier' })).toBeVisible();
	await expect(title).toHaveValue('Saisie en cours');

	// Fiche quittée avant la réponse : le document suivant garde ses propres valeurs.
	const second = (await get(ids[1])).title;
	let release = () => {};
	const held = new Promise<void>((r) => (release = r));
	await page.route(`**/api/v1/documents/${ids[0]}`, async (route) => {
		await held;
		await route.continue();
	});
	await page.goto(`/documents/${ids[0]}?file=unconfirmed`);
	await follow(page, `/documents/${ids[1]}?file=unconfirmed`);
	await expect(title).toHaveValue(second);
	const late = page.waitForResponse((r) => r.url().endsWith(`/documents/${ids[0]}`));
	release();
	await (await late).finished();
	await page.waitForTimeout(200);
	await expect(title).toHaveValue(second);
	await page.unroute(`**/api/v1/documents/${ids[0]}`);

	// « Valider et suivant » : une validation lente ne porte que sur son document.
	const confirms: string[] = [];
	page.on('request', (r) => {
		if (r.url().endsWith('/confirm')) confirms.push(r.url().split('/').at(-2)!);
	});
	await page.goto(`/documents/${ids[0]}?file=unconfirmed`);
	await expect(title).toHaveValue(`${(await get(ids[0])).title}`);
	let go = () => {};
	const wait = new Promise<void>((r) => (go = r));
	await page.route(`**/api/v1/documents/${ids[0]}`, async (route) => {
		if (route.request().method() === 'PATCH') await wait;
		await route.continue();
	});
	await page.getByRole('button', { name: 'Valider et suivant' }).click();
	await expect(page.getByRole('button', { name: 'Passer' })).toBeDisabled();
	await page.keyboard.press('Control+Enter'); // enregistrement en cours : sans effet
	await follow(page, `/documents/${ids[1]}`);
	await expect(title).toHaveValue(second);
	const confirmed = page.waitForResponse((r) => r.url().endsWith('/confirm'));
	go();
	await confirmed;
	expect(confirms).toEqual([ids[0]]);
	expect((await get(ids[1])).status).not.toBe('confirmed');
	await expect(page).toHaveURL(new RegExp(ids[1]));

	// Saisie pendant l'enregistrement : gardée, sans être annoncée comme enregistrée.
	await page.unroute(`**/api/v1/documents/${ids[0]}`);
	let answer = () => {};
	const pending = new Promise<void>((r) => (answer = r));
	await page.route(`**/api/v1/documents/${ids[1]}`, async (route) => {
		if (route.request().method() === 'PATCH') await pending;
		await route.continue();
	});
	await page.goto(`/documents/${ids[1]}`);
	await expect(title).toHaveValue(second);
	await title.fill('Première version');
	await page.getByRole('button', { name: 'Enregistrer', exact: true }).click();
	await title.fill('Deuxième version');
	answer();
	await expect(page.getByRole('heading', { name: 'Première version' })).toBeVisible();
	await expect(title).toHaveValue('Deuxième version');
	expect((await get(ids[1])).title).toBe('Première version');

	// Corbeille filtrée : le nombre annoncé est celui de toute la corbeille.
	for (const id of ids) await page.request.delete(`/api/v1/documents/${id}`, { headers });
	const total = (await (await page.request.get('/api/v1/documents?trash=true&limit=1')).json()).total;
	await page.goto(`/documents?trash=true&q=${encodeURIComponent(`"${word} deux"`)}`);
	await expect(page.getByText('1 document', { exact: true })).toBeVisible();
	await page.getByRole('button', { name: 'Vider la corbeille' }).click();
	const dialog = page.getByRole('dialog');
	await expect(dialog).toContainText(`${total} document(s) et leurs fichiers`);
	await dialog.getByRole('button', { name: 'Annuler' }).click();
	for (const id of ids) await page.request.post(`/api/v1/documents/${id}/restore`, { headers });
});
