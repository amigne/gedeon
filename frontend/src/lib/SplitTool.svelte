<script lang="ts">
	// Outil de découpage (F-21) : un clic entre deux pages pose (ou retire) une coupure.
	import { api, errorMessage, type SplitResult } from './api';

	let {
		documentId,
		fileId,
		pages,
		title,
		initialCuts = [],
		ondone,
		oncancel
	}: {
		documentId: string;
		fileId: string;
		pages: number;
		title: string;
		/** Coupures proposées (par l'IA), modifiables. */
		initialCuts?: number[];
		ondone: (r: SplitResult) => void;
		oncancel: () => void;
	} = $props();

	let cuts = $state<number[]>([]);
	$effect(() => {
		cuts = initialCuts.filter((c) => c >= 1 && c < pages);
	});
	let grouped = $state(true);
	let folderTitle = $state('');
	let busy = $state(false);
	let error = $state('');

	$effect(() => {
		folderTitle = title;
	});

	let parts = $derived.by(() => {
		const sorted = [...cuts].sort((a, b) => a - b);
		const out: [number, number][] = [];
		let start = 1;
		for (const c of sorted) {
			out.push([start, c]);
			start = c + 1;
		}
		out.push([start, pages]);
		return out;
	});

	function toggle(after: number) {
		cuts = cuts.includes(after) ? cuts.filter((c) => c !== after) : [...cuts, after];
	}

	const range = ([a, b]: [number, number]) => (a === b ? `p. ${a}` : `p. ${a}–${b}`);

	async function submit() {
		busy = true;
		error = '';
		try {
			const r = await api.post<SplitResult>(`/documents/${documentId}/split`, {
				after_pages: cuts,
				folder_title: grouped ? folderTitle.trim() || title : null
			});
			ondone(r);
		} catch (e) {
			error = errorMessage(e);
		} finally {
			busy = false;
		}
	}
</script>

<div class="card split">
	<div class="toolbar">
		<h2>Découper le document</h2>
		<button class="secondary small" onclick={oncancel} disabled={busy}>Annuler</button>
	</div>
	<p class="muted">
		Cliquez entre deux pages pour poser une coupure (✂). Chaque morceau deviendra un document distinct ; l’original
		ira à la corbeille.
	</p>
	<div class="pages">
		{#each { length: pages } as _, i (i)}
			{@const n = i + 1}
			<figure class="page" class:start={n === 1 || cuts.includes(n - 1)}>
				<img src="/api/v1/documents/{documentId}/files/{fileId}/pages/{n}" alt="Page {n}" loading="lazy" />
				<figcaption>{n}</figcaption>
			</figure>
			{#if n < pages}
				<button
					type="button"
					class="gap"
					class:cut={cuts.includes(n)}
					aria-pressed={cuts.includes(n)}
					aria-label={cuts.includes(n) ? `Retirer la coupure après la page ${n}` : `Couper après la page ${n}`}
					title={cuts.includes(n) ? 'Retirer la coupure' : 'Couper ici'}
					onclick={() => toggle(n)}><span>✂</span></button
				>
			{/if}
		{/each}
	</div>
	{#if error}<p class="error">{error}</p>{/if}
	<div class="row">
		<span
			>{parts.length} document{parts.length > 1 ? 's' : ''} : {parts.map(range).join(' · ')}</span
		>
	</div>
	<label class="inline">
		<input type="checkbox" bind:checked={grouped} /> Regrouper les morceaux dans un nouveau dossier
	</label>
	{#if grouped}
		<label>Titre du dossier <input bind:value={folderTitle} maxlength="300" /></label>
	{/if}
	<div class="row">
		<button onclick={submit} disabled={busy || cuts.length === 0}
			>{busy ? 'Découpage…' : `Découper en ${parts.length} documents`}</button
		>
	</div>
</div>

<style>
	.pages {
		display: flex;
		flex-wrap: wrap;
		align-items: stretch;
		gap: 0.75rem 0;
		margin: 1rem 0;
	}
	.page {
		margin: 0;
		width: 8rem;
		text-align: center;
	}
	.page img {
		display: block;
		width: 100%;
		aspect-ratio: 210 / 297;
		object-fit: contain;
		background: #fff;
		border: 1px solid var(--border);
		border-radius: 4px;
	}
	.page.start img {
		box-shadow: -4px 0 0 var(--accent);
	}
	.page figcaption {
		font-size: 0.8rem;
		color: var(--muted);
	}
	.gap {
		width: 1.6rem;
		padding: 0;
		margin: 0 0.15rem 1.2rem;
		background: transparent;
		border: none;
		border-radius: 4px;
		color: transparent;
		cursor: pointer;
		position: relative;
	}
	.gap::before {
		content: '';
		position: absolute;
		inset: 0.5rem auto 0.5rem 50%;
		border-left: 2px dashed transparent;
	}
	.gap:hover,
	.gap:focus-visible {
		background: color-mix(in srgb, var(--accent) 10%, transparent);
		color: var(--muted);
	}
	.gap:hover::before {
		border-color: var(--border);
	}
	.gap.cut {
		color: var(--danger, #b00020);
	}
	.gap.cut::before {
		border-color: var(--danger, #b00020);
	}
	.gap span {
		position: relative;
		background: var(--surface);
		font-size: 1rem;
	}
	.inline {
		display: inline-flex;
		align-items: center;
		gap: 0.4rem;
		font-weight: normal;
	}
</style>
