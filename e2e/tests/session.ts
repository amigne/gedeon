// Signing in and adding a document, for the tests that start from there.
import { expect, type Page } from '@playwright/test';
import { textPdf, unique } from './fixtures';

export const ADMIN = process.env.GEDEON_E2E_USER ?? 'e2e';
export const PASSWORD = process.env.GEDEON_E2E_PASSWORD ?? '';

/** Signs in as the administrator; returns the headers of the requests that change data. */
export async function login(page: Page): Promise<Record<string, string>> {
	await page.goto('/connexion');
	await page.getByLabel('Identifiant').fill(ADMIN);
	await page.getByLabel('Mot de passe').fill(PASSWORD);
	await page.getByRole('button', { name: 'Se connecter' }).click();
	// The footer has a link with the same text until the version is loaded.
	await expect(page.getByRole('navigation').getByRole('link', { name: 'Gedeon', exact: true })).toBeVisible();
	return { 'x-csrf-token': (await (await page.request.get('/api/v1/auth/me')).json()).csrf_token };
}

/** Adds a PDF (one page with its name by default) and waits for its processing. */
export async function addDocument(
	page: Page,
	headers: Record<string, string>,
	pdf: (word: string) => Buffer = (word) => textPdf([word])
): Promise<string> {
	const word = unique('Regression');
	const up = await page.request.post('/api/v1/documents', {
		headers,
		multipart: { files: { name: `${word}.pdf`, mimeType: 'application/pdf', buffer: pdf(word) } }
	});
	const id = (await up.json()).documents[0].id;
	await expect
		.poll(async () => (await (await page.request.get(`/api/v1/documents/${id}`)).json()).processing, { timeout: 60_000 })
		.not.toBe('pending');
	return id;
}
