<script lang="ts">
	// Zone de dépôt de fichiers (glisser-déposer ou sélection), avec compte rendu.
	import { api, errorMessage, type UploadResult } from './api';
	import { m } from './i18n';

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
	aria-label={m.dropzone_label()}
	ondragover={(e) => {
		e.preventDefault();
		dragging = true;
	}}
	ondragleave={() => (dragging = false)}
	ondrop={onDrop}
>
	{#if uploading}
		<p>{m.dropzone_uploading()}</p>
	{:else}
		{#if large}<p class="icon" aria-hidden="true">⇪</p>{/if}
		<p>
			{m.dropzone_drop_or()}
			<button class="small" class:secondary={!large} onclick={() => fileInput?.click()}>{m.dropzone_choose()}</button>
		</p>
		{#if large}<p class="muted hint">{m.dropzone_formats()}</p>{/if}
		<label class="inline muted">
			<input type="checkbox" bind:checked={single} /> {m.dropzone_single()}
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
				{m.dropzone_added({ n: report.documents.length })}
				{#if report.documents.length === 1}
					<a href="/documents/{report.documents[0].id}?file=unconfirmed">{m.dropzone_file_now()}</a>
				{:else}
					<a href="/documents?status=unconfirmed">{m.dropzone_see_unconfirmed()}</a>
				{/if}
			</p>
		{/if}
		<!-- By position: several files can have the same name. -->
		{#each report.duplicates as d, i (i)}
			<p>
				<strong>{d.name}</strong> {m.dropzone_exists()}
				<a href="/documents/{d.document_id}">{d.title}</a>{d.in_trash ? ` ${m.dropzone_in_trash()}` : ''}.
			</p>
		{/each}
		{#each report.rejected as r, i (i)}
			<p class="error"><strong>{r.name}</strong>{m.dropzone_after_name({ reason: r.reason })}</p>
		{/each}
		<button class="secondary small" onclick={() => (report = null)}>{m.common_close()}</button>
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
