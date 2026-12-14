<script lang="ts">
	// Envoi de documents par e-mail (F-42) : sélection de la liste, fiche ou dossier.
	import { api, errorMessage, formatSize } from './api';

	interface Props {
		/** Documents à envoyer (exclusif avec `folderId`). */
		documentIds?: string[];
		folderId?: string;
		/** Objet proposé (titre du document ou du dossier). */
		subject?: string;
		/** Nombre de documents, pour le résumé. */
		count: number;
		onclose: () => void;
	}
	let { documentIds = [], folderId, subject: initialSubject = '', count, onclose }: Props = $props();

	const MAX_RECIPIENTS = 10;
	let el = $state<HTMLDialogElement>();
	let to = $state('');
	let subject = $state('');
	let message = $state('');
	let version = $state<'original' | 'ocr'>('original');
	let busy = $state(false);
	let error = $state('');
	let sent = $state<{ recipients: string[]; files: number; bytes: number } | null>(null);

	$effect(() => {
		subject = initialSubject;
		el?.showModal();
	});

	// Saisie libre : une adresse par ligne, ou séparées par des virgules.
	let recipients = $derived(
		to
			.split(/[\n,;]+/)
			.map((s) => s.trim())
			.filter(Boolean)
	);

	async function send(e: SubmitEvent) {
		e.preventDefault();
		if (busy) return;
		error = '';
		if (recipients.length > MAX_RECIPIENTS) {
			error = `${MAX_RECIPIENTS} destinataires au plus.`;
			return;
		}
		busy = true;
		try {
			const body: Record<string, unknown> = { to: recipients, subject, message, version };
			if (folderId) body.folder_id = folderId;
			else body.document_ids = documentIds;
			sent = await api.post('/email', body);
		} catch (e) {
			error = errorMessage(e);
		} finally {
			busy = false;
		}
	}

	function close() {
		el?.close();
		onclose();
	}
</script>

<dialog
	bind:this={el}
	aria-labelledby="email-title"
	oncancel={(e) => {
		e.preventDefault();
		close();
	}}
>
	{#if sent}
		<h2 id="email-title">E-mail envoyé</h2>
		<p>
			{sent.files} fichier{sent.files > 1 ? 's' : ''} ({formatSize(sent.bytes)}) envoyé{sent.files > 1 ? 's' : ''} à
			{sent.recipients.join(', ')}.
		</p>
		<div class="actions">
			<!-- svelte-ignore a11y_autofocus -->
			<button autofocus onclick={close}>Fermer</button>
		</div>
	{:else}
		<form onsubmit={send}>
			<h2 id="email-title">Envoyer par e-mail</h2>
			<p class="muted">
				{folderId ? 'Documents du dossier' : count > 1 ? `${count} documents` : '1 document'}, en pièces jointes.
			</p>
			<label
				>Destinataires (une adresse par ligne ou séparées par des virgules, {MAX_RECIPIENTS} au plus)
				<!-- svelte-ignore a11y_autofocus -->
				<textarea rows="2" bind:value={to} required autofocus placeholder="nom@exemple.ch"></textarea>
			</label>
			<label>Objet <input bind:value={subject} required maxlength="200" /></label>
			<label>Message <textarea rows="4" bind:value={message} maxlength="10000"></textarea></label>
			<fieldset>
				<legend>Fichiers</legend>
				<label class="inline"><input type="radio" bind:group={version} value="original" /> Originaux</label>
				<label class="inline"
					><input type="radio" bind:group={version} value="ocr" /> PDF avec texte (OCR) lorsqu’il existe</label
				>
			</fieldset>
			{#if error}<p class="error">{error}</p>{/if}
			<div class="actions">
				<button type="button" class="secondary" onclick={close}>Annuler</button>
				<button disabled={busy || recipients.length === 0}>{busy ? 'Envoi…' : 'Envoyer'}</button>
			</div>
		</form>
	{/if}
</dialog>

<style>
	dialog {
		width: min(34rem, calc(100vw - 2rem));
		padding: 1.25rem;
		border: 1px solid var(--border);
		border-radius: var(--radius);
		background: var(--surface);
		color: var(--text);
		box-shadow: 0 10px 40px rgb(0 0 0 / 0.25);
	}
	dialog::backdrop {
		background: rgb(0 0 0 / 0.4);
	}
	label {
		display: block;
		margin-bottom: 0.75rem;
	}
	textarea,
	input:not([type='radio']) {
		width: 100%;
	}
	fieldset {
		border: none;
		padding: 0;
		margin: 0 0 0.75rem;
	}
	legend {
		padding: 0;
		margin-bottom: 0.3rem;
	}
	.inline {
		display: flex;
		align-items: center;
		gap: 0.4rem;
		margin-bottom: 0.3rem;
		font-weight: normal;
	}
	.inline input {
		width: auto;
	}
	.actions {
		display: flex;
		justify-content: flex-end;
		gap: 0.5rem;
		margin-top: 0.5rem;
	}
</style>
