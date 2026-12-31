// Pages on a phone: an emulated touch screen of 360 × 780 px.
import { expect, type Locator, type Page, test } from '@playwright/test';
import { qrBillPdf, unique } from './fixtures';
import { addDocument, login } from './session';

const PHONE = { width: 360, height: 780 };

let headers: Record<string, string> = {};
test.beforeEach(async ({ page }) => {
	headers = await login(page);
});

const qrBill = (word: string) => qrBillPdf([word, 'Section paiement', 'Compte / Payable à', 'Robert Schneider AG']);
const position = (l: Locator) => l.evaluate((e) => getComputedStyle(e).position);

/** Each field of the form, once scrolled to the top of the screen, is what a tap reaches there. */
async function expectFormReachable(page: Page) {
	const fields = page.locator('.meta form.card').locator('input, select, textarea');
	const count = await fields.count();
	expect(count).toBeGreaterThan(4);
	for (let i = 0; i < count; i++) {
		const covering = await fields.nth(i).evaluate((e) => {
			e.scrollIntoView({ block: 'start' });
			const r = e.getBoundingClientRect();
			const top = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
			return top === e ? '' : `${top?.tagName}.${top?.className}`;
		});
		expect(covering, `field ${i}`).toBe('');
	}
}

/** Neither the document column nor its cards go beyond the right edge of the screen. */
async function expectColumnFits(page: Page) {
	const right = await page
		.locator('.layout, .layout .card, .layout dd, .queue-bar')
		.evaluateAll((all) => Math.max(...all.map((e) => e.getBoundingClientRect().right + window.scrollX)));
	expect(right).toBeLessThanOrEqual(PHONE.width);
}

test.describe('phone', () => {
	test.use({ viewport: PHONE, isMobile: true, hasTouch: true });

	test('the preview and the queue bar scroll with the document page (#363)', async ({ page }) => {
		const id = await addDocument(page, headers, qrBill);
		for (const url of [`/documents/${id}`, `/documents/${id}?file=unconfirmed`]) {
			await page.goto(url);
			await expect(page.getByRole('heading', { name: 'QR-facture' })).toBeVisible();
			await expectFormReachable(page);
			await expectColumnFits(page);
		}
		await page.evaluate(() => window.scrollTo(0, document.body.scrollHeight));
		await expect(page.locator('.queue-bar')).not.toBeInViewport();
		await expect(page.locator('.preview')).not.toBeInViewport();
	});

	test('no page is wider than the screen; the menu gives access to every entry (#364)', async ({ page }) => {
		const id = await addDocument(page, headers, qrBill);
		// An upcoming deadline, shown by the home page and by the document page.
		const due = new Date(Date.now() + 10 * 86_400_000).toISOString().slice(0, 10);
		const dated = await page.request.patch(`/api/v1/documents/${id}`, {
			headers,
			data: { fields: { '00000000-0000-7000-8000-000000000205': due } }
		});
		expect(dated.ok()).toBe(true);
		const folder = await (
			await page.request.post('/api/v1/folders', { headers, data: { title: unique('Dossier') } })
		).json();
		const name = unique('Recherche épinglée ');
		const saved = await page.request.post('/api/v1/saved-searches', {
			headers,
			data: { name, query: 'status=confirmed', pinned: true }
		});
		expect(saved.ok()).toBe(true);
		const me = (await (await page.request.get('/api/v1/auth/me')).json()).user;
		const urls = ['/', '/documents', `/documents/${id}`, '/dossiers', `/dossiers/${folder.id}`, '/parametres'];
		for (const url of [...urls, '/compte', '/admin/utilisateurs', '/admin/journal']) {
			await page.goto(url);
			await expect(page.locator('main')).toBeVisible();
			await page.waitForLoadState('networkidle');
			// The width that the page takes, not the one of the layout: it grows with an overflow.
			const width = await page.evaluate(() => document.documentElement.scrollWidth);
			expect(width, url).toBeLessThanOrEqual(PHONE.width);
			expect((await page.locator('header').boundingBox())!.height, url).toBeLessThanOrEqual(64);
		}

		// Each entry, reached from the menu.
		const button = page.getByRole('button', { name: 'Menu', exact: true });
		const header = page.locator('header');
		const entries: [string, string][] = [
			['Documents', '/documents'],
			['Dossiers', '/dossiers'],
			[name, '/documents?status=confirmed'],
			['Paramètres', '/parametres'],
			['Utilisateurs', '/admin/utilisateurs'],
			['Journal', '/admin/journal'],
			[me.display_name, '/compte']
		];
		for (const [label, url] of entries) {
			const link = header.getByRole('link', { name: new RegExp(`${label}$`), includeHidden: true });
			await expect(button).toHaveAttribute('aria-expanded', 'false');
			await expect(link).toBeHidden();
			await button.tap();
			await expect(button).toHaveAttribute('aria-expanded', 'true');
			await expect(link).toBeInViewport({ ratio: 1 });
			await link.tap();
			await expect(page).toHaveURL(url);
			await expect(link).toBeHidden();
			await expect(link).toHaveAttribute('aria-current', 'page');
		}

		// Keyboard, then a tap outside.
		await button.focus();
		await page.keyboard.press('Enter');
		await page.keyboard.press('Tab');
		await expect(header.getByRole('link', { name: 'Documents', exact: true })).toBeFocused();
		await page.keyboard.press('Escape');
		await expect(button).toHaveAttribute('aria-expanded', 'false');
		await expect(button).toBeFocused();
		await button.tap();
		await page.touchscreen.tap(180, 740);
		await expect(button).toHaveAttribute('aria-expanded', 'false');

		await page.goto(`/documents/${id}`);
		await page.getByRole('button', { name: 'Afficher le QR de paiement' }).tap();
		await expect(page.locator('dialog[open] img.code')).toBeInViewport({ ratio: 1 });
		await page.getByRole('button', { name: 'Fermer', exact: true }).tap();

		await button.tap();
		await page.getByRole('button', { name: 'Déconnexion' }).tap();
		await expect(page).toHaveURL('/connexion');
	});
});

test('many pinned searches do not make a page wider than a wide screen (#364)', async ({ page }) => {
	await page.route('**/api/v1/saved-searches', (r) =>
		r.fulfill({
			json: Array.from({ length: 15 }, (_, i) => ({
				id: String(i),
				name: `Recherche épinglée ${i}`,
				query: `q=${i}`,
				pinned: true,
				position: i,
				created_at: '2026-12-01T08:00:00Z'
			}))
		})
	);
	await page.goto('/dossiers');
	await expect(page.locator('header').getByRole('link', { name: 'Recherche épinglée 14' })).toBeVisible();
	await expect(page.getByRole('button', { name: 'Menu', exact: true })).toBeHidden();
	expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(1280);
});

test('the preview stays next to the form on a wide screen (#363)', async ({ page }) => {
	const id = await addDocument(page, headers);
	await page.goto(`/documents/${id}?file=unconfirmed`);
	await expect(page.getByLabel('Titre')).not.toHaveValue('');
	expect(await position(page.locator('.preview'))).toBe('sticky');
	expect(await position(page.locator('.queue-bar'))).toBe('sticky');
	await page.evaluate(() => window.scrollTo(0, document.body.scrollHeight));
	await expect(page.locator('.preview')).toBeInViewport();
});
