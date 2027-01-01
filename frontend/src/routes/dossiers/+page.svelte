<script lang="ts">
	import { goto } from '$app/navigation';
	import { onDestroy } from 'svelte';
	import { api, errorMessage, formatDay, m, query, session, type Folder, type FolderDetail } from '#lib';

	let canWrite = $derived(session.user?.role !== 'reader');
	let folders = $state<Folder[]>([]);
	let error = $state('');
	let search = $state('');
	let creating = $state(false);
	let form = $state({ title: '', folder_date: '', notes: '' });

	async function load() {
		try {
			folders = await api.get<Folder[]>(`/folders${query({ q: search.trim() })}`);
		} catch (e) {
			error = errorMessage(e);
		}
	}
	load();

	let alive = true;
	onDestroy(() => (alive = false));
	let busy = $state(false);
	async function create(e: SubmitEvent) {
		e.preventDefault();
		if (busy) return;
		busy = true;
		try {
			const f = await api.post<FolderDetail>('/folders', {
				...form,
				folder_date: form.folder_date || null
			});
			if (alive) await goto(`/dossiers/${f.id}`);
		} catch (err) {
			error = errorMessage(err);
		} finally {
			busy = false;
		}
	}
</script>

<svelte:head>
	<title>{m.common_page_title({ page: m.common_folders() })}</title>
</svelte:head>

<div class="toolbar">
	<h1>{m.common_folders()}</h1>
	<div class="row">
		<form
			class="row"
			onsubmit={(e) => {
				e.preventDefault();
				load();
			}}
		>
			<input type="search" placeholder={m.folders_search_placeholder()} bind:value={search} />
		</form>
		{#if canWrite}
			<button onclick={() => (creating = !creating)}>{m.folders_new()}</button>
		{/if}
	</div>
</div>

<p class="muted">
	{m.folders_intro()}
</p>

{#if error}<p class="error">{error}</p>{/if}

{#if creating}
	<form class="card" onsubmit={create}>
		<div class="grid2">
			<label>{m.common_title()} <input bind:value={form.title} required maxlength="300" /></label>
			<label>{m.common_date()} <input type="date" bind:value={form.folder_date} /></label>
		</div>
		<label>{m.folders_notes()} <textarea rows="2" bind:value={form.notes}></textarea></label>
		<div class="row">
			<button disabled={busy}>{m.common_create()}</button>
			<button type="button" class="secondary" onclick={() => (creating = false)}>{m.common_cancel()}</button>
		</div>
	</form>
{/if}

<div class="card table-wrap">
	{#if folders.length === 0}
		<p class="muted">{m.folders_empty()}</p>
	{:else}
		<table>
			<thead><tr><th>{m.common_title()}</th><th>{m.common_date()}</th><th>{m.common_documents()}</th></tr></thead>
			<tbody>
				{#each folders as f (f.id)}
					<tr>
						<td><a href="/dossiers/{f.id}">{f.title}</a></td>
						<td>{formatDay(f.folder_date)}</td>
						<td>{f.document_count}</td>
					</tr>
				{/each}
			</tbody>
		</table>
	{/if}
</div>

<style>
	.toolbar input {
		margin: 0;
	}
</style>
