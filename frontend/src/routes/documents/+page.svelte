<script lang="ts">
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { SvelteSet } from 'svelte/reactivity';
	import {
		api,
		ask,
		askText,
		catalog,
		Dropzone,
		errorMessage,
		formatDate,
		formatDay,
		highlight,
		listQuery,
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
		type Folder,
		EmailDialog
	} from '#lib';

	const PAGE_SIZE = 50;
	let canWrite = $derived(session.user?.role !== 'reader');
	let isAdmin = $derived(session.user?.role === 'admin');

	// Filtres lus depuis l'URL (partageables, conservés au retour arrière).
	let params = $derived(page.url.searchParams);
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
		ai_gap: params.get('ai_gap') === 'true',
		ai_failed: params.get('ai_failed') === 'true',
		missing_required: params.get('missing_required') === 'true',
		field_id: params.get('field_id') ?? '',
		field_op: params.get('field_op') ?? '',
		field_value: params.get('field_value') ?? '',
		q: params.get('q') ?? '',
		sort: params.get('sort') ?? '',
		semantic: params.get('semantic') ?? '',
		offset: Number(params.get('offset') ?? 0)
	});
	let selectedTags = $derived(filters.tags ? filters.tags.split(',').filter(Boolean) : []);
	let advancedCount = $derived(
		[filters.folder_id, filters.date_from, filters.date_to, filters.added_from, filters.added_to, filters.deadline_before, filters.field_id, filters.doubtful, filters.ai_gap, filters.ai_failed, filters.missing_required].filter(
			Boolean
		).length + (selectedTags.length > 1 ? 1 : 0)
	);
	let advancedOpen = $state(false);
	$effect(() => {
		if (advancedCount) advancedOpen = true;
	});
	let currentQuery = $derived(listQuery(params));
	let hasFilters = $derived(currentQuery.replace(/(^|&)sort=[^&]*/g, '') !== '');

	let result = $state<DocumentPage>({ total: 0, items: [] });
	let done = $derived(params.get('done'));
	let loading = $state(true);
	let error = $state('');
	let notice = $state('');

	function setFilter(changes: Record<string, string | boolean | number>) {
		const next: Record<string, string | boolean | number | null> = { ...filters, offset: 0, ...changes };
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
			message: `Les ${result.total} document(s) de la corbeille et leurs fichiers seront supprimés définitivement. Cette action est irréversible.`,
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
	async function load() {
		loading = true;
		try {
			const [r, s] = await Promise.all([
				api.get<DocumentPage>(`/documents${query({ ...filters, limit: PAGE_SIZE })}`),
				api.get<DocumentPage>('/documents?status=sample&limit=1').catch(() => null)
			]);
			result = r;
			toCheck = s?.total ?? 0;
			error = '';
		} catch (e) {
			error = errorMessage(e);
		} finally {
			loading = false;
		}
	}

	$effect(() => {
		catalog.load().catch((e) => (error = errorMessage(e)));
	});
	$effect(() => {
		void filters;
		load();
	});

	// Tant que des documents sont en traitement, la liste se met à jour toute seule.
	$effect(() => {
		if (!result.items.some((d) => d.processing_pending)) return;
		const t = setTimeout(load, 4000);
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
	let allSelected = $derived(result.items.length > 0 && result.items.every((d) => selected.has(d.id)));
	function toggleAll() {
		if (allSelected) for (const d of result.items) selected.delete(d.id);
		else for (const d of result.items) selected.add(d.id);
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
		const docs = result.items.filter((d) => selected.has(d.id));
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
		{done === 'unconfirmed' ? 'Plus aucun document non confirmé' : 'Plus aucun document à contrôler'}{result.total
			? ` (hors documents passés : ${result.total} restant${result.total > 1 ? 's' : ''})`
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
	{#if isAdmin && filters.trash && result.total}
		<button class="danger" onclick={emptyTrash}>Vider la corbeille</button>
	{/if}
	{#if canWrite && queue.isQueueMode(filters.status) && !filters.trash && result.total}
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
		value={filters.sort}
		onchange={(e) => setFilter({ sort: e.currentTarget.value })}
	>
		<option value="">{filters.q ? 'Pertinence' : 'Ajout récent'}</option>
		{#if filters.q}<option value="added">Ajout récent</option>{/if}
		<option value="date">Date du document</option>
		<option value="title">Titre</option>
		<option value="added_asc">Ajout ancien</option>
	</select>
	{#if filters.q && result.semantic !== undefined}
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
						checked={filters.ai_gap}
						onchange={(e) => setFilter({ ai_gap: e.currentTarget.checked })}
					/> Écart avec l’IA</label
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
		{loading ? 'Chargement…' : `${result.total} document${result.total > 1 ? 's' : ''}`}
	</p>
	{#if result.items.length}
		<table>
			<thead>
				<tr>
					{#if selectable}
						<th class="check-col"
							><input type="checkbox" aria-label="Tout sélectionner" checked={allSelected} onchange={toggleAll} /></th
						>
					{/if}
					<th class="thumb-col"></th>
					<th>Titre</th>
					<th>Catégorie</th>
					<th>Correspondant</th>
					<th>Date</th>
					<th>Étiquettes</th>
					<th>{filters.trash ? 'Supprimé le' : 'Ajouté le'}</th>
				</tr>
			</thead>
			<tbody>
				{#each result.items as d (d.id)}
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
						<td>{catalog.category(d.category_id)?.name ?? ''}</td>
						<td>{catalog.correspondent(d.correspondent_id)?.name ?? ''}</td>
						<td class="nowrap">{formatDay(d.document_date)}</td>
						<td>
							<div class="row tags">
								{#each d.tag_ids as id (id)}
									{@const t = catalog.tag(id)}
									{#if t}<span class="tag" style:--tag={t.color}>{t.name}</span>{/if}
								{/each}
							</div>
						</td>
						<td class="muted nowrap">{formatDate(d.deleted_at ?? d.created_at)}</td>
					</tr>
				{/each}
			</tbody>
		</table>
	{/if}
	{#if result.total > PAGE_SIZE}
		<div class="row pager">
			<button
				class="secondary small"
				disabled={filters.offset === 0}
				onclick={() => setFilter({ offset: Math.max(0, filters.offset - PAGE_SIZE) })}
				>Précédents</button
			>
			<span class="muted"
				>{filters.offset + 1}–{Math.min(filters.offset + PAGE_SIZE, result.total)} sur {result.total}</span
			>
			<button
				class="secondary small"
				disabled={filters.offset + PAGE_SIZE >= result.total}
				onclick={() => setFilter({ offset: filters.offset + PAGE_SIZE })}>Suivants</button
			>
		</div>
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
	.pager {
		justify-content: center;
		margin-top: 0.75rem;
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
