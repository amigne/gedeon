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

	/** Title, status and image of the file are visible without scrolling; the page fits in the screen. */
	async function expectIdentified(page: Page) {
		await expect(page.getByRole('heading', { level: 1 })).toBeInViewport({ ratio: 1 });
		await expect(page.locator('.state .badge').first()).toBeInViewport({ ratio: 1 });
		const image = page.locator('.open-file img');
		await expect(image).toBeInViewport({ ratio: 1 });
		await expect.poll(() => image.evaluate((e: HTMLImageElement) => e.naturalWidth)).toBeGreaterThan(0);
		expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(PHONE.width);
	}

	test('the document page starts with its title, its status and its image (#365)', async ({ page, context }) => {
		const id = await addDocument(page, headers, qrBill);
		await page.goto(`/documents/${id}?file=unconfirmed`);
		await expectIdentified(page);
		await page.goto(`/documents/${id}`);
		await expectIdentified(page);

		// Input in progress is kept when a card is unfolded or folded, and when the file is opened.
		const title = page.getByLabel('Titre');
		await title.fill('Input in progress');
		const folders = page.locator('details.card').filter({ has: page.getByRole('heading', { name: 'Dossiers (0)' }) });
		await expect(folders.getByText('Dans aucun dossier.')).toBeHidden();
		await folders.locator('summary').focus();
		await page.keyboard.press('Enter');
		await expect(folders.getByText('Dans aucun dossier.')).toBeVisible();
		await page.keyboard.press('Enter');
		await expect(folders.getByText('Dans aucun dossier.')).toBeHidden();
		// Simulated: the browser of the tests has no PDF viewer and would download the file.
		await context.route('**/content', (r) => r.fulfill({ contentType: 'text/html', body: 'the file' }));
		const [tab] = await Promise.all([context.waitForEvent('page'), page.locator('.open-file').tap()]);
		await expect(tab).toHaveURL(new RegExp(`/api/v1/documents/${id}/files/[^/]+/content$`));
		await tab.close();
		await expect(title).toHaveValue('Input in progress');

		// The result of an action is brought into the screen.
		await page.getByRole('button', { name: 'Enregistrer', exact: true }).tap();
		await expect(page.getByText('Modifications enregistrées.')).toBeInViewport();
		await expect(page.getByRole('heading', { level: 1 })).toHaveText('Input in progress');
	});

	test('the image follows the selected file (#365)', async ({ page }) => {
		const id = await addDocument(page, headers);
		// A picture of its own: the same one twice would be refused as a duplicate.
		const word = unique('photo');
		await page.setContent(`<h1>${word}</h1>`);
		const picture = { name: `${word}.png`, mimeType: 'image/png', buffer: await page.screenshot() };
		const added = await page.request.post(`/api/v1/documents/${id}/files`, { headers, multipart: { files: picture } });
		expect(added.ok()).toBe(true);
		await expect
			.poll(async () => (await (await page.request.get(`/api/v1/documents/${id}`)).json()).processing, { timeout: 60_000 })
			.not.toBe('pending');
		await page.goto(`/documents/${id}`);
		const image = page.locator('.open-file img');
		const first = await image.getAttribute('src');
		await page.getByRole('button', { name: `2. ${picture.name}` }).tap();
		await expect(image).toHaveAttribute('alt', picture.name);
		expect(await image.getAttribute('src')).not.toBe(first);
		await expectIdentified(page);
		await expect(page.getByRole('heading', { name: 'Fichiers (2)' })).toBeVisible();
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

/** What the document page offers: buttons, links, fields and headings, folded cards included. */
async function offered(page: Page): Promise<string[]> {
	return page.locator('.fiche').evaluate((root) => {
		const names = [...root.querySelectorAll('button, a, input, select, textarea, h2, dt, .muted, .badge')]
			.filter((e) => !(e as HTMLInputElement).hidden && !e.closest('.open-file'))
			.map((e) => {
				const field = e as HTMLInputElement;
				const name = field.placeholder || field.ariaLabel || field.labels?.[0]?.textContent || e.textContent || '';
				// The heading of a folded card also gives the number of items.
				return `${e.tagName} ${name.replace(/\s+/g, ' ').replace(/ \(\d+\) ?$/, '').trim()}`;
			});
		return [...new Set(names)].sort();
	});
}

test('the phone layout offers everything that the document page does (#365)', async ({ page }) => {
	const id = await addDocument(page, headers, qrBill);
	const folder = await (
		await page.request.post('/api/v1/folders', { headers, data: { title: unique('Dossier') } })
	).json();
	await page.request.post(`/api/v1/folders/${folder.id}/documents`, { headers, data: { document_ids: [id] } });
	await page.request.post(`/api/v1/documents/${id}/links`, { headers, data: { document_id: await addDocument(page, headers) } });
	const compare = async (url: string, role?: string) => {
		if (role)
			await page.route('**/api/v1/auth/me', async (r) => {
				const res = await r.fetch();
				const me = await res.json();
				await r.fulfill({ response: res, json: { ...me, user: { ...me.user, role } } });
			});
		await page.setViewportSize({ width: 1280, height: 720 });
		await page.goto(url);
		await expect(page.getByLabel('Titre')).not.toHaveValue('');
		await page.waitForLoadState('networkidle');
		await expect(page.locator('.preview iframe')).toHaveCount(1);
		const desktop = await offered(page);
		await page.setViewportSize(PHONE);
		await expect(page.locator('.open-file')).toBeVisible();
		await expect(page.locator('.preview iframe')).toHaveCount(0);
		expect(await offered(page), `${url} ${role ?? ''}`).toEqual(desktop);
		await page.unroute('**/api/v1/auth/me');
	};
	await compare(`/documents/${id}`);
	await compare(`/documents/${id}?file=unconfirmed`);
	await compare(`/documents/${id}`, 'editor');
	await compare(`/documents/${id}`, 'reader');
	await page.request.delete(`/api/v1/documents/${id}`, { headers });
	await compare(`/documents/${id}`);
});

test('a narrow window on a computer keeps the embedded viewer (#365)', async ({ page }) => {
	const id = await addDocument(page, headers);
	await page.setViewportSize({ width: 800, height: 780 });
	await page.goto(`/documents/${id}`);
	await expect(page.locator('.preview iframe')).toBeVisible();
	await expect(page.locator('.open-file')).toHaveCount(0);
	await expect(page.locator('details.card').filter({ hasText: 'Dossiers' })).toHaveCount(0);
});

test.describe('phone in landscape', () => {
	test.use({ viewport: { width: 780, height: 360 }, isMobile: true, hasTouch: true });
	test('a touch screen up to 900 px wide has the phone layout (#365)', async ({ page }) => {
		const id = await addDocument(page, headers);
		await page.goto(`/documents/${id}`);
		await expect(page.locator('.open-file img')).toBeVisible();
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
