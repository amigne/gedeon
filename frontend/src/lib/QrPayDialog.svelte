<script lang="ts">
	// QR de paiement d'une QR-facture (issue #107) : le code d'origine en grand, à
	// scanner avec l'appli bancaire, et les données à contrôler avant de payer.
	import { formatIban, type QrBill } from './api';

	interface Props {
		documentId: string;
		bill: QrBill;
		onclose: () => void;
	}
	let { documentId, bill, onclose }: Props = $props();

	let el = $state<HTMLDialogElement>();
	$effect(() => {
		el?.showModal();
	});

	function close() {
		el?.close();
		onclose();
	}
</script>

<dialog
	bind:this={el}
	aria-labelledby="qr-pay-title"
	oncancel={(e) => {
		e.preventDefault();
		close();
	}}
>
	<h2 id="qr-pay-title">QR de paiement</h2>
	<p class="muted small">
		Scannez ce code avec l’appli de votre banque. Le paiement se vérifie et se signe dans l’appli ; Gedeon n’envoie
		rien à la banque.
	</p>
	<p class="caution small">
		<strong>Gedeon n’a pas vérifié le compte du créancier.</strong> Ces données viennent de la facture elle-même : avant
		de payer, comparez le compte à celui d’une facture précédente ou demandez-le au créancier par un canal connu.
	</p>
	<img class="code" src="/api/v1/documents/{documentId}/qr-bill" alt="QR-code de paiement de la facture" />
	<dl>
		<dt>Créancier</dt>
		<dd>{bill.creditor.name}</dd>
		<dt>Compte</dt>
		<dd><code>{formatIban(bill.iban)}</code></dd>
		<dt>Montant</dt>
		<dd>{bill.amount ? `${bill.currency} ${bill.amount}` : `libre (${bill.currency}), à saisir dans l’appli`}</dd>
		{#if bill.reference}<dt>Référence</dt><dd><code>{bill.reference}</code></dd>{/if}
	</dl>
	<div class="actions">
		<button onclick={close}>Fermer</button>
	</div>
</dialog>

<style>
	dialog {
		width: min(30rem, calc(100vw - 2rem));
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
	h2 {
		margin-top: 0;
	}
	.caution {
		padding: 0.5rem 0.75rem;
		border: 1px solid var(--border);
		border-left: 4px solid var(--warning, #c80);
		border-radius: var(--radius);
	}
	.code {
		display: block;
		/* Fond blanc même en thème sombre : le code doit garder son contraste. */
		background: #fff;
		width: min(100%, 60vh, 22rem);
		aspect-ratio: 1;
		margin: 0.75rem auto;
		image-rendering: pixelated;
	}
	dl {
		display: grid;
		grid-template-columns: auto 1fr;
		gap: 0.25rem 0.75rem;
		margin: 0 0 1rem;
	}
	dt {
		color: var(--muted);
	}
	dd {
		margin: 0;
		overflow-wrap: anywhere;
	}
	.actions {
		display: flex;
		justify-content: flex-end;
	}
</style>
