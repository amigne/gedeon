<script lang="ts">
	import { goto } from '$app/navigation';
	import { api, errorMessage, formatDay, query, session, type Folder, type FolderDetail } from '#lib';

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

	async function create(e: SubmitEvent) {
		e.preventDefault();
		try {
			const f = await api.post<FolderDetail>('/folders', {
				...form,
				folder_date: form.folder_date || null
			});
			goto(`/dossiers/${f.id}`);
		} catch (err) {
			error = errorMessage(err);
		}
	}
</script>

<svelte:head>
	<title>Dossiers · Gedeon</title>
</svelte:head>

<div class="toolbar">
	<h1>Dossiers</h1>
	<div class="row">
		<form
			class="row"
			onsubmit={(e) => {
				e.preventDefault();
				load();
			}}
		>
			<input type="search" placeholder="Rechercher…" bind:value={search} />
		</form>
		{#if canWrite}
			<button onclick={() => (creating = !creating)}>Nouveau dossier</button>
		{/if}
	</div>
</div>

<p class="muted">
	Un dossier regroupe des documents qui vont ensemble : un envoi, un sinistre, un achat important… Un
	document peut figurer dans plusieurs dossiers.
</p>

{#if error}<p class="error">{error}</p>{/if}

{#if creating}
	<form class="card" onsubmit={create}>
		<div class="grid2">
			<label>Titre <input bind:value={form.title} required maxlength="300" /></label>
			<label>Date <input type="date" bind:value={form.folder_date} /></label>
		</div>
		<label>Notes <textarea rows="2" bind:value={form.notes}></textarea></label>
		<div class="row">
			<button>Créer</button>
			<button type="button" class="secondary" onclick={() => (creating = false)}>Annuler</button>
		</div>
	</form>
{/if}

<div class="card table-wrap">
	{#if folders.length === 0}
		<p class="muted">Aucun dossier.</p>
	{:else}
		<table>
			<thead><tr><th>Titre</th><th>Date</th><th>Documents</th></tr></thead>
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
