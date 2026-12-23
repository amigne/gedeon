<script lang="ts">
	// QR de paiement d'une QR-facture (issue #107) : le code d'origine en grand, à
	// scanner avec l'appli bancaire, et les données à contrôler avant de payer.
	import { formatIban, type QrBill } from './api';
	import { m } from './i18n';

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
	<h2 id="qr-pay-title">{m.qrpay_title()}</h2>
	<p class="muted small">
		{m.qrpay_help()}
	</p>
	<p class="caution small">
		<strong>{m.qrpay_unverified()}</strong> {m.qrpay_caution()}
	</p>
	<img class="code" src="/api/v1/documents/{documentId}/qr-bill" alt={m.qrpay_alt()} />
	<dl>
		<dt>{m.qrpay_creditor()}</dt>
		<dd>{bill.creditor.name}</dd>
		<dt>{m.qrpay_account()}</dt>
		<dd><code>{formatIban(bill.iban)}</code></dd>
		<dt>{m.qrpay_amount()}</dt>
		<dd>{bill.amount ? `${bill.currency} ${bill.amount}` : m.qrpay_open_amount({ currency: bill.currency })}</dd>
		{#if bill.reference}<dt>{m.qrpay_reference()}</dt><dd><code>{bill.reference}</code></dd>{/if}
	</dl>
	<div class="actions">
		<button onclick={close}>{m.common_close()}</button>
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
