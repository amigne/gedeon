<script lang="ts">
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import {
		api,
		ask,
		catalog,
		errorMessage,
		formatDay,
		session,
		statusLabels,
		Thumb,
		EmailDialog,
		type FolderDetail
	} from '#lib';

	let id = $derived(page.params.id as string);
	let emailOpen = $state(false);
	let canWrite = $derived(session.user?.role !== 'reader');
	let folder = $state<FolderDetail | null>(null);
	let error = $state('');
	let notice = $state('');
	let editing = $state(false);
	let form = $state({ title: '', folder_date: '', notes: '' });
	let zipUrl = $derived(`/api/v1/folders/${id}/archive`);

	async function load() {
		try {
			folder = await api.get<FolderDetail>(`/folders/${id}`);
			form = { title: folder.title, folder_date: folder.folder_date ?? '', notes: folder.notes };
		} catch (e) {
			error = errorMessage(e);
		}
	}

	$effect(() => {
		catalog.load().catch(() => {});
	});
	$effect(() => {
		void id;
		load();
	});

	async function save(e: SubmitEvent) {
		e.preventDefault();
		try {
			folder = await api.put<FolderDetail>(`/folders/${id}`, {
				...form,
				folder_date: form.folder_date || null
			});
			editing = false;
			notice = 'Dossier enregistré.';
		} catch (err) {
			error = errorMessage(err);
		}
	}

	async function removeDoc(docId: string) {
		try {
			await api.delete(`/folders/${id}/documents/${docId}`);
			load();
		} catch (e) {
			error = errorMessage(e);
		}
	}

	async function remove() {
		const ok = await ask({
			title: 'Supprimer ce dossier ?',
			message: 'Les documents qu’il contient sont conservés.',
			confirmLabel: 'Supprimer',
			danger: true
		});
		if (!ok) return;
		try {
			await api.delete(`/folders/${id}`);
			goto('/dossiers');
		} catch (e) {
			error = errorMessage(e);
		}
	}
</script>

<svelte:head>
	<title>{folder?.title ?? 'Dossier'} · Gedeon</title>
</svelte:head>

<p><a href="/dossiers">← Dossiers</a></p>
{#if error}<p class="error">{error}</p>{/if}
{#if notice}<p class="success">{notice}</p>{/if}

{#if folder}
	{#if editing}
		<form class="card" onsubmit={save}>
			<div class="grid2">
				<label>Titre <input bind:value={form.title} required maxlength="300" /></label>
				<label>Date <input type="date" bind:value={form.folder_date} /></label>
			</div>
			<label>Notes <textarea rows="3" bind:value={form.notes}></textarea></label>
			<div class="row">
				<button>Enregistrer</button>
				<button type="button" class="secondary" onclick={() => (editing = false)}>Annuler</button>
			</div>
		</form>
	{:else}
		<div class="toolbar">
			<h1>{folder.title}</h1>
			{#if canWrite}
				<div class="row">
					<button class="secondary" onclick={() => (editing = true)}>Modifier</button>
					<button class="danger" onclick={remove}>Supprimer</button>
				</div>
			{/if}
		</div>
		{#if folder.folder_date}<p class="muted">{formatDay(folder.folder_date)}</p>{/if}
		{#if folder.notes}<p class="notes">{folder.notes}</p>{/if}
	{/if}

	<div class="card table-wrap">
		<div class="toolbar">
			<h2>{folder.document_count} document{folder.document_count > 1 ? 's' : ''}</h2>
			{#if folder.documents.length}
				<div class="row">
					<a class="button secondary small" href={zipUrl} download>Télécharger le dossier (ZIP)</a>
					<a class="button secondary small" href="{zipUrl}?version=ocr" download title="PDF avec texte sélectionnable lorsqu’il existe"
						>ZIP des PDF OCR</a
					>
					<button class="secondary small" onclick={() => (emailOpen = true)}>Envoyer par e-mail…</button>
				</div>
			{/if}
		</div>
		{#if folder.documents.length === 0}
			<p class="muted">
				Ajoutez des documents depuis leur page (section « Dossiers »).
			</p>
		{:else}
			<table>
				<tbody>
					{#each folder.documents as d (d.id)}
						<tr>
							<td class="thumb-col"><Thumb id={d.id} fileId={d.thumbnail_file_id} /></td>
							<td>
								<a href="/documents/{d.id}">{d.title}</a>
								{#if d.status !== 'confirmed'}<span class="badge">{statusLabels[d.status]}</span>{/if}
							</td>
							<td>{catalog.category(d.category_id)?.name ?? ''}</td>
							<td>{catalog.correspondent(d.correspondent_id)?.name ?? ''}</td>
							<td>{formatDay(d.document_date)}</td>
							{#if canWrite}
								<td><button class="secondary small" onclick={() => removeDoc(d.id)}>Retirer</button></td>
							{/if}
						</tr>
					{/each}
				</tbody>
			</table>
		{/if}
	</div>
{/if}

{#if emailOpen && folder}
	<EmailDialog folderId={id} subject={folder.title} count={folder.document_count} onclose={() => (emailOpen = false)} />
{/if}

<style>
	.thumb-col {
		width: 3.5rem;
		padding-right: 0;
	}
	.notes {
		white-space: pre-wrap;
	}
</style>
