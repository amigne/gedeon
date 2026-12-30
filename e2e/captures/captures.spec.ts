// Captures d'écran de la documentation utilisateur. Voir docs/users/README.md.
import { mkdirSync } from 'node:fs';
import { chromium, expect, test, type Locator, type Page } from '@playwright/test';
import { client, furnish, type Home } from './foyer';

const USER = process.env.GEDEON_E2E_USER ?? 'e2e';
const PASSWORD = process.env.GEDEON_E2E_PASSWORD ?? '';

let home: Home;

/** Navigateur entier dans la langue voulue : les champs de date suivent sa langue, pas celle de la page. */
async function open(lang: 'fr' | 'en') {
	const browser = await chromium.launch({
		channel: 'chromium',
		env: { ...(process.env as Record<string, string>), LANGUAGE: lang === 'fr' ? 'fr' : 'en_GB' }
	});
	const { baseURL, viewport, timezoneId } = test.info().project.use;
	const context = await browser.newContext({ baseURL, viewport, timezoneId, locale: `${lang}-CH` });
	return { browser, page: await context.newPage() };
}

async function login(page: Page) {
	await page.goto('/connexion');
	await page.locator('input[autocomplete="username"]').fill(USER);
	await page.locator('input[type="password"]').fill(PASSWORD);
	await page.locator('button[type="submit"]').click();
	await expect(page.locator('nav .brand')).toBeVisible();
}

test.beforeAll(async ({ browser }) => {
	test.setTimeout(600_000);
	const page = await (await browser.newContext()).newPage();
	await login(page);
	const api = await client(page);
	const me = (await api.get('/auth/me')).user;
	await api.send('PATCH', `/users/${me.id}`, { display_name: 'Camille Exemple', email: 'camille@example.org' });
	home = await furnish(page);
	await page.close();
});

for (const lang of ['fr', 'en'] as const) {
	test(`captures (${lang})`, async () => {
		const dir = `test-results/images/${lang}`;
		mkdirSync(dir, { recursive: true });
		const t = (fr: string, en: string) => (lang === 'fr' ? fr : en);
		const { browser, page } = await open(lang);
		const wait = async () => {
			await page.waitForLoadState('networkidle');
			await page.evaluate(() => (document.activeElement as HTMLElement | null)?.blur?.());
		};
		/** Fenêtre entière, ou zone d'un élément avec une marge. */
		const shot = async (name: string, target?: Locator) => {
			await wait();
			const path = `${dir}/${name}.png`;
			if (!target) return void (await page.screenshot({ path }));
			await expect(target.first()).toBeVisible();
			await target.first().screenshot({ path });
		};
		/** Haut d'une page, à la hauteur demandée. */
		const top = async (name: string, height: number) => {
			await page.setViewportSize({ width: 1200, height });
			await shot(name);
			await page.setViewportSize({ width: 1200, height: 800 });
		};
		/** The current page in a window as narrow as a phone. */
		const phone = async (take: () => Promise<void>, height = 640) => {
			await page.setViewportSize({ width: 360, height });
			await take();
			await page.setViewportSize({ width: 1200, height: 800 });
		};
		const card = (title: string) => page.locator('.card').filter({ has: page.getByRole('heading', { name: title, exact: true }) });
		const button = (fr: string, en: string) => page.getByRole('button', { name: t(fr, en), exact: true });
		const doc = async (id: string) => {
			await page.goto(`/documents/${id}`);
			await expect(page.locator('form.card input').first()).toBeVisible();
		};
		const tab = async (fr: string, en: string) => {
			await page.goto('/parametres');
			await page.locator('.tabs').getByRole('button', { name: t(fr, en), exact: true }).click();
		};

		// --- Premiers pas
		await page.goto('/connexion');
		await top('connexion', 480);
		await login(page);
		await page.goto('/');
		await expect(card(t('Échéances à venir', 'Upcoming deadlines')).getByRole('link').first()).toBeVisible();
		await top('accueil', 980);
		await shot('menu', page.locator('header'));
		await phone(async () => {
			await button('Menu', 'Menu').click();
			await shot('menu-telephone');
		});
		await shot('pied-de-page', page.locator('footer'));
		await shot('echeances-accueil', card(t('Échéances à venir', 'Upcoming deadlines')));

		// --- Arrivée des documents : un doublon et un fichier refusé.
		await page.goto('/documents');
		await page.locator('input[type="file"]').first().setInputFiles([
			{ name: 'mode-emploi-chaudiere.txt', mimeType: 'text/plain', buffer: Buffer.from('Mode d’emploi fictif de la chaudière.\n\nPurger une fois par an.') },
			{ name: 'page.html', mimeType: 'text/html', buffer: Buffer.from('<!doctype html><html><body>x</body></html>') }
		]);
		await expect(page.getByText('page.html').first()).toBeVisible();
		await top('depot', 560);

		await tab('Sources', 'Sources');
		await expect(button('Nouveau dossier surveillé', 'New watched folder')).toBeVisible();
		await button('Nouveau dossier surveillé', 'New watched folder').click();
		await shot('source-dossier', page.locator('form.card'));
		await tab('Sources', 'Sources');
		await button('Nouvelle boîte e-mail', 'New mailbox').click();
		await shot('source-email', page.locator('form.card'));

		// --- Fiche, traitement et QR-facture
		await doc(home.ids.electricity);
		await page.waitForTimeout(1500);
		await top('fiche', 1000);
		await phone(async () => {
			await expect(page.locator('.open-file img')).toBeVisible();
			await shot('fiche-telephone');
		}, 780);
		await shot('candidats', page.locator('section.meta form.card'));
		await page.locator('details.text summary').click();
		await shot('texte-extrait', page.locator('details.text'));

		await doc(home.ids.garage);
		await shot('telechargements', page.locator('.file-actions'));

		await doc(home.ids.bill);
		await shot('qr-facture', card(t('QR-facture', 'QR-bill')));
		await button('Afficher le QR de paiement', 'Show the payment QR code').click();
		await expect(page.locator('dialog[open] svg, dialog[open] img').first()).toBeVisible();
		await shot('qr-paiement', page.locator('dialog[open]'));

		// --- Classement
		await page.goto('/documents?status=unconfirmed');
		await expect(page.locator('.tabs')).toBeVisible();
		await top('a-classer', 820);
		await button('Classer un par un', 'File one by one').click();
		await expect(page.locator('.queue-bar')).toBeVisible();
		await page.waitForTimeout(1500);
		await top('classement', 1000);
		await phone(async () => {
			await expect(page.locator('.open-file img')).toBeVisible();
			await shot('classement-telephone');
		}, 780);

		await page.goto('/documents?status=confirmed');
		for (const title of ['Assurance ménage', 'Service annuel de la voiture']) {
			await page.getByLabel(t(`Sélectionner ${title}`, `Select ${title}`), { exact: true }).check();
		}
		await expect(page.locator('.bulk')).toBeVisible();
		await shot('modification-lot', page.locator('.bulk'));
		await page.locator('.bulk').getByRole('button', { name: t('Fusionner…', 'Merge…') }).click();
		await shot('fusion', page.locator('dialog[open]'));
		await page.locator('dialog[open]').getByRole('button', { name: t('Annuler', 'Cancel') }).click();

		await doc(home.ids.scan);
		await button('Découper…', 'Split…').click();
		await expect(page.locator('main img').nth(3)).toBeVisible();
		await page.getByRole('button', { name: t('Couper après la page 1', 'Cut after page 1') }).click();
		await page.getByRole('button', { name: t('Couper après la page 3', 'Cut after page 3') }).click();
		await page.waitForTimeout(1000);
		await shot('decoupage', page.locator('main .card').first());

		await doc(home.ids.contract);
		await shot('statut-confirme', page.locator('.state'));
		await shot('echeances-fiche', page.locator('section.deadlines'));
		await shot('liens', card(t('Documents liés', 'Linked documents')));
		await shot('dossiers-fiche', card(t('Dossiers', 'Folders')));
		await shot('fichiers', card(t('Fichiers', 'Files')));
		await button('Envoyer par e-mail…', 'Send by e-mail…').click();
		await shot('envoi-email', page.locator('dialog[open]'));

		// --- Dossiers
		await page.goto('/dossiers');
		await expect(page.getByText('Dégât d’eau dans la cuisine')).toBeVisible();
		await top('dossiers', 460);
		await page.goto(`/dossiers/${home.folder}`);
		await expect(page.getByRole('link', { name: 'Assurance ménage' })).toBeVisible();
		await top('dossier', 720);

		// --- Recherche
		await page.goto('/documents?q=ski');
		await expect(page.getByRole('link', { name: 'Camp de ski de Marie' })).toBeVisible();
		await top('recherche', 640);
		await page.goto(`/documents?category_id=${home.categories['Facture']}&date_from=2026-01-01`);
		await expect(page.locator('main table, main ul').first()).toBeVisible();
		if (!(await page.locator('.advanced').isVisible())) await button('Plus de filtres', 'More filters').click();
		await top('filtres', 900);
		await button('Enregistrer cette recherche', 'Save this search').click();
		await shot('enregistrer-recherche', page.locator('dialog[open]'));
		await page.locator('dialog[open]').getByRole('button', { name: t('Annuler', 'Cancel') }).click();
		await page.goto('/documents');
		await shot('recherches-enregistrees', page.locator('.saved'));
		await page.goto('/documents?trash=true');
		await page.locator('.tabs').getByRole('button', { name: t('Corbeille', 'Trash') }).click();
		await expect(page.getByRole('link', { name: 'brouillon' })).toBeVisible();
		await top('corbeille', 640);

		// --- Catalogue
		const settings: [string, string, string, number][] = [
			['categories', 'Catégories', 'Categories', 850],
			['champs', 'Champs', 'Fields', 620],
			['correspondants', 'Correspondants', 'Correspondents', 720],
			['etiquettes', 'Étiquettes', 'Tags', 640],
			['regles', 'Règles', 'Rules', 620],
			['sauvegardes', 'Sauvegardes', 'Backups', 720],
			['reglages-email', 'E-mail', 'E-mail', 900],
			['recherche-sens', 'Recherche par le sens', 'Semantic search', 460],
			['classement-automatique', 'Classement automatique', 'Automatic filing', 1000],
			['pages-generees', 'Pages générées', 'Generated pages', 480]
		];
		for (const [name, fr, en, height] of settings) {
			await tab(fr, en);
			await wait();
			await top(name, height);
		}
		await tab('Catégories', 'Categories');
		await button('Nouvelle catégorie', 'New category').click();
		await shot('categorie-nouvelle', page.locator('form.card'));
		await tab('Règles', 'Rules');
		await button('Nouvelle règle', 'New rule').click();
		await shot('regle-nouvelle', page.locator('form.card'));

		// --- Mon compte
		await page.goto('/compte');
		await expect(page.locator('main .card').nth(4)).toBeVisible();
		await shot('compte-langue', card(t('Langue', 'Language')));
		await shot('compte-rappels', card(t('Rappels d’échéances', 'Deadline reminders')));
		await shot('compte-mot-de-passe', card(t('Mot de passe', 'Password')));
		await shot('compte-2fa', card(t('Double authentification', 'Two-factor authentication')));
		await shot('compte-sessions', card(t('Sessions ouvertes', 'Open sessions')));

		// --- Administration
		await page.goto('/admin/utilisateurs');
		await expect(page.getByRole('cell', { name: 'Paul Exemple' }).first()).toBeVisible();
		await top('utilisateurs', 520);
		await button('Nouveau compte', 'New account').click();
		await shot('utilisateur-nouveau', page.locator('form.card'));
		await page.goto('/admin/journal');
		await expect(page.locator('tbody tr').first()).toBeVisible();
		await top('journal', 720);
		await browser.close();
	});
}

test('captures de l’envoi et de l’IA (faux fournisseur)', async ({ browser: setupBrowser }) => {
	// Après les autres : le découpage et l'activation changent les fiches et les réglages.
	const setup = await setupBrowser.newPage();
	await login(setup);
	const api = await client(setup);
	const parts = (await api.send('POST', `/documents/${home.ids.scan}/split`, { after_pages: [1, 3] })).documents as string[];
	const current = await api.get('/settings/ai');
	await api.send('PUT', '/settings/ai', {
		enabled: true,
		provider: current.provider,
		model: current.model,
		monthly_budget_cents: 500,
		max_chars: current.max_chars,
		instructions: '',
		reread_enabled: true,
		backfill_enabled: true,
		api_key: 'sk-ant-e2e-cle-fictive'
	});
	await setup.close();
	for (const lang of ['fr', 'en'] as const) {
		const t = (fr: string, en: string) => (lang === 'fr' ? fr : en);
		const { browser, page } = await open(lang);
		const card = (title: string) =>
			page.locator('.card').filter({ has: page.getByRole('heading', { name: title, exact: true }) });
		const shot = async (name: string, target: Locator) => {
			await page.waitForLoadState('networkidle');
			await page.waitForTimeout(500);
			await target.first().screenshot({ path: `test-results/images/${lang}/${name}.png` });
		};
		await login(page);
		await page.goto(`/documents/${parts[0]}`);
		await shot('envoi', card(t('Même envoi', 'Same shipment')));

		await page.goto(`/documents/${home.ids.electricity}`);
		const reread = card(t('Lecture du texte', 'Text reading'));
		await reread.locator('summary').click();
		await reread.locator('.pages input').first().check();
		// Aperçu avant envoi (taille, coût) : rien ne part à ce stade.
		await reread.getByRole('button', { name: t('Faire relire 1 page', 'Have AI re-read 1 page') }).click();
		await expect(reread.getByRole('button', { name: t('Envoyer pour relecture', 'Send for re-reading') })).toBeVisible();
		await shot('relecture-ia', reread);

		await page.goto('/parametres');
		await page.locator('.tabs').getByRole('button', { name: t('Classification par l’IA', 'AI classification') }).click();
		await expect(card(t('Reproposer par lots', 'Suggest again in batches'))).toBeVisible();
		await page.setViewportSize({ width: 1200, height: 1000 });
		await page.waitForLoadState('networkidle');
		await page.screenshot({ path: `test-results/images/${lang}/classification-ia.png` });
		await page.getByRole('button', { name: t('Estimer', 'Estimate'), exact: true }).click();
		await expect(page.getByRole('button', { name: t('Lancer la reprise', 'Start backfill') })).toBeVisible();
		await shot('ia-lots', card(t('Reproposer par lots', 'Suggest again in batches')));
		await browser.close();
	}
});
