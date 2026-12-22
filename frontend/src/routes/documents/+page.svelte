<script lang="ts">
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { tick, untrack } from 'svelte';
	import { SvelteSet } from 'svelte/reactivity';
	import type { Snapshot } from './$types';
	import {
		api,
		rememberList,
		ask,
		askText,
		catalog,
		Dropzone,
		errorMessage,
		formatDate,
		formatDateOnly,
		formatDay,
		highlight,
		listQuery,
		matches,
		narrows,
		query,
		saved,
		queue,
		session,
		statusLabels,
		texts,
		Thumb,
		type BulkResult,
		type DocumentDetail,
		type DocumentPage,
		type DocumentSummary,
		type Folder,
		type ListFilters,
		EmailDialog
	} from '#lib';

	const PAGE_SIZE = 50;
	let canWrite = $derived(session.user?.role !== 'reader');
	let isAdmin = $derived(session.user?.role === 'admin');

	// Filtres lus depuis l'URL (partageables, conservés au retour arrière).
	let params = $derived(page.url.searchParams);
	// Retenue pour le lien « ← Documents » de la fiche (issue #89).
	$effect(() => rememberList(page.url.search));
	let filters = $derived({
		status: params.get('status') ?? '',
		trash: params.get('trash') === 'true',
		category_id: params.get('category_id') ?? '',
		correspondent_id: params.get('correspondent_id') ?? '',
		tag_id: params.get('tag_id') ?? '',
		tags: params.get('tags') ?? '',
		folder_id: params.get('folder_id') ?? '',
		date_from: params.get('date_from') ?? '',
		date_to: params.get('date_to') ?? '',
		added_from: params.get('added_from') ?? '',
		added_to: params.get('added_to') ?? '',
		deadline_before: params.get('deadline_before') ?? '',
		doubtful: params.get('doubtful') === 'true',
		ai_failed: params.get('ai_failed') === 'true',
		missing_required: params.get('missing_required') === 'true',
		field_id: params.get('field_id') ?? '',
		field_op: params.get('field_op') ?? '',
		field_value: params.get('field_value') ?? '',
		q: params.get('q') ?? '',
		sort: params.get('sort') ?? '',
		semantic: params.get('semantic') ?? ''
	});
	let selectedTags = $derived(filters.tags ? filters.tags.split(',').filter(Boolean) : []);
	let advancedCount = $derived(
		[filters.folder_id, filters.date_from, filters.date_to, filters.added_from, filters.added_to, filters.deadline_before, filters.field_id, filters.doubtful, filters.ai_failed, filters.missing_required].filter(
			Boolean
		).length + (selectedTags.length > 1 ? 1 : 0)
	);
	let advancedOpen = $state(false);
	$effect(() => {
		if (advancedCount) advancedOpen = true;
	});
	// Tri (issue #100) : une colonne, dans un sens ou dans l'autre ; `first` est le sens
	// du premier clic sur l'en-tête. Valeurs du paramètre `sort` de l'API.
	const SORTS = {
		title: { asc: 'title', desc: 'title_desc', first: 'asc' },
		date: { asc: 'date_asc', desc: 'date', first: 'desc' },
		category: { asc: 'category', desc: 'category_desc', first: 'asc' },
		correspondent: { asc: 'correspondent', desc: 'correspondent_desc', first: 'asc' },
		added: { asc: 'added_asc', desc: 'added', first: 'desc' },
		deleted: { asc: 'deleted_asc', desc: 'deleted', first: 'desc' }
	} as const;
	type SortColumn = keyof typeof SORTS;
	const SORT_LABELS: Record<string, string> = {
		relevance: 'Pertinence',
		date: 'Date du document, récente',
		date_asc: 'Date du document, ancienne',
		added: 'Ajout récent',
		added_asc: 'Ajout ancien',
		title: 'Titre, A → Z',
		title_desc: 'Titre, Z → A',
		category: 'Catégorie, A → Z',
		category_desc: 'Catégorie, Z → A',
		correspondent: 'Correspondant, A → Z',
		correspondent_desc: 'Correspondant, Z → A',
		deleted: 'Suppression récente',
		deleted_asc: 'Suppression ancienne'
	};
	// Défaut du serveur : pertinence avec une recherche, suppression dans la corbeille,
	// date du document sinon.
	let defaultSort = $derived(filters.q ? 'relevance' : filters.trash ? 'deleted' : 'date');
	let sort = $derived(filters.sort || defaultSort);
	let sortOptions = $derived(
		Object.keys(SORT_LABELS).filter(
			(k) =>
				k !== defaultSort &&
				(k !== 'relevance' || !!filters.q) &&
				(!k.startsWith('deleted') || filters.trash)
		)
	);
	function sortState(col: SortColumn): 'ascending' | 'descending' | 'none' {
		if (sort === SORTS[col].asc) return 'ascending';
		if (sort === SORTS[col].desc) return 'descending';
		return 'none';
	}
	function sortBy(col: SortColumn) {
		const state = sortState(col);
		const dir = state === 'none' ? SORTS[col].first : state === 'ascending' ? 'desc' : 'asc';
		const value: string = SORTS[col][dir];
		setFilter({ sort: value === defaultSort ? '' : value });
	}
	const arrow = (state: string) => (state === 'ascending' ? ' ▲' : state === 'descending' ? ' ▼' : '');
	let currentQuery = $derived(listQuery(params));
	let hasFilters = $derived(currentQuery.replace(/(^|&)sort=[^&]*/g, '') !== '');

	// Liste sans fin (issue #101) : documents du plein texte (ou de la liste simple),
	// puis, une fois ceux-ci épuisés, ceux trouvés par le sens seulement.
	let textItems = $state<DocumentSummary[]>([]);
	let textTotal = $state(0);
	let meaningItems = $state<DocumentSummary[]>([]);
	/** Second temps : `null` hors recherche par le sens ou en attente. */
	let meaningTotal = $state<number | null>(null);
	/** Position côté serveur du second temps (documents déjà demandés). */
	let meaningOffset = $state(0);
	let meaningPending = $state(false);
	/** Recherche par le sens disponible (modèle chargé). */
	let semanticAvail = $state(false);
	let textDone = $derived(textItems.length >= textTotal);
	let items = $derived(textDone ? [...textItems, ...meaningItems] : textItems);
	let more = $derived(!textDone || (meaningTotal !== null && meaningOffset < meaningTotal));
	let done = $derived(params.get('done'));
	let loading = $state(true);
	let error = $state('');
	let notice = $state('');

	function setFilter(changes: Record<string, string | boolean | number>) {
		const next: Record<string, string | boolean | number | null> = { ...filters, ...changes };
		for (const k of Object.keys(next)) if (next[k] === '' || next[k] === false || next[k] === 0) next[k] = null;
		goto(`/documents${query(next)}`, { reset: false });
	}

	function toggleTag(id: string) {
		const list = selectedTags.includes(id) ? selectedTags.filter((t) => t !== id) : [...selectedTags, id];
		setFilter({ tags: list.join(','), tag_id: '' });
	}

	// --- Champ personnalisé ---
	let fieldDraft = $state({ id: '', op: 'eq', value: '' });
	$effect(() => {
		fieldDraft = { id: filters.field_id, op: filters.field_op || 'eq', value: filters.field_value };
	});
	let draftField = $derived(catalog.field(fieldDraft.id));
	function applyField(e: SubmitEvent) {
		e.preventDefault();
		setFilter({ field_id: fieldDraft.id, field_op: fieldDraft.id ? fieldDraft.op : '', field_value: fieldDraft.id ? fieldDraft.value : '' });
	}

	// --- Recherches enregistrées ---
	let folders = $state<Folder[]>([]);
	$effect(() => {
		api.get<Folder[]>('/folders').then((f) => (folders = f)).catch(() => {});
	});
	async function saveSearch() {
		const name = await askText({
			title: 'Enregistrer la recherche',
			message: 'Elle sera épinglée dans le menu et sur l’accueil ; ses résultats se mettent à jour d’eux-mêmes.',
			input: { label: 'Nom', maxlength: 100, placeholder: 'ex. Déclaration 2025' },
			confirmLabel: 'Enregistrer'
		});
		if (!name) return;
		try {
			await saved.create(name, currentQuery, true);
		} catch (e) {
			error = errorMessage(e);
		}
	}
	async function removeSearch(s: (typeof saved.items)[number]) {
		const ok = await ask({
			title: 'Supprimer la recherche ?',
			message: `La recherche « ${s.name} » sera supprimée. Les documents ne sont pas touchés.`,
			confirmLabel: 'Supprimer',
			danger: true
		});
		if (ok) await saved.remove(s).catch((e) => (error = errorMessage(e)));
	}

	async function emptyTrash() {
		const ok = await ask({
			title: 'Vider la corbeille ?',
			message: `Les ${textTotal} document(s) de la corbeille et leurs fichiers seront supprimés définitivement. Cette action est irréversible.`,
			confirmLabel: 'Vider la corbeille',
			danger: true
		});
		if (!ok) return;
		try {
			const r = await api.post<{ purged: number }>('/documents/trash/empty', {});
			notice = `${r.purged} document(s) supprimé(s) définitivement.`;
			await load();
		} catch (e) {
			error = errorMessage(e);
		}
	}

	// Documents tirés au sort pour contrôle : mis en avant hors de leur onglet.
	let toCheck = $state(0);
	// Jeton de la liste en cours : une réponse arrivée après un changement de recherche
	// ou de filtre est ignorée.
	let gen = 0;
	let busy = false;
	/** Filtres de la liste affichée. */
	let shown: ListFilters | null = null;

	/** Premier temps d'une recherche (plein texte seul, affiché aussitôt) ou liste simple. */
	function request(extra: Record<string, string | number | boolean>) {
		return api.get<DocumentPage>(
			`/documents${query({ ...filters, semantic: filters.q ? 'false' : '', limit: PAGE_SIZE, ...extra })}`
		);
	}

	function withoutDuplicates(list: DocumentSummary[], add: DocumentSummary[]) {
		const known = new Set(list.map((d) => d.id));
		return [...list, ...add.filter((d) => !known.has(d.id))];
	}

	/** Second temps : documents trouvés par le sens seulement, à partir de `offset`. */
	async function loadMeaning(g: number, offset: number) {
		meaningPending = true;
		try {
			const r = await api.get<DocumentPage>(
				`/documents${query({ ...filters, semantic: '', meaning: true, limit: PAGE_SIZE, offset })}`
			);
			if (g !== gen) return;
			const known = new Set(textItems.map((d) => d.id));
			meaningItems = withoutDuplicates(
				meaningItems,
				r.items.filter((d) => !known.has(d.id))
			);
			meaningOffset = offset + r.items.length;
			meaningTotal = r.items.length ? r.total : meaningOffset;
		} catch {
			if (g === gen) meaningTotal = meaningTotal ?? 0;
		} finally {
			if (g === gen) meaningPending = false;
		}
	}

	/** Nouvelle liste depuis le serveur. */
	async function load() {
		const g = ++gen;
		shown = { ...filters };
		loading = true;
		busy = false;
		textItems = [];
		textTotal = 0;
		meaningItems = [];
		meaningTotal = null;
		meaningOffset = 0;
		meaningPending = false;
		// Second temps en parallèle ; ses documents s'affichent à la suite du plein texte.
		if (filters.q && filters.semantic !== 'false') loadMeaning(g, 0);
		try {
			const [r, s] = await Promise.all([
				request({}),
				api.get<DocumentPage>('/documents?status=sample&limit=1').catch(() => null)
			]);
			if (g !== gen) return;
			textItems = r.items;
			textTotal = r.total;
			semanticAvail = r.semantic !== undefined;
			toCheck = s?.total ?? 0;
			error = '';
		} catch (e) {
			if (g === gen) error = errorMessage(e);
		} finally {
			if (g === gen) loading = false;
		}
		if (g === gen) {
			await tick();
			checkSentinel();
		}
	}

	/** Suite de la liste, au défilement. */
	async function loadMore() {
		if (busy || loading || !more) return;
		const g = gen;
		busy = true;
		try {
			if (!textDone) {
				const r = await request({ offset: textItems.length });
				if (g !== gen) return;
				textItems = withoutDuplicates(textItems, r.items);
				textTotal = r.items.length ? r.total : textItems.length;
			} else if (!meaningPending) {
				await loadMeaning(g, meaningOffset);
			}
		} catch (e) {
			if (g === gen) error = errorMessage(e);
		} finally {
			if (g === gen) busy = false;
		}
		if (g === gen) {
			await tick();
			checkSentinel();
		}
	}

	/**
	 * Filtre qui restreint la liste : appliqué tout de suite aux documents déjà chargés,
	 * qui sont le début exact de la nouvelle liste ; la suite (et le nombre réel de
	 * résultats) est ensuite demandée au serveur avec ce filtre.
	 */
	async function narrow() {
		const g = ++gen;
		shown = { ...filters };
		busy = true;
		textItems = textItems.filter((d) => matches(d, filters));
		meaningItems = meaningItems.filter((d) => matches(d, filters));
		meaningOffset = meaningItems.length;
		// Second temps actif (ou en cours) : repris avec le filtre.
		const meaning = meaningTotal !== null || meaningPending;
		meaningPending = false;
		try {
			const r = await request({ offset: textItems.length });
			if (g !== gen) return;
			textItems = withoutDuplicates(textItems, r.items);
			textTotal = Math.max(r.total, textItems.length);
			if (meaning) await loadMeaning(g, meaningOffset);
		} catch (e) {
			if (g === gen) error = errorMessage(e);
		} finally {
			if (g === gen) busy = false;
		}
		if (g === gen) {
			await tick();
			checkSentinel();
		}
	}

	// Sentinelle en bas du tableau : la suite se charge à son approche.
	let sentinel = $state<HTMLElement | null>(null);
	function checkSentinel() {
		if (sentinel && sentinel.getBoundingClientRect().top < window.innerHeight + 400) loadMore();
	}
	$effect(() => {
		if (!sentinel) return;
		const o = new IntersectionObserver((e) => e.some((x) => x.isIntersecting) && loadMore(), {
			rootMargin: '400px'
		});
		o.observe(sentinel);
		return () => o.disconnect();
	});

	// Retour arrière depuis une fiche : liste chargée et position de défilement retrouvées.
	let restoredKey: string | null = null;
	interface Saved {
		key: string;
		textItems: DocumentSummary[];
		textTotal: number;
		meaningItems: DocumentSummary[];
		meaningTotal: number | null;
		meaningOffset: number;
		semanticAvail: boolean;
		toCheck: number;
		y: number;
	}
	export const snapshot: Snapshot<Saved> = {
		capture: () => ({
			key: currentQuery,
			textItems: $state.snapshot(textItems),
			textTotal,
			meaningItems: $state.snapshot(meaningItems),
			meaningTotal,
			meaningOffset,
			semanticAvail,
			toCheck,
			y: window.scrollY
		}),
		restore: (v) => {
			if (v.key !== currentQuery) return;
			gen++;
			restoredKey = v.key;
			shown = { ...filters };
			textItems = v.textItems;
			textTotal = v.textTotal;
			meaningItems = v.meaningItems;
			meaningTotal = v.meaningTotal;
			meaningOffset = v.meaningOffset;
			semanticAvail = v.semanticAvail;
			toCheck = v.toCheck;
			loading = false;
			meaningPending = false;
			busy = false;
			// Position retrouvée, puis documents remis à jour en silence (modifiés depuis
			// la fiche, ou page rechargée).
			tick().then(() => {
				window.scrollTo(0, v.y);
				refresh();
			});
		}
	};

	$effect(() => {
		catalog.load().catch((e) => (error = errorMessage(e)));
	});
	$effect(() => {
		const f = filters;
		untrack(() => {
			// Liste retrouvée au retour arrière : rien à recharger.
			if (restoredKey !== null && restoredKey === currentQuery) {
				restoredKey = null;
				shown = { ...f };
				return;
			}
			restoredKey = null;
			if (shown && !loading && narrows(shown, f)) narrow();
			else load();
		});
	});

	// Tant que des documents sont en traitement, la liste déjà chargée se met à jour
	// toute seule, sans revenir en haut.
	async function refresh() {
		const g = gen;
		try {
			const r = await request({ limit: Math.min(Math.max(textItems.length, PAGE_SIZE), 500) });
			if (g !== gen) return;
			textItems = r.items;
			textTotal = r.total;
		} catch {
			/* nouvel essai au prochain passage */
		}
	}
	$effect(() => {
		if (!items.some((d) => d.processing_pending)) return;
		const t = setTimeout(refresh, 4000);
		return () => clearTimeout(t);
	});

	let search = $state('');
	$effect(() => {
		search = filters.q;
	});
	function submitSearch(e: SubmitEvent) {
		e.preventDefault();
		setFilter({ q: search.trim() });
	}

	// --- Classement enchaîné ---
	async function startQueue(mode: queue.QueueMode) {
		queue.resetQueue(mode);
		const r = await queue.next(mode);
		if (r.id) goto(queue.queueUrl(mode, r.id));
	}

	// --- Sélection et modification en lot (F-25) ---
	const selected = new SvelteSet<string>();
	// Sélection : modification en lot (rédacteurs) et téléchargement ZIP (tous).
	let selectable = $derived(!filters.trash);
	const MAX_ZIP = 200;
	// Envoi par e-mail : 50 documents au plus (limite du serveur).
	const MAX_EMAIL = 50;
	let emailIds = $state<string[] | null>(null);
	let zipUrl = $derived(`/api/v1/documents/archive?ids=${[...selected].join(',')}`);
	let allSelected = $derived(items.length > 0 && items.every((d) => selected.has(d.id)));
	function toggleAll() {
		if (allSelected) for (const d of items) selected.delete(d.id);
		else for (const d of items) selected.add(d.id);
	}
	$effect(() => {
		void filters;
		selected.clear();
	});

	const NO_CHANGE = '';
	const NONE = '__none__';
	let bulk = $state({ category: NO_CHANGE, correspondent: NO_CHANGE, addTag: '', removeTag: '', status: '', folder: '' });
	let bulkReport = $state<BulkResult | null>(null);
	let bulkBusy = $state(false);
	let bulkEmpty = $derived(Object.values(bulk).every((v) => v === ''));

	async function applyBulk() {
		const body: Record<string, unknown> = { ids: [...selected] };
		if (bulk.category) body.category_id = bulk.category === NONE ? null : bulk.category;
		if (bulk.correspondent) body.correspondent_id = bulk.correspondent === NONE ? null : bulk.correspondent;
		if (bulk.addTag) body.add_tag_ids = [bulk.addTag];
		if (bulk.removeTag) body.remove_tag_ids = [bulk.removeTag];
		if (bulk.folder) body.folder_id = bulk.folder;
		const validate = bulk.status === 'confirm';
		bulkBusy = true;
		error = '';
		try {
			if (Object.keys(body).length > 1) bulkReport = await api.post<BulkResult>('/documents/bulk', body);
			else bulkReport = { updated: 0, errors: [] };
			// Valider : après les modifications, les valeurs retenues deviennent finales.
			if (validate) {
				const failed = new Set(bulkReport.errors.map((e) => e.id));
				const ids = [...selected].filter((i) => !failed.has(i));
				const r = await api.post<{ confirmed: number; errors: BulkResult['errors'] }>('/documents/confirm', { ids });
				bulkReport = { updated: Math.max(bulkReport.updated, r.confirmed), errors: [...bulkReport.errors, ...r.errors] };
			}
			bulk = { category: NO_CHANGE, correspondent: NO_CHANGE, addTag: '', removeTag: '', status: '', folder: '' };
			selected.clear();
			for (const e of bulkReport.errors) selected.add(e.id);
			await load();
		} catch (e) {
			error = errorMessage(e);
		} finally {
			bulkBusy = false;
		}
	}

	async function mergeSelected() {
		const docs = items.filter((d) => selected.has(d.id));
		if (docs.length < 2) return;
		const [target, ...sources] = docs;
		const ok = await ask({
			title: `Fusionner ${docs.length} documents ?`,
			message: `Tous les fichiers seront réunis dans « ${target.title} » (le premier de la liste), avec les étiquettes, dossiers et notes des autres. Les ${sources.length} autre${sources.length > 1 ? 's' : ''} document${sources.length > 1 ? 's' : ''} seront supprimés.`,
			confirmLabel: 'Fusionner',
			danger: true
		});
		if (!ok) return;
		bulkBusy = true;
		try {
			const d = await api.post<DocumentDetail>(`/documents/${target.id}/merge`, {
				source_ids: sources.map((x) => x.id)
			});
			goto(`/documents/${d.id}`);
		} catch (e) {
			error = errorMessage(e);
		} finally {
			bulkBusy = false;
		}
	}

	const tabs = [
		{ label: 'Tous', status: '', trash: false },
		{ label: statusLabels.unconfirmed, status: 'unconfirmed', trash: false },
		{ label: statusLabels.auto, status: 'auto', trash: false },
		{ label: statusLabels.sample, status: 'sample', trash: false },
		{ label: statusLabels.confirmed, status: 'confirmed', trash: false },
		{ label: 'Corbeille', status: '', trash: true }
	];
</script>

<svelte:head>
	<title>Documents · Gedeon</title>
</svelte:head>

<div class="toolbar">
	<h1>Documents</h1>
	<form class="row search" onsubmit={submitSearch}>
		<input
			type="search"
			placeholder="Rechercher (contenu, titre, correspondant…)"
			title={'Mots, "expression exacte", -mot à exclure, mot1 OR mot2'}
			bind:value={search}
		/>
		<button class="secondary">Rechercher</button>
	</form>
</div>

{#if canWrite && !filters.trash}
	<Dropzone onuploaded={() => load()} />
{/if}

{#if toCheck && filters.status !== 'sample' && !filters.trash && canWrite}
	<p class="card to-check row">
		<span>{texts.list.toCheck(toCheck)}</span>
		<button class="small" onclick={() => startQueue('sample')}>{texts.list.startCheck}</button>
	</p>
{/if}

{#if done === 'unconfirmed' || done === 'sample'}
	<p class="success">
		{done === 'unconfirmed' ? 'Plus aucun document non confirmé' : 'Plus aucun document à contrôler'}{textTotal
			? ` (hors documents passés : ${textTotal} restant${textTotal > 1 ? 's' : ''})`
			: ''}.
	</p>
{/if}

{#if saved.items.length || hasFilters}
	<div class="row saved">
		{#each saved.items as s (s.id)}
			<span class="chip" class:active={s.query === currentQuery}>
				<a href="/documents?{s.query}">{s.name}</a>
				<button
					type="button"
					class="icon"
					title={s.pinned ? 'Retirer du menu' : 'Épingler dans le menu'}
					aria-label={s.pinned ? `Retirer « ${s.name} » du menu` : `Épingler « ${s.name} » dans le menu`}
					onclick={() => saved.update(s, { pinned: !s.pinned })}>{s.pinned ? '★' : '☆'}</button
				>
				<button type="button" class="icon" aria-label="Supprimer « {s.name} »" onclick={() => removeSearch(s)}
					>×</button
				>
			</span>
		{/each}
		{#if hasFilters && !saved.items.some((s) => s.query === currentQuery)}
			<button class="secondary small" onclick={saveSearch}>Enregistrer cette recherche</button>
		{/if}
		{#if hasFilters}
			<a class="small" href="/documents">Effacer les filtres</a>
		{/if}
	</div>
{/if}

<div class="tabs">
	{#each tabs as t (t.label)}
		<button
			class:active={filters.status === t.status && filters.trash === t.trash}
			onclick={() => setFilter({ status: t.status, trash: t.trash })}>{t.label}</button
		>
	{/each}
</div>

<div class="row filters">
	{#if isAdmin && filters.trash && textTotal}
		<button class="danger" onclick={emptyTrash}>Vider la corbeille</button>
	{/if}
	{#if canWrite && queue.isQueueMode(filters.status) && !filters.trash && textTotal}
		<button onclick={() => startQueue(filters.status as queue.QueueMode)}
			>{filters.status === 'unconfirmed' ? 'Classer un par un' : 'Contrôler un par un'}</button
		>
	{/if}
	<select
		aria-label="Catégorie"
		value={filters.category_id}
		onchange={(e) => setFilter({ category_id: e.currentTarget.value })}
	>
		<option value="">Toutes les catégories</option>
		{#each catalog.categories as c (c.id)}<option value={c.id}>{c.name}</option>{/each}
	</select>
	<select
		aria-label="Correspondant"
		value={filters.correspondent_id}
		onchange={(e) => setFilter({ correspondent_id: e.currentTarget.value })}
	>
		<option value="">Tous les correspondants</option>
		{#each catalog.correspondents as c (c.id)}<option value={c.id}>{c.name}</option>{/each}
	</select>
	<select
		aria-label="Étiquette"
		value=""
		onchange={(e) => {
			if (e.currentTarget.value) toggleTag(e.currentTarget.value);
			e.currentTarget.value = '';
		}}
	>
		<option value="">{selectedTags.length ? 'Ajouter une étiquette…' : 'Toutes les étiquettes'}</option>
		{#each catalog.tags.filter((t) => !selectedTags.includes(t.id)) as t (t.id)}<option value={t.id}>{t.name}</option>{/each}
	</select>
	{#each selectedTags as tid (tid)}
		{@const t = catalog.tag(tid)}
		<span class="tag" style:--tag={t?.color}
			>{t?.name ?? '…'}
			<button type="button" aria-label="Retirer {t?.name}" onclick={() => toggleTag(tid)}>×</button></span
		>
	{/each}
	<select
		aria-label="Tri"
		value={sort === defaultSort ? '' : sort}
		onchange={(e) => setFilter({ sort: e.currentTarget.value })}
	>
		<option value="">{SORT_LABELS[defaultSort]}</option>
		{#each sortOptions as k (k)}<option value={k}>{SORT_LABELS[k]}</option>{/each}
	</select>
	{#if filters.q && semanticAvail}
		<label
			class="inline semantic"
			title="Trouve aussi les documents proches par le sens, sans les mots cherchés. Décochée : plein texte seul."
			><input
				type="checkbox"
				checked={filters.semantic !== 'false'}
				onchange={(e) => setFilter({ semantic: e.currentTarget.checked ? '' : 'false' })}
			/>Par le sens</label
		>
	{/if}
	<button class="secondary small" aria-expanded={advancedOpen} onclick={() => (advancedOpen = !advancedOpen)}
		>Plus de filtres{advancedCount ? ` (${advancedCount})` : ''}</button
	>
</div>

{#if advancedOpen}
	<div class="card advanced">
		<div class="grid-adv">
			<label
				>Dossier
				<select value={filters.folder_id} onchange={(e) => setFilter({ folder_id: e.currentTarget.value })}>
					<option value="">Tous</option>
					{#each folders as f (f.id)}<option value={f.id}>{f.title}</option>{/each}
				</select>
			</label>
			<fieldset>
				<legend>Date du document</legend>
				<div class="row nowrap">
					<input
						type="date"
						aria-label="Du"
						value={filters.date_from}
						onchange={(e) => setFilter({ date_from: e.currentTarget.value })}
					/>
					<span>au</span>
					<input
						type="date"
						aria-label="Au"
						value={filters.date_to}
						onchange={(e) => setFilter({ date_to: e.currentTarget.value })}
					/>
				</div>
			</fieldset>
			<fieldset>
				<legend>Date d’ajout</legend>
				<div class="row nowrap">
					<input
						type="date"
						aria-label="Du"
						value={filters.added_from}
						onchange={(e) => setFilter({ added_from: e.currentTarget.value })}
					/>
					<span>au</span>
					<input
						type="date"
						aria-label="Au"
						value={filters.added_to}
						onchange={(e) => setFilter({ added_to: e.currentTarget.value })}
					/>
				</div>
			</fieldset>
			<fieldset>
				<legend>Échéance</legend>
				<div class="row nowrap">
					<span>avant le</span>
					<input
						type="date"
						aria-label="Échéance avant le"
						title="Échéance non traitée à cette date au plus tard (reports compris)"
						value={filters.deadline_before}
						onchange={(e) => setFilter({ deadline_before: e.currentTarget.value })}
					/>
				</div>
			</fieldset>
			<fieldset>
				<legend>Lecture et IA</legend>
				<label class="row nowrap"
					><input
						type="checkbox"
						checked={filters.missing_required}
						onchange={(e) => setFilter({ missing_required: e.currentTarget.checked })}
					/> {texts.list.missingRequired}</label
				>
				<label class="row nowrap"
					><input
						type="checkbox"
						checked={filters.doubtful}
						onchange={(e) => setFilter({ doubtful: e.currentTarget.checked })}
					/> Lecture douteuse</label
				>
				<label class="row nowrap"
					><input
						type="checkbox"
						checked={filters.ai_failed}
						onchange={(e) => setFilter({ ai_failed: e.currentTarget.checked })}
					/> Échec de l’IA</label
				>
			</fieldset>
		</div>
		<form class="row field-filter" onsubmit={applyField}>
			<select aria-label="Champ" bind:value={fieldDraft.id}>
				<option value="">Champ personnalisé…</option>
				{#each catalog.fields as f (f.id)}<option value={f.id}>{f.name}</option>{/each}
			</select>
			{#if fieldDraft.id}
				<select aria-label="Comparaison" bind:value={fieldDraft.op}>
					<option value="eq">=</option>
					{#if draftField?.kind !== 'select' && draftField?.kind !== 'boolean'}
						<option value="gt">&gt;</option>
						<option value="gte">≥</option>
						<option value="lt">&lt;</option>
						<option value="lte">≤</option>
					{/if}
					{#if draftField?.kind === 'text'}<option value="contains">contient</option>{/if}
				</select>
				{#if draftField?.kind === 'select'}
					<select aria-label="Valeur" bind:value={fieldDraft.value}>
						{#each draftField.options.choices ?? [] as c (c)}<option value={c}>{c}</option>{/each}
					</select>
				{:else if draftField?.kind === 'boolean'}
					<select aria-label="Valeur" bind:value={fieldDraft.value}>
						<option value="true">Oui</option>
						<option value="false">Non</option>
					</select>
				{:else if draftField?.kind === 'date'}
					<input type="date" aria-label="Valeur" bind:value={fieldDraft.value} />
				{:else}
					<input
						aria-label="Valeur"
						inputmode={draftField?.kind === 'number' || draftField?.kind === 'monetary' ? 'decimal' : 'text'}
						bind:value={fieldDraft.value}
					/>
				{/if}
			{/if}
			<button class="secondary small">Appliquer</button>
			{#if filters.field_id}
				<button type="button" class="secondary small" onclick={() => setFilter({ field_id: '', field_op: '', field_value: '' })}
					>Retirer</button
				>
			{/if}
		</form>
	</div>
{/if}

{#if bulkReport}
	<div class="card report">
		<p class={bulkReport.errors.length ? '' : 'success'}>
			{bulkReport.updated} document{bulkReport.updated > 1 ? 's' : ''} modifié{bulkReport.updated > 1 ? 's' : ''}.
			{#if bulkReport.errors.length}Les documents refusés restent sélectionnés :{/if}
		</p>
		{#each bulkReport.errors as e (e.id)}
			<p class="error"><a href="/documents/{e.id}">{e.title}</a> : {e.message}</p>
		{/each}
		<button class="secondary small" onclick={() => (bulkReport = null)}>Fermer</button>
	</div>
{/if}

{#if emailIds}
	<EmailDialog documentIds={emailIds} count={emailIds.length} onclose={() => (emailIds = null)} />
{/if}

{#if selectable && selected.size}
	<div class="card bulk">
		<div class="row">
			<strong>{selected.size} sélectionné{selected.size > 1 ? 's' : ''}</strong>
			<button class="secondary small" onclick={() => selected.clear()}>Désélectionner</button>
			{#if selected.size <= MAX_ZIP}
				<a class="button secondary small" href={zipUrl} download>Télécharger (ZIP)</a>
				<a class="button secondary small" href="{zipUrl}&version=ocr" download title="PDF avec texte sélectionnable lorsqu’il existe"
					>ZIP des PDF OCR</a
				>
			{:else}
				<span class="muted">Téléchargement : {MAX_ZIP} documents au plus.</span>
			{/if}
			{#if selected.size <= MAX_EMAIL}
				<button class="secondary small" onclick={() => (emailIds = [...selected])}>Envoyer par e-mail…</button>
			{/if}
			{#if canWrite && selected.size > 1}
				<button class="secondary small" disabled={bulkBusy} onclick={mergeSelected}>Fusionner…</button>
			{/if}
		</div>
		{#if canWrite}
		<div class="row">
			<select aria-label="Catégorie" bind:value={bulk.category}>
				<option value={NO_CHANGE}>Catégorie : inchangée</option>
				<option value={NONE}>Catégorie : aucune</option>
				{#each catalog.categories as c (c.id)}<option value={c.id}>{c.name}</option>{/each}
			</select>
			<select aria-label="Correspondant" bind:value={bulk.correspondent}>
				<option value={NO_CHANGE}>Correspondant : inchangé</option>
				<option value={NONE}>Correspondant : aucun</option>
				{#each catalog.correspondents as c (c.id)}<option value={c.id}>{c.name}</option>{/each}
			</select>
			<select aria-label="Ajouter une étiquette" bind:value={bulk.addTag}>
				<option value="">Ajouter une étiquette…</option>
				{#each catalog.tags as t (t.id)}<option value={t.id}>{t.name}</option>{/each}
			</select>
			<select aria-label="Retirer une étiquette" bind:value={bulk.removeTag}>
				<option value="">Retirer une étiquette…</option>
				{#each catalog.tags as t (t.id)}<option value={t.id}>{t.name}</option>{/each}
			</select>
			<select aria-label="État" bind:value={bulk.status}>
				<option value="">État : inchangé</option>
				<option value="confirm">Valider</option>
			</select>
			{#if folders.length}
				<select aria-label="Dossier" bind:value={bulk.folder}>
					<option value="">Ajouter à un dossier…</option>
					{#each folders as f (f.id)}<option value={f.id}>{f.title}</option>{/each}
				</select>
			{/if}
			<button disabled={bulkBusy || bulkEmpty} onclick={applyBulk}>Appliquer</button>
		</div>
		{/if}
	</div>
{/if}

{#if error}<p class="error">{error}</p>{/if}
{#if notice}<p class="success">{notice}</p>{/if}

<div class="card table-wrap">
	<p class="muted count">
		{#if loading}
			Chargement…
		{:else}
			{textTotal} document{textTotal > 1 ? 's' : ''}{#if meaningTotal}
				+ {meaningTotal} par le sens{#if !textDone}, à la suite{/if}{/if}{#if meaningPending}
				· recherche par le sens…{/if}
		{/if}
	</p>
	{#if items.length}
		<table>
			<thead>
				<tr>
					{#if selectable}
						<th class="check-col"
							><input type="checkbox" aria-label="Tout sélectionner" checked={allSelected} onchange={toggleAll} /></th
						>
					{/if}
					<th class="thumb-col"></th>
					{#snippet sortable(col: SortColumn, label: string, muted = false)}
						{@const state = sortState(col)}
						<th aria-sort={state} class:muted
							><button type="button" class="sort" onclick={() => sortBy(col)}
								>{label}<span aria-hidden="true">{arrow(state)}</span></button
							></th
						>
					{/snippet}
					{@render sortable('title', 'Titre')}
					{@render sortable('date', 'Date')}
					{@render sortable('category', 'Catégorie')}
					{@render sortable('correspondent', 'Correspondant')}
					<th>Étiquettes</th>
					{#if filters.trash}
						{@render sortable('deleted', 'Supprimé le')}
					{:else}
						{@render sortable('added', 'Ajouté le', true)}
					{/if}
				</tr>
			</thead>
			<tbody>
				{#each items as d (d.id)}
					<tr class:selected={selected.has(d.id)}>
						{#if selectable}
							<td class="check-col"
								><input
									type="checkbox"
									aria-label="Sélectionner {d.title}"
									checked={selected.has(d.id)}
									onchange={(e) => (e.currentTarget.checked ? selected.add(d.id) : selected.delete(d.id))}
								/></td
							>
						{/if}
						<td class="thumb-col">
							<Thumb id={d.id} fileId={d.thumbnail_file_id} />
						</td>
						<td>
							<a href="/documents/{d.id}">{d.title}</a>
							{#if d.processing_pending}<span class="badge">Traitement…</span>{/if}
							{#if d.status !== 'confirmed'}<span class="badge" class:sample={d.status === 'sample'}
									>{statusLabels[d.status]}</span
								>{/if}
							{#if d.file_count > 1}<span class="muted"> · {d.file_count} fichiers</span>{/if}
							{#if d.snippet?.trim()}
								<p class="snippet">
									{#each highlight(d.snippet) as part, i (i)}{#if part.hit}<mark>{part.text}</mark>{:else}{part.text}{/if}{/each}
								</p>
							{/if}
						</td>
						<td class="nowrap">{formatDay(d.document_date)}</td>
						<td>{catalog.category(d.category_id)?.name ?? ''}</td>
						<td>{catalog.correspondent(d.correspondent_id)?.name ?? ''}</td>
						<td>
							<div class="row tags">
								{#each d.tag_ids as id (id)}
									{@const t = catalog.tag(id)}
									{#if t}<span class="tag" style:--tag={t.color}>{t.name}</span>{/if}
								{/each}
							</div>
						</td>
						{#if d.deleted_at}
							<td class="nowrap">{formatDate(d.deleted_at)}</td>
						{:else}
							<td class="muted nowrap" title={formatDate(d.created_at)}>{formatDateOnly(d.created_at)}</td>
						{/if}
					</tr>
				{/each}
			</tbody>
		</table>
	{/if}
	{#if more}
		<p class="muted more" bind:this={sentinel}>Chargement de la suite…</p>
	{/if}
</div>

<style>
	.search input {
		width: 18rem;
		margin: 0;
	}
	.report p {
		margin: 0 0 0.4rem;
	}
	.filters {
		margin-bottom: 1rem;
	}
	.filters select {
		width: auto;
		margin: 0;
	}
	.count {
		margin: 0 0 0.5rem;
	}
	.tags {
		gap: 0.25rem;
	}
	.nowrap {
		white-space: nowrap;
	}
	.thumb-col {
		width: 3.5rem;
		padding-right: 0;
	}
	.saved {
		gap: 0.4rem;
		margin-bottom: 0.75rem;
	}
	.chip {
		display: inline-flex;
		align-items: center;
		gap: 0.2rem;
		border: 1px solid var(--border);
		border-radius: 999px;
		padding: 0.1rem 0.3rem 0.1rem 0.7rem;
		background: var(--surface);
	}
	.chip.active {
		border-color: var(--accent);
		background: color-mix(in srgb, var(--accent) 10%, var(--surface));
	}
	.chip a {
		text-decoration: none;
	}
	.icon {
		background: none;
		border: none;
		color: var(--muted);
		padding: 0 0.25rem;
		cursor: pointer;
		font-size: 1rem;
	}
	.icon:hover {
		color: var(--text);
	}
	.advanced {
		margin-bottom: 1rem;
	}
	.grid-adv {
		display: grid;
		grid-template-columns: repeat(auto-fit, minmax(16rem, 1fr));
		gap: 0.75rem 1.5rem;
	}
	.advanced fieldset {
		border: none;
		margin: 0;
		padding: 0;
	}
	.advanced legend {
		font-weight: 600;
		padding: 0;
	}
	.advanced input,
	.advanced select {
		margin: 0;
	}
	.field-filter {
		margin-top: 0.75rem;
	}
	.field-filter select,
	.field-filter input {
		width: auto;
	}
	.snippet {
		margin: 0.25rem 0 0;
		font-size: 0.85rem;
		color: var(--muted);
		max-width: 60ch;
	}
	.snippet mark {
		background: color-mix(in srgb, #f5c400 45%, transparent);
		color: var(--text);
		border-radius: 2px;
		padding: 0 0.1em;
	}
	th button.sort {
		all: unset;
		cursor: pointer;
		font: inherit;
		color: inherit;
		white-space: nowrap;
	}
	th button.sort:hover {
		text-decoration: underline;
	}
	th button.sort:focus-visible {
		outline: 2px solid var(--accent, currentColor);
		outline-offset: 2px;
	}
	.check-col {
		width: 1.5rem;
		padding-right: 0;
	}
	.check-col input {
		margin: 0;
	}
	tr.selected {
		background: color-mix(in srgb, var(--accent) 7%, transparent);
	}
	.bulk {
		position: sticky;
		top: 0.5rem;
		z-index: 2;
	}
	.bulk select {
		width: auto;
		margin: 0;
	}
	.bulk .row + .row {
		margin-top: 0.5rem;
	}
	.more {
		text-align: center;
		margin: 0.75rem 0 0;
	}
	.to-check {
		justify-content: space-between;
		border-left: 4px solid var(--warning, #c80);
	}
	.badge.sample {
		border-color: var(--warning, #c80);
		font-weight: 600;
	}
</style>
