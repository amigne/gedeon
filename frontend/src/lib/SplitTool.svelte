<script lang="ts">
	// Outil de découpage (F-21) : un clic entre deux pages pose (ou retire) une coupure.
	import { api, errorMessage, type SplitResult } from './api';
	import { m } from './i18n';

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
	let busy = $state(false);
	let error = $state('');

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

	const range = ([a, b]: [number, number]) => (a === b ? m.split_page({ a }) : m.split_page_range({ a, b }));

	async function submit() {
		busy = true;
		error = '';
		try {
			const r = await api.post<SplitResult>(`/documents/${documentId}/split`, { after_pages: cuts });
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
		<h2>{m.split_title()}</h2>
		<button class="secondary small" onclick={oncancel} disabled={busy}>{m.common_cancel()}</button>
	</div>
	<p class="muted">
		{m.split_help()}
	</p>
	<div class="pages">
		{#each { length: pages } as _, i (i)}
			{@const n = i + 1}
			<figure class="page" class:start={n === 1 || cuts.includes(n - 1)}>
				<img src="/api/v1/documents/{documentId}/files/{fileId}/pages/{n}" alt={m.split_page_alt({ n })} loading="lazy" />
				<figcaption>{n}</figcaption>
			</figure>
			{#if n < pages}
				<button
					type="button"
					class="gap"
					class:cut={cuts.includes(n)}
					aria-pressed={cuts.includes(n)}
					aria-label={cuts.includes(n) ? m.split_remove_cut_after({ n }) : m.split_cut_after({ n })}
					title={cuts.includes(n) ? m.split_remove_cut() : m.split_cut_here()}
					onclick={() => toggle(n)}><span>✂</span></button
				>
			{/if}
		{/each}
	</div>
	{#if error}<p class="error">{error}</p>{/if}
	<div class="row">
		<span>{m.split_summary({ n: parts.length, parts: parts.map(range).join(' · ') })}</span>
	</div>
	<div class="row">
		<button onclick={submit} disabled={busy || cuts.length === 0}
			>{busy ? m.split_busy() : m.split_submit({ n: parts.length })}</button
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
</style>
