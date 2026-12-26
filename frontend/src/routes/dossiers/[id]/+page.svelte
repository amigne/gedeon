<script lang="ts">
	import { onDestroy } from 'svelte';
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import {
		api,
		ask,
		catalog,
		errorMessage,
		formatDay,
		m,
		session,
		statusLabels,
		Thumb,
		EmailDialog,
		type FolderDetail
	} from '#lib';

	let id = $derived(page.params.id as string);
	let alive = true;
	onDestroy(() => (alive = false));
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
		} catch (e) {
			error = errorMessage(e);
		}
	}

	$effect(() => {
		catalog.load().catch(() => {});
	});
	$effect(() => {
		void id;
		editing = false;
		load();
	});

	/** The form is filled when it opens only: a reload keeps the input in progress. */
	function edit() {
		if (!folder) return;
		form = { title: folder.title, folder_date: folder.folder_date ?? '', notes: folder.notes };
		editing = true;
	}

	async function save(e: SubmitEvent) {
		e.preventDefault();
		try {
			folder = await api.put<FolderDetail>(`/folders/${id}`, {
				...form,
				folder_date: form.folder_date || null
			});
			editing = false;
			notice = m.folders_saved();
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
			title: m.folders_delete_title(),
			message: m.folders_delete_message(),
			confirmLabel: m.common_delete(),
			danger: true
		});
		if (!ok) return;
		try {
			await api.delete(`/folders/${id}`);
			if (alive) goto('/dossiers');
		} catch (e) {
			error = errorMessage(e);
		}
	}
</script>

<svelte:head>
	<title>{m.common_page_title({ page: folder?.title ?? m.folders_folder() })}</title>
</svelte:head>

<p><a href="/dossiers">← {m.common_folders()}</a></p>
{#if error}<p class="error">{error}</p>{/if}
{#if notice}<p class="success">{notice}</p>{/if}

{#if folder}
	{#if editing}
		<form class="card" onsubmit={save}>
			<div class="grid2">
				<label>{m.common_title()} <input bind:value={form.title} required maxlength="300" /></label>
				<label>{m.common_date()} <input type="date" bind:value={form.folder_date} /></label>
			</div>
			<label>{m.folders_notes()} <textarea rows="3" bind:value={form.notes}></textarea></label>
			<div class="row">
				<button>{m.common_save()}</button>
				<button type="button" class="secondary" onclick={() => (editing = false)}>{m.common_cancel()}</button>
			</div>
		</form>
	{:else}
		<div class="toolbar">
			<h1>{folder.title}</h1>
			{#if canWrite}
				<div class="row">
					<button class="secondary" onclick={edit}>{m.common_edit()}</button>
					<button class="danger" onclick={remove}>{m.common_delete()}</button>
				</div>
			{/if}
		</div>
		{#if folder.folder_date}<p class="muted">{formatDay(folder.folder_date)}</p>{/if}
		{#if folder.notes}<p class="notes">{folder.notes}</p>{/if}
	{/if}

	<div class="card table-wrap">
		<div class="toolbar">
			<h2>{m.common_document_count({ n: folder.document_count })}</h2>
			{#if folder.documents.length}
				<div class="row">
					<a class="button secondary small" href={zipUrl} download>{m.folders_download_zip()}</a>
					<a class="button secondary small" href="{zipUrl}?version=ocr" download title={m.folders_ocr_help()}
						>{m.folders_ocr_zip()}</a
					>
					<button class="secondary small" onclick={() => (emailOpen = true)}>{m.folders_send_email()}</button>
				</div>
			{/if}
		</div>
		{#if folder.documents.length === 0}
			<p class="muted">
				{m.folders_add_hint()}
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
								<td><button class="secondary small" onclick={() => removeDoc(d.id)}>{m.common_remove()}</button></td>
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
