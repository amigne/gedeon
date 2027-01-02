// Regressions of the interface: input kept, errors shown, late answers ignored. The API answers
// that are hard to provoke are simulated in the browser.
import { expect, type Page, test } from '@playwright/test';
import { unique } from './fixtures';
import { addDocument, ADMIN, login, PASSWORD } from './session';

let headers: Record<string, string> = {};

test.beforeEach(async ({ page }) => {
	headers = await login(page);
});

/** Follows an internal link without reloading the page. */
async function follow(page: Page, url: string) {
	await expect(page.locator('main')).toBeVisible();
	await page.evaluate((href) => {
		const a = document.createElement('a');
		a.href = href;
		document.querySelector('main')!.append(a);
		a.click();
	}, url);
	await expect(page).toHaveURL(url);
}

async function addFolder(page: Page, ids: string[] = []) {
	const title = unique('Dossier');
	const folder = await (await page.request.post('/api/v1/folders', { headers, data: { title } })).json();
	if (ids.length)
		await page.request.post(`/api/v1/folders/${folder.id}/documents`, { headers, data: { document_ids: ids } });
	return { id: folder.id as string, title };
}

test('a confirmation dialog is cancelled when navigating back (#222)', async ({ page }) => {
	const folder = await addFolder(page);
	await page.goto('/dossiers');
	await follow(page, `/dossiers/${folder.id}`);
	await page.getByRole('button', { name: 'Supprimer', exact: true }).click();
	await expect(page.getByRole('dialog')).toBeVisible();
	await page.goBack();
	await expect(page).toHaveURL('/dossiers');
	await expect(page.getByRole('dialog')).toBeHidden();
	expect((await page.request.get(`/api/v1/folders/${folder.id}`)).status()).toBe(200);
});

test('removing a document from a folder keeps the input in progress; Cancel restores (#223)', async ({ page }) => {
	const folder = await addFolder(page, [await addDocument(page, headers)]);
	await page.goto(`/dossiers/${folder.id}`);
	const title = page.getByLabel('Titre');
	await page.getByRole('button', { name: 'Modifier', exact: true }).click();
	await title.fill('Unsaved title');
	await page.getByRole('button', { name: 'Retirer', exact: true }).click();
	await expect(page.getByRole('button', { name: 'Retirer', exact: true })).toHaveCount(0);
	await expect(title).toHaveValue('Unsaved title');
	await page.getByRole('button', { name: 'Annuler', exact: true }).click();
	await page.getByRole('button', { name: 'Modifier', exact: true }).click();
	await expect(title).toHaveValue(folder.title);
});

test('resuming auto-confirmation keeps the unsaved settings (#224)', async ({ page }) => {
	const settings = await (await page.request.get('/api/v1/settings/classification')).json();
	await page.route('**/api/v1/settings/classification', (r) =>
		r.fulfill({ json: { ...settings, suspended_at: '2026-12-01T08:00:00Z' } })
	);
	await page.route('**/api/v1/settings/classification/resume', (r) => r.fulfill({ json: settings }));
	await page.goto('/parametres');
	await page.getByRole('button', { name: 'Classement automatique' }).click();
	const field = page.getByLabel('Garde-fou : erreurs tolérées (%)');
	await field.fill('17');
	await page.getByRole('button', { name: 'Reprendre l’auto-confirmation' }).click();
	await page.getByRole('dialog').getByRole('button', { name: 'Reprendre', exact: true }).click();
	await expect(page.getByText('Auto-confirmation reprise.')).toBeVisible();
	await expect(page.getByRole('button', { name: 'Reprendre l’auto-confirmation' })).toHaveCount(0);
	await expect(field).toHaveValue('17');
});

/** Opens the page of a document shown as a two-page PDF, which can therefore be split. */
async function openTwoPages(page: Page, id: string) {
	await page.route(`**/api/v1/documents/${id}`, async (route) => {
		const res = await route.fetch();
		const doc = await res.json();
		if (doc.files) doc.files[0].page_count = 2;
		await route.fulfill({ response: res, json: doc });
	});
	await page.goto(`/documents/${id}`);
}

test('splitting offers to save the unsaved input first (#217)', async ({ page }) => {
	const id = await addDocument(page, headers);
	await openTwoPages(page, id);
	const title = page.getByLabel('Titre');
	const dialog = page.getByRole('dialog');
	await title.fill('Title before splitting');
	await page.getByRole('button', { name: 'Découper…' }).click();
	await dialog.getByRole('button', { name: 'Annuler' }).click();
	await expect(title).toHaveValue('Title before splitting');
	await page.getByRole('button', { name: 'Découper…' }).click();
	await dialog.getByRole('button', { name: 'Enregistrer et continuer' }).click();
	await expect(page.getByRole('heading', { name: 'Découper le document' })).toBeVisible();
	const saved = await (await page.request.get(`/api/v1/documents/${id}`)).json();
	expect(saved.title).toBe('Title before splitting');
});

/** Holds the answer to a request until `release` is called; it is then `json`. */
async function hold(page: Page, url: string, method: string, json: unknown) {
	let release = () => {};
	const held = new Promise<void>((r) => (release = r));
	await page.route(url, async (route) => {
		if (route.request().method() !== method) return route.fallback();
		await held;
		await route.fulfill({ json });
	});
	return release;
}

test('no forced return after an action if the user has left (#218)', async ({ page }) => {
	const id = await addDocument(page, headers);
	const other = await addDocument(page, headers);
	const stays = async (release: () => void, url: string) => {
		await follow(page, '/dossiers');
		const answered = page.waitForResponse((r) => r.url().includes(url));
		release();
		await (await answered).finished();
		await page.waitForTimeout(300);
		await expect(page).toHaveURL('/dossiers');
	};

	await openTwoPages(page, id);
	await page.getByRole('button', { name: 'Découper…' }).click();
	await page.getByRole('button', { name: 'Couper après la page 1' }).click();
	let release = await hold(page, `**/api/v1/documents/${id}/split`, 'POST', { documents: [other] });
	await page.getByRole('button', { name: /^Découper en/ }).click();
	await stays(release, '/split');

	await page.request.delete(`/api/v1/documents/${other}`, { headers });
	await page.goto(`/documents/${other}`);
	release = await hold(page, `**/api/v1/documents/${other}/purge`, 'DELETE', {});
	await page.getByRole('button', { name: 'Supprimer définitivement' }).click();
	await page.getByRole('dialog').getByRole('button', { name: 'Supprimer définitivement' }).click();
	await stays(release, '/purge');
});

test('the refusal of an AI suggestion stays displayed (#219)', async ({ page }) => {
	const id = await addDocument(page, headers);
	await page.route('**/api/v1/ai/status', (r) =>
		r.fulfill({ json: { enabled: true, reread: false, provider: 'Test', model: 'test' } })
	);
	await page.route(`**/api/v1/documents/${id}/ai-suggest`, (r) =>
		r.fulfill({ status: 409, json: { error: 'conflict', message: 'Refus simulé' } })
	);
	await page.goto(`/documents/${id}`);
	const reload = page.waitForResponse((r) => r.url().endsWith(`/documents/${id}/ai-suggest`));
	await page.getByRole('button', { name: 'Proposer un classement par l’IA' }).click();
	await reload;
	await page.waitForTimeout(500);
	await expect(page.getByText('Refus simulé')).toBeVisible();
});

test('continuous filing reports that the next document cannot be fetched (#220)', async ({ page }) => {
	const id = await addDocument(page, headers);
	const categories = await (await page.request.get('/api/v1/categories')).json();
	await page.request.patch(`/api/v1/documents/${id}`, { headers, data: { category_id: categories[0].id } });
	await page.goto(`/documents/${id}?file=unconfirmed`);
	await expect(page.getByLabel('Titre')).not.toHaveValue('');
	await page.route('**/api/v1/documents?*', (r) => r.abort());
	await page.getByRole('button', { name: 'Valider et suivant' }).click();
	await expect(page.getByText('Document validé.')).toBeVisible();
	await expect(page.getByText('Le document suivant n’a pas pu être chargé')).toBeVisible();
});

test('processing status is still tracked after a network error (#221)', async ({ page }) => {
	const id = await addDocument(page, headers);
	let calls = 0;
	await page.route(`**/api/v1/documents/${id}`, async (route) => {
		calls++;
		if (calls === 2) return route.abort();
		const res = await route.fetch();
		const doc = await res.json();
		await route.fulfill({ response: res, json: calls === 1 ? { ...doc, processing: 'pending' } : doc });
	});
	await page.goto(`/documents/${id}`);
	await expect(page.getByLabel('Titre')).toBeVisible();
	await expect.poll(() => calls, { timeout: 15_000 }).toBeGreaterThanOrEqual(3);
});

test('a session that cannot be closed is reported (#225)', async ({ page, playwright, baseURL }) => {
	// A second session of the same account.
	const other = await playwright.request.newContext({ baseURL });
	await other.post('/api/v1/auth/login', { data: { username: ADMIN, password: PASSWORD } });
	await page.route('**/api/v1/auth/sessions/*', (r) =>
		r.fulfill({ status: 500, json: { error: 'internal', message: 'Échec simulé' } })
	);
	await page.goto('/compte');
	await page.getByRole('button', { name: 'Fermer', exact: true }).first().click();
	await expect(page.getByRole('alert').filter({ hasText: 'Échec simulé' })).toBeVisible();
	await other.dispose();
});

test('the audit log reports an error and can be loaded again (#226)', async ({ page }) => {
	await page.route('**/api/v1/audit?*', (r) => r.abort());
	await page.goto('/admin/journal');
	await expect(page.getByRole('alert')).toBeVisible();
	await page.unroute('**/api/v1/audit?*');
	await page.getByRole('button', { name: 'Réessayer' }).click();
	await expect(page.getByRole('cell', { name: ADMIN, exact: true }).first()).toBeVisible();
	await expect(page.getByRole('alert')).toHaveCount(0);
});

test('after a refusal, the list of users shows the actual role (#227)', async ({ page }) => {
	const username = unique('role');
	const created = await page.request.post('/api/v1/users', {
		headers,
		data: { username, display_name: username, email: null, role: 'reader', password: 'a long enough e2e passphrase' }
	});
	expect(created.ok()).toBe(true);
	await page.route('**/api/v1/users/*', (r) =>
		r.fulfill({ status: 409, json: { error: 'conflict', message: 'Refus simulé' } })
	);
	await page.goto('/admin/utilisateurs');
	const role = page.getByRole('row').filter({ hasText: username }).getByLabel('Rôle');
	await role.selectOption('editor');
	await expect(page.getByRole('alert')).toHaveText('Refus simulé');
	await expect(role).toHaveValue('reader');
});

test('files with the same name, duplicates or rejected, are all reported (#183)', async ({ page }) => {
	const word = unique('SameName');
	const text = { name: `${word}.txt`, mimeType: 'text/plain', buffer: Buffer.from(word) };
	const binary = { name: `${word}.bin`, mimeType: 'application/octet-stream', buffer: Buffer.from([0, 1, 2, 255]) };
	const input = page.locator('.dropzone input[type="file"]');
	await page.goto('/');
	await input.setInputFiles(text);
	await expect(page.getByText('1 document ajouté')).toBeVisible();
	await input.setInputFiles([text, text, binary, binary]);
	const report = page.locator('.report');
	await expect(report.getByText(`${word}.txt`, { exact: true })).toHaveCount(2);
	await expect(report.getByText(`${word}.bin`, { exact: true })).toHaveCount(2);
});

test('an AI preview only counts for the pages it describes (#342)', async ({ page }) => {
	const id = await addDocument(page, headers);
	await page.route('**/api/v1/ai/status', (r) =>
		r.fulfill({ json: { enabled: true, reread: true, provider: 'Test', model: 'test' } })
	);
	const pages = [0.9, 0.3, 0.4].map((quality, i) => ({
		file_id: id,
		page: i + 1,
		number: i + 1,
		quality,
		renderable: true,
		reread: false
	}));
	await page.route(`**/api/v1/documents/${id}/reread`, (r) => r.fulfill({ json: { pages, latest: null, max_pages: 20 } }));
	const preview = {
		pages: [1],
		bytes: 1000,
		max_cost_micros: 2000,
		estimated_cost_micros: 1000,
		provider: 'Test',
		model: 'test',
		notes: []
	};
	const url = `**/api/v1/documents/${id}/reread/preview`;
	await page.route(url, (r) => r.fulfill({ json: preview }));
	await page.goto(`/documents/${id}`);
	const send = page.getByRole('button', { name: 'Envoyer pour relecture' });
	const box = (n: number) => page.getByRole('checkbox', { name: new RegExp(`^Page ${n}`) });
	await box(1).check();
	await page.getByRole('button', { name: /^Faire relire 1 page/ }).click();
	await expect(send).toBeVisible();
	await page.getByRole('button', { name: 'Choisir les pages douteuses' }).click();
	await expect(box(2)).toBeChecked();
	await expect(send).toBeHidden();

	// Pages changed while the preview is prepared: it does not describe them.
	await page.unroute(url);
	const release = await hold(page, url, 'POST', preview);
	await page.getByRole('button', { name: /^Faire relire 2 page/ }).click();
	await box(3).uncheck();
	release();
	await expect(page.getByRole('button', { name: /^Faire relire 1 page/ })).toBeEnabled();
	await expect(send).toBeHidden();
});

test('a batch run estimate only counts for its filters (#342)', async ({ page }) => {
	const estimate = { documents: 3, estimated_cost_micros: 1000, max_cost_micros: 2000, batches: 1, provider: 'Test', model: 'test' };
	await page.route('**/api/v1/ai/backfill/preview', (r) => r.fulfill({ json: estimate }));
	await page.route('**/api/v1/settings/ai', async (route) => {
		const res = await route.fetch();
		await route.fulfill({ response: res, json: { ...(await res.json()), backfill_enabled: true, has_key: true } });
	});
	await page.goto('/parametres');
	await page.getByRole('button', { name: 'Classification par l’IA' }).click();
	const start = page.getByRole('button', { name: 'Lancer la reprise' });
	for (const change of [
		() => page.getByLabel('Sans catégorie seulement').check(),
		() => page.getByLabel('Sans catégorie seulement').uncheck(),
		() => page.locator('.card', { hasText: 'Reproposer par lots' }).locator('input[type=date]').first().fill('2026-01-01')
	]) {
		await page.getByRole('button', { name: 'Estimer', exact: true }).click();
		await expect(start).toBeVisible();
		await change();
		await expect(start).toBeHidden();
	}
});

test('the e-mail dialog stays open during the sending and keeps the typed subject (#344)', async ({ page }) => {
	const id = await addDocument(page, headers);
	// Processing in progress: the page reads the document again every three seconds.
	let title = 'First title';
	await page.route(`**/api/v1/documents/${id}`, async (route) => {
		const res = await route.fetch();
		await route.fulfill({ response: res, json: { ...(await res.json()), title, processing: 'pending' } });
	});
	await page.goto(`/documents/${id}`);
	await page.getByRole('button', { name: 'Envoyer par e-mail' }).click();
	const dialog = page.getByRole('dialog');
	const subject = dialog.getByLabel('Objet');
	await expect(subject).toHaveValue('First title');
	await subject.fill('Typed subject');
	title = 'Second title';
	await expect(page.getByLabel('Titre')).toHaveValue('Second title', { timeout: 15_000 });
	await expect(subject).toHaveValue('Typed subject');

	const release = await hold(page, '**/api/v1/email', 'POST', { recipients: ['a@example.org'], files: 1, bytes: 1000 });
	await dialog.getByLabel(/^Destinataires/).fill('a@example.org');
	await dialog.getByRole('button', { name: 'Envoyer', exact: true }).click();
	await expect(dialog.getByRole('button', { name: 'Annuler' })).toBeDisabled();
	for (let i = 0; i < 3; i++) await page.keyboard.press('Escape');
	await page.waitForTimeout(300);
	await expect(dialog).toBeVisible();
	release();
	await expect(dialog.getByRole('heading', { name: 'E-mail envoyé' })).toBeVisible();
	await page.keyboard.press('Escape');
	await expect(dialog).toBeHidden();
});

test('creating a folder: one request, and no forced opening after leaving (#345)', async ({ page }) => {
	let requests = 0;
	page.on('request', (r) => {
		if (r.method() === 'POST' && r.url().endsWith('/api/v1/folders')) requests++;
	});
	const release = await hold(page, '**/api/v1/folders', 'POST', { id: 'created' });
	await page.goto('/dossiers');
	await page.getByRole('button', { name: 'Nouveau dossier' }).click();
	await page.getByLabel('Titre').fill('Folder');
	await page.getByLabel('Titre').press('Enter');
	await page.getByLabel('Titre').press('Enter');
	await expect(page.getByRole('button', { name: 'Créer', exact: true })).toBeDisabled();
	await follow(page, '/documents');
	const answered = page.waitForResponse((r) => r.request().method() === 'POST' && r.url().endsWith('/folders'));
	release();
	await (await answered).finished();
	await page.waitForTimeout(300);
	await expect(page).toHaveURL('/documents');
	expect(requests).toBe(1);
});

test('the end of a save only closes the saved form (#345)', async ({ page }) => {
	await page.goto('/parametres');
	const name = page.getByLabel('Nom', { exact: true });
	const cancel = page.getByRole('button', { name: 'Annuler', exact: true });
	for (const [tab, open, url, saved] of [
		['Étiquettes', 'Nouvelle étiquette', '**/api/v1/tags', 'Étiquette enregistrée.'],
		['Sources', 'Nouveau dossier surveillé', '**/api/v1/sources', 'Source enregistrée.']
	]) {
		await page.locator('.tabs').getByRole('button', { name: tab, exact: true }).click();
		let requests = 0;
		page.on('request', (r) => {
			if (r.method() === 'POST' && r.url().endsWith(url.slice(2))) requests++;
		});
		const release = await hold(page, url, 'POST', {});
		await page.getByRole('button', { name: open }).click();
		await name.fill('first');
		if (tab === 'Sources') await page.getByLabel(/^Sous-dossier/).fill('watched');
		await name.press('Enter');
		await name.press('Enter');
		await cancel.click();
		await page.getByRole('button', { name: open }).click();
		await name.fill('second');
		release();
		await expect(page.getByText(saved)).toBeVisible();
		await page.waitForTimeout(300);
		await expect(name).toHaveValue('second');
		expect(requests).toBe(1);
		await cancel.click();
	}
});

test('upcoming deadlines: the answer for an earlier period is ignored (#345)', async ({ page }) => {
	const answer = (title: string) => ({
		overdue: [],
		upcoming: [{ document_id: 'd', field_id: 'f', field_name: 'Due', title, effective_date: '2030-01-01', postponed_to: null }],
		days: 7
	});
	const release = await hold(page, '**/api/v1/deadlines?days=7', 'GET', answer('Older answer'));
	await page.route('**/api/v1/deadlines?days=90', (r) => r.fulfill({ json: answer('Newer answer') }));
	await page.goto('/');
	const period = page.getByLabel('Période');
	const asked = page.waitForRequest((r) => r.url().endsWith('days=7'));
	await period.selectOption('7');
	await asked;
	await period.selectOption('90');
	await expect(page.getByText('Newer answer')).toBeVisible();
	const answered = page.waitForResponse((r) => r.url().endsWith('days=7'));
	release();
	await (await answered).finished();
	await page.waitForTimeout(300);
	await expect(page.getByText('Newer answer')).toBeVisible();
	await expect(page.getByText('Older answer')).toHaveCount(0);
});

test('a value that was not displayed is not confirmed (#338)', async ({ page }) => {
	const id = await addDocument(page, headers);
	const url = `/api/v1/documents/${id}`;
	const categories = await (await page.request.get('/api/v1/categories')).json();
	await page.request.patch(url, { headers, data: { category_id: categories[0].id, document_date: '2026-03-01' } });
	await page.goto(`/documents/${id}`);
	const date = page.getByLabel('Date du document');
	await expect(date).toHaveValue('2026-03-01');
	// Changed behind the page, as the worker does.
	await page.request.patch(url, { headers, data: { document_date: '2026-04-02' } });
	await page.getByLabel('Titre').fill('Title typed here');
	const confirm = page.getByRole('button', { name: 'Valider', exact: true });
	await confirm.click();
	await expect(page.getByText('Des valeurs ont changé ou se sont ajoutées')).toBeVisible();
	await expect(date).toHaveValue('2026-04-02');
	expect((await (await page.request.get(url)).json()).status).not.toBe('confirmed');
	await confirm.click();
	await expect(page.getByText('Document validé.')).toBeVisible();
	const saved = await (await page.request.get(url)).json();
	expect([saved.status, saved.document_date, saved.title]).toEqual(['confirmed', '2026-04-02', 'Title typed here']);
});

test('the period of the upcoming deadlines is remembered for the account (#366)', async ({ page }) => {
	const url = '**/api/v1/auth/deadline-period';
	const period = page.getByLabel('Période');
	const save = (days: number) => page.request.put('/api/v1/auth/deadline-period', { headers, data: { days } });
	await save(30);
	await page.goto('/');
	await expect(period).toHaveValue('30');
	await period.selectOption('365');
	await expect
		.poll(async () => (await (await page.request.get('/api/v1/auth/me')).json()).user.deadline_days)
		.toBe(365);
	// Opened directly with the saved period.
	const asked: string[] = [];
	page.on('request', (r) => {
		if (r.url().includes('/api/v1/deadlines?')) asked.push(new URL(r.url()).search);
	});
	await follow(page, '/dossiers');
	await follow(page, '/');
	await expect(period).toHaveValue('365');
	await page.getByRole('button', { name: 'Déconnexion' }).click();
	await expect(page).toHaveURL(/connexion/);
	headers = await login(page);
	await page.goto('/');
	await expect(period).toHaveValue('365');
	expect(new Set(asked)).toEqual(new Set(['?days=365']));

	// Two quick changes: the last one is kept.
	const sent: number[] = [];
	await page.route(url, async (route) => {
		sent.push(route.request().postDataJSON().days);
		if (sent.length === 1) await new Promise((r) => setTimeout(r, 500));
		await route.continue();
	});
	await period.selectOption('7');
	await period.selectOption('90');
	await expect
		.poll(async () => (await (await page.request.get('/api/v1/auth/me')).json()).user.deadline_days)
		.toBe(90);
	expect(sent).toEqual([7, 90]);

	// Not saved: the list follows the choice all the same, and the error is shown.
	await page.unroute(url);
	await page.route(url, (r) => r.fulfill({ status: 500, json: { error: 'internal', message: 'Échec simulé' } }));
	const listed = page.waitForResponse((r) => r.url().endsWith('/deadlines?days=7'));
	await period.selectOption('7');
	await listed;
	await expect(page.getByText('Échec simulé')).toBeVisible();
	await expect(period).toHaveValue('7');
	await page.unroute(url);
	await save(30);
});

test('an error without a message, as a proxy sends over HTTP/2, is shown (#402)', async ({ page }) => {
	const id = await addDocument(page, headers);
	const url = `**/api/v1/documents/${id}`;
	await page.route(url, (r) => r.fulfill({ status: 502, contentType: 'text/html', body: '' }));
	await page.goto(`/documents/${id}`);
	await expect(page.getByText('Une erreur est survenue (erreur 502).')).toBeVisible();
});

test('a date being typed is not erased by a confirmation (#402)', async ({ page }) => {
	const id = await addDocument(page, headers);
	const url = `/api/v1/documents/${id}`;
	const categories = await (await page.request.get('/api/v1/categories')).json();
	await page.request.patch(url, { headers, data: { category_id: categories[0].id, document_date: '2026-03-01' } });
	let changes = 0;
	page.on('request', (r) => {
		if (r.method() !== 'GET' && r.url().includes(url)) changes++;
	});
	for (const queue of ['', '?file=unconfirmed']) {
		await page.goto(`/documents/${id}${queue}`);
		const date = page.getByLabel('Date du document');
		await expect(date).toHaveValue('2026-03-01');
		// Without its day, the date has no value.
		await date.focus();
		await page.keyboard.press('Backspace');
		await expect(date).toHaveValue('');
		if (queue) await page.keyboard.press('Control+Enter');
		else await page.getByRole('button', { name: 'Valider', exact: true }).click();
		await page.waitForTimeout(300);
		expect(changes).toBe(0);
	}
	const saved = await (await page.request.get(url)).json();
	expect(saved.document_date).toBe('2026-03-01');
	expect(saved.status).not.toBe('confirmed');
});

test('upcoming deadlines: the same error for the list and for the period is shown (#402)', async ({ page }) => {
	const failure = { status: 500, json: { error: 'internal', message: 'Échec simulé' } };
	await page.goto('/');
	const period = page.getByLabel('Période');
	await expect(period).toBeVisible();
	await page.route('**/api/v1/deadlines?*', (r) => r.fulfill(failure));
	await page.route('**/api/v1/auth/deadline-period', (r) => r.fulfill(failure));
	const other = (await period.inputValue()) === '7' ? '90' : '7';
	const answers = Promise.all([
		page.waitForResponse('**/api/v1/deadlines?*'),
		page.waitForResponse('**/api/v1/auth/deadline-period')
	]);
	await period.selectOption(other);
	await answers;
	await expect(page.getByText('Échec simulé')).toHaveCount(1);
	// The card still works.
	await page.unroute('**/api/v1/deadlines?*');
	await page.unroute('**/api/v1/auth/deadline-period');
	await period.selectOption('365');
	await expect(page.getByText('Échec simulé')).toHaveCount(0);
});
