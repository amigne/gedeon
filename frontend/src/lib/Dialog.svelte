<script lang="ts">
	import { dialog } from './dialog.svelte';
	import { m } from './i18n';

	let el = $state<HTMLDialogElement>();
	let value = $state('');

	// Ouvre la boîte native (modale, focus piégé, Échap) quand une demande arrive.
	$effect(() => {
		const c = dialog.current;
		if (!el) return;
		if (c && !el.open) {
			value = c.input?.value ?? '';
			el.showModal();
		} else if (!c && el.open) {
			el.close();
		}
	});

	function submit(e: SubmitEvent) {
		e.preventDefault();
		const c = dialog.current;
		if (!c) return;
		if (c.input) {
			const v = value.trim();
			if (!v) return;
			dialog.close(c.input.type === 'password' ? value : v);
		} else {
			dialog.close('');
		}
	}
</script>

<dialog
	bind:this={el}
	aria-labelledby="dialog-title"
	oncancel={(e) => {
		e.preventDefault();
		dialog.close(null);
	}}
	onclick={(e) => {
		// Clic sur le fond (en dehors du contenu) : annulation.
		if (e.target === el) dialog.close(null);
	}}
>
	{#if dialog.current}
		{@const c = dialog.current}
		<form onsubmit={submit}>
			<h2 id="dialog-title">{c.title}</h2>
			{#if c.message}<p>{c.message}</p>{/if}
			{#if c.input}
				<label
					>{c.input.label}
					<!-- svelte-ignore a11y_autofocus -->
					<input
						type={c.input.type ?? 'text'}
						bind:value
						placeholder={c.input.placeholder}
						minlength={c.input.minlength}
						maxlength={c.input.maxlength}
						autocomplete={c.input.autocomplete ?? 'off'}
						required
						autofocus
					/>
				</label>
			{/if}
			<div class="actions">
				<button type="button" class="secondary" onclick={() => dialog.close(null)}
					>{c.cancelLabel ?? m.common_cancel()}</button
				>
				<!-- svelte-ignore a11y_autofocus -->
				<button class:danger={c.danger} autofocus={!c.input}>{c.confirmLabel ?? m.common_validate()}</button>
			</div>
		</form>
	{/if}
</dialog>

<style>
	dialog {
		width: min(28rem, calc(100vw - 2rem));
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
	p {
		margin: 0 0 1rem;
		white-space: pre-line;
	}
	.actions {
		display: flex;
		justify-content: flex-end;
		gap: 0.5rem;
		margin-top: 0.5rem;
	}
	button.danger {
		background: var(--danger);
		border-color: var(--danger);
		color: var(--surface);
	}
</style>
