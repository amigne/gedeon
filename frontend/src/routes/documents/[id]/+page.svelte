<script lang="ts">
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import {
		api,
		ask,
		askText,
		catalog,
		errorMessage,
		formatDate,
		formatSize,
		query,
		session,
		statusLabels,
		type DocumentDetail,
		type DocumentPage,
		type Field,
		type Folder,
		type Status,
		type Tag,
		type UploadResult
	} from '#lib';

	let id = $derived(page.params.id as string);
	let canWrite = $derived(session.user?.role !== 'reader');
	let isAdmin = $derived(session.user?.role === 'admin');

	let doc = $state<DocumentDetail | null>(null);
	let error = $state('');
	let notice = $state('');
	let saving = $state(false);
	let selectedFile = $state<string | null>(null);

	// Formulaire d'édition (copie locale du document).
	let form = $state({
		title: '',
		category_id: '',
		correspondent_id: '',
		document_date: '',
		notes: '',
		status: 'inbox' as Status,
		tag_ids: [] as string[],
		fields: {} as Record<string, unknown>
	});

	function fill(d: DocumentDetail) {
		doc = d;
		form = {
			title: d.title,
			category_id: d.category_id ?? '',
			correspondent_id: d.correspondent_id ?? '',
			document_date: d.document_date ?? '',
			notes: d.notes,
			status: d.status,
			tag_ids: [...d.tag_ids],
			fields: Object.fromEntries(d.fields.map((f) => [f.field_id, f.value]))
		};
		if (!d.files.some((f) => f.id === selectedFile)) selectedFile = d.files[0]?.id ?? null;
	}

	async function load() {
		try {
			fill(await api.get<DocumentDetail>(`/documents/${id}`));
			error = '';
		} catch (e) {
			error = errorMessage(e);
		}
	}

	$effect(() => {
		catalog.load().catch((e) => (error = errorMessage(e)));
	});
	$effect(() => {
		void id;
		doc = null;
		notice = '';
		load();
	});

	let file = $derived(doc?.files.find((f) => f.id === selectedFile) ?? null);
	let fileUrl = $derived(file ? `/api/v1/documents/${id}/files/${file.id}/content` : '');
	let readonly = $derived(!canWrite || !!doc?.deleted_at);

	// Champs : ceux de la catégorie choisie, puis ceux déjà renseignés hors catégorie.
	let shownFields = $derived.by(() => {
		const cat = catalog.category(form.category_id || null);
		const list: { field: Field; required: boolean }[] = [];
		for (const cf of cat?.fields ?? []) {
			const f = catalog.field(cf.field_id);
			if (f) list.push({ field: f, required: cf.required });
		}
		for (const fid of Object.keys(form.fields)) {
			if (!list.some((x) => x.field.id === fid)) {
				const f = catalog.field(fid);
				if (f) list.push({ field: f, required: false });
			}
		}
		return list;
	});

	async function save(status?: Status) {
		saving = true;
		error = '';
		notice = '';
		try {
			const fields: Record<string, unknown> = {};
			for (const { field } of shownFields) {
				const v = form.fields[field.id];
				fields[field.id] = v === '' || v === undefined ? null : v;
			}
			fill(
				await api.patch<DocumentDetail>(`/documents/${id}`, {
					title: form.title,
					category_id: form.category_id || null,
					correspondent_id: form.correspondent_id || null,
					document_date: form.document_date || null,
					notes: form.notes,
					status: status ?? form.status,
					tag_ids: form.tag_ids,
					fields
				})
			);
			notice = 'Modifications enregistrées.';
			catalog.load(true);
		} catch (e) {
			error = errorMessage(e);
		} finally {
			saving = false;
		}
	}

	function submit(e: SubmitEvent) {
		e.preventDefault();
		save();
	}

	// --- Étiquettes ---
	let tagInput = $state('');
	let tagSuggestions = $derived(
		tagInput.trim()
			? catalog.tags
					.filter(
						(t) =>
							!form.tag_ids.includes(t.id) &&
							t.name.toLowerCase().includes(tagInput.trim().toLowerCase())
					)
					.slice(0, 8)
			: []
	);

	function addTag(t: Tag) {
		if (!form.tag_ids.includes(t.id)) form.tag_ids = [...form.tag_ids, t.id];
		tagInput = '';
	}

	async function createTag() {
		const name = tagInput.trim();
		if (!name) return;
		const existing = catalog.tags.find((t) => t.name.toLowerCase() === name.toLowerCase());
		if (existing) return addTag(existing);
		try {
			const t = await api.post<Tag>('/tags', { name });
			await catalog.load(true);
			addTag(t);
		} catch (e) {
			error = errorMessage(e);
		}
	}

	function tagKey(e: KeyboardEvent) {
		if (e.key === 'Enter') {
			e.preventDefault();
			if (tagSuggestions.length === 1) addTag(tagSuggestions[0]);
			else createTag();
		}
	}

	// --- Correspondant créé à la volée ---
	async function newCorrespondent() {
		const name = await askText({
			title: 'Nouveau correspondant',
			input: { label: 'Nom', maxlength: 200, placeholder: 'ex. Banque Cantonale' },
			confirmLabel: 'Créer'
		});
		if (!name) return;
		try {
			const c = await api.post<{ id: string }>('/correspondents', { name });
			await catalog.load(true);
			form.correspondent_id = c.id;
		} catch (e) {
			error = errorMessage(e);
		}
	}

	// --- Fichiers ---
	let fileInput = $state<HTMLInputElement>();
	async function addFiles(files: FileList | null) {
		if (!files?.length) return;
		const fd = new FormData();
		for (const f of Array.from(files)) fd.append('files', f, f.name);
		try {
			const r = await api.upload<UploadResult>(`/documents/${id}/files`, fd);
			if (r.documents[0]) fill(r.documents[0]);
			const problems = [
				...r.duplicates.map((d) => `${d.name} : déjà présent dans « ${d.title} »`),
				...r.rejected.map((x) => `${x.name} : ${x.reason}`)
			];
			error = problems.join(' · ');
		} catch (e) {
			error = errorMessage(e);
		} finally {
			if (fileInput) fileInput.value = '';
		}
	}

	async function removeFile(fid: string, name: string) {
		const ok = await ask({
			title: 'Retirer le fichier ?',
			message: `« ${name} » sera retiré de ce document et supprimé du disque.`,
			confirmLabel: 'Retirer',
			danger: true
		});
		if (!ok) return;
		await act(api.delete(`/documents/${id}/files/${fid}`), 'Fichier retiré.');
	}

	async function act(p: Promise<unknown>, text: string) {
		error = '';
		try {
			await p;
			notice = text;
			await load();
		} catch (e) {
			error = errorMessage(e);
		}
	}

	// --- Corbeille ---
	async function trash() {
		const ok = await ask({
			title: 'Mettre à la corbeille ?',
			message: `Le document pourra être restauré pendant la durée de conservation de la corbeille.`,
			confirmLabel: 'Mettre à la corbeille',
			danger: true
		});
		if (!ok) return;
		await act(api.delete(`/documents/${id}`), 'Document mis à la corbeille.');
	}
	async function purge() {
		const ok = await ask({
			title: 'Supprimer définitivement ?',
			message: 'Le document et ses fichiers seront effacés. Cette action est irréversible.',
			confirmLabel: 'Supprimer définitivement',
			danger: true
		});
		if (!ok) return;
		try {
			await api.delete(`/documents/${id}/purge`);
			goto('/documents?trash=true');
		} catch (e) {
			error = errorMessage(e);
		}
	}

	// --- Dossiers ---
	let folders = $state<Folder[]>([]);
	let folderChoice = $state('');
	$effect(() => {
		if (canWrite) api.get<Folder[]>('/folders').then((f) => (folders = f));
	});
	async function addToFolder() {
		if (!folderChoice) return;
		await act(
			api.post(`/folders/${folderChoice}/documents`, { document_ids: [id] }),
			'Document ajouté au dossier.'
		);
		folderChoice = '';
	}

	// --- Liens ---
	let linkSearch = $state('');
	let linkResults = $state<DocumentPage['items']>([]);
	let linkTimer: ReturnType<typeof setTimeout>;
	function searchLinks() {
		clearTimeout(linkTimer);
		const q = linkSearch.trim();
		if (q.length < 2) {
			linkResults = [];
			return;
		}
		linkTimer = setTimeout(async () => {
			const r = await api.get<DocumentPage>(`/documents${query({ q, limit: 8 })}`);
			linkResults = r.items.filter((d) => d.id !== id && !doc?.links.some((l) => l.document_id === d.id));
		}, 250);
	}
	async function addLink(other: string) {
		linkSearch = '';
		linkResults = [];
		await act(api.post(`/documents/${id}/links`, { document_id: other }), 'Lien ajouté.');
	}
</script>

<svelte:head>
	<title>{doc?.title ?? 'Document'} · Gedeon</title>
</svelte:head>

<p><a href="/documents">← Documents</a></p>

{#if error}<p class="error">{error}</p>{/if}
{#if notice}<p class="success">{notice}</p>{/if}

{#if doc}
	{#if doc.deleted_at}
		<div class="card warn row">
			<span>Ce document est dans la corbeille depuis le {formatDate(doc.deleted_at)}.</span>
			{#if canWrite}
				<button class="small" onclick={() => act(api.post(`/documents/${id}/restore`), 'Document restauré.')}
					>Restaurer</button
				>
			{/if}
			{#if isAdmin}
				<button class="danger small" onclick={purge}>Supprimer définitivement</button>
			{/if}
		</div>
	{/if}

	<div class="layout">
		<section class="preview card">
			{#if doc.files.length > 1}
				<div class="tabs">
					{#each doc.files as f, i (f.id)}
						<button class:active={f.id === selectedFile} onclick={() => (selectedFile = f.id)}
							>{i + 1}. {f.original_name}</button
						>
					{/each}
				</div>
			{/if}
			{#if file}
				{#if file.mime_type === 'application/pdf' || file.mime_type === 'text/plain'}
					<iframe src={fileUrl} title={file.original_name}></iframe>
				{:else if file.mime_type.startsWith('image/') && !file.mime_type.includes('heif') && !file.mime_type.includes('tiff')}
					<img src={fileUrl} alt={file.original_name} />
				{:else}
					<p class="muted">Aperçu indisponible pour ce type de fichier.</p>
				{/if}
				<div class="row file-actions">
					<a href="{fileUrl}?download=true">Télécharger</a>
					<span class="muted">{file.original_name} · {formatSize(file.size)}</span>
				</div>
			{/if}
		</section>

		<section class="meta">
			<form class="card" onsubmit={submit}>
				<label
					>Titre
					<input bind:value={form.title} required maxlength="300" disabled={readonly} />
				</label>
				<div class="grid2">
					<label
						>Catégorie
						<select bind:value={form.category_id} disabled={readonly}>
							<option value="">—</option>
							{#each catalog.categories as c (c.id)}<option value={c.id}>{c.name}</option>{/each}
						</select>
					</label>
					<label
						>Date du document
						<input type="date" bind:value={form.document_date} disabled={readonly} />
					</label>
				</div>
				<label
					>Correspondant
					<div class="row nowrap">
						<select bind:value={form.correspondent_id} disabled={readonly}>
							<option value="">—</option>
							{#each catalog.correspondents as c (c.id)}<option value={c.id}>{c.name}</option>{/each}
						</select>
						{#if !readonly}
							<button type="button" class="secondary small" onclick={newCorrespondent}>Nouveau</button>
						{/if}
					</div>
				</label>

				{#if shownFields.length}
					<div class="grid2">
						{#each shownFields as { field, required } (field.id)}
							<label>
								{field.name}{required ? ' *' : ''}
								{#if field.kind === 'select'}
									<select bind:value={form.fields[field.id]} disabled={readonly}>
										<option value={null}>—</option>
										{#each field.options.choices ?? [] as c (c)}<option value={c}>{c}</option>{/each}
									</select>
								{:else if field.kind === 'boolean'}
									<select bind:value={form.fields[field.id]} disabled={readonly}>
										<option value={null}>—</option>
										<option value={true}>Oui</option>
										<option value={false}>Non</option>
									</select>
								{:else if field.kind === 'date'}
									<input type="date" bind:value={form.fields[field.id]} disabled={readonly} />
								{:else if field.kind === 'monetary'}
									<input
										inputmode="decimal"
										placeholder={field.options.currency}
										bind:value={form.fields[field.id]}
										disabled={readonly}
									/>
								{:else if field.kind === 'number'}
									<input inputmode="decimal" bind:value={form.fields[field.id]} disabled={readonly} />
								{:else}
									<input bind:value={form.fields[field.id]} maxlength="1000" disabled={readonly} />
								{/if}
							</label>
						{/each}
					</div>
				{/if}

				<div class="field-block">
					<span class="label">Étiquettes</span>
					<div class="row tags">
						{#each form.tag_ids as tid (tid)}
							{@const t = catalog.tag(tid)}
							{#if t}
								<span class="tag" style:--tag={t.color}
									>{t.name}
									{#if !readonly}
										<button
											type="button"
											aria-label="Retirer {t.name}"
											onclick={() => (form.tag_ids = form.tag_ids.filter((x) => x !== tid))}>×</button
										>
									{/if}
								</span>
							{/if}
						{/each}
					</div>
					{#if !readonly}
						<div class="suggest">
							<input
								placeholder="Ajouter une étiquette (Entrée pour créer)"
								bind:value={tagInput}
								onkeydown={tagKey}
							/>
							{#if tagSuggestions.length}
								<ul>
									{#each tagSuggestions as t (t.id)}
										<li><button type="button" onclick={() => addTag(t)}>{t.name}</button></li>
									{/each}
								</ul>
							{/if}
						</div>
					{/if}
				</div>

				<label
					>Notes
					<textarea rows="3" bind:value={form.notes} disabled={readonly}></textarea>
				</label>

				{#if !readonly}
					<div class="row">
						<label class="inline"
							>État
							<select bind:value={form.status}>
								{#each Object.entries(statusLabels) as [value, label] (value)}
									<option {value}>{label}</option>
								{/each}
							</select>
						</label>
						<button disabled={saving}>Enregistrer</button>
						{#if form.status !== 'filed'}
							<button type="button" class="secondary" disabled={saving} onclick={() => save('filed')}
								>Enregistrer et classer</button
							>
						{/if}
					</div>
				{:else}
					<p class="muted">État : {statusLabels[doc.status]}</p>
				{/if}
			</form>

			<div class="card">
				<h2>Fichiers</h2>
				<ul class="plain">
					{#each doc.files as f, i (f.id)}
						<li class="row">
							<span>{i + 1}. {f.original_name}</span>
							<span class="muted">{formatSize(f.size)}</span>
							{#if !readonly && doc.files.length > 1}
								<button class="danger small" onclick={() => removeFile(f.id, f.original_name)}>Retirer</button>
							{/if}
						</li>
					{/each}
				</ul>
				{#if !readonly}
					<button class="secondary small" onclick={() => fileInput?.click()}>Ajouter des fichiers</button>
					<input bind:this={fileInput} type="file" multiple hidden onchange={(e) => addFiles(e.currentTarget.files)} />
				{/if}
			</div>

			<div class="card">
				<h2>Dossiers</h2>
				{#if doc.folders.length}
					<ul class="plain">
						{#each doc.folders as f (f.id)}
							<li class="row">
								<a href="/dossiers/{f.id}">{f.title}</a>
								{#if !readonly}
									<button
										class="secondary small"
										onclick={() => act(api.delete(`/folders/${f.id}/documents/${id}`), 'Retiré du dossier.')}
										>Retirer</button
									>
								{/if}
							</li>
						{/each}
					</ul>
				{:else}
					<p class="muted">Dans aucun dossier.</p>
				{/if}
				{#if !readonly && folders.length}
					<div class="row nowrap">
						<select bind:value={folderChoice} aria-label="Dossier">
							<option value="">Ajouter à un dossier…</option>
							{#each folders.filter((f) => !doc?.folders.some((x) => x.id === f.id)) as f (f.id)}
								<option value={f.id}>{f.title}</option>
							{/each}
						</select>
						<button class="secondary small" disabled={!folderChoice} onclick={addToFolder}>Ajouter</button>
					</div>
				{/if}
			</div>

			<div class="card">
				<h2>Documents liés</h2>
				{#if doc.links.length}
					<ul class="plain">
						{#each doc.links as l (l.document_id)}
							<li class="row">
								<a href="/documents/{l.document_id}">{l.title}</a>
								{#if l.note}<span class="muted">{l.note}</span>{/if}
								{#if !readonly}
									<button
										class="secondary small"
										onclick={() => act(api.delete(`/documents/${id}/links/${l.document_id}`), 'Lien retiré.')}
										>Retirer</button
									>
								{/if}
							</li>
						{/each}
					</ul>
				{:else}
					<p class="muted">Aucun lien.</p>
				{/if}
				{#if !readonly}
					<div class="suggest">
						<input placeholder="Lier à un document (titre)…" bind:value={linkSearch} oninput={searchLinks} />
						{#if linkResults.length}
							<ul>
								{#each linkResults as d (d.id)}
									<li><button type="button" onclick={() => addLink(d.id)}>{d.title}</button></li>
								{/each}
							</ul>
						{/if}
					</div>
				{/if}
			</div>

			<p class="muted small">
				Ajouté le {formatDate(doc.created_at)} · modifié le {formatDate(doc.updated_at)} · source : {doc.source}
			</p>
			{#if canWrite && !doc.deleted_at}
				<button class="danger" onclick={trash}>Mettre à la corbeille</button>
			{/if}
		</section>
	</div>
{:else if !error}
	<p class="muted">Chargement…</p>
{/if}

<style>
	.layout {
		display: grid;
		grid-template-columns: minmax(0, 3fr) minmax(20rem, 2fr);
		gap: 1rem;
		align-items: start;
	}
	@media (max-width: 900px) {
		.layout {
			grid-template-columns: 1fr;
		}
	}
	.preview {
		position: sticky;
		top: 1rem;
	}
	.preview iframe,
	.preview img {
		width: 100%;
		height: 75vh;
		border: 1px solid var(--border);
		border-radius: 6px;
		background: #fff;
		object-fit: contain;
	}
	.file-actions {
		margin-top: 0.5rem;
	}
	.warn {
		border-color: var(--danger);
	}
	.nowrap {
		flex-wrap: nowrap;
	}
	.nowrap select {
		margin: 0;
	}
	.field-block {
		margin-bottom: 0.75rem;
	}
	.label {
		font-weight: 500;
		display: block;
	}
	.tags {
		gap: 0.3rem;
		margin: 0.25rem 0;
	}
	.suggest {
		position: relative;
	}
	.suggest ul {
		position: absolute;
		z-index: 2;
		left: 0;
		right: 0;
		margin: 0;
		padding: 0.25rem 0;
		list-style: none;
		background: var(--surface);
		border: 1px solid var(--border);
		border-radius: 6px;
	}
	.suggest li button {
		width: 100%;
		text-align: left;
		background: none;
		border: none;
		color: var(--text);
		border-radius: 0;
	}
	.suggest li button:hover {
		background: var(--bg);
	}
	.inline {
		display: flex;
		align-items: center;
		gap: 0.4rem;
		margin: 0;
	}
	.inline select {
		margin: 0;
		width: auto;
	}
	.plain {
		list-style: none;
		padding: 0;
		margin: 0 0 0.75rem;
	}
	.plain li {
		padding: 0.25rem 0;
	}
	.small {
		font-size: 0.85rem;
	}
</style>
