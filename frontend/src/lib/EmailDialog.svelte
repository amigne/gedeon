<script lang="ts">
	// Envoi de documents par e-mail (F-42) : sélection de la liste, fiche ou dossier.
	import { untrack } from 'svelte';
	import { api, errorMessage } from './api';
	import { formatSize, m } from './i18n';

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
	// Set only once: the title of the document may change while the subject is being typed (#344).
	let subject = $state(untrack(() => initialSubject));
	let message = $state('');
	let version = $state<'original' | 'ocr'>('original');
	let busy = $state(false);
	let error = $state('');
	let sent = $state<{ recipients: string[]; files: number; bytes: number } | null>(null);

	$effect(() => {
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
			error = m.email_too_many({ max: MAX_RECIPIENTS });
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

	/** Not during the sending: the message would go out without its result being shown (#344). */
	function close() {
		if (!busy) el?.close();
	}

	/** The browser can close the dialog by itself (Escape pressed twice). */
	function closed() {
		if (busy) el?.showModal();
		else onclose();
	}
</script>

<dialog
	bind:this={el}
	aria-labelledby="email-title"
	oncancel={(e) => {
		e.preventDefault();
		close();
	}}
	onclose={closed}
>
	{#if sent}
		<h2 id="email-title">{m.email_sent_title()}</h2>
		<p>
			{m.email_sent({
				n: sent.files,
				size: formatSize(sent.bytes),
				recipients: sent.recipients.join(', ')
			})}
		</p>
		<div class="actions">
			<!-- svelte-ignore a11y_autofocus -->
			<button autofocus onclick={close}>{m.common_close()}</button>
		</div>
	{:else}
		<form onsubmit={send}>
			<h2 id="email-title">{m.email_title()}</h2>
			<p class="muted">
				{folderId ? m.email_attached_folder() : m.email_attached_count({ n: count })}
			</p>
			<label
				>{m.email_recipients({ max: MAX_RECIPIENTS })}
				<!-- svelte-ignore a11y_autofocus -->
				<textarea rows="2" bind:value={to} required autofocus placeholder={m.email_recipient_placeholder()}></textarea>
			</label>
			<label>{m.email_subject()} <input bind:value={subject} required maxlength="200" /></label>
			<label>{m.email_message()} <textarea rows="4" bind:value={message} maxlength="10000"></textarea></label>
			<fieldset>
				<legend>{m.email_files()}</legend>
				<label class="inline"><input type="radio" bind:group={version} value="original" /> {m.email_originals()}</label>
				<label class="inline"
					><input type="radio" bind:group={version} value="ocr" /> {m.email_ocr_pdf()}</label
				>
			</fieldset>
			{#if error}<p class="error">{error}</p>{/if}
			<div class="actions">
				<button type="button" class="secondary" disabled={busy} onclick={close}>{m.common_cancel()}</button>
				<button disabled={busy || recipients.length === 0}>{busy ? m.email_sending() : m.email_send()}</button>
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
