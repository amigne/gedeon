<script lang="ts">
	// Zone de dépôt de fichiers (glisser-déposer ou sélection), avec compte rendu.
	import { api, errorMessage, type UploadResult } from './api';

	let { large = false, onuploaded }: { large?: boolean; onuploaded?: (r: UploadResult) => void } = $props();

	let dragging = $state(false);
	let uploading = $state(false);
	let single = $state(false);
	let report = $state<UploadResult | null>(null);
	let error = $state('');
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
			onuploaded?.(report);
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
</script>

<div
	class="dropzone card"
	class:dragging
	class:large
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
		{#if large}<p class="icon" aria-hidden="true">⇪</p>{/if}
		<p>
			Glissez des fichiers ici ou
			<button class="small" class:secondary={!large} onclick={() => fileInput?.click()}>choisissez-les</button>
		</p>
		{#if large}<p class="muted hint">PDF, photos (JPEG, PNG, HEIC…), TIFF, TXT, DOCX, ODT</p>{/if}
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

{#if error}<p class="error">{error}</p>{/if}

{#if report}
	<div class="card report">
		{#if report.documents.length}
			<p class="success">
				{report.documents.length} document{report.documents.length > 1 ? 's' : ''} ajouté{report.documents.length > 1
					? 's'
					: ''}.
				{#if report.documents.length === 1}
					<a href="/documents/{report.documents[0].id}?file=unconfirmed">Classer maintenant</a>
				{:else}
					<a href="/documents?status=unconfirmed">Voir les documents non confirmés</a>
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

<style>
	.dropzone {
		border: 2px dashed var(--border);
		text-align: center;
	}
	.dropzone.large {
		padding: 2.5rem 1rem;
	}
	.dropzone.dragging {
		border-color: var(--accent);
		background: color-mix(in srgb, var(--accent) 8%, var(--surface));
	}
	.dropzone p {
		margin: 0 0 0.5rem;
	}
	.icon {
		font-size: 2.2rem;
		line-height: 1;
		color: var(--accent);
	}
	.hint {
		font-size: 0.85rem;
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
</style>
