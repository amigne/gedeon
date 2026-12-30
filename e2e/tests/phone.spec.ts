// Pages on a phone: an emulated touch screen of 360 × 780 px.
import { expect, type Locator, type Page, test } from '@playwright/test';
import { qrBillPdf } from './fixtures';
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
