<script lang="ts">
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { SvelteSet } from 'svelte/reactivity';
	import {
		api,
		ask,
		catalog,
		errorMessage,
		formatDate,
		formatDay,
		query,
		queue,
		session,
		statusLabels,
		type BulkResult,
		type DocumentDetail,
		type DocumentPage,
		type Folder,
		type UploadResult
	} from '#lib';

	const PAGE_SIZE = 50;
	let canWrite = $derived(session.user?.role !== 'reader');

	// Filtres lus depuis l'URL (partageables, conservés au retour arrière).
	let params = $derived(page.url.searchParams);
	let filters = $derived({
		status: params.get('status') ?? '',
		trash: params.get('trash') === 'true',
		category_id: params.get('category_id') ?? '',
		correspondent_id: params.get('correspondent_id') ?? '',
		tag_id: params.get('tag_id') ?? '',
		q: params.get('q') ?? '',
		sort: params.get('sort') ?? 'added',
		offset: Number(params.get('offset') ?? 0)
	});

	let result = $state<DocumentPage>({ total: 0, items: [] });
	let done = $derived(params.get('done'));
	let loading = $state(true);
	let error = $state('');

	function setFilter(changes: Record<string, string | boolean | number>) {
		const next = { ...filters, offset: 0, ...changes };
		goto(`/documents${query({ ...next, offset: next.offset || null })}`, { reset: false });
	}

	async function load() {
		loading = true;
		try {
			result = await api.get<DocumentPage>(
				`/documents${query({ ...filters, limit: PAGE_SIZE })}`
			);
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
	async function startQueue(mode: 'inbox' | 'review') {
		queue.resetQueue(mode);
		const r = await queue.next(mode);
		if (r.id) goto(queue.queueUrl(mode, r.id));
	}

	// --- Sélection et modification en lot (F-25) ---
	const selected = new SvelteSet<string>();
	let selectable = $derived(canWrite && !filters.trash);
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
	let folders = $state<Folder[]>([]);
	$effect(() => {
		if (selectable && selected.size && !folders.length) api.get<Folder[]>('/folders').then((f) => (folders = f));
	});
	let bulkEmpty = $derived(Object.values(bulk).every((v) => v === ''));

	async function applyBulk() {
		const body: Record<string, unknown> = { ids: [...selected] };
		if (bulk.category) body.category_id = bulk.category === NONE ? null : bulk.category;
		if (bulk.correspondent) body.correspondent_id = bulk.correspondent === NONE ? null : bulk.correspondent;
		if (bulk.addTag) body.add_tag_ids = [bulk.addTag];
		if (bulk.removeTag) body.remove_tag_ids = [bulk.removeTag];
		if (bulk.status) body.status = bulk.status;
		if (bulk.folder) body.folder_id = bulk.folder;
		bulkBusy = true;
		error = '';
		try {
			bulkReport = await api.post<BulkResult>('/documents/bulk', body);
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

	// --- Dépôt ---
	let dragging = $state(false);
	let uploading = $state(false);
	let single = $state(false);
	let report = $state<UploadResult | null>(null);
	let fileInput = $state<HTMLInputElement>();

	async function send(files: FileList | File[]) {
		const list = Array.from(files);
		if (list.length === 0) return;
		const form = new FormData();
		if (single) form.append('mode', 'single');
		for (const f of list) form.append('files', f, f.name);
		uploading = true;
		error = '';
		report = null;
		try {
			report = await api.upload<UploadResult>('/documents', form);
			load();
		} catch (e) {
			error = errorMessage(e);
		} finally {
			uploading = false;
			if (fileInput) fileInput.value = '';
		}
	}

	function onDrop(e: DragEvent) {
		e.preventDefault();
		dragging = false;
		if (e.dataTransfer?.files) send(e.dataTransfer.files);
	}

	const tabs = [
		{ label: 'Tous', status: '', trash: false },
		{ label: statusLabels.inbox, status: 'inbox', trash: false },
		{ label: statusLabels.review, status: 'review', trash: false },
		{ label: statusLabels.filed, status: 'filed', trash: false },
		{ label: 'Corbeille', status: '', trash: true }
	];
</script>

<svelte:head>
	<title>Documents · Gedeon</title>
</svelte:head>

<div class="toolbar">
	<h1>Documents</h1>
	<form class="row search" onsubmit={submitSearch}>
		<input type="search" placeholder="Rechercher dans les titres…" bind:value={search} />
		<button class="secondary">Rechercher</button>
	</form>
</div>

{#if canWrite && !filters.trash}
	<div
		class="dropzone card"
		class:dragging
		role="region"
		aria-label="Déposer des fichiers"
		ondragover={(e) => {
			e.preventDefault();
			dragging = true;
		}}
		ondragleave={() => (dragging = false)}
		ondrop={onDrop}
	>
		{#if uploading}
			<p>Envoi en cours…</p>
		{:else}
			<p>
				Glissez des fichiers ici ou
				<button class="secondary small" onclick={() => fileInput?.click()}>choisissez-les</button>
			</p>
			<label class="inline muted">
				<input type="checkbox" bind:checked={single} /> Regrouper tous les fichiers en un seul document
			</label>
		{/if}
		<input
			bind:this={fileInput}
			type="file"
			multiple
			hidden
			accept=".pdf,.jpg,.jpeg,.png,.tif,.tiff,.heic,.heif,.webp,.txt,.md,.docx,.odt"
			onchange={(e) => send(e.currentTarget.files ?? [])}
		/>
	</div>
{/if}

{#if report}
	<div class="card report">
		{#if report.documents.length}
			<p class="success">
				{report.documents.length} document{report.documents.length > 1 ? 's' : ''} ajouté{report
					.documents.length > 1
					? 's'
					: ''}.
				{#if report.documents.length === 1}
					<a href="/documents/{report.documents[0].id}">Classer maintenant</a>
				{/if}
			</p>
		{/if}
		{#each report.duplicates as d (d.name)}
			<p>
				<strong>{d.name}</strong> existe déjà :
				<a href="/documents/{d.document_id}">{d.title}</a>{d.in_trash ? ' (dans la corbeille)' : ''}.
			</p>
		{/each}
		{#each report.rejected as r (r.name)}
			<p class="error"><strong>{r.name}</strong> : {r.reason}</p>
		{/each}
		<button class="secondary small" onclick={() => (report = null)}>Fermer</button>
	</div>
{/if}

{#if done === 'inbox' || done === 'review'}
	<p class="success">
		{done === 'inbox' ? 'Plus aucun document à classer' : 'Plus aucun document à vérifier'}{result.total
			? ` (hors documents passés : ${result.total} restant${result.total > 1 ? 's' : ''})`
			: ''}.
	</p>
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
	{#if canWrite && (filters.status === 'inbox' || filters.status === 'review') && !filters.trash && result.total}
		<button onclick={() => startQueue(filters.status as 'inbox' | 'review')}
			>{filters.status === 'inbox' ? 'Classer un par un' : 'Revoir un par un'}</button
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
		value={filters.tag_id}
		onchange={(e) => setFilter({ tag_id: e.currentTarget.value })}
	>
		<option value="">Toutes les étiquettes</option>
		{#each catalog.tags as t (t.id)}<option value={t.id}>{t.name}</option>{/each}
	</select>
	<select
		aria-label="Tri"
		value={filters.sort}
		onchange={(e) => setFilter({ sort: e.currentTarget.value })}
	>
		<option value="added">Ajout récent</option>
		<option value="date">Date du document</option>
		<option value="title">Titre</option>
		<option value="added_asc">Ajout ancien</option>
	</select>
</div>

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

{#if selectable && selected.size}
	<div class="card bulk">
		<div class="row">
			<strong>{selected.size} sélectionné{selected.size > 1 ? 's' : ''}</strong>
			<button class="secondary small" onclick={() => selected.clear()}>Désélectionner</button>
			{#if selected.size > 1}
				<button class="secondary small" disabled={bulkBusy} onclick={mergeSelected}>Fusionner…</button>
			{/if}
		</div>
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
				{#each Object.entries(statusLabels) as [value, label] (value)}<option {value}>{label}</option>{/each}
			</select>
			{#if folders.length}
				<select aria-label="Dossier" bind:value={bulk.folder}>
					<option value="">Ajouter à un dossier…</option>
					{#each folders as f (f.id)}<option value={f.id}>{f.title}</option>{/each}
				</select>
			{/if}
			<button disabled={bulkBusy || bulkEmpty} onclick={applyBulk}>Appliquer</button>
		</div>
	</div>
{/if}

{#if error}<p class="error">{error}</p>{/if}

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
							<a href="/documents/{d.id}" tabindex="-1" aria-hidden="true">
								{#if d.thumbnail_file_id}
									<img
										class="thumb"
										src="/api/v1/documents/{d.id}/files/{d.thumbnail_file_id}/thumbnail"
										alt=""
										loading="lazy"
									/>
								{:else}
									<span class="thumb placeholder"></span>
								{/if}
							</a>
						</td>
						<td>
							<a href="/documents/{d.id}">{d.title}</a>
							{#if d.processing_pending}<span class="badge">Traitement…</span>{/if}
							{#if d.status !== 'filed'}<span class="badge">{statusLabels[d.status]}</span>{/if}
							{#if d.file_count > 1}<span class="muted"> · {d.file_count} fichiers</span>{/if}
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
	.dropzone {
		border: 2px dashed var(--border);
		text-align: center;
	}
	.dropzone.dragging {
		border-color: var(--accent);
		background: color-mix(in srgb, var(--accent) 8%, var(--surface));
	}
	.dropzone p {
		margin: 0 0 0.5rem;
	}
	.inline {
		display: inline-flex;
		align-items: center;
		font-weight: normal;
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
	.thumb {
		display: block;
		width: 3rem;
		height: 4rem;
		object-fit: cover;
		object-position: top;
		border: 1px solid var(--border);
		border-radius: 4px;
		background: #fff;
	}
	.thumb.placeholder {
		background: var(--bg);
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
</style>
